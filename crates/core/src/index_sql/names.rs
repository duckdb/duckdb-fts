use crate::{TableName, sql_template::Sql};

/// The names the scripts of one index refer to.
pub(super) struct IndexNames {
    fts_schema_name: String,
    pub(super) fts_schema: Sql,
    pub(super) input_table: Sql,
}

impl IndexNames {
    pub(super) fn new(table: &TableName) -> Self {
        Self {
            fts_schema_name: table.fts_schema_name(),
            fts_schema: table.fts_schema_sql(),
            input_table: table.sql(),
        }
    }

    /// An object that belongs to this index, such as a trigger or an index on one of its tables.
    pub(super) fn object(&self, name: &str) -> Sql {
        Sql::identifier(&format!("__fts_{}_{name}", self.fts_schema_name))
    }

    /// A temporary table that exists while the index is built.
    pub(super) fn build_table(&self, contents: &str) -> Sql {
        Sql::identifier(&format!("__fts_build_{contents}_{}", self.fts_schema_name))
    }
}
