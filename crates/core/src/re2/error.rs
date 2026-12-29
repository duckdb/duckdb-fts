use std::fmt;

/// Why RE2 rejects a pattern, displayed with RE2's wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    /// The offending part of the pattern, if RE2 reports one.
    argument: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorKind {
    BadEscape,
    BadCharRange,
    MissingBracket,
    MissingParen,
    UnexpectedParen,
    TrailingBackslash,
    RepeatArgument,
    RepeatSize,
    RepeatOp,
    BadPerlOp,
    BadUtf8,
    BadNamedCapture,
    PatternTooLarge,
}

impl Error {
    pub(super) fn new(kind: ErrorKind, argument: impl Into<String>) -> Self {
        Self {
            kind,
            argument: argument.into(),
        }
    }
}

/// An error that is not about a part of the pattern.
impl From<ErrorKind> for Error {
    fn from(kind: ErrorKind) -> Self {
        Self::new(kind, "")
    }
}

impl ErrorKind {
    fn text(self) -> &'static str {
        match self {
            Self::BadEscape => "invalid escape sequence",
            Self::BadCharRange => "invalid character class range",
            Self::MissingBracket => "missing ]",
            Self::MissingParen => "missing )",
            Self::UnexpectedParen => "unexpected )",
            Self::TrailingBackslash => "trailing \\",
            Self::RepeatArgument => "no argument for repetition operator",
            Self::RepeatSize => "invalid repetition size",
            Self::RepeatOp => "bad repetition operator",
            Self::BadPerlOp => "invalid perl operator",
            Self::BadUtf8 => "invalid UTF-8",
            Self::BadNamedCapture => "invalid named capture group",
            Self::PatternTooLarge => "pattern too large - compile failed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.text())?;
        if !self.argument.is_empty() {
            write!(f, ": {}", self.argument)?;
        }

        Ok(())
    }
}

impl std::error::Error for Error {}

impl From<Error> for duckdb_neo::Error {
    fn from(error: Error) -> Self {
        Self::invalid_input(error.to_string())
    }
}
