use super::char_class::CharClass;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Empty,
    /// A code point, which may be a surrogate that no text contains.
    Literal(u32),
    Class(CharClass),
    AnyByte,
    Assertion(Assertion),
    Capture(Box<Node>),
    Repeat {
        node: Box<Node>,
        bounds: Bounds,
        greedy: bool,
    },
    Concat(Vec<Node>),
    Alternate(Vec<Node>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Assertion {
    TextStart,
    TextEnd,
    LineStart,
    LineEnd,
    WordBoundary,
    NotWordBoundary,
}

/// Repetition counts, unbounded without a maximum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bounds {
    pub(super) min: u32,
    pub(super) max: Option<u32>,
}
