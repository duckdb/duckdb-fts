use std::ops::Range;

use crate::unicode::{CharProperties, Script};

/// The byte ranges of the tokens of a text, close to those of OpenSearch's `standard` tokenizer.
///
/// Tokens are runs of letters and digits. Ideographs, Hiragana and emoji are tokens of their own.
#[derive(Debug, Clone)]
pub struct OpenSearchTokens<'a> {
    text: &'a str,
    position: usize,
}

impl<'a> OpenSearchTokens<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, position: 0 }
    }

    #[inline]
    fn char_at(&self, position: usize) -> Option<(char, CharProperties)> {
        let c = self.text[position..].chars().next()?;
        Some((c, CharProperties::from(c)))
    }

    /// Skips to the end of the token around `position`.
    #[inline]
    fn token_end(&self, mut position: usize) -> usize {
        while let Some((c, properties)) = self.char_at(position) {
            let next = position + c.len_utf8();
            let belongs = properties.is_combining_mark()
                || !stands_alone(properties) && starts_token(c, properties)
                || joins_characters(c) && self.continues_after_joiner(next);
            if !belongs {
                break;
            }
            position = next;
        }
        position
    }

    fn continues_after_joiner(&self, position: usize) -> bool {
        self.char_at(position).is_some_and(|(c, properties)| {
            !stands_alone(properties) && (starts_token(c, properties) || properties.is_combining_mark())
        })
    }
}

impl Iterator for OpenSearchTokens<'_> {
    type Item = Range<usize>;

    #[inline]
    fn next(&mut self) -> Option<Range<usize>> {
        while let Some((c, properties)) = self.char_at(self.position) {
            let start = self.position;
            self.position += c.len_utf8();

            if stands_alone(properties) {
                return Some(start..self.position);
            }
            if starts_token(c, properties) {
                self.position = self.token_end(self.position);
                return Some(start..self.position);
            }
        }
        None
    }
}

fn stands_alone(properties: CharProperties) -> bool {
    matches!(properties.script(), Script::Han | Script::Hiragana) || properties.is_emoji()
}

fn starts_token(c: char, properties: CharProperties) -> bool {
    if properties.is_whitespace() || properties.is_punctuation() {
        return false;
    }

    properties.is_alphabetic()
        || properties.is_decimal_number()
        || properties.script() == Script::Katakana
        || is_prolonged_sound_mark(c)
}

/// Punctuation that stays inside a token, as in `don't` and `example.com`.
fn joins_characters(c: char) -> bool {
    matches!(c, '\'' | '’' | '.' | '_')
}

/// Used in Katakana words, but shared between scripts in Unicode.
fn is_prolonged_sound_mark(c: char) -> bool {
    matches!(c, 'ー' | 'ｰ')
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn tokens(text: &str) -> Vec<&str> {
        OpenSearchTokens::new(text).map(|span| &text[span]).collect()
    }

    #[test]
    fn words_and_numbers() {
        assert_eq!(
            tokens("The 2 QUICK Brown-Foxes, jumped!"),
            ["The", "2", "QUICK", "Brown", "Foxes", "jumped"]
        );
        assert_eq!(tokens("naïve Straße ٣٤ x1"), ["naïve", "Straße", "٣٤", "x1"]);
        assert_eq!(tokens(""), [""; 0]);
        assert_eq!(tokens(" -\0+$ "), [""; 0]);
    }

    #[test]
    fn joiners_stay_only_between_characters() {
        assert_eq!(
            tokens("don't dog’s example.com snake_case"),
            ["don't", "dog’s", "example.com", "snake_case"]
        );
        assert_eq!(
            tokens("'quoted' end. a..b _x_ a.-b"),
            ["quoted", "end", "a", "b", "x", "a", "b"]
        );
        assert_eq!(tokens("a.漢 a.😀"), ["a", "漢", "a", "😀"]);
        assert_eq!(tokens("a.\u{301}b"), ["a.\u{301}b"]);
    }

    #[test]
    fn combining_marks_continue_a_token() {
        assert_eq!(tokens("cafe\u{301}s"), ["cafe\u{301}s"]);
        assert_eq!(tokens("\u{301}a"), ["a"]);
        assert_eq!(tokens("漢\u{301}a"), ["漢", "a"]);
        assert_eq!(tokens("-\u{93E}"), ["\u{93E}"]);
    }

    /// U+16FF0 is a mark in the Han script.
    #[test]
    fn a_han_mark_continues_a_token_but_not_after_a_joiner() {
        assert_eq!(tokens("a\u{16FF0}b"), ["a\u{16FF0}b"]);
        assert_eq!(tokens("a.\u{16FF0}b"), ["a", "\u{16FF0}", "b"]);
        assert_eq!(tokens("\u{16FF0}"), ["\u{16FF0}"]);
    }

    #[test]
    fn ideographs_and_hiragana_stand_alone() {
        assert_eq!(tokens("東京abcひら"), ["東", "京", "abc", "ひ", "ら"]);
        assert_eq!(tokens("한국어 단어"), ["한국어", "단어"]);
    }

    #[test]
    fn katakana_forms_words() {
        assert_eq!(tokens("コンピューター"), ["コンピューター"]);
        assert_eq!(tokens("ー ｶﾞｰ"), ["ー", "ｶﾞｰ"]);
    }

    #[test]
    fn emoji_stand_alone() {
        assert_eq!(tokens("a😀b👍🏽"), ["a", "😀", "b", "👍", "🏽"]);
        assert_eq!(tokens("👩\u{200D}💻 ❤\u{FE0F}"), ["👩", "💻", "❤"]);
        assert_eq!(tokens("1\u{FE0F}\u{20E3}"), ["1\u{FE0F}\u{20E3}"]);
    }

    fn any_text() -> impl Strategy<Value = String> {
        let c = prop_oneof![
            4 => prop::sample::select("aZ9 '._’-漢ひカーｰ한é😀\u{301}\u{93E}\u{16FF0}\u{200D}\u{FE0F}\0".chars().collect::<Vec<_>>()),
            1 => any::<char>(),
        ];
        prop::collection::vec(c, 0..24).prop_map(String::from_iter)
    }

    proptest! {
        #[test]
        fn tokens_are_ordered_and_never_empty(text in any_text()) {
            let mut previous_end = 0;
            for span in OpenSearchTokens::new(&text) {
                prop_assert!(previous_end <= span.start);
                prop_assert!(text.get(span.clone()).is_some_and(|token| !token.is_empty()));
                previous_end = span.end;
            }
        }

        #[test]
        fn everything_that_can_start_a_token_is_in_one(text in any_text()) {
            let spans: Vec<_> = OpenSearchTokens::new(&text).collect();
            for (position, c) in text.char_indices() {
                let properties = CharProperties::from(c);
                if stands_alone(properties) || starts_token(c, properties) {
                    prop_assert!(spans.iter().any(|span| span.contains(&position)));
                }
            }
        }
    }
}
