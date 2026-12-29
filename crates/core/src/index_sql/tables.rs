//! The tables of the index and the metadata that describes it.

use duckdb_neo::Result;

use super::{
    analysis::{Analyzer, TokenProjection},
    config::{IndexConfig, Stopwords},
    field_lists::{field_length_aggregates, field_list, zero_field_lengths},
    names::IndexNames,
};
use crate::{sql_assets, sql_template::Sql};

const INDEX_FORMAT_VERSION: i64 = 4;
const ANALYZER_VERSION: i64 = 1;

pub(super) fn index_tables_script(config: &IndexConfig, names: &IndexNames, analyzer: &Analyzer) -> Result<Sql> {
    let build_tables = BuildTables::new(names);
    let raw_terms = if config.layered_search {
        RawTermFragments::layered(names, &build_tables)?
    } else {
        RawTermFragments::default()
    };
    let token_projection = if config.layered_search {
        TokenProjection::DocidFieldidPosition
    } else {
        TokenProjection::DocidFieldid
    };
    let field_count = config.input_values.len();

    sql_assets::INDEX_TABLES.render(&[
        ("fts_schema", &names.fts_schema),
        ("input_table", &names.input_table),
        ("input_id", &Sql::identifier(&config.input_id)),
        ("field_values", &field_values(&config.input_values)),
        ("build_terms_table", &build_tables.terms),
        ("build_dict_table", &build_tables.dict),
        ("build_raw_dict_table", &build_tables.raw_dict),
        ("union_fields_query", &tokenize_fields_query(config, names)?),
        ("analyzed_tokens", &analyzer.token_stream(token_projection)?),
        ("raw_term_output", &raw_terms.raw_term_output),
        ("build_position_output", &raw_terms.build_position_output),
        ("build_raw_dict", &raw_terms.build_raw_dict),
        ("raw_dict_table", &raw_terms.raw_dict_table),
        ("raw_dict_join", &raw_terms.raw_dict_join),
        ("rawtermid_select", &raw_terms.rawtermid_select),
        ("position_select", &raw_terms.position_select),
        ("terms_order_by", &terms_order_by(config)),
        ("field_length_aggregates", &field_length_aggregates(field_count)),
        ("zero_field_lengths", &zero_field_lengths(field_count)),
        ("average_field_lengths", &average_field_lengths(field_count)),
        ("total_field_lengths", &total_field_lengths(field_count)),
    ])
}

struct BuildTables {
    terms: Sql,
    dict: Sql,
    raw_dict: Sql,
}

impl BuildTables {
    fn new(names: &IndexNames) -> Self {
        Self {
            terms: names.build_table("terms"),
            dict: names.build_table("dict"),
            raw_dict: names.build_table("raw_dict"),
        }
    }
}

/// The additions for layered search, which also stores unstemmed terms and positions.
#[derive(Default)]
struct RawTermFragments {
    build_raw_dict: Sql,
    raw_dict_table: Sql,
    raw_dict_join: Sql,
    raw_term_output: Sql,
    build_position_output: Sql,
    rawtermid_select: Sql,
    position_select: Sql,
}

impl RawTermFragments {
    fn layered(names: &IndexNames, build_tables: &BuildTables) -> Result<Self> {
        let raw_dict = &build_tables.raw_dict;

        Ok(Self {
            build_raw_dict: sql_assets::BUILD_RAW_DICT.render(&[
                ("build_raw_dict_table", raw_dict),
                ("build_terms_table", &build_tables.terms),
                ("build_dict_table", &build_tables.dict),
            ])?,
            raw_dict_table: sql_assets::RAW_DICT_TABLE
                .render(&[("fts_schema", &names.fts_schema), ("build_raw_dict_table", raw_dict)])?,
            raw_dict_join: Sql::trusted(format!(
                "JOIN temp.{raw_dict} AS build_raw_dict ON build_raw_dict.raw_term = build_terms.raw_term \
                 AND build_raw_dict.termid = build_dict.termid"
            )),
            raw_term_output: Sql::trusted("stemmed_stopped.raw_term,"),
            build_position_output: Sql::trusted(",\n       stemmed_stopped.position"),
            rawtermid_select: Sql::trusted("build_raw_dict.rawtermid,"),
            position_select: Sql::trusted(",\n       build_terms.position::UINTEGER AS position"),
        })
    }
}

fn field_values(input_values: &[String]) -> Sql {
    let rows: Vec<Sql> = input_values
        .iter()
        .enumerate()
        .map(|(field_id, column)| Sql::trusted(format!("({field_id}, {})", Sql::literal(column))))
        .collect();
    Sql::join(&rows, ", ")
}

fn tokenize_fields_query(config: &IndexConfig, names: &IndexNames) -> Result<Sql> {
    let template = if config.layered_search {
        sql_assets::TOKENIZE_POSITIONAL_FIELD
    } else {
        sql_assets::TOKENIZE_FIELD
    };
    let queries = (0i64..)
        .zip(&config.input_values)
        .map(|(field_id, column)| {
            template.render(&[
                ("fts_schema", &names.fts_schema),
                ("input_table", &names.input_table),
                ("input_value", &Sql::identifier(column)),
                ("field_id", &Sql::integer(field_id)),
            ])
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Sql::join(&queries, " UNION ALL "))
}

fn terms_order_by(config: &IndexConfig) -> Sql {
    Sql::trusted(match (config.cluster_terms, config.layered_search) {
        (false, _) => "",
        (true, false) => "ORDER BY build_dict.termid, build_terms.fieldid, build_terms.docid",
        (true, true) => "ORDER BY build_dict.termid, build_raw_dict.rawtermid, build_terms.fieldid, build_terms.docid",
    })
}

fn average_field_lengths(field_count: usize) -> Sql {
    field_list(field_count, |field_id| {
        format!("avg(list_extract(docs.field_lens, {}))::DOUBLE", field_id + 1)
    })
}

fn total_field_lengths(field_count: usize) -> Sql {
    field_list(field_count, |field_id| {
        format!(
            "coalesce(sum(list_extract(docs.field_lens, {})), 0)::HUGEINT",
            field_id + 1
        )
    })
}

pub(super) fn index_metadata_script(config: &IndexConfig, names: &IndexNames) -> Result<Sql> {
    sql_assets::INDEX_METADATA.render(&[
        ("fts_schema", &names.fts_schema),
        ("format_version", &Sql::integer(INDEX_FORMAT_VERSION)),
        ("analyzer_version", &Sql::integer(ANALYZER_VERSION)),
        ("incremental", &Sql::boolean(config.incremental)),
        ("cluster_terms", &Sql::boolean(config.cluster_terms)),
        ("layered_search", &Sql::boolean(config.layered_search)),
        ("positions", &Sql::boolean(config.layered_search)),
        ("stemmer", &Sql::literal(&config.stemmer)),
        ("stopwords", &Sql::literal(&stopwords_description(&config.stopwords))),
        ("tokenizer", &Sql::literal(config.tokenizer.as_str())),
        ("ignore", &Sql::literal(&config.ignore)),
        ("strip_accents", &Sql::boolean(config.strip_accents)),
        ("lower", &Sql::boolean(config.lower)),
        ("analyzer_config", &Sql::literal(&analyzer_description(config))),
    ])
}

fn stopwords_description(stopwords: &Stopwords) -> String {
    match stopwords {
        Stopwords::None => "none".to_owned(),
        Stopwords::English => "english".to_owned(),
        Stopwords::Table(table) => format!("table:{}", table.quoted()),
    }
}

/// Lists the analyzer settings as `name:length:value;`, which the index fingerprint is a hash of.
fn analyzer_description(config: &IndexConfig) -> String {
    let version = ANALYZER_VERSION.to_string();
    let settings = [
        ("version", version.as_str()),
        ("stemmer", &config.stemmer),
        ("tokenizer", config.tokenizer.as_str()),
        ("ignore", &config.ignore),
        ("strip_accents", bool_name(config.strip_accents)),
        ("lower", bool_name(config.lower)),
    ];
    settings
        .iter()
        .map(|(name, value)| format!("{name}:{}:{value};", value.len()))
        .collect()
}

fn bool_name(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index_sql::tests::sample_config;

    #[test]
    fn analyzer_description_counts_bytes() {
        let mut config = sample_config();
        config.ignore = "é;".into();
        config.lower = false;
        assert_eq!(
            analyzer_description(&config),
            "version:1:1;stemmer:6:porter;tokenizer:5:regex;ignore:3:é;;strip_accents:4:true;lower:5:false;"
        );
    }

    #[test]
    fn field_values_are_numbered_and_quoted() {
        assert_eq!(
            field_values(&["title".into(), "it's".into()]).to_string(),
            "(0, 'title'), (1, 'it''s')"
        );
    }
}
