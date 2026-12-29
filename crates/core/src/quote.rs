//! Quoting of names and values for use in SQL text.

/// Quotes a name as an SQL identifier, keeping its case.
pub fn quote_identifier(name: &str) -> String {
    quote(name, '"')
}

/// Quotes a value as an SQL string literal.
pub fn quote_literal(value: &str) -> String {
    quote(value, '\'')
}

fn quote(text: &str, delimiter: char) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push(delimiter);

    for character in text.chars() {
        if character == delimiter {
            quoted.push(delimiter);
        }
        quoted.push(character);
    }

    quoted.push(delimiter);
    quoted
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn quotes_identifiers() {
        assert_eq!(quote_identifier(""), r#""""#);
        assert_eq!(quote_identifier("Body"), r#""Body""#);
        assert_eq!(quote_identifier(r#"a"b.c'd"#), r#""a""b.c'd""#);
        assert_eq!(quote_identifier("größe 文"), r#""größe 文""#);
    }

    #[test]
    fn quotes_literals() {
        assert_eq!(quote_literal(""), "''");
        assert_eq!(quote_literal("it's"), "'it''s'");
        assert_eq!(quote_literal(r#"\n"{{x}}"#), r#"'\n"{{x}}'"#);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn quoting_is_reversible(text in any::<String>()) {
            let identifier = quote_identifier(&text);
            let literal = quote_literal(&text);

            prop_assert_eq!(identifier[1..identifier.len() - 1].replace("\"\"", "\""), text.clone());
            prop_assert_eq!(literal[1..literal.len() - 1].replace("''", "'"), text);
        }
    }
}
