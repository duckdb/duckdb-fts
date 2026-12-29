//! The part of the index that turns text into terms.

use duckdb_neo::Result;

use super::{
    config::{IndexConfig, NO_STEMMER, Stopwords},
    names::IndexNames,
};
use crate::{sql_assets, sql_template::Sql};

/// Renders the steps from raw tokens to indexed terms: stopword removal and stemming.
#[derive(Clone, Copy)]
pub(super) struct Analyzer<'a> {
    fts_schema: &'a Sql,
    stemmer: &'a str,
    filter_stopwords: bool,
}

/// The columns of the token source that an analyzed token keeps besides its term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenProjection {
    TermOnly,
    PositionOffsets,
    DocidFieldid,
    DocidFieldidPosition,
    TokenPosition,
}

impl TokenProjection {
    fn columns(self) -> &'static str {
        match self {
            Self::TermOnly => "",
            Self::PositionOffsets => {
                ",\n       tokenized.position,\n       tokenized.start_offset,\n       tokenized.end_offset"
            }
            Self::DocidFieldid => ",\n       tokenized.docid,\n       tokenized.fieldid",
            Self::DocidFieldidPosition => {
                ",\n       tokenized.docid,\n       tokenized.fieldid,\n       tokenized.position"
            }
            Self::TokenPosition => ",\n       tokenized.token_position",
        }
    }
}

impl<'a> Analyzer<'a> {
    pub(super) fn new(config: &'a IndexConfig, names: &'a IndexNames) -> Self {
        Self {
            fts_schema: &names.fts_schema,
            stemmer: &config.stemmer,
            filter_stopwords: config.stopwords != Stopwords::None,
        }
    }

    pub(super) fn token_stream(&self, projection: TokenProjection) -> Result<Sql> {
        let term_expression = if self.stemmer == NO_STEMMER {
            Sql::trusted("tokenized.raw_term")
        } else {
            let stemmer = Sql::literal(self.stemmer);
            Sql::trusted(format!("stem(tokenized.raw_term, {stemmer})"))
        };
        let stopwords_filter = if self.filter_stopwords {
            Sql::trusted(format!(
                "  AND tokenized.raw_term NOT IN (\n      SELECT sw\n      FROM {}.stopwords\n  )",
                self.fts_schema
            ))
        } else {
            Sql::default()
        };

        sql_assets::ANALYZE_TOKEN_STREAM.render(&[
            ("term_expression", &term_expression),
            ("projected_columns", &Sql::trusted(projection.columns())),
            ("stopwords_filter", &stopwords_filter),
        ])
    }

    pub(super) fn query_analysis(&self) -> Result<Sql> {
        let trailing_stopword = if self.filter_stopwords {
            sql_assets::QUERY_TRAILING_STOPWORD.render(&[("fts_schema", self.fts_schema)])?
        } else {
            Sql::default()
        };

        sql_assets::QUERY_ANALYSIS_CTES.render(&[
            ("fts_schema", self.fts_schema),
            ("analyzed_tokens", &self.token_stream(TokenProjection::TokenPosition)?),
            ("trailing_stopword_token", &trailing_stopword),
        ])
    }
}

/// Fills the stopwords table and creates the macros that analyze documents and queries.
pub(super) fn analysis_script(config: &IndexConfig, names: &IndexNames, analyzer: &Analyzer) -> Result<Sql> {
    let scripts = [
        stopwords_script(&config.stopwords, names)?,
        tokenize_macro(config, names, "tokenize", "fts_tokenize")?,
        tokenize_macro(config, names, "tokenize_spans", "fts_tokenize_spans")?,
        sql_assets::ANALYZE_TEXT_MACRO.render(&[
            ("fts_schema", &names.fts_schema),
            (
                "analyzed_tokens",
                &analyzer.token_stream(TokenProjection::PositionOffsets)?,
            ),
        ])?,
        sql_assets::HIGHLIGHT_MACROS.render(&[
            ("fts_schema", &names.fts_schema),
            ("query_analysis_ctes", &analyzer.query_analysis()?),
        ])?,
    ];
    Ok(Sql::join(&scripts, ""))
}

fn stopwords_script(stopwords: &Stopwords, names: &IndexNames) -> Result<Sql> {
    match stopwords {
        Stopwords::None => Ok(Sql::default()),
        Stopwords::English => sql_assets::ENGLISH_STOPWORDS.render(&[("fts_schema", &names.fts_schema)]),
        Stopwords::Table(table) => {
            sql_assets::IMPORT_STOPWORDS.render(&[("fts_schema", &names.fts_schema), ("stopwords_table", &table.sql())])
        }
    }
}

fn tokenize_macro(
    config: &IndexConfig,
    names: &IndexNames,
    macro_name: &'static str,
    function: &'static str,
) -> Result<Sql> {
    sql_assets::TOKENIZE_MACRO.render(&[
        ("fts_schema", &names.fts_schema),
        ("macro_name", &Sql::trusted(macro_name)),
        ("tokenize_function", &Sql::trusted(function)),
        ("tokenizer", &Sql::literal(config.tokenizer.as_str())),
        ("ignore", &Sql::literal(&config.ignore)),
        ("strip_accents", &Sql::boolean(config.strip_accents)),
        ("lower", &Sql::boolean(config.lower)),
    ])
}
