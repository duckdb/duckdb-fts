//! `fts_analyze_pattern`: how to look up the terms that match a wildcard or regex pattern.

use duckdb_neo::{
    AsDuckDB, DuckDBType, Result, connection::Context, data_chunk::VectorCollection, enums::FunctionProperty,
    extension::Extension, scalar::MicroScalar, vector::Vector,
};

use super::{Arguments, positional, signature};
use crate::pattern::analyze_pattern;

/// Either the lookup or an error message is NULL. The verification pattern is empty for an invalid pattern.
#[derive(AsDuckDB)]
#[duckdb(writer)]
struct AnalyzedPattern {
    verification_pattern: String,
    lookup_kind: Option<String>,
    lookup_literal: Option<String>,
    error_message: Option<String>,
}

fn exec(_context: &Context, vectors: &mut VectorCollection, mut output: Vector<'_, AnalyzedPattern>) -> Result<()> {
    vectors.flatten()?;

    let patterns = vectors.text_reader(0)?;
    let modes = vectors.text_reader(1)?;

    let mut writer = output.row_writer()?;
    for row in 0..writer.len() {
        match analyze_pattern(patterns.get(row)?, modes.get(row)?) {
            Ok(analysis) => {
                writer.verification_pattern.set(row, &analysis.verification_pattern)?;
                writer.lookup_kind.set(row, analysis.lookup_kind.into())?;
                writer.lookup_literal.set(row, &analysis.lookup_literal)?;
                writer.error_message.set_null(row)?;
            }
            Err(message) => {
                writer.verification_pattern.set(row, "")?;
                writer.lookup_kind.set_null(row)?;
                writer.lookup_literal.set_null(row)?;
                writer.error_message.set(row, message)?;
            }
        }
        writer.set_valid(row)?;
    }
    Ok(())
}

pub fn register(extension: &Extension) -> Result<()> {
    let signature = signature(
        "Find the literal to look up in the index, and the regular expression to verify, for a 'wildcard' or 'regex' \
         pattern.",
        "fts_analyze_pattern('data*', 'wildcard')",
    )
    .param(positional::<String>("pattern"))
    .param(positional::<String>("mode"))
    .return_type(AnalyzedPattern::logical_type(extension)?);

    MicroScalar::with_signature("fts_analyze_pattern", signature, exec)
        .set_property(FunctionProperty::HasSpecialNullHandling(true))
        .register(extension)
}
