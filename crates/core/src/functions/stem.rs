//! `stem`: reduces a word to its stem with one of the Snowball stemmers.

use duckdb_neo::{
    DuckDBType, Result,
    connection::Context,
    data_chunk::VectorCollection,
    error::Error,
    extension::Extension,
    scalar::{ScalarCallbacks, ScalarExecInput, ScalarFunctionBuilder, ScalarInitCallbacks, ScalarInitInput},
    vector::{Unknown, Vector},
};
use fts_snowball::Stemmer;

use super::{TextReader, flatten_arguments, last_used::LastUsed, positional, signature};
use crate::index_sql::NO_STEMMER;

fn find_stemmer(name: &str) -> Result<Stemmer> {
    Stemmer::new(name).ok_or_else(|| {
        Error::invalid_input(format!(
            "Unrecognized stemmer '{name}'. Supported stemmers are: ['{}'], or use '{NO_STEMMER}' for no stemming",
            fts_snowball::algorithm_names().join("', '")
        ))
    })
}

struct Stem;

impl ScalarInitCallbacks for Stem {
    fn init(&self, _context: &Context, _input: ScalarInitInput<'_, Self>) -> Result<LastUsed<Stemmer>> {
        Ok(LastUsed::default())
    }
}

impl ScalarCallbacks for Stem {
    type BindData = ();
    type InitData = LastUsed<Stemmer>;

    fn exec(
        &self,
        _context: &Context,
        _input: ScalarExecInput<'_, Self>,
        init_data: Option<&mut LastUsed<Stemmer>>,
        vectors: &mut VectorCollection,
        output: Vector<'_, Unknown>,
    ) -> Result<()> {
        let stemmers = init_data.ok_or_else(|| Error::internal("stem: the state of the worker is missing"))?;
        flatten_arguments(vectors)?;

        let mut output = output.cast::<String>()?;
        output.set_size(vectors.row_count()?)?;

        let words = TextReader::new(vectors, 0)?;
        let names = TextReader::new(vectors, 1)?;

        let mut writer = output.writer()?;
        for row in 0..writer.len() {
            match (words.get(row)?, names.get(row)?) {
                (Some(word), Some(NO_STEMMER)) => writer.set(row, word)?,
                (Some(word), Some(name)) => writer.set(row, stemmers.get(name, find_stemmer)?.stem(word))?,
                _ => writer.set_null(row)?,
            }
        }
        Ok(())
    }
}

pub fn register(extension: &Extension) -> Result<()> {
    let signature = signature(
        "Reduce a word to its stem with a Snowball stemmer, or 'none' to keep it.",
        "stem('running', 'porter')",
    )
    .param(positional::<String>("input"))
    .param(positional::<String>("stemmer"))
    .return_type(String::logical_type(extension)?);

    ScalarFunctionBuilder::new("stem", signature, Stem)
        .with_init()
        .register(extension)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_stemmers_by_name() {
        assert_eq!(find_stemmer("english").unwrap().stem("generously"), "generous");
        assert_eq!(find_stemmer("porter").unwrap().stem("generously"), "gener");
    }

    #[test]
    fn unknown_names_list_the_supported_stemmers() {
        let error = find_stemmer("klingon").err().unwrap();
        assert!(
            error
                .message
                .starts_with("Unrecognized stemmer 'klingon'. Supported stemmers are: ['arabic', 'armenian', ")
        );
        assert!(error.message.ends_with("'yiddish'], or use 'none' for no stemming"));
    }
}
