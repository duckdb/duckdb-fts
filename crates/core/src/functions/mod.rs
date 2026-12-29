//! The scalar functions the index macros are built from.

use duckdb_neo::{
    DuckDBType, Result,
    data_chunk::VectorCollection,
    error::Error,
    extension::Extension,
    signature::{FunctionDocumentationBuilder, FunctionParameter, FunctionParameterKind, SignatureBuilder},
    types::Varchar,
    vector::{StorageKind, VectorReader},
};

mod highlight;
mod last_used;
mod near;
mod pattern;
mod stem;
mod tokenize;

/// The category of the functions in `duckdb_functions()`.
const CATEGORY: &str = "fts";

pub fn register(extension: &Extension) -> Result<()> {
    stem::register(extension)?;
    tokenize::register(extension)?;
    pattern::register(extension)?;
    near::register(extension)?;
    highlight::register(extension)
}

fn signature(description: &str, example: &str) -> SignatureBuilder {
    SignatureBuilder::new().documentation(
        FunctionDocumentationBuilder::new()
            .description(description)
            .add_example("", example)
            .add_category(CATEGORY),
    )
}

fn positional<T: DuckDBType>(name: &str) -> FunctionParameter {
    FunctionParameter::new::<T>(name).kind(FunctionParameterKind::PositionalOnly)
}

/// The arguments of a scalar function.
trait Arguments {
    /// Makes every argument readable: sequences and compressed vectors, also as the elements of a list, are not.
    fn flatten(&mut self) -> Result<()>;

    fn text_reader(&self, index: usize) -> Result<TextReader<'_>>;
}

impl Arguments for VectorCollection {
    fn flatten(&mut self) -> Result<()> {
        for index in 0..self.col_count() {
            let mut vector = self.get_untyped_vector_at_mut(index)?;
            if vector.storage_kind() == StorageKind::Other {
                vector.flatten()?;
            }

            let child_count = vector.children().map_or(0, VectorCollection::col_count);
            let Some(mut children) = vector.children_mut() else {
                continue;
            };
            for index in 0..child_count {
                let mut child = children.get_untyped_vector_at_mut(index)?;
                if child.storage_kind() == StorageKind::Other {
                    child.flatten()?;
                }
            }
        }
        Ok(())
    }

    fn text_reader(&self, index: usize) -> Result<TextReader<'_>> {
        self.get_vector_at::<Varchar>(index)?.reader().map(TextReader)
    }
}

/// Reads a VARCHAR argument, reporting invalid UTF-8 as an error the query can catch.
/// Reading it as a `String` would panic, which invalidates the database.
struct TextReader<'a>(VectorReader<'a, Varchar>);

impl<'a> TextReader<'a> {
    fn get(&self, row: usize) -> Result<Option<&'a str>> {
        self.0
            .get(row)?
            .map(|bytes| std::str::from_utf8(bytes).map_err(|_| Error::invalid_input("Invalid UTF-8 in FTS input")))
            .transpose()
    }
}
