use super::tables::{
    ALPHABETIC, COMBINING_MARK, DECIMAL_NUMBER, EMOJI, PROPERTIES, PUNCTUATION, SCRIPT_HAN, SCRIPT_HIRAGANA,
    SCRIPT_KATAKANA, SCRIPT_MASK, WHITESPACE,
};

/// The scripts that tokenization treats specially.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Han,
    Hiragana,
    Katakana,
    Other,
}

/// The Unicode properties that decide where tokens begin and end.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CharProperties(u8);

impl From<char> for CharProperties {
    #[inline]
    fn from(c: char) -> Self {
        Self(PROPERTIES.get(c))
    }
}

impl CharProperties {
    #[inline]
    pub fn script(self) -> Script {
        match self.0 & SCRIPT_MASK {
            SCRIPT_HAN => Script::Han,
            SCRIPT_HIRAGANA => Script::Hiragana,
            SCRIPT_KATAKANA => Script::Katakana,
            _ => Script::Other,
        }
    }

    #[inline]
    pub fn is_alphabetic(self) -> bool {
        self.has(ALPHABETIC)
    }

    #[inline]
    pub fn is_decimal_number(self) -> bool {
        self.has(DECIMAL_NUMBER)
    }

    #[inline]
    pub fn is_whitespace(self) -> bool {
        self.has(WHITESPACE)
    }

    #[inline]
    pub fn is_punctuation(self) -> bool {
        self.has(PUNCTUATION)
    }

    #[inline]
    pub fn is_combining_mark(self) -> bool {
        self.has(COMBINING_MARK)
    }

    /// Whether the character is shown as an emoji by default or is a pictograph.
    #[inline]
    pub fn is_emoji(self) -> bool {
        self.has(EMOJI)
    }

    #[inline]
    fn has(self, property: u8) -> bool {
        self.0 & property != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts() {
        assert_eq!(CharProperties::from('漢').script(), Script::Han);
        assert_eq!(CharProperties::from('ひ').script(), Script::Hiragana);
        assert_eq!(CharProperties::from('カ').script(), Script::Katakana);
        assert_eq!(CharProperties::from('ー').script(), Script::Other);
        assert_eq!(CharProperties::from('a').script(), Script::Other);
    }

    #[test]
    fn properties() {
        assert!(CharProperties::from('é').is_alphabetic());
        assert!(CharProperties::from('٣').is_decimal_number());
        assert!(CharProperties::from('\u{3000}').is_whitespace());
        assert!(CharProperties::from('’').is_punctuation());
        assert!(CharProperties::from('\u{301}').is_combining_mark());
        assert!(CharProperties::from('😀').is_emoji());
        assert!(!CharProperties::from('1').is_emoji());
        assert!(!CharProperties::from('+').is_punctuation());
    }

    #[test]
    fn characters_past_the_table_have_no_properties() {
        assert!(CharProperties::from(char::MAX) == CharProperties(0));
        assert!(CharProperties::from('\u{E0100}').is_combining_mark());
    }
}
