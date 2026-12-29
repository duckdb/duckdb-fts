//! Full-text search for DuckDB.

pub mod index_sql;
pub mod pattern;
pub mod quote;
pub mod re2;
mod sql_assets;
mod sql_template;
mod table_name;
pub mod tokenizer;
pub mod unicode;

pub use table_name::TableName;
