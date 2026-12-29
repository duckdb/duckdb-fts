//! Full-text search for DuckDB.
//!
//! The macros of an index, whose SQL comes from [`index_sql`], call the scalar functions in [`functions`].

use duckdb_neo::{Result, extension::Extension};

mod functions;
pub mod index_sql;
mod pattern;
pub mod quote;
mod re2;
mod sql_assets;
mod sql_template;
mod table_name;
mod tokenizer;
mod unicode;

pub use table_name::TableName;

/// Registers everything the extension provides.
pub fn register(extension: &Extension) -> Result<()> {
    functions::register(extension)
}
