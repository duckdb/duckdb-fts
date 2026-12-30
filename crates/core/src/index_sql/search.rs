//! The macros that search the index.

use duckdb_neo::Result;

use super::{
    analysis::{Analyzer, TokenProjection},
    names::IndexNames,
};
use crate::{sql_assets, sql_template::Sql};

pub(super) fn match_macro(names: &IndexNames, analyzer: &Analyzer) -> Result<Sql> {
    sql_assets::MATCH_BM25.render(&[
        ("fts_schema", &names.fts_schema),
        ("analyzed_tokens", &analyzer.token_stream(TokenProjection::TermOnly)?),
        ("field_scoring_config_ctes", &field_scoring_config(names)?),
        ("field_scoring_score_ctes", &field_scoring_scores(names)?),
    ])
}

/// The tables with term statistics that layered search needs.
pub(super) fn layered_sidecars_script(names: &IndexNames) -> Result<Sql> {
    sql_assets::LAYERED_SIDECARS.render(&[
        ("fts_schema", &names.fts_schema),
        ("term_stats_term_index", &names.object("term_stats_term_idx")),
        ("term_grams_gram_index", &names.object("term_grams_gram_idx")),
        ("term_prefixes_prefix_index", &names.object("term_prefixes_prefix_idx")),
        ("raw_term_grams_gram_index", &names.object("raw_term_grams_gram_idx")),
    ])
}

pub(super) fn layered_search_macros(names: &IndexNames, analyzer: &Analyzer) -> Result<Sql> {
    let fts_schema = ("fts_schema", &names.fts_schema);
    let scoring_config = field_scoring_config(names)?;

    let macros = [
        sql_assets::SEARCH_LAYERED_BM25.render(&[
            fts_schema,
            ("query_analysis_ctes", &analyzer.query_analysis()?),
            ("field_scoring_config_ctes", &scoring_config),
            ("field_scoring_score_ctes", &field_scoring_scores(names)?),
        ])?,
        sql_assets::SEARCH_LAYERED_PATTERN.render(&[fts_schema, ("field_scoring_config_ctes", &scoring_config)])?,
        sql_assets::SEARCH_LAYERED_BM25_DISPATCH.render(&[fts_schema])?,
        sql_assets::MATCH_LAYERED_BM25.render(&[fts_schema])?,
    ];
    Ok(Sql::join(&macros, ""))
}

pub(super) fn structured_query_macros(names: &IndexNames) -> Result<Sql> {
    let fts_schema = ("fts_schema", &names.fts_schema);
    let validation = ScoringParameters::STRUCTURED_QUERY.validation(names)?;

    let macros = [
        sql_assets::SEARCH_LAYERED_BM25_QUERY.render(&[fts_schema, ("field_scoring_validation_ctes", &validation)])?,
        sql_assets::MATCH_LAYERED_BM25_QUERY.render(&[fts_schema])?,
    ];
    Ok(Sql::join(&macros, ""))
}

fn field_scoring_config(names: &IndexNames) -> Result<Sql> {
    sql_assets::FIELD_SCORING_CONFIG_CTES.render(&[
        ("fts_schema", &names.fts_schema),
        (
            "field_scoring_validation_ctes",
            &ScoringParameters::SEARCH.validation(names)?,
        ),
    ])
}

fn field_scoring_scores(names: &IndexNames) -> Result<Sql> {
    sql_assets::FIELD_SCORING_SCORE_CTES.render(&[("fts_schema", &names.fts_schema)])
}

/// Where a search macro keeps its scoring parameters: a CTE and the names of its columns.
struct ScoringParameters {
    params: &'static str,
    field_weights: &'static str,
    field_b: &'static str,
    scoring_model: &'static str,
    tie_breaker: &'static str,
    default_b: &'static str,
    /// Whether the macro has a `requested_fields` CTE to check.
    has_requested_fields: bool,
}

impl ScoringParameters {
    const SEARCH: Self = Self {
        params: "params",
        field_weights: "field_weights",
        field_b: "field_b",
        scoring_model: "scoring_model",
        tie_breaker: "tie_breaker",
        default_b: "default_b",
        has_requested_fields: true,
    };

    const STRUCTURED_QUERY: Self = Self {
        params: "query_params",
        field_weights: "scoring_weights",
        field_b: "scoring_field_b",
        scoring_model: "scoring_model",
        tie_breaker: "scoring_tie_breaker",
        default_b: "bm25_b",
        has_requested_fields: false,
    };

    fn validation(&self, names: &IndexNames) -> Result<Sql> {
        let requested_fields_validation = if self.has_requested_fields {
            unknown_requested_fields(names)
        } else {
            Sql::default()
        };

        sql_assets::FIELD_SCORING_VALIDATION_CTES.render(&[
            ("fts_schema", &names.fts_schema),
            ("params", &Sql::identifier(self.params)),
            ("field_weights", &Sql::identifier(self.field_weights)),
            ("field_b", &Sql::identifier(self.field_b)),
            ("scoring_model", &Sql::identifier(self.scoring_model)),
            ("tie_breaker", &Sql::identifier(self.tie_breaker)),
            ("default_b", &Sql::identifier(self.default_b)),
            ("requested_fields_validation", &requested_fields_validation),
        ])
    }
}

/// Reported before errors in the weighting maps because `fields` selects what is searched at all.
/// Empty `fields` are valid: they select nothing and return no rows.
fn unknown_requested_fields(names: &IndexNames) -> Sql {
    Sql::trusted(format!(
        "
    UNION ALL
    SELECT 15 AS priority,
           'fields contains unknown field: ' || field AS message
    FROM requested_fields
    WHERE field NOT IN (SELECT field FROM {}.fields)",
        names.fts_schema
    ))
}
