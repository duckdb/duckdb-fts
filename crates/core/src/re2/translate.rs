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
    let mut translated = String::new();
    write_node(&mut translated, node)?;
    Ok(translated)
}

fn write_node(out: &mut String, node: &Node) -> Result<(), Error> {
    match node {
        Node::Empty => out.push_str("(?:)"),
        Node::Literal(code_point) => write_literal(out, *code_point),
        Node::Class(class) => write_class(out, class),
        // A single byte can end a match within a character.
        Node::AnyByte => return Err(Error::new(ErrorKind::BadEscape, "\\C")),
        Node::Assertion(assertion) => out.push_str(assertion_syntax(*assertion)),
        Node::Capture(node) => return write_node(out, node),
        Node::Repeat { node, bounds, greedy } => {
            write_group(out, node)?;
            write_bounds(out, *bounds);
            if !greedy {
                out.push('?');
            }
        }
        Node::Concat(nodes) => {
            for node in nodes {
                write_node_in_concat(out, node)?;
            }
        }
        Node::Alternate(nodes) => {
            for (index, node) in nodes.iter().enumerate() {
                if index > 0 {
                    out.push('|');
                }
                write_node(out, node)?;
            }
        }
    }

    Ok(())
}

fn write_group(out: &mut String, node: &Node) -> Result<(), Error> {
    out.push_str("(?:");
    write_node(out, node)?;
    out.push(')');
    Ok(())
}

fn write_node_in_concat(out: &mut String, node: &Node) -> Result<(), Error> {
    match node {
        Node::Alternate(_) | Node::Capture(_) => write_group(out, node),
        _ => write_node(out, node),
    }
}

fn write_bounds(out: &mut String, bounds: Bounds) {
    let result = match bounds {
        Bounds { min: 0, max: None } => write!(out, "*"),
        Bounds { min: 1, max: None } => write!(out, "+"),
        Bounds { min, max: None } => write!(out, "{{{min},}}"),
        Bounds { min, max: Some(max) } => write!(out, "{{{min},{max}}}"),
    };
    result.expect("writing to a string cannot fail");
}

fn write_code_point(out: &mut String, code_point: u32) {
    write!(out, "\\x{{{code_point:X}}}").expect("writing to a string cannot fail");
}

fn write_literal(out: &mut String, code_point: u32) {
    if char::from_u32(code_point).is_some() {
        write_code_point(out, code_point);
    } else {
        out.push_str(NEVER);
    }
}

/// Surrogates never occur in text and have no syntax, so ranges are cut around them.
fn write_class(out: &mut String, class: &CharClass) {
    let start = out.len();

    for &(lo, hi) in class.ranges() {
        let below = (lo, hi.min(SURROGATES.0 - 1));
        let above = (lo.max(SURROGATES.1 + 1), hi);
        for (lo, hi) in [below, above] {
            if lo <= hi {
                out.push_str(if out.len() == start { "[" } else { "" });
                write_code_point(out, lo);
                out.push('-');
                write_code_point(out, hi);
            }
        }
    }

    out.push_str(if out.len() == start { NEVER } else { "]" });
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
