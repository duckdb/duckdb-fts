//! What the pragmas need to know about the tables, schemas and databases they are called on.

use duckdb_neo::{
    Parameters, Result,
    connection::Connection,
    error::{DuckDBError, Error},
};

use crate::{TableName, quote::quote_literal};

/// A column of the indexed table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub logical_type: String,
    pub not_null: bool,
}

/// Looks things up on a connection in the transaction of the pragma, so that it sees the changes of the transaction
/// and resolves names the way the pragma does.
pub struct Catalog<'c> {
    connection: &'c Connection,
}

impl<'c> Catalog<'c> {
    pub fn new(connection: &'c Connection) -> Self {
        Self { connection }
    }

    /// The rows of a query whose columns are all VARCHAR.
    fn rows<const N: usize>(&self, sql: &str) -> Result<Vec<[Option<String>; N]>> {
        let mut result = self.connection.query(sql, Parameters::None)?;

        let mut rows = Vec::new();
        while let Some(chunk) = result.next_chunk()? {
            let mut readers = Vec::with_capacity(N);
            for column in 0..N {
                readers.push(chunk.get_vector_at::<String>(column)?.reader()?);
            }

            for row in 0..chunk.row_count()? {
                let mut values = [const { None }; N];
                for (value, reader) in values.iter_mut().zip(&readers) {
                    *value = reader.get(row)?.map(str::to_owned);
                }
                rows.push(values);
            }
        }
        Ok(rows)
    }

    fn exists(&self, from: &str) -> Result<bool> {
        Ok(!self.rows::<1>(&format!("SELECT '' FROM {from} LIMIT 1"))?.is_empty())
    }

    pub fn default_schema(&self) -> Result<String> {
        let rows = self.rows("SELECT current_schema()::VARCHAR")?;
        let schema = rows.into_iter().next().and_then(|[schema]| schema);
        Ok(schema.unwrap_or_default())
    }

    pub fn json_is_loaded(&self) -> Result<bool> {
        self.exists("duckdb_extensions() WHERE extension_name = 'json' AND loaded")
    }

    fn database_exists(&self, name: &str) -> Result<bool> {
        self.exists(&format!(
            "duckdb_databases() WHERE {}",
            same_name("database_name", name)
        ))
    }

    /// Whether `parent.child` is a nested schema of the default database.
    fn nested_schema_exists(&self, parent: &str, child: &str) -> Result<bool> {
        self.exists(&format!(
            "duckdb_schemas() WHERE {} AND {} AND {}",
            same_name("parent_schema", parent),
            same_name("schema_name", child),
            in_database(None)
        ))
    }

    /// Whether the table has an index: a schema that holds it.
    pub fn index_exists(&self, table: &TableName) -> Result<bool> {
        self.exists(&format!(
            "duckdb_schemas() WHERE parent_schema IS NULL AND {} AND {}",
            same_name("schema_name", &table.fts_schema_name()),
            in_database(table.catalog.as_deref())
        ))
    }

    pub fn table_exists(&self, table: &TableName) -> Result<bool> {
        self.exists(&format!("duckdb_tables() WHERE {}", is_table(table)))
    }

    pub fn table_macro_exists(&self, name: &TableName) -> Result<bool> {
        self.exists(&format!(
            "duckdb_functions() WHERE function_type = 'table_macro' AND {} AND {} AND {}",
            in_database(name.catalog.as_deref()),
            same_name("schema_name", &name.schema),
            same_name("function_name", &name.name)
        ))
    }

    /// The columns of a table, in its order. A primary key column cannot hold NULL either.
    pub fn columns(&self, table: &TableName) -> Result<Vec<Column>> {
        let is_table = is_table(table);
        let primary_key = self.rows(&format!(
            "SELECT unnest(constraint_column_names)::VARCHAR FROM duckdb_constraints() \
             WHERE constraint_type = 'PRIMARY KEY' AND {is_table}"
        ))?;
        let in_primary_key = |name: &str| {
            primary_key
                .iter()
                .any(|[key]| key.as_deref().is_some_and(|key| key.eq_ignore_ascii_case(name)))
        };

        let columns = self.rows(&format!(
            "SELECT column_name, data_type, (NOT is_nullable)::VARCHAR FROM duckdb_columns() \
             WHERE {is_table} ORDER BY column_index"
        ))?;
        Ok(columns
            .into_iter()
            .map(|[name, logical_type, not_null]| {
                let name = name.unwrap_or_default();
                Column {
                    not_null: not_null.as_deref() == Some("true") || in_primary_key(&name),
                    logical_type: logical_type.unwrap_or_default(),
                    name,
                }
            })
            .collect())
    }

    /// Whether a database can hold triggers: it is in memory, or has storage version v2.0.0 or higher.
    pub fn supports_triggers(&self, database: Option<&str>) -> Result<bool> {
        let rows = self.rows(&format!(
            "SELECT path, tags['storage_version'] FROM duckdb_databases() WHERE {}",
            in_database(database)
        ))?;
        Ok(match rows.into_iter().next() {
            Some([Some(path), version]) if !path.is_empty() => version
                .as_deref()
                .and_then(major_version)
                .is_none_or(|major| major >= 2),
            _ => true,
        })
    }

    /// The table a possibly qualified name refers to, completed with the default schema.
    pub fn resolve(&self, text: &str) -> Result<TableName> {
        let mut parts = split_name(text)?;
        if parts.len() > 3 {
            return Err(nested_schema(text));
        }

        let name = parts.pop().expect("a name has at least one part");
        let Some(schema) = parts.pop() else {
            return Ok(TableName {
                catalog: None,
                schema: self.default_schema()?,
                name,
            });
        };
        let catalog = parts.pop();

        // a.b.c is a nested schema of the default database when `a` is not a database
        if let Some(catalog) = &catalog
            && !self.database_exists(catalog)?
            && self.nested_schema_exists(catalog, &schema)?
        {
            return Err(nested_schema(text));
        }
        Ok(TableName { catalog, schema, name })
    }
}

fn same_name(column: &str, name: &str) -> String {
    format!("lower({column}) = lower({})", quote_literal(name))
}

/// A name without a database refers to the default database or to a temporary table.
fn in_database(database: Option<&str>) -> String {
    match database {
        Some(database) => same_name("database_name", database),
        None => "database_name IN (current_database(), 'temp')".to_owned(),
    }
}

/// The schema is matched by its oid, since a nested schema can have the same name.
fn is_table(table: &TableName) -> String {
    format!(
        "{} AND schema_oid IN (SELECT oid FROM duckdb_schemas() WHERE parent_schema IS NULL AND {}) AND {}",
        in_database(table.catalog.as_deref()),
        same_name("schema_name", &table.schema),
        same_name("table_name", &table.name)
    )
}

/// The major version of a storage version such as `v1.5.0+`.
fn major_version(version: &str) -> Option<u32> {
    let version = version.strip_prefix('v')?;
    let digits = version.find(|c: char| !c.is_ascii_digit()).unwrap_or(version.len());
    version[..digits].parse().ok()
}

fn nested_schema(text: &str) -> Error {
    Error {
        code: DuckDBError::QueryNotImplemented,
        message: format!("FTS does not support nested schemas yet: '{text}' - use at most catalog.schema.table"),
    }
}

/// Splits a name at its dots. A double-quoted part may contain dots, and quotes when they are doubled.
fn split_name(text: &str) -> Result<Vec<String>> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        let part = parts.last_mut().expect("there is always a current part");
        match c {
            '"' if quoted && chars.next_if_eq(&'"').is_some() => part.push('"'),
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(String::new()),
            _ => part.push(c),
        }
    }

    if quoted {
        return Err(Error::invalid_input(format!("Unterminated quote in the name '{text}'")));
    }
    if parts.iter().any(String::is_empty) {
        return Err(Error::invalid_input(format!(
            "Zero-length identifier in the name '{text}'"
        )));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_names_at_dots_outside_quotes() {
        assert_eq!(split_name("t").unwrap(), ["t"]);
        assert_eq!(split_name("db.s.t").unwrap(), ["db", "s", "t"]);
        assert_eq!(split_name(r#""a.b".c"#).unwrap(), ["a.b", "c"]);
        assert_eq!(split_name(r#""say ""hi""".t"#).unwrap(), [r#"say "hi""#, "t"]);
        assert_eq!(split_name(r#"a"b.c"d.e"#).unwrap(), ["ab.cd", "e"]);
    }

    #[test]
    fn rejects_malformed_names() {
        for name in ["", ".", "a.", ".a", "a..b", "\"\"", "a.\"\""] {
            let error = split_name(name).unwrap_err();
            assert_eq!(error.message, format!("Zero-length identifier in the name '{name}'"));
        }
        for name in ["\"a", "a.\"\"\""] {
            let error = split_name(name).unwrap_err();
            assert_eq!(error.message, format!("Unterminated quote in the name '{name}'"));
        }
    }

    #[test]
    fn reads_the_major_storage_version() {
        assert_eq!(major_version("v1.5.0+"), Some(1));
        assert_eq!(major_version("v2.0.0"), Some(2));
        assert_eq!(major_version("v10"), Some(10));
        assert_eq!(major_version("latest"), None);
        assert_eq!(major_version("v"), None);
        assert_eq!(major_version(""), None);
    }
}
