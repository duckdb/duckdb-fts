use super::tables::{LOWERCASE, WITHOUT_ACCENT};

const UNCHANGED: u16 = 0;
const REMOVED: u16 = u16::MAX;

/// A two-stage table from characters to an entry: unchanged, removed, or a one-based position in `targets`.
pub(super) struct CharMap {
    pub shift: u32,
    pub index: &'static [u8],
    pub blocks: &'static [u16],
    pub targets: &'static [char],
}

impl CharMap {
    #[inline]
    fn get(&self, c: char) -> Option<char> {
        let codepoint = c as usize;
        let Some(&block) = self.index.get(codepoint >> self.shift) else {
            return Some(c);
        };

        let offset = codepoint & ((1 << self.shift) - 1);
        match self.blocks[(usize::from(block) << self.shift) | offset] {
            UNCHANGED => Some(c),
            REMOVED => None,
            entry => Some(self.targets[usize::from(entry) - 1]),
        }
    }
}

/// The simple, single-character lowercase mapping.
#[inline]
pub(super) fn lowercase(c: char) -> char {
    LOWERCASE.get(c).unwrap_or(c)
}

/// The base character of `c`, or `None` when `c` is itself a mark.
#[inline]
pub(super) fn without_accent(c: char) -> Option<char> {
    WITHOUT_ACCENT.get(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_uses_the_simple_mapping() {
        assert_eq!(lowercase('Q'), 'q');
        assert_eq!(lowercase('É'), 'é');
        assert_eq!(lowercase('ẞ'), 'ß');
        assert_eq!(lowercase('Ⱥ'), 'ⱥ');
        assert_eq!(lowercase('\u{130}'), 'i');
        assert_eq!(lowercase('\u{1E921}'), '\u{1E943}');
        assert_eq!(lowercase('ß'), 'ß');
        assert_eq!(lowercase('漢'), '漢');
        assert_eq!(lowercase(char::MAX), char::MAX);
    }

    #[test]
    fn characters_newer_than_unicode_15_1_are_unchanged() {
        for c in ['\u{1C89}', '\u{A7CB}', '\u{10D50}'] {
            assert_eq!(lowercase(c), c);
        }
        for mark in ['\u{897}', '\u{10D69}'] {
            assert_eq!(without_accent(mark), Some(mark));
        }
    }

    #[test]
    fn accents_are_stripped_to_the_base_character() {
        assert_eq!(without_accent('é'), Some('e'));
        assert_eq!(without_accent('Ệ'), Some('E'));
        assert_eq!(without_accent('ẛ'), Some('ſ'));
        assert_eq!(without_accent('\u{212B}'), Some('A'));
        assert_eq!(without_accent('が'), Some('か'));
        assert_eq!(without_accent('ø'), Some('ø'));
        assert_eq!(without_accent('\u{2F81A}'), Some('冬'));
        assert_eq!(without_accent('한'), Some('한'));
    }

    #[test]
    fn marks_are_removed() {
        for mark in ['\u{301}', '\u{344}', '\u{93E}', '\u{20DD}', '\u{FE0F}', '\u{E0100}'] {
            assert_eq!(without_accent(mark), None);
        }
    }
}
