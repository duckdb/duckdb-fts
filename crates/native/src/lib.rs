use duckdb_neo::{Result, duckdb_entrypoint_c_api_v2, extension::Extension};

#[duckdb_entrypoint_c_api_v2(extension_name = "fts", api_version = "v2.1.0-alpha62611")]
pub fn entrypoint(extension: &Extension) -> Result<()> {
    fts_core::register(extension)
}
