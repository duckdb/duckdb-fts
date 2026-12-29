//! Strict one-pass rendering of SQL templates with `{{name}}` placeholders.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt,
};

use duckdb_neo::{Error, Result};

use crate::quote::{quote_identifier, quote_literal};

const OPEN: &str = "{{";
const CLOSE: &str = "}}";

/// SQL text that is safe to embed in other SQL: quoted input, or a fragment the extension controls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sql(Cow<'static, str>);

impl Sql {
    pub(crate) fn identifier(name: &str) -> Self {
        Self(quote_identifier(name).into())
    }

    /// The identifier `name` qualified by this one.
    pub(crate) fn member(&self, name: &str) -> Self {
        Self(format!("{self}.{}", quote_identifier(name)).into())
    }

    pub(crate) fn literal(value: &str) -> Self {
        Self(quote_literal(value).into())
    }

    pub(crate) fn integer(value: i64) -> Self {
        Self(value.to_string().into())
    }

    pub(crate) fn boolean(value: bool) -> Self {
        Self(if value { "true" } else { "false" }.into())
    }

    /// Takes the text as it is, so it must not contain unquoted user input.
    pub(crate) fn trusted(sql: impl Into<Cow<'static, str>>) -> Self {
        Self(sql.into())
    }

    pub(crate) fn join(parts: &[Sql], separator: &'static str) -> Self {
        let parts: Vec<&str> = parts.iter().map(|part| part.0.as_ref()).collect();
        Self(parts.join(separator).into())
    }

    pub(crate) fn into_string(self) -> String {
        self.0.into_owned()
    }
}

impl fmt::Display for Sql {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The name of a placeholder and the SQL that replaces it.
pub(crate) type Binding<'a> = (&'a str, &'a Sql);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Template {
    source: &'static str,
    sql: &'static str,
}

impl Template {
    /// Panics on carriage returns: templates are constants, so converted line endings fail the build.
    pub(crate) const fn new(source: &'static str, sql: &'static str) -> Self {
        let bytes = sql.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            assert!(bytes[index] != b'\r', "SQL templates must have LF line endings");
            index += 1;
        }

        Self { source, sql }
    }

    /// Replaces every placeholder. Bindings and placeholders must match exactly, and the
    /// replacements are not searched for placeholders.
    pub(crate) fn render(&self, bindings: &[Binding]) -> Result<Sql> {
        #[cfg(test)]
        rendered::record(self.source);

        let arguments = self.collect_arguments(bindings)?;
        let mut used = HashSet::with_capacity(bindings.len());
        let mut result = String::new();
        let mut rest = self.sql;

        while let Some((text, name, tail)) = self.split_at_placeholder(rest)? {
            let argument = arguments.get(name).ok_or_else(|| self.binding_error("Missing", name))?;
            result.push_str(text);
            result.push_str(&argument.0);
            used.insert(name);
            rest = tail;
        }
        result.push_str(rest);

        match bindings.iter().find(|(name, _)| !used.contains(name)) {
            Some((name, _)) => Err(self.binding_error("Unknown", name)),
            None => Ok(Sql::trusted(result)),
        }
    }

    fn collect_arguments<'a>(&self, bindings: &[Binding<'a>]) -> Result<HashMap<&'a str, &'a Sql>> {
        let mut arguments = HashMap::with_capacity(bindings.len());
        for &(name, argument) in bindings {
            if !is_placeholder_name(name) {
                return Err(self.binding_error("Malformed", name));
            }
            if arguments.insert(name, argument).is_some() {
                return Err(self.binding_error("Duplicate", name));
            }
        }
        Ok(arguments)
    }

    /// Splits off the first placeholder: the text before it, its name and the text after it.
    fn split_at_placeholder<'a>(&self, sql: &'a str) -> Result<Option<(&'a str, &'a str, &'a str)>> {
        let malformed = || Error::internal(format!("Malformed placeholder in SQL template '{}'", self.source));

        let Some((text, placeholder)) = sql.split_once(OPEN) else {
            return if sql.contains(CLOSE) {
                Err(malformed())
            } else {
                Ok(None)
            };
        };
        if text.contains(CLOSE) {
            return Err(malformed());
        }

        let (name, tail) = placeholder.split_once(CLOSE).ok_or_else(malformed)?;
        if name.contains(OPEN) {
            return Err(malformed());
        }
        if !is_placeholder_name(name) {
            return Err(Error::internal(format!(
                "Malformed placeholder '{{{{{name}}}}}' in SQL template '{}'",
                self.source
            )));
        }
        Ok(Some((text, name, tail)))
    }

    fn binding_error(&self, problem: &str, name: &str) -> Error {
        Error::internal(format!("{problem} binding '{name}' for SQL template '{}'", self.source))
    }
}

fn is_placeholder_name(name: &str) -> bool {
    !name.starts_with(|first: char| first.is_ascii_digit())
        && !name.is_empty()
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Records which templates a test renders, to prove that a test covers all of them.
#[cfg(test)]
pub(crate) mod rendered {
    use std::{cell::RefCell, collections::BTreeSet};

    thread_local! {
        static SOURCES: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
    }

    pub(super) fn record(source: &'static str) {
        SOURCES.with_borrow_mut(|sources| sources.insert(source));
    }

    /// The sources of the templates rendered by this thread since the last call.
    pub(crate) fn take() -> BTreeSet<&'static str> {
        SOURCES.take()
    }
}

#[cfg(test)]
impl Template {
    pub(crate) fn source(&self) -> &'static str {
        self.source
    }
}

#[cfg(test)]
mod tests {
    use duckdb_neo::error::DuckDBError;
    use proptest::prelude::*;

    use super::*;

    fn render(sql: &'static str, bindings: &[(&str, &str)]) -> Result<String> {
        let arguments: Vec<Sql> = bindings
            .iter()
            .map(|(_, value)| Sql::trusted(value.to_string()))
            .collect();
        let bindings: Vec<Binding> = bindings.iter().map(|(name, _)| *name).zip(&arguments).collect();
        Template::new("test.sql", sql).render(&bindings).map(Sql::into_string)
    }

    #[track_caller]
    fn assert_internal_error(result: Result<String>, message: &str) {
        let error = result.unwrap_err();
        assert_eq!(error.code, DuckDBError::RuntimeInternal);
        assert_eq!(error.message, message);
    }

    #[test]
    fn arguments_are_quoted_by_type() {
        assert_eq!(Sql::identifier("a\"b").to_string(), r#""a""b""#);
        assert_eq!(Sql::identifier("a.b").member("c").to_string(), r#""a.b"."c""#);
        assert_eq!(Sql::literal("a'b").to_string(), "'a''b'");
        assert_eq!(Sql::integer(i64::MIN).to_string(), "-9223372036854775808");
        assert_eq!(Sql::boolean(true).to_string(), "true");
        assert_eq!(Sql::boolean(false).to_string(), "false");
        assert_eq!(Sql::trusted("now()").to_string(), "now()");
        assert_eq!(Sql::join(&[Sql::integer(1), Sql::integer(2)], ", ").to_string(), "1, 2");
        assert_eq!(Sql::join(&[], ", ").to_string(), "");
    }

    #[test]
    fn replaces_every_occurrence() {
        assert_eq!(render("", &[]).unwrap(), "");
        assert_eq!(render("{ a } }", &[]).unwrap(), "{ a } }");
        assert_eq!(
            render("{{a}}{{_b1}}-{{a}}}", &[("_b1", "2"), ("a", "1")]).unwrap(),
            "12-1}"
        );
    }

    #[test]
    fn replacements_are_not_expanded() {
        assert_eq!(
            render("{{a}} {{b}}", &[("a", "{{b}}"), ("b", "}}{{")]).unwrap(),
            "{{b}} }}{{"
        );
    }

    #[test]
    fn rejects_malformed_placeholders() {
        let bindings = [("a", "1")];
        for sql in ["{{a", "a}}", "}}{{a}}", "{{a}}}}", "{{a {{a}}", "{{a}} {{"] {
            assert_internal_error(
                render(sql, &bindings),
                "Malformed placeholder in SQL template 'test.sql'",
            );
        }
        for (sql, name) in [
            ("{{}}", ""),
            ("{{ a }}", " a "),
            ("{{1a}}", "1a"),
            ("{{é}}", "é"),
            ("{{{a}}", "{a"),
        ] {
            assert_internal_error(
                render(sql, &bindings),
                &format!("Malformed placeholder '{{{{{name}}}}}' in SQL template 'test.sql'"),
            );
        }
    }

    #[test]
    fn rejects_mismatched_bindings() {
        for name in ["", "1a", "a b", "é"] {
            assert_internal_error(
                render("{{a}}", &[("a", "1"), (name, "2")]),
                &format!("Malformed binding '{name}' for SQL template 'test.sql'"),
            );
        }
        assert_internal_error(
            render("{{a}}", &[("a", "1"), ("a", "1")]),
            "Duplicate binding 'a' for SQL template 'test.sql'",
        );
        assert_internal_error(
            render("{{a}} {{b}}", &[("a", "1")]),
            "Missing binding 'b' for SQL template 'test.sql'",
        );
        assert_internal_error(
            render("{{a}}", &[("a", "1"), ("c", "1"), ("b", "1")]),
            "Unknown binding 'c' for SQL template 'test.sql'",
        );
    }

    #[test]
    #[should_panic(expected = "LF line endings")]
    fn rejects_carriage_returns() {
        Template::new("test.sql", "SELECT 1;\r\n");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn renders_any_argument_verbatim(value in any::<String>()) {
            let rendered = render("<{{a}}|{{a}}>", &[("a", &value)]).unwrap();
            prop_assert_eq!(rendered, format!("<{value}|{value}>"));
        }
    }
}
