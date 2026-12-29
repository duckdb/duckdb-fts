use std::fmt::Write;

use super::{
    ast::{Assertion, Bounds, Node},
    char_class::CharClass,
    error::{Error, ErrorKind},
};

const SURROGATES: (u32, u32) = (0xD800, 0xDFFF);

/// Matches nothing.
const NEVER: &str = "[a&&b]";

/// Writes a parsed pattern in the syntax of the `regex` crate, without capture groups.
pub(super) fn translate(node: &Node) -> Result<String, Error> {
    let mut translation = Translation::default();
    translation.push_node(node)?;
    Ok(translation.pattern)
}

#[derive(Default)]
struct Translation {
    pattern: String,
}

impl Translation {
    fn push_node(&mut self, node: &Node) -> Result<(), Error> {
        match node {
            Node::Empty => self.pattern.push_str("(?:)"),
            Node::Literal(code_point) => self.push_literal(*code_point),
            Node::Class(class) => self.push_class(class),
            // A single byte can end a match within a character.
            Node::AnyByte => return Err(Error::new(ErrorKind::BadEscape, "\\C")),
            Node::Assertion(assertion) => self.pattern.push_str(assertion_syntax(*assertion)),
            Node::Capture(node) => return self.push_node(node),
            Node::Repeat { node, bounds, greedy } => {
                self.push_group(node)?;
                self.push_bounds(*bounds);
                if !greedy {
                    self.pattern.push('?');
                }
            }
            Node::Concat(nodes) => {
                for node in nodes {
                    self.push_node_in_concat(node)?;
                }
            }
            Node::Alternate(nodes) => {
                for (index, node) in nodes.iter().enumerate() {
                    if index > 0 {
                        self.pattern.push('|');
                    }
                    self.push_node(node)?;
                }
            }
        }

        Ok(())
    }

    fn push_group(&mut self, node: &Node) -> Result<(), Error> {
        self.pattern.push_str("(?:");
        self.push_node(node)?;
        self.pattern.push(')');
        Ok(())
    }

    fn push_node_in_concat(&mut self, node: &Node) -> Result<(), Error> {
        match node {
            Node::Alternate(_) | Node::Capture(_) => self.push_group(node),
            _ => self.push_node(node),
        }
    }

    fn push_bounds(&mut self, bounds: Bounds) {
        let result = match bounds {
            Bounds { min: 0, max: None } => write!(self.pattern, "*"),
            Bounds { min: 1, max: None } => write!(self.pattern, "+"),
            Bounds { min, max: None } => write!(self.pattern, "{{{min},}}"),
            Bounds { min, max: Some(max) } => write!(self.pattern, "{{{min},{max}}}"),
        };
        result.expect("writing to a string cannot fail");
    }

    fn push_code_point(&mut self, code_point: u32) {
        write!(self.pattern, "\\x{{{code_point:X}}}").expect("writing to a string cannot fail");
    }

    fn push_literal(&mut self, code_point: u32) {
        if char::from_u32(code_point).is_some() {
            self.push_code_point(code_point);
        } else {
            self.pattern.push_str(NEVER);
        }
    }

    /// Surrogates never occur in text and have no syntax, so ranges are cut around them.
    fn push_class(&mut self, class: &CharClass) {
        let start = self.pattern.len();

        for &(lo, hi) in class.ranges() {
            let below = (lo, hi.min(SURROGATES.0 - 1));
            let above = (lo.max(SURROGATES.1 + 1), hi);
            for (lo, hi) in [below, above] {
                if lo <= hi {
                    let is_first = self.pattern.len() == start;
                    self.pattern.push_str(if is_first { "[" } else { "" });
                    self.push_code_point(lo);
                    self.pattern.push('-');
                    self.push_code_point(hi);
                }
            }
        }

        let is_empty = self.pattern.len() == start;
        self.pattern.push_str(if is_empty { NEVER } else { "]" });
    }
}

fn assertion_syntax(assertion: Assertion) -> &'static str {
    match assertion {
        Assertion::TextStart => r"\A",
        Assertion::TextEnd => r"\z",
        Assertion::LineStart => "(?m:^)",
        Assertion::LineEnd => "(?m:$)",
        Assertion::WordBoundary => r"(?-u:\b)",
        Assertion::NotWordBoundary => r"(?-u:\B)",
    }
}
