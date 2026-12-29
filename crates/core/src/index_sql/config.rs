use std::{fmt, str::FromStr};

use duckdb_neo::Error;

use crate::TableName;

/// The name that stands for no stemming.
pub const NO_STEMMER: &str = "none";

/// The names of the stopword lists that are not tables.
pub const NO_STOPWORDS: &str = "none";
pub const ENGLISH_STOPWORDS: &str = "english";

/// What to index and how, as given to `PRAGMA create_fts_index`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexConfig {
    pub input_table: TableName,
    /// The column that identifies a document.
    pub input_id: String,
    /// The columns whose text is searched.
    pub input_values: Vec<String>,
    /// The name of a Snowball stemmer, or [`NO_STEMMER`].
    pub stemmer: String,
    pub stopwords: Stopwords,
    pub tokenizer: Tokenizer,
    /// The regular expression that separates tokens.
    pub ignore: String,
    pub strip_accents: bool,
    pub lower: bool,
    /// Keep the index up to date with triggers.
    pub incremental: bool,
    /// Store the postings ordered by term.
    pub cluster_terms: bool,
    /// Store positions and term statistics for the layered search macros.
    pub layered_search: bool,
    /// Create the macros for structured queries, which need the json extension.
    pub structured_queries: bool,
}

/// The words that are left out of the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopwords {
    None,
    English,
    /// The rows of a table with a single column.
    Table(TableName),
}

/// The description that the metadata of an index keeps.
impl fmt::Display for Stopwords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str(NO_STOPWORDS),
            Self::English => f.write_str(ENGLISH_STOPWORDS),
            Self::Table(table) => write!(f, "table:{}", table.sql()),
        }
    }
}

/// How text is split into tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tokenizer {
    Regex,
    OpenSearchStandard,
}

impl Tokenizer {
    const ALL: [Self; 2] = [Self::Regex, Self::OpenSearchStandard];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Regex => "regex",
            Self::OpenSearchStandard => "opensearch_standard",
        }
    }
}

impl FromStr for Tokenizer {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|tokenizer| tokenizer.as_str() == name)
            .ok_or_else(|| {
                Error::invalid_input(format!(
                    "Unrecognized tokenizer '{name}'. Supported tokenizers are: ['{}']",
                    Self::ALL.map(Self::as_str).join("', '")
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_names_round_trip() {
        for tokenizer in Tokenizer::ALL {
            assert_eq!(tokenizer.as_str().parse::<Tokenizer>().unwrap(), tokenizer);
        }
        assert_eq!(
            "Regex".parse::<Tokenizer>().unwrap_err().message,
            "Unrecognized tokenizer 'Regex'. Supported tokenizers are: ['regex', 'opensearch_standard']"
        );
    }
}
