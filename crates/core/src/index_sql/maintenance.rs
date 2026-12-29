//! The scripts that make an index follow the changes of its table.

use std::collections::HashSet;

use duckdb_neo::Result;

use super::{
    analysis::{Analyzer, TokenProjection},
    config::IndexConfig,
    field_lists::{field_length_aggregates, field_list, zero_field_lengths},
    names::IndexNames,
    triggers::{self, PhaseAction, TriggerGroup, TriggerPhase},
};
use crate::{
    sql_assets,
    sql_template::{Binding, Sql},
};

pub(super) fn maintenance_script(config: &IndexConfig, names: &IndexNames, analyzer: &Analyzer) -> Result<Sql> {
    let layout = TermsLayout::of(config);
    let mut scripts = vec![sql_assets::INCREMENTAL_INDEX_SETUP.render(&[
        ("index_name", &names.object("docs_name_idx")),
        ("fts_schema", &names.fts_schema),
    ])?];
    if layout == TermsLayout::Clustered {
        scripts.push(sql_assets::CLUSTERED_INCREMENTAL_INDEX_SETUP.render(&[
            ("fts_schema", &names.fts_schema),
            ("terms_storage_table", &terms_storage_table()),
        ])?);
    }

    for phase in TriggerPhase::ALL {
        let script = PhaseScript {
            config,
            names,
            analyzer,
            phase,
            rows: phase_rows(phase, config),
            input_id: Sql::identifier(&config.input_id),
        };
        scripts.push(script.render(layout)?);
    }
    Ok(Sql::join(&scripts, ""))
}

/// How the postings are stored, which decides the triggers that maintain them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermsLayout {
    Plain,
    /// A view hides a storage table, so that the triggers can append to it.
    Clustered,
    Layered,
}

impl TermsLayout {
    fn of(config: &IndexConfig) -> Self {
        if config.layered_search {
            Self::Layered
        } else if config.cluster_terms {
            Self::Clustered
        } else {
            Self::Plain
        }
    }
}

fn terms_storage_table() -> Sql {
    Sql::identifier("__terms_storage")
}

/// The row source of the documents that a phase indexes or removes.
fn phase_rows(phase: TriggerPhase, config: &IndexConfig) -> Sql {
    match phase {
        TriggerPhase::Insert => Sql::trusted("fts_new_rows"),
        TriggerPhase::Delete => Sql::trusted("fts_old_rows"),
        TriggerPhase::UpdateDelete => changed_rows(config, "fts_old_rows", "fts_new_rows"),
        TriggerPhase::UpdateInsert => changed_rows(config, "fts_new_rows", "fts_old_rows"),
    }
}

/// The rows an UPDATE gave another document id or text. EXCEPT ALL keeps duplicate ids, so the
/// unique index on `docs(name)` rejects them as it does for INSERT.
fn changed_rows(config: &IndexConfig, from: &str, other: &str) -> Sql {
    let columns = distinct_columns(&config.input_id, &config.input_values);
    // Collations can make different texts equal, so the bytes are compared as well.
    let compared: Vec<Sql> = columns
        .iter()
        .map(|column| Sql::trusted(format!("{column}, encode({column}::VARCHAR)")))
        .collect();

    let columns = Sql::join(&columns, ", ");
    let compared = Sql::join(&compared, ", ");
    Sql::trusted(format!(
        "(SELECT {columns} FROM (SELECT {compared} FROM {from} EXCEPT ALL SELECT {compared} FROM {other}))"
    ))
}

/// The indexed columns without repetitions, which a derived table would rename. Column names are
/// case-insensitive.
fn distinct_columns(input_id: &str, input_values: &[String]) -> Vec<Sql> {
    let mut seen = HashSet::new();
    std::iter::once(input_id)
        .chain(input_values.iter().map(String::as_str))
        .filter(|column| seen.insert(column.to_ascii_lowercase()))
        .map(Sql::identifier)
        .collect()
}

/// Renders the triggers of one phase.
struct PhaseScript<'a> {
    config: &'a IndexConfig,
    names: &'a IndexNames,
    analyzer: &'a Analyzer<'a>,
    phase: TriggerPhase,
    rows: Sql,
    input_id: Sql,
}

impl PhaseScript<'_> {
    fn render(&self, layout: TermsLayout) -> Result<Sql> {
        match (self.phase.action(), layout) {
            (PhaseAction::Index, TermsLayout::Plain) => self.insert_triggers(),
            (PhaseAction::Index, TermsLayout::Clustered) => self.clustered_insert_triggers(),
            (PhaseAction::Index, TermsLayout::Layered) => self.layered_insert_triggers(),
            (PhaseAction::Remove, TermsLayout::Plain) => self.delete_triggers(&Sql::default(), &Sql::default()),
            (PhaseAction::Remove, TermsLayout::Clustered) => self.clustered_delete_triggers(),
            (PhaseAction::Remove, TermsLayout::Layered) => self.layered_delete_triggers(),
        }
    }

    fn render_triggers(&self, group: &TriggerGroup, bindings: &[Binding]) -> Result<Sql> {
        let event = self.phase.event();
        let trigger_event = event.sql();
        let transition_tables = event.transition_tables();
        let triggers: Vec<(String, Sql)> = group
            .steps
            .iter()
            .map(|step| (format!("trigger_{step}"), self.phase.trigger_name(self.names, step)))
            .collect();

        let mut all_bindings: Vec<Binding> = vec![
            ("trigger_event", &trigger_event),
            ("transition_tables", &transition_tables),
            ("input_table", &self.names.input_table),
            ("fts_schema", &self.names.fts_schema),
        ];
        all_bindings.extend(triggers.iter().map(|(placeholder, name)| (placeholder.as_str(), name)));
        all_bindings.extend_from_slice(bindings);
        group.template.render(&all_bindings)
    }

    fn insert_triggers(&self) -> Result<Sql> {
        let fields_query = self.inserted_fields_query(false)?;
        let token_ctes = self.insert_token_ctes(&fields_query, TokenProjection::DocidFieldid)?;
        let none = Sql::default();

        self.render_insert_triggers(
            &triggers::INSERT,
            &fields_query,
            &token_ctes,
            &[
                ("terms_insert_columns", &Sql::trusted("docid, fieldid, termid")),
                ("layered_term_select", &none),
                ("raw_dict_join", &none),
                ("insert_terms_order_by", &none),
                ("layered_insert_new_terms_triggers", &none),
                ("layered_insert_df_triggers", &none),
            ],
        )
    }

    fn layered_insert_triggers(&self) -> Result<Sql> {
        let fields_query = self.inserted_fields_query(true)?;
        let token_ctes = self.insert_token_ctes(&fields_query, TokenProjection::DocidFieldidPosition)?;

        let new_terms_triggers =
            self.render_triggers(&triggers::LAYERED_INSERT_NEW_TERMS, &[("token_ctes", &token_ctes)])?;
        let df_triggers = self.render_triggers(
            &triggers::LAYERED_INSERT_DF,
            &[
                ("input_id", &self.input_id),
                ("new_rows", &self.rows),
                ("affected_termids", &self.affected_termids(&token_ctes)?),
            ],
        )?;
        let raw_dict_join = Sql::trusted(format!(
            "JOIN {}.raw_dict AS rd ON rd.raw_term = ss.raw_term AND rd.termid = d.termid",
            self.names.fts_schema
        ));

        self.render_insert_triggers(
            &triggers::INSERT,
            &fields_query,
            &token_ctes,
            &[
                (
                    "terms_insert_columns",
                    &Sql::trusted("docid, fieldid, termid, rawtermid, position"),
                ),
                (
                    "layered_term_select",
                    &Sql::trusted(", rd.rawtermid,\n           ss.position"),
                ),
                ("raw_dict_join", &raw_dict_join),
                (
                    "insert_terms_order_by",
                    &Sql::trusted("ORDER BY d.termid, rd.rawtermid, ss.fieldid, ss.docid"),
                ),
                ("layered_insert_new_terms_triggers", &new_terms_triggers),
                ("layered_insert_df_triggers", &df_triggers),
            ],
        )
    }

    fn clustered_insert_triggers(&self) -> Result<Sql> {
        let fields_query = self.inserted_fields_query(false)?;
        let token_ctes = sql_assets::CLUSTERED_INSERT_TOKEN_CTES.render(&[
            ("new_docs_cte", &self.new_docs_with_existing_ids()?),
            ("union_fields_query", &fields_query),
            (
                "analyzed_tokens",
                &self.analyzer.token_stream(TokenProjection::DocidFieldid)?,
            ),
        ])?;

        self.render_insert_triggers(
            &triggers::CLUSTERED_INSERT,
            &fields_query,
            &token_ctes,
            &[("terms_storage_table", &terms_storage_table())],
        )
    }

    /// Adds the bindings that the insert triggers of every layout have in common.
    fn render_insert_triggers(
        &self,
        group: &TriggerGroup,
        fields_query: &Sql,
        token_ctes: &Sql,
        layout_bindings: &[Binding],
    ) -> Result<Sql> {
        let field_count = self.config.input_values.len();
        let new_docs = self.new_docs_with_next_ids()?;
        let analyzed_tokens = self.analyzer.token_stream(TokenProjection::DocidFieldid)?;
        let field_length_aggregates = field_length_aggregates(field_count);
        let zero_field_lengths = zero_field_lengths(field_count);
        let stats_update = self.stats_update()?;

        let mut bindings: Vec<Binding> = vec![
            ("docs_new_docs_cte", &new_docs),
            ("union_fields_query", fields_query),
            ("analyzed_tokens", &analyzed_tokens),
            ("field_length_aggregates", &field_length_aggregates),
            ("zero_field_lengths", &zero_field_lengths),
            ("token_ctes", token_ctes),
            ("input_id", &self.input_id),
            ("new_rows", &self.rows),
            ("stats_delta_update", &stats_update),
        ];
        bindings.extend_from_slice(layout_bindings);
        self.render_triggers(group, &bindings)
    }

    fn inserted_fields_query(&self, with_positions: bool) -> Result<Sql> {
        let template = if with_positions {
            sql_assets::TOKENIZE_INSERTED_POSITIONAL_FIELD
        } else {
            sql_assets::TOKENIZE_INSERTED_FIELD
        };
        self.union_fields(|column| {
            template.render(&[
                ("fts_schema", &self.names.fts_schema),
                ("input_value", &Sql::identifier(column)),
                ("input_value_string", &Sql::literal(column)),
            ])
        })
    }

    fn union_fields(&self, query: impl Fn(&str) -> Result<Sql>) -> Result<Sql> {
        let columns = self.config.input_values.iter();
        let queries = columns.map(|column| query(column)).collect::<Result<Vec<_>>>()?;
        Ok(Sql::join(&queries, " UNION ALL "))
    }

    fn insert_token_ctes(&self, fields_query: &Sql, projection: TokenProjection) -> Result<Sql> {
        sql_assets::LAYERED_INSERT_TOKEN_CTES.render(&[
            ("new_docs_cte", &self.new_docs_with_existing_ids()?),
            ("union_fields_query", fields_query),
            ("analyzed_tokens", &self.analyzer.token_stream(projection)?),
        ])
    }

    /// The new documents with the ids that the first trigger of the phase gives them.
    fn new_docs_with_next_ids(&self) -> Result<Sql> {
        sql_assets::INSERT_DOCS_CTE.render(&self.new_docs_bindings(&self.new_docs_columns()))
    }

    /// The new documents with the same ids, for the triggers that run after the first one.
    fn new_docs_with_existing_ids(&self) -> Result<Sql> {
        sql_assets::INSERT_TOKEN_DOCS_CTE.render(&self.new_docs_bindings(&self.new_docs_columns()))
    }

    fn new_docs_bindings<'a>(&'a self, columns: &'a Sql) -> [Binding<'a>; 4] {
        [
            ("fts_schema", &self.names.fts_schema),
            ("input_id", &self.input_id),
            ("new_rows", &self.rows),
            ("input_value_select_list", columns),
        ]
    }

    fn new_docs_columns(&self) -> Sql {
        let columns: Vec<Sql> = self
            .config
            .input_values
            .iter()
            .map(|column| {
                let column = Sql::identifier(column);
                Sql::trusted(format!("fts_new_rows.{column} AS {column}"))
            })
            .collect();
        Sql::join(&columns, ",\n                   ")
    }

    fn affected_termids(&self, token_ctes: &Sql) -> Result<Sql> {
        let query = sql_assets::LAYERED_AFFECTED_TERM_IDS.render(&[("fts_schema", &self.names.fts_schema)])?;
        Ok(Sql::join(&[token_ctes.clone(), query], ""))
    }

    fn delete_triggers(&self, before_terms: &Sql, after_df: &Sql) -> Result<Sql> {
        self.render_triggers(
            &triggers::DELETE,
            &[
                ("input_id", &self.input_id),
                ("old_rows", &self.rows),
                ("stats_delta_update", &self.stats_update()?),
                ("layered_delete_before_terms_triggers", before_terms),
                ("layered_delete_after_df_triggers", after_df),
            ],
        )
    }

    fn layered_delete_triggers(&self) -> Result<Sql> {
        let before_terms = self.render_triggers(
            &triggers::LAYERED_DELETE_BEFORE_TERMS,
            &[("input_id", &self.input_id), ("old_rows", &self.rows)],
        )?;
        let affected_termids = self.affected_termids(&self.delete_token_ctes()?)?;
        let after_df = self.render_triggers(
            &triggers::LAYERED_DELETE_AFTER_DF,
            &[("affected_termids", &affected_termids)],
        )?;

        self.delete_triggers(&before_terms, &after_df)
    }

    fn clustered_delete_triggers(&self) -> Result<Sql> {
        self.render_triggers(
            &triggers::CLUSTERED_DELETE,
            &[
                ("terms_storage_table", &terms_storage_table()),
                ("stats_delta_update", &self.stats_update()?),
                ("input_id", &self.input_id),
                ("old_rows", &self.rows),
            ],
        )
    }

    fn delete_token_ctes(&self) -> Result<Sql> {
        let fields_query = self.union_fields(|column| {
            sql_assets::TOKENIZE_DELETED_FIELD.render(&[
                ("fts_schema", &self.names.fts_schema),
                ("input_value", &Sql::identifier(column)),
                ("old_rows", &self.rows),
            ])
        })?;

        sql_assets::DELETE_TOKEN_CTES.render(&[
            ("union_fields_query", &fields_query),
            (
                "analyzed_tokens",
                &self.analyzer.token_stream(TokenProjection::TermOnly)?,
            ),
        ])
    }

    fn stats_update(&self) -> Result<Sql> {
        let operation = match self.phase.action() {
            PhaseAction::Index => "+",
            PhaseAction::Remove => "-",
        };
        let field_count = self.config.input_values.len();
        let new_total = |field_id: usize| {
            let position = field_id + 1;
            format!("list_extract(fts_stats.total_field_lens, {position}) {operation} delta.field_len_{field_id}")
        };
        let averages = field_list(field_count, |field_id| {
            let total = new_total(field_id);
            format!("({total})::DOUBLE / (fts_stats.num_docs {operation} delta.num_docs)")
        });
        let totals = field_list(field_count, |field_id| format!("({})::HUGEINT", new_total(field_id)));

        sql_assets::STATS_DELTA_UPDATE.render(&[
            ("fts_schema", &self.names.fts_schema),
            ("operation", &Sql::trusted(operation)),
            ("average_field_lengths", &averages),
            ("total_field_lengths", &totals),
            ("delta_field_lengths", &delta_field_lengths(field_count)),
            ("changed_rows", &self.rows),
            ("input_id", &self.input_id),
        ])
    }
}

fn delta_field_lengths(field_count: usize) -> Sql {
    let columns: Vec<Sql> = (0..field_count)
        .map(|field_id| {
            let position = field_id + 1;
            Sql::trusted(format!(
                "coalesce(sum(list_extract(docs.field_lens, {position})), 0)::HUGEINT AS field_len_{field_id}"
            ))
        })
        .collect();
    Sql::join(&columns, ",\n                       ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distinct(input_id: &str, input_values: &[&str]) -> String {
        let input_values: Vec<String> = input_values.iter().map(|value| value.to_string()).collect();
        Sql::join(&distinct_columns(input_id, &input_values), " ").to_string()
    }

    #[test]
    fn keeps_the_first_spelling_of_each_column() {
        assert_eq!(distinct("id", &["body"]), r#""id" "body""#);
        assert_eq!(
            distinct("id", &["ID", "Body", "id_1", "bODY", "Body"]),
            r#""id" "Body" "id_1""#
        );
    }

    #[test]
    fn ignores_the_case_of_ascii_letters_only() {
        assert_eq!(distinct("é", &["É", "é", "éA", "éa"]), r#""é" "É" "éA""#);
    }
}
