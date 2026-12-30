use std::{borrow::Cow, ops::Range};

use super::{
    char_map::{lowercase, without_accent},
    offset_map::{OffsetMap, OffsetMapBuilder, OffsetRecorder},
};

/// How text is normalized before it is split into tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Normalization {
    /// Replaces characters by their base character and removes marks.
    pub strip_accents: bool,
    pub lowercase: bool,
}

impl Normalization {
    /// Stripping accents cuts text that is not pure ASCII at its first NUL.
    pub fn apply(self, text: &str) -> Cow<'_, str> {
        if text.is_ascii() {
            return self.apply_ascii(text);
        }

        let text = self.relevant_part(text);
        if self.changes_nothing() {
            return Cow::Borrowed(text);
        }

        let (normalized, ()) = Rewriter::rewrite(self, text);
        Cow::Owned(normalized)
    }

    /// Like [`Self::apply`], with a map from the result back to `text`.
    pub fn apply_with_offsets(self, text: &str) -> (Cow<'_, str>, OffsetMap) {
        if text.is_ascii() {
            return (self.apply_ascii(text), OffsetMap::identity(text.len()));
        }

        let text = self.relevant_part(text);
        if self.changes_nothing() {
            return (Cow::Borrowed(text), OffsetMap::identity(text.len()));
        }

        let (normalized, offsets) = Rewriter::<OffsetMapBuilder>::rewrite(self, text);
        (Cow::Owned(normalized), offsets.finish(text.len()))
    }

    fn apply_ascii(self, text: &str) -> Cow<'_, str> {
        if self.lowercase {
            Cow::Owned(text.to_ascii_lowercase())
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Terms in persisted indexes were cut at NUL, so queries have to be as well.
    fn relevant_part(self, text: &str) -> &str {
        match text.find('\0') {
            Some(nul) if self.strip_accents => &text[..nul],
            _ => text,
        }
    }

    fn changes_nothing(self) -> bool {
        !self.strip_accents && !self.lowercase
    }
}

struct Rewriter<R> {
    normalization: Normalization,
    output: String,
    offsets: R,
}

impl<R: OffsetRecorder + Default> Rewriter<R> {
    fn rewrite(normalization: Normalization, text: &str) -> (String, R) {
        let mut rewriter = Self {
            normalization,
            output: String::with_capacity(text.len()),
            offsets: R::default(),
        };

        let mut position = 0;
        while position < text.len() {
            let ascii_end = position + ascii_prefix_len(&text.as_bytes()[position..]);
            rewriter.push_ascii(&text[position..ascii_end], position);

            position = ascii_end;
            for c in text[ascii_end..].chars().take_while(|c| !c.is_ascii()) {
                let end = position + c.len_utf8();
                rewriter.push_char(c, position..end);
                position = end;
            }
        }
        (rewriter.output, rewriter.offsets)
    }

    #[inline]
    fn push_ascii(&mut self, ascii: &str, position: usize) {
        let start = self.output.len();
        self.output.push_str(ascii);
        if self.normalization.lowercase {
            self.output[start..].make_ascii_lowercase();
        }
        self.offsets.push_ascii(position..position + ascii.len());
    }

    #[inline]
    fn push_char(&mut self, c: char, original: Range<usize>) {
        let mut normalized = c;
        if self.normalization.strip_accents {
            let Some(base) = without_accent(c) else {
                self.offsets.extend_last_char(original.end);
                return;
            };

            if let Some(syllable) = compose_with_last(&self.output, base) {
                self.output.pop();
                self.output.push(syllable);
                self.offsets.extend_last_char(original.end);
                return;
            }
            normalized = base;
        }

        if self.normalization.lowercase {
            normalized = lowercase(normalized);
        }
        self.output.push(normalized);
        self.offsets.push_char(normalized.len_utf8(), original);
    }
}

fn ascii_prefix_len(bytes: &[u8]) -> usize {
    bytes.iter().position(|byte| !byte.is_ascii()).unwrap_or(bytes.len())
}

const LEADING_JAMO: u32 = 0x1100;
const VOWEL_JAMO: u32 = 0x1161;
/// One before the first trailing jamo, as a syllable without one counts as index 0.
const TRAILING_JAMO: u32 = 0x11A7;
const SYLLABLE: u32 = 0xAC00;
const LEADING_COUNT: u32 = 19;
const VOWEL_COUNT: u32 = 21;
const TRAILING_COUNT: u32 = 28;
const SYLLABLE_COUNT: u32 = LEADING_COUNT * VOWEL_COUNT * TRAILING_COUNT;

#[inline]
fn compose_with_last(output: &str, next: char) -> Option<char> {
    let composes = (VOWEL_JAMO..TRAILING_JAMO + TRAILING_COUNT).contains(&u32::from(next));
    if !composes {
        return None;
    }

    compose(output.chars().next_back()?, next)
}

/// Only Hangul can compose here: every other pair in Unicode ends in a mark, which was removed before.
fn compose(first: char, second: char) -> Option<char> {
    let (first, second) = (u32::from(first), u32::from(second));

    let leading = first.wrapping_sub(LEADING_JAMO);
    let vowel = second.wrapping_sub(VOWEL_JAMO);
    if leading < LEADING_COUNT && vowel < VOWEL_COUNT {
        return char::from_u32(SYLLABLE + (leading * VOWEL_COUNT + vowel) * TRAILING_COUNT);
    }

    let syllable = first.wrapping_sub(SYLLABLE);
    let trailing = second.wrapping_sub(TRAILING_JAMO);
    if syllable < SYLLABLE_COUNT && syllable.is_multiple_of(TRAILING_COUNT) && (1..TRAILING_COUNT).contains(&trailing) {
        return char::from_u32(first + trailing);
    }
    None
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const STRIP: Normalization = Normalization {
        strip_accents: true,
        lowercase: false,
    };
    const LOWER: Normalization = Normalization {
        strip_accents: false,
        lowercase: true,
    };
    const BOTH: Normalization = Normalization {
        strip_accents: true,
        lowercase: true,
    };
    const NONE: Normalization = Normalization {
        strip_accents: false,
        lowercase: false,
    };

    /// The original text of every normalized character.
    fn origins(normalization: Normalization, text: &str) -> Vec<(char, &str)> {
        let (normalized, offsets) = normalization.apply_with_offsets(text);
        normalized
            .char_indices()
            .map(|(start, c)| (c, &text[offsets.original_span(start..start + c.len_utf8())]))
            .collect()
    }

    #[test]
    fn each_option_applies_on_its_own() {
        let text = "Écoute ÇA, É";
        assert_eq!(NONE.apply(text), "Écoute ÇA, É");
        assert_eq!(STRIP.apply(text), "Ecoute CA, E");
        assert_eq!(LOWER.apply(text), "écoute ça, é");
        assert_eq!(BOTH.apply(text), "ecoute ca, e");
    }

    #[test]
    fn unchanged_text_is_borrowed() {
        assert!(matches!(STRIP.apply("Plain ASCII"), Cow::Borrowed(_)));
        assert!(matches!(NONE.apply("Été"), Cow::Borrowed(_)));
        assert!(matches!(NONE.apply_with_offsets("Été").0, Cow::Borrowed(_)));
    }

    #[test]
    fn a_removed_mark_belongs_to_the_character_before_it() {
        assert_eq!(
            origins(BOTH, "cafE\u{301}s"),
            [('c', "c"), ('a', "a"), ('f', "f"), ('e', "E\u{301}"), ('s', "s")]
        );
        assert_eq!(
            origins(STRIP, "é\u{323}\u{302}x"),
            [('e', "é\u{323}\u{302}"), ('x', "x")]
        );
    }

    #[test]
    fn leading_marks_belong_to_nothing() {
        assert_eq!(origins(STRIP, "\u{301}\u{302}ab"), [('a', "a"), ('b', "b")]);
        assert_eq!(STRIP.apply("\u{301}"), "");
        assert_eq!(STRIP.apply_with_offsets("\u{301}").1.original_span(0..0), 2..2);
    }

    #[test]
    fn marks_are_kept_without_stripping() {
        assert_eq!(LOWER.apply("E\u{301}"), "e\u{301}");
    }

    #[test]
    fn lowercasing_can_change_the_length() {
        assert_eq!(origins(LOWER, "aȺb"), [('a', "a"), ('ⱥ', "Ⱥ"), ('b', "b")]);
        assert_eq!(origins(LOWER, "xİy"), [('x', "x"), ('i', "İ"), ('y', "y")]);
        assert_eq!(origins(LOWER, "\u{212A}m"), [('k', "\u{212A}"), ('m', "m")]);
    }

    #[test]
    fn jamo_compose_into_a_syllable() {
        assert_eq!(
            origins(STRIP, "\u{1112}\u{1161}\u{11AB}"),
            [('한', "\u{1112}\u{1161}\u{11AB}")]
        );
        assert_eq!(origins(STRIP, "하\u{11AB}"), [('한', "하\u{11AB}")]);
        assert_eq!(origins(STRIP, "\u{1112}하"), [('\u{1112}', "\u{1112}"), ('하', "하")]);
        assert_eq!(LOWER.apply("\u{1112}\u{1161}"), "\u{1112}\u{1161}");
    }

    #[test]
    fn jamo_compose_across_a_removed_mark() {
        let text = "\u{1112}\u{301}\u{1161}\u{302}\u{11AB}\u{303}!";
        assert_eq!(
            origins(STRIP, text),
            [('한', text.strip_suffix('!').unwrap()), ('!', "!")]
        );
    }

    #[test]
    fn a_complete_syllable_does_not_compose() {
        assert_eq!(origins(STRIP, "한\u{11AB}"), [('한', "한"), ('\u{11AB}', "\u{11AB}")]);
        assert_eq!(STRIP.apply("하\u{11A7}"), "하\u{11A7}");
        assert_eq!(STRIP.apply("a\u{1161}"), "a\u{1161}");
        assert_eq!(STRIP.apply("\u{1161}\u{11AB}"), "\u{1161}\u{11AB}");
    }

    #[test]
    fn stripping_cuts_non_ascii_text_at_nul() {
        assert_eq!(STRIP.apply("ab\0é"), "ab");
        assert_eq!(BOTH.apply("É\0x"), "e");
        assert_eq!(STRIP.apply("\0é"), "");
        assert_eq!(STRIP.apply_with_offsets("ab\0é").1.original_span(2..2), 2..2);

        assert_eq!(STRIP.apply("ab\0c"), "ab\0c");
        assert_eq!(LOWER.apply("É\0X"), "é\0x");
        assert_eq!(NONE.apply("é\0x"), "é\0x");
    }

    fn any_normalization() -> impl Strategy<Value = Normalization> {
        (any::<bool>(), any::<bool>()).prop_map(|(strip_accents, lowercase)| Normalization {
            strip_accents,
            lowercase,
        })
    }

    fn any_text() -> impl Strategy<Value = String> {
        let c = prop_oneof![
            4 => prop::char::range(' ', '~'),
            2 => prop::char::range('\u{C0}', '\u{24F}'),
            2 => prop::char::range('\u{300}', '\u{36F}'),
            2 => prop::sample::select(vec!['\u{1112}', '\u{1161}', '\u{11AB}', '하', '한', '\0', 'İ', 'Ⱥ', 'が']),
            1 => any::<char>(),
        ];
        prop::collection::vec(c, 0..24).prop_map(String::from_iter)
    }

    proptest! {
        #[test]
        fn offsets_do_not_change_the_text(text in any_text(), normalization in any_normalization()) {
            prop_assert_eq!(normalization.apply(&text), normalization.apply_with_offsets(&text).0);
        }

        #[test]
        fn original_spans_are_ordered_and_on_character_boundaries(
            text in any_text(),
            normalization in any_normalization(),
        ) {
            let (normalized, offsets) = normalization.apply_with_offsets(&text);
            let mut previous_end = 0;
            for (start, c) in normalized.char_indices() {
                let span = offsets.original_span(start..start + c.len_utf8());
                prop_assert!(text.get(span.clone()).is_some_and(|original| !original.is_empty()));
                prop_assert!(previous_end <= span.start);
                prop_assert_eq!(offsets.original_span(start..start), span.start..span.start);
                previous_end = span.end;
            }
            prop_assert!(offsets.original_span(0..normalized.len()).end <= text.len());
        }

        #[test]
        fn normalizing_twice_changes_nothing(text in any_text(), normalization in any_normalization()) {
            let once = normalization.apply(&text);
            prop_assert_eq!(normalization.apply(&once), once.clone());
        }
    }
}
