//! Splits text at the matches of a user-supplied regular expression and at whitespace.

use std::ops::Range;

use crate::re2::{Error, Regex};

/// Splits text into the possibly empty spans between delimiters.
#[derive(Clone, Debug)]
pub struct Splitter {
    delimiter: Regex,
}

/// Keeps the splitter of the last `ignore` pattern, one per worker.
#[derive(Debug, Default)]
pub struct SplitterCache {
    last: Option<(String, Splitter)>,
}

/// Iterator over the byte ranges of the tokens.
pub struct Tokens<'s, 't> {
    splitter: &'s Splitter,
    text: &'t str,
    position: usize,
    done: bool,
}

impl Splitter {
    pub fn new(ignore: &str) -> Result<Self, Error> {
        let delimiter = Regex::new(&format!("({ignore})|\\s+"))?;

        Ok(Self { delimiter })
    }

    pub fn split<'s, 't>(&'s self, text: &'t str) -> Tokens<'s, 't> {
        Tokens {
            splitter: self,
            text,
            position: 0,
            done: false,
        }
    }
}

impl SplitterCache {
    pub fn get(&mut self, ignore: &str) -> Result<&Splitter, Error> {
        let last = self.last.take().filter(|(pattern, _)| pattern == ignore);
        let entry = match last {
            Some(entry) => entry,
            None => (ignore.to_owned(), Splitter::new(ignore)?),
        };

        Ok(&self.last.insert(entry).1)
    }
}

impl Tokens<'_, '_> {
    /// Finds the next delimiter relative to the current position, which counts as the start of the text.
    fn next_delimiter(&self) -> Option<Range<usize>> {
        let rest = &self.text[self.position..];
        if rest.is_empty() {
            return None;
        }

        let found = self.splitter.delimiter.find(rest)?;
        if found.end > 0 {
            return Some(found);
        }

        // An empty match at the start splits off one character, unless it is the last.
        let width = rest.chars().next()?.len_utf8();
        (width < rest.len()).then_some(width..width)
    }
}

impl Iterator for Tokens<'_, '_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }

        let start = self.position;
        if let Some(delimiter) = self.next_delimiter() {
            self.position = start + delimiter.end;
            return Some(start..start + delimiter.start);
        }

        self.done = true;
        Some(start..self.text.len())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const DEFAULT_IGNORE: &str = r#"[0-9!@#$%^&*()_+={}\[\]:;<>,.?~\\/\|''"`-]+"#;

    fn split<'t>(ignore: &str, text: &'t str) -> Vec<&'t str> {
        let splitter = Splitter::new(ignore).unwrap();
        splitter.split(text).map(|span| &text[span]).collect()
    }

    #[test]
    fn splits_at_ignored_text_and_whitespace() {
        assert_eq!(
            split(DEFAULT_IGNORE, "the quick, brown-fox 42 \\ jumps"),
            ["the", "quick", "", "brown", "fox", "", "", "", "", "jumps"]
        );
        assert_eq!(split("[!]", "a!!b c"), ["a", "", "b", "c"]);
        assert_eq!(split(" +", "a  b\tc"), ["a", "b", "c"]);
        assert_eq!(split("[^a-z0-9]+", "fußball 2é"), ["fu", "ball", "2", ""]);
    }

    #[test]
    fn keeps_empty_tokens_at_the_ends() {
        assert_eq!(split("[,]+", ""), [""]);
        assert_eq!(split("[,]+", ","), ["", ""]);
        assert_eq!(split("[,]+", ",a,"), ["", "a", ""]);
    }

    #[test]
    fn only_ascii_whitespace_separates() {
        assert_eq!(split("[,]+", "a\u{A0}b\u{3000}c\x0Bd"), ["a\u{A0}b\u{3000}c\x0Bd"]);
        assert_eq!(split("[,]+", "a\0b\nc"), ["a\0b", "c"]);
    }

    #[test]
    fn empty_matches_split_between_characters() {
        assert_eq!(split("", "aé中"), ["a", "é", "中"]);
        assert_eq!(split("", "a b"), ["a", " ", "b"]);
        assert_eq!(split("x*", "axxb"), ["a", "", "b"]);
        assert_eq!(split("$", "ab c"), ["ab", "c", ""]);
    }

    #[test]
    fn the_rest_of_the_text_starts_anew_after_a_delimiter() {
        assert_eq!(split("^b", "abb bb"), ["abb", "", "", ""]);
        assert_eq!(split(r"\Bb", "abb"), ["a", "b"]);
    }

    #[test]
    fn the_delimiter_is_part_of_error_messages() {
        let message = |ignore: &str| Splitter::new(ignore).unwrap_err().to_string();

        assert_eq!(message("("), r"missing ): (()|\s+");
        assert_eq!(message("["), r"missing ]: [)|\s+");
        assert_eq!(message("*"), "no argument for repetition operator: *");
        assert!(Splitter::new("a)|(b").is_ok());
    }

    #[test]
    fn cache_follows_the_pattern() {
        let mut cache = SplitterCache::default();
        let mut count = |ignore: &str| cache.get(ignore).map(|splitter| splitter.split("a,b;c;d").count());

        assert_eq!(count(","), Ok(2));
        assert_eq!(count(","), Ok(2));
        assert_eq!(count(";"), Ok(3));
        assert!(count("[").is_err());
        assert_eq!(count(";"), Ok(3));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn spans_are_ordered_and_on_character_boundaries(
            ignore in prop::sample::select(vec![
                DEFAULT_IGNORE, "", "[^a-z]+", r"\b", r"\B", "$", "(?m)^", "(|a)*", r"\pL", "b*?", r"[é-ü]|(?i)k",
            ]),
            text in "[a-c ,é中\u{301}\n\0😀]{0,20}",
        ) {
            let splitter = Splitter::new(ignore).unwrap();
            let mut end = 0;

            for span in splitter.split(&text) {
                prop_assert!(end <= span.start);
                prop_assert!(text.get(span.clone()).is_some());
                end = span.end;
            }
            prop_assert!(end <= text.len());
        }

        #[test]
        fn tokens_of_the_default_pattern_contain_no_delimiters(text in "\\PC{0,30}") {
            for token in split(DEFAULT_IGNORE, &text) {
                prop_assert!(!token.contains(|c: char| c == ' ' || c.is_ascii_digit() || c.is_ascii_punctuation()));
            }
        }
    }
}
