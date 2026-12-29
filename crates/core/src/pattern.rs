//! Analyzes wildcard and regex query patterns: which literal finds candidate terms in the index,
//! and which regular expression verifies them.

use crate::re2;

const MAX_REPEAT: u32 = 1000;

const EMPTY_PATTERN: &str = "pattern must not be empty";
const UNKNOWN_MODE: &str = "pattern mode must be wildcard or regex";
const NO_LOOKUP: &str = "pattern must contain a leading literal prefix of at least two characters or a mandatory \
                         literal run of at least three characters";
const WILDCARD_TRAILING_ESCAPE: &str = "wildcard pattern must not end with an escape character";
const INVALID_REGEX: &str = "regex pattern is invalid";
const TRAILING_ESCAPE: &str = "regex pattern must not end with an escape character";
const UNSUPPORTED_ESCAPE: &str = "regex pattern contains an unsupported escape sequence";
const INVALID_CLASS: &str = "regex pattern contains an invalid character class";
const UNSUPPORTED_CLASS_ESCAPE: &str = "regex character classes contain an unsupported escape sequence";
const UNSUPPORTED_CLASS: &str = "regex pattern contains unsupported character class syntax";
const DANGLING_QUANTIFIER: &str = "regex pattern contains a quantifier without an atom";
const INVALID_QUANTIFIER: &str = "regex pattern contains an invalid quantifier";
const QUANTIFIER_TOO_LARGE: &str = "regex quantifier exceeds the supported repetition limit";
const INVALID_QUANTIFIER_RANGE: &str = "regex pattern contains an invalid quantifier range";
const UNSUPPORTED_SYNTAX: &str = "regex pattern contains unsupported syntax";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternAnalysis {
    /// RE2 pattern that a term has to match completely.
    pub verification_pattern: String,
    pub lookup_kind: LookupKind,
    /// Text that every matching term contains.
    pub lookup_literal: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookupKind {
    /// Terms start with the literal.
    Prefix,
    /// Terms contain the literal.
    Gram,
}

impl From<LookupKind> for &'static str {
    fn from(kind: LookupKind) -> Self {
        match kind {
            LookupKind::Prefix => "prefix",
            LookupKind::Gram => "gram",
        }
    }
}

/// One entry per pattern element: its character if every match contains it.
type Literals<'p> = Vec<Option<&'p str>>;

/// Analyzes a pattern, or returns the message to report for SQL `NULL`s and invalid patterns.
pub fn analyze_pattern(pattern: Option<&str>, mode: Option<&str>) -> Result<PatternAnalysis, &'static str> {
    let pattern = pattern.ok_or("pattern must not be NULL")?;
    let mode = mode.ok_or(UNKNOWN_MODE)?;
    if pattern.is_empty() {
        return Err(EMPTY_PATTERN);
    }

    let (literals, verification_pattern) = if mode.eq_ignore_ascii_case("wildcard") {
        parse_wildcard(pattern)?
    } else if mode.eq_ignore_ascii_case("regex") {
        (RegexScanner::scan(pattern)?, pattern.to_owned())
    } else {
        return Err(UNKNOWN_MODE);
    };

    let (lookup_kind, lookup_literal) = select_lookup(&literals).ok_or(NO_LOOKUP)?;
    re2::validate(&verification_pattern).map_err(|_| INVALID_REGEX)?;
    Ok(PatternAnalysis {
        verification_pattern,
        lookup_kind,
        lookup_literal,
    })
}

/// Prefers a prefix over the longest run of literals elsewhere.
fn select_lookup(literals: &[Option<&str>]) -> Option<(LookupKind, String)> {
    let mut longest: &[Option<&str>] = &[];
    let mut start = 0;

    for run in literals.chunk_by(|a, b| a.is_some() == b.is_some()) {
        if run[0].is_some() {
            if start == 0 && run.len() >= 2 {
                return Some((LookupKind::Prefix, run.iter().copied().flatten().collect()));
            }
            if run.len() >= 3 && run.len() > longest.len() {
                longest = run;
            }
        }
        start += run.len();
    }

    (!longest.is_empty()).then(|| (LookupKind::Gram, longest.iter().copied().flatten().collect()))
}

fn parse_wildcard(pattern: &str) -> Result<(Literals<'_>, String), &'static str> {
    let mut literals = Literals::new();
    let mut verification_pattern = String::with_capacity(pattern.len());
    let mut rest = pattern;

    while let Some(mut character) = take_char(&mut rest) {
        match character {
            "*" => {
                verification_pattern.push_str(".*");
                literals.push(None);
                continue;
            }
            "?" => {
                verification_pattern.push('.');
                literals.push(None);
                continue;
            }
            "\\" => character = take_char(&mut rest).ok_or(WILDCARD_TRAILING_ESCAPE)?,
            _ => {}
        }

        re2::quote_meta_into(&mut verification_pattern, character);
        literals.push(Some(character));
    }

    Ok((literals, verification_pattern))
}

/// Accepts the subset of RE2 syntax whose literals are easy to locate.
struct RegexScanner<'p> {
    rest: &'p str,
    literals: Literals<'p>,
    can_repeat: bool,
}

impl<'p> RegexScanner<'p> {
    fn scan(pattern: &'p str) -> Result<Literals<'p>, &'static str> {
        let mut scanner = Self {
            rest: pattern,
            literals: Literals::new(),
            can_repeat: false,
        };

        while let Some(character) = take_char(&mut scanner.rest) {
            scanner.element(character)?;
        }
        Ok(scanner.literals)
    }

    fn element(&mut self, character: &'p str) -> Result<(), &'static str> {
        let literal = match character {
            "*" | "+" | "?" | "{" => {
                if !self.can_repeat {
                    return Err(DANGLING_QUANTIFIER);
                }
                if character == "{" {
                    self.counted_quantifier()?;
                }
                if let Some(repeated) = self.literals.last_mut() {
                    *repeated = None;
                }
                self.literals.push(None);
                self.can_repeat = false;
                return Ok(());
            }
            "(" | ")" | "|" | "^" | "$" => return Err(UNSUPPORTED_SYNTAX),
            "]" | "}" => return Err(DANGLING_QUANTIFIER),
            "\\" => {
                let escaped = take_char(&mut self.rest).ok_or(TRAILING_ESCAPE)?;
                if is_ascii_alphanumeric(escaped) {
                    return Err(UNSUPPORTED_ESCAPE);
                }
                Some(escaped)
            }
            "[" => {
                self.character_class()?;
                None
            }
            "." => None,
            _ => Some(character),
        };

        self.literals.push(literal);
        self.can_repeat = true;
        Ok(())
    }

    /// Skips the rest of `{2}`, `{2,}` or `{2,4}`.
    fn counted_quantifier(&mut self) -> Result<(), &'static str> {
        let (counts, rest) = self.rest.split_once('}').ok_or(INVALID_QUANTIFIER)?;
        let (min, max) = counts.split_once(',').unwrap_or((counts, ""));

        let min = repeat_count(min).ok_or(INVALID_QUANTIFIER)?;
        if min > MAX_REPEAT {
            return Err(QUANTIFIER_TOO_LARGE);
        }
        if !max.is_empty() && !repeat_count(max).is_some_and(|max| (min..=MAX_REPEAT).contains(&max)) {
            return Err(INVALID_QUANTIFIER_RANGE);
        }

        self.rest = rest;
        Ok(())
    }

    /// Skips the rest of a character class.
    fn character_class(&mut self) -> Result<(), &'static str> {
        let mut is_empty = true;
        let mut unsupported_escape = false;
        let mut nested = false;

        loop {
            match take_char(&mut self.rest).ok_or(INVALID_CLASS)? {
                "]" if is_empty => return Err(INVALID_CLASS),
                "]" => break,
                "[" => nested = true,
                "\\" => {
                    let escaped = take_char(&mut self.rest).ok_or(INVALID_CLASS)?;
                    unsupported_escape |= is_ascii_alphanumeric(escaped);
                    nested |= escaped == "[";
                }
                _ => {}
            }
            is_empty = false;
        }

        if unsupported_escape {
            Err(UNSUPPORTED_CLASS_ESCAPE)
        } else if nested {
            Err(UNSUPPORTED_CLASS)
        } else {
            Ok(())
        }
    }
}

fn take_char<'t>(rest: &mut &'t str) -> Option<&'t str> {
    let width = rest.chars().next()?.len_utf8();
    let (character, tail) = rest.split_at(width);
    *rest = tail;
    Some(character)
}

fn is_ascii_alphanumeric(character: &str) -> bool {
    character.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// A decimal count, capped just above the limit.
fn repeat_count(digits: &str) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }

    digits.chars().try_fold(0, |count: u32, digit| {
        Some((count * 10 + digit.to_digit(10)?).min(MAX_REPEAT + 1))
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn analyze(pattern: &str, mode: &str) -> Result<(String, &'static str, String), &'static str> {
        analyze_pattern(Some(pattern), Some(mode)).map(|analysis| {
            (
                analysis.verification_pattern,
                analysis.lookup_kind.into(),
                analysis.lookup_literal,
            )
        })
    }

    fn valid(
        verification: &str,
        kind: &'static str,
        literal: &str,
    ) -> Result<(String, &'static str, String), &'static str> {
        Ok((verification.to_owned(), kind, literal.to_owned()))
    }

    #[test]
    fn wildcards() {
        assert_eq!(analyze("ab*", "wildcard"), valid("ab.*", "prefix", "ab"));
        assert_eq!(analyze("a?bcd*", "WildCard"), valid("a.bcd.*", "gram", "bcd"));
        assert_eq!(analyze("*abc?defg", "wildcard"), valid(".*abc.defg", "gram", "defg"));
        assert_eq!(analyze("*abc?def", "wildcard"), valid(".*abc.def", "gram", "abc"));
        assert_eq!(analyze(r"\*é.\\", "wildcard"), valid(r"\*é\.\\", "prefix", r"*é.\"));
    }

    #[test]
    fn regexes() {
        assert_eq!(analyze("abc.*", "regex"), valid("abc.*", "prefix", "abc"));
        assert_eq!(analyze("abc*", "REGEX"), valid("abc*", "prefix", "ab"));
        assert_eq!(analyze("ab?cde", "regex"), valid("ab?cde", "gram", "cde"));
        assert_eq!(
            analyze("[a-c]+foo{2,}bar", "regex"),
            valid("[a-c]+foo{2,}bar", "gram", "bar")
        );
        assert_eq!(analyze(r"\.\-x[\]]", "regex"), valid(r"\.\-x[\]]", "prefix", ".-x"));
        assert_eq!(analyze("中文.", "regex"), valid("中文.", "prefix", "中文"));
    }

    #[test]
    fn errors() {
        assert_eq!(analyze_pattern(None, None), Err("pattern must not be NULL"));
        assert_eq!(analyze_pattern(Some("ab"), None), Err(UNKNOWN_MODE));

        for (pattern, mode, message) in [
            ("", "glob", EMPTY_PATTERN),
            ("ab", "glob", UNKNOWN_MODE),
            ("*ab", "wildcard", NO_LOOKUP),
            ("ab\\", "wildcard", WILDCARD_TRAILING_ESCAPE),
            ("ab\\", "regex", TRAILING_ESCAPE),
            (r"ab\d", "regex", UNSUPPORTED_ESCAPE),
            ("ab[]", "regex", INVALID_CLASS),
            ("ab[c", "regex", INVALID_CLASS),
            ("ab[c\\", "regex", INVALID_CLASS),
            (r"ab[\d]", "regex", UNSUPPORTED_CLASS_ESCAPE),
            ("ab[[]", "regex", UNSUPPORTED_CLASS),
            (r"ab[\[]", "regex", UNSUPPORTED_CLASS),
            ("*ab", "regex", DANGLING_QUANTIFIER),
            ("ab+?", "regex", DANGLING_QUANTIFIER),
            ("ab]", "regex", DANGLING_QUANTIFIER),
            ("ab{2", "regex", INVALID_QUANTIFIER),
            ("ab{,2}", "regex", INVALID_QUANTIFIER),
            ("ab{1001}", "regex", QUANTIFIER_TOO_LARGE),
            ("ab{3,2}", "regex", INVALID_QUANTIFIER_RANGE),
            ("ab{3,1001}", "regex", INVALID_QUANTIFIER_RANGE),
            ("(ab)", "regex", UNSUPPORTED_SYNTAX),
            ("ab$", "regex", UNSUPPORTED_SYNTAX),
            ("a.b", "regex", NO_LOOKUP),
        ] {
            assert_eq!(analyze(pattern, mode), Err(message), "{pattern}");
        }
    }

    #[test]
    fn re2_has_the_last_word() {
        assert_eq!(analyze("ab[z-a]", "regex"), Err(INVALID_REGEX));
        assert_eq!(analyze("ab[^]", "regex"), Err(INVALID_REGEX));
        assert_eq!(analyze(r"ab\é", "regex"), Err(INVALID_REGEX));
        assert_eq!(
            analyze(&format!("ab{}", "[^é]{1000}".repeat(60)), "regex"),
            Err(INVALID_REGEX)
        );
        assert_eq!(analyze("abc{01}", "regex"), valid("abc{01}", "prefix", "ab"));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn lookup_literals_have_a_minimum_length(pattern in "[a-cé*?.+\\\\\\[\\]{}2,^-]{0,12}", wildcard: bool) {
            let mode = if wildcard { "wildcard" } else { "regex" };

            if let Ok(analysis) = analyze_pattern(Some(&pattern), Some(mode)) {
                let minimum = match analysis.lookup_kind {
                    LookupKind::Prefix => 2,
                    LookupKind::Gram => 3,
                };
                prop_assert!(analysis.lookup_literal.chars().count() >= minimum);
                prop_assert_eq!(re2::validate(&analysis.verification_pattern), Ok(()));
            }
        }

        #[test]
        fn escaped_text_is_its_own_prefix(text in "\\PC{2,10}") {
            let escaped: String = text.chars().flat_map(|c| ['\\', c]).collect();
            let analysis = analyze_pattern(Some(&escaped), Some("wildcard")).unwrap();

            prop_assert_eq!(analysis.lookup_kind, LookupKind::Prefix);
            prop_assert_eq!(analysis.lookup_literal, text);
        }
    }
}
