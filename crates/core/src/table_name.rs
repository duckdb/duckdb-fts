use crate::sql_template::Sql;

/// The name of a table: a schema, a name, and a catalog unless the default one is meant.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TableName {
    pub catalog: Option<String>,
    pub schema: String,
    pub name: String,
}

impl TableName {
    /// The unquoted name of the schema that holds the FTS index on this table.
    pub fn fts_schema_name(&self) -> String {
        format!("fts_{}_{}", self.schema, self.name)
    }

    /// The quoted name of this table, qualified with the catalog if there is one.
    pub(crate) fn sql(&self) -> Sql {
        self.schema_sql(&self.schema).member(&self.name)
    }

    /// The quoted name of the FTS schema, qualified with the catalog if there is one.
    pub(crate) fn fts_schema_sql(&self) -> Sql {
        self.schema_sql(&self.fts_schema_name())
    }

    fn schema_sql(&self, schema: &str) -> Sql {
        match &self.catalog {
            Some(catalog) => Sql::identifier(catalog).member(schema),
            None => Sql::identifier(schema),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualifies_with_the_catalog_if_there_is_one() {
        let mut table = TableName {
            catalog: None,
            schema: "main".into(),
            name: "my \"docs\"".into(),
        };
        assert_eq!(table.fts_schema_name(), "fts_main_my \"docs\"");
        assert_eq!(table.fts_schema_sql().to_string(), r#""fts_main_my ""docs""""#);
        assert_eq!(table.sql().to_string(), r#""main"."my ""docs""""#);

        table.catalog = Some("a.b".into());
        assert_eq!(table.fts_schema_sql().to_string(), r#""a.b"."fts_main_my ""docs""""#);
        assert_eq!(table.sql().to_string(), r#""a.b"."main"."my ""docs""""#);
    }
}
