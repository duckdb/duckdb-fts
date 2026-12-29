//! Compiles RE2 syntax with the `regex` crate.
//!
//! Patterns are parsed the way RE2 does, with its limits, character tables and error messages, and
//! then written in the syntax of the `regex` crate. Matching is leftmost-first in both.

mod ast;
mod byte_runs;
mod char_class;
mod error;
mod parser;
mod program_size;
#[rustfmt::skip]
mod tables;
mod translate;

use std::ops::Range;

use ast::Node;
use byte_runs::ByteRuns;
pub use error::Error;
use error::ErrorKind;

const MAX_COMPILED_BYTES: usize = 256 << 20;

#[derive(Clone, Debug)]
pub struct Regex {
    matcher: Matcher,
}

#[derive(Clone, Debug)]
enum Matcher {
    ByteRuns(ByteRuns),
    Regex(regex::Regex),
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Self, Error> {
        let node = parse(pattern)?;
        let matcher = match ByteRuns::new(&node) {
            Some(runs) => Matcher::ByteRuns(runs),
            None => Matcher::Regex(compile(&node)?),
        };

        Ok(Self { matcher })
    }

    /// Byte range of the leftmost match.
    pub fn find(&self, text: &str) -> Option<Range<usize>> {
        match &self.matcher {
            Matcher::ByteRuns(runs) => runs.find(text),
            Matcher::Regex(regex) => regex.find(text).map(|found| found.range()),
        }
    }
}

fn compile(node: &Node) -> Result<regex::Regex, Error> {
    let translated = translate::translate(node)?;

    // Patterns that RE2 accepts stay far below this, except for long runs of repetitions that RE2 merges.
    regex::RegexBuilder::new(&translated)
        .size_limit(MAX_COMPILED_BYTES)
        .nest_limit(8 * parser::MAX_DEPTH)
        .build()
        .map_err(|_| Error::new(ErrorKind::PatternTooLarge, ""))
}

/// Checks whether RE2 accepts a pattern.
pub fn validate(pattern: &str) -> Result<(), Error> {
    parse(pattern).map(drop)
}

fn parse(pattern: &str) -> Result<Node, Error> {
    let node = parser::parse(pattern)?;
    if program_size::is_too_large(&node) {
        return Err(Error::new(ErrorKind::PatternTooLarge, ""));
    }

    Ok(node)
}

/// Appends `text` to `pattern` so that it matches literally, escaped like RE2's `QuoteMeta`.
pub fn quote_meta_into(pattern: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\0' => pattern.push_str("\\x00"),
            c if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_' => {
                pattern.push('\\');
                pattern.push(c);
            }
            c => pattern.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn find(pattern: &str, text: &str) -> Option<Range<usize>> {
        Regex::new(pattern).unwrap().find(text)
    }

    fn error(pattern: &str) -> String {
        validate(pattern).unwrap_err().to_string()
    }

    #[test]
    fn errors_use_the_wording_of_re2() {
        for (pattern, message) in [
            ("(a", "missing ): (a"),
            ("a)b", "unexpected ): a)b"),
            ("x[a", "missing ]: [a"),
            ("[]", "missing ]: []"),
            ("[^]", "missing ]: [^]"),
            ("a\\", "trailing \\"),
            (r"\q", r"invalid escape sequence: \q"),
            (r"\8", r"invalid escape sequence: \8"),
            (r"\1", r"invalid escape sequence: \1"),
            (r"\é", r"invalid escape sequence: \é"),
            (r"\x4", r"invalid escape sequence: \x4"),
            (r"\x{110000}", r"invalid escape sequence: \x{110000"),
            (r"\x{}", r"invalid escape sequence: \x{}"),
            (r"\x{", "invalid UTF-8"),
            (r"\Z", r"invalid escape sequence: \Z"),
            (r"[\p", r"invalid escape sequence: \p"),
            (r"\p", r"invalid character class range: \p"),
            (r"\p{Foo}", r"invalid character class range: \p{Foo}"),
            (r"\p{Lu", r"invalid character class range: \p{Lu"),
            (r"\p{greek}", r"invalid character class range: \p{greek}"),
            ("[[:foo:]]", "invalid character class range: [:foo:]"),
            ("[z-a]", "invalid character class range: z-a"),
            ("[a--b]", "invalid character class range: a--"),
            ("*", "no argument for repetition operator: *"),
            ("a|*?", "no argument for repetition operator: *?"),
            ("(+a)", "no argument for repetition operator: +"),
            ("{2}", "no argument for repetition operator: {2}"),
            ("a**", "bad repetition operator: **"),
            ("a+?{2}?", "bad repetition operator: +?{2}?"),
            ("x{1001}", "invalid repetition size: {1001}"),
            ("x{2,1}", "invalid repetition size: {2,1}"),
            ("((a{100}){10}){2}", "invalid repetition size: {2}"),
            ("(?=a)", "invalid perl operator: (?="),
            ("(?i", "invalid perl operator: (?i"),
            ("(?i-)", "invalid perl operator: (?i-)"),
            ("(?<n>a)", "invalid perl operator: (?<"),
            ("(?P<", "invalid perl operator: (?P"),
            ("(?P<n", "invalid named capture group: (?P<n"),
            ("(?P<a-b>x)", "invalid named capture group: (?P<a-b>"),
        ] {
            assert_eq!(error(pattern), message, "{pattern}");
        }
    }

    #[test]
    fn accepts_what_re2_accepts() {
        for pattern in [
            "",
            "|",
            "()",
            "{",
            "a{,2}",
            "a{01}",
            "a{2",
            "a{9999999999}",
            "x{1000}",
            "((a{100}){10})",
            "[[a]",
            "[]a]",
            "[a-]",
            "[a&&b]",
            r"[\d-z]",
            "(?P<n>a)(?P<n>b)",
            "(?P<é1>a)",
            "a(?i)*",
            r"\_",
        ] {
            assert_eq!(validate(pattern), Ok(()), "{pattern}");
        }
    }

    #[test]
    fn errors_are_reported_as_invalid_input() {
        let error = duckdb_neo::Error::from(validate("(").unwrap_err());
        assert_eq!(error.message, "missing ): (");
        assert_eq!(error.code, duckdb_neo::Error::invalid_input("").code);
    }

    #[test]
    fn literal_syntax() {
        assert_eq!(find(r"\Qa.b\E+", "a.bbb"), Some(0..5));
        assert_eq!(find(r"\Q*", "a*"), Some(1..2));
        assert_eq!(find("a{,2}", "aa{,2}"), Some(1..6));
        assert_eq!(find(r"\x41\x{e9}\101\0", "AéA\0"), Some(0..5));
        assert_eq!(find(r"\a\f\t\n\r\v", "\x07\x0C\t\n\r\x0B"), Some(0..6));
        assert_eq!(find("", "abc"), Some(0..0));
    }

    #[test]
    fn classes_are_ascii_unless_named_by_a_unicode_property() {
        assert_eq!(find(r"\s+", "\u{A0}\u{3000}\x0B \t"), Some(6..8));
        assert_eq!(find(r"[[:space:]]+", "\u{A0}\x0B "), Some(2..4));
        assert_eq!(find(r"\d", "٣3"), Some(2..3));
        assert_eq!(find(r"\w+", "éa_1é"), Some(2..5));
        assert_eq!(find(r"\W+", "aé中b"), Some(1..6));
        assert_eq!(find(r"\pN+", "a٣3"), Some(1..4));
        assert_eq!(find(r"\p{^Greek}", "αa"), Some(2..3));
        assert_eq!(find(r"[^\p{L}\s]", "é 中-"), Some(6..7));
        assert_eq!(find(r"\bb", "éb"), Some(2..3));
    }

    #[test]
    fn classes_have_no_set_operators() {
        assert_eq!(find("[a&&b]+", "x&a&b"), Some(1..5));
        assert_eq!(find("[a~~b]+", "x~a"), Some(1..3));
        assert_eq!(find("[[a]+", "x[a]"), Some(1..3));
        assert_eq!(find("[]a]+", "xa]"), Some(1..3));
        assert_eq!(find(r"[\x{D800}-\x{E000}]", "\u{D7FF}\u{E000}"), Some(3..6));
        assert_eq!(find(r"\x{D800}|[^\x00-\x{10FFFF}]", "abc"), None);
    }

    #[test]
    fn flags() {
        assert_eq!(find("(?i)k+", "Kk\u{212A}"), Some(0..5));
        assert_eq!(find("(?i)[^k]", "K\u{212A}x"), Some(4..5));
        assert_eq!(find("(?i:A)b", "aB ab"), Some(3..5));
        assert_eq!(find(".+", "a\nb"), Some(0..1));
        assert_eq!(find("(?s).+", "a\nb"), Some(0..3));
        assert_eq!(find("^b|a$", "a\nb"), None);
        assert_eq!(find("(?m)^b", "a\nb"), Some(2..3));
        assert_eq!(find("(?m)a$", "a\nb"), Some(0..1));
        assert_eq!(find("(?U)a+", "aaa"), Some(0..1));
        assert_eq!(find("(?U)a+?", "aaa"), Some(0..3));
        assert_eq!(find("((?i)a)a", "Aa"), Some(0..2));
        assert_eq!(find("((?i)a)a", "aA"), None);
    }

    #[test]
    fn prefers_the_leftmost_first_alternative() {
        assert_eq!(find("a|ab", "xab"), Some(1..2));
        assert_eq!(find("(|a)+", "aaa"), Some(0..0));
        assert_eq!(find("(a|b*)*", "abba"), Some(0..4));
        assert_eq!(find("a{2,3}?", "aaaa"), Some(0..2));
    }

    #[test]
    fn repeated_ascii_classes_match_like_other_patterns() {
        let runs = Regex::new(r"([0-9,]+)|[, ]+").unwrap();
        assert!(matches!(runs.matcher, Matcher::ByteRuns(_)));
        assert_eq!(runs.find("aé1, 2"), Some(3..5));
        assert_eq!(runs.find("a , 2"), Some(1..4));
        assert_eq!(runs.find("aé"), None);

        let general = Regex::new("[^a-z]+").unwrap();
        assert!(matches!(general.matcher, Matcher::Regex(_)));
    }

    #[test]
    fn bytes_within_characters_are_valid_but_not_supported() {
        assert_eq!(validate(r"a\C"), Ok(()));
        assert_eq!(
            Regex::new(r"a\C").unwrap_err().to_string(),
            r"invalid escape sequence: \C"
        );
    }

    #[test]
    fn limits_the_program_size() {
        // One instruction per letter and four around them, of at most 698,996.
        let filler = "a{1000}b{1000}".repeat(349);
        assert_eq!(validate(&format!("{filler}c{{992}}")), Ok(()));
        assert_eq!(
            error(&format!("{filler}c{{993}}")),
            "pattern too large - compile failed"
        );

        assert_eq!(validate(r"\pL{400}"), Ok(()));
        assert!(validate(r"\pL{500}").is_err());
        assert_eq!(validate(&"a{0,1000}a*".repeat(1000)), Ok(()));
    }

    #[test]
    fn limits_the_memory_of_a_compiled_pattern() {
        let merged_by_re2 = "a{0,1000}a*".repeat(20_000);
        assert_eq!(validate(&merged_by_re2), Ok(()));
        assert_eq!(
            Regex::new(&merged_by_re2).unwrap_err().to_string(),
            "pattern too large - compile failed"
        );
    }

    #[test]
    fn limits_the_nesting() {
        let nested = |depth: usize| format!("{}a{}", "(?:".repeat(depth), "b?|c)*".repeat(depth));

        assert!(Regex::new(&nested(80)).is_ok());
        assert_eq!(error(&nested(10_000)), "pattern too large - compile failed");
    }

    #[test]
    fn quoting_escapes_ascii_punctuation() {
        let mut quoted = String::from(".*");
        quote_meta_into(&mut quoted, "a_1 é.\0-\n");
        assert_eq!(quoted, ".*a_1\\ é\\.\\x00\\-\\\n");
    }

    fn pattern() -> impl Strategy<Value = String> {
        let fragment = prop_oneof![
            "[a-c \\[\\](){}|*+?.^$\\\\0-3,:-]{1,3}",
            any::<char>().prop_map(String::from),
            prop::sample::select(vec![
                "(?i)",
                "(?:",
                "(?s-i:",
                "(?P<n>",
                ")",
                "[^",
                "]",
                r"\pL",
                r"\p{Han}",
                r"\x{",
                "}",
                r"\Q",
                r"\E",
                "{2,3}",
                "{0,}",
                r"\b",
                r"\B",
                r"\W",
                "[:alpha:]",
                "é-ü",
            ])
            .prop_map(String::from),
        ];

        prop::collection::vec(fragment, 0..10).prop_map(|fragments| fragments.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn valid_patterns_compile_and_match_in_range(pattern in pattern(), text in "\\PC{0,12}") {
            match Regex::new(&pattern) {
                Ok(regex) => {
                    prop_assert_eq!(validate(&pattern), Ok(()));
                    if let Some(found) = regex.find(&text) {
                        prop_assert!(text.get(found).is_some());
                    }
                }
                Err(error) => prop_assert!(validate(&pattern).is_err() || error.to_string().ends_with("\\C")),
            }
        }

        #[test]
        fn quoted_text_matches_itself(text in any::<String>()) {
            let mut pattern = String::new();
            quote_meta_into(&mut pattern, &text);
            prop_assert_eq!(find(&pattern, &text), Some(0..text.len()));
        }
    }
}
