//! Full-text search for DuckDB.
//!
//! `PRAGMA create_fts_index` ([`pragmas`]) expands to SQL ([`index_sql`]) that tokenizes a table into an inverted index
//! in a schema of its own, with macros that search it. The macros call the scalar functions in [`functions`].

use duckdb_neo::{Result, extension::Extension};

mod catalog;
mod functions;
mod index_sql;
mod pattern;
mod pragmas;
mod quote;
mod re2;
mod sql_assets;
mod sql_template;
mod table_name;
mod tokenizer;
mod unicode;

use table_name::TableName;

/// Registers everything the extension provides.
pub fn register(extension: &Extension) -> Result<()> {
    functions::register(extension)?;
    pragmas::register(extension)
}
