//! The SQL scripts behind the FTS pragmas.

mod analysis;
mod config;
mod field_lists;
mod maintenance;
mod names;
mod search;
mod tables;
mod triggers;

use duckdb_neo::Result;

pub use self::config::{ENGLISH_STOPWORDS, IndexConfig, NO_STEMMER, NO_STOPWORDS, Stopwords, Tokenizer};
use self::{analysis::Analyzer, names::IndexNames};
use crate::{TableName, sql_assets, sql_template::Sql};

/// The script that creates an index, replacing the existing one.
///
/// Set `drop_existing_triggers` if the database supports triggers, since an older index may have
/// left some on the table.
pub fn create_index_sql(config: &IndexConfig, drop_existing_triggers: bool) -> Result<String> {
    let names = IndexNames::new(&config.input_table);
    let analyzer = Analyzer::new(config, &names);
    let mut scripts = Vec::new();

    if drop_existing_triggers {
        scripts.push(triggers::drop_triggers(&names));
    }
    scripts.push(sql_assets::SCHEMA_SETUP.render(&[("fts_schema", &names.fts_schema)])?);
    scripts.push(analysis::analysis_script(config, &names, &analyzer)?);
    scripts.push(tables::index_tables_script(config, &names, &analyzer)?);
    scripts.push(tables::index_metadata_script(config, &names)?);
    scripts.push(search::match_macro(&names, &analyzer)?);
    if config.layered_search {
        scripts.push(search::layered_sidecars_script(&names)?);
        scripts.push(search::layered_search_macros(&names, &analyzer)?);
        if config.structured_queries {
            scripts.push(search::structured_query_macros(&names)?);
        }
    }
    if config.incremental {
        scripts.push(maintenance::maintenance_script(config, &names, &analyzer)?);
    }

    Ok(Sql::join(&scripts, "").into_string())
}

/// The script that adds the structured query macros to an index with layered search.
pub fn structured_query_macros_sql(input_table: &TableName) -> Result<String> {
    let names = IndexNames::new(input_table);
    Ok(search::structured_query_macros(&names)?.into_string())
}

/// The script that drops the triggers of any index on a table.
pub fn drop_triggers_sql(input_table: &TableName) -> String {
    triggers::drop_triggers(&IndexNames::new(input_table)).into_string()
}

#[cfg(test)]
mod tests;
