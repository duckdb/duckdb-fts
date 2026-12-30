use std::ops::Range;

use super::ast::{Bounds, Node};

const MAX_ALTERNATIVES: usize = 8;

/// Matcher for alternatives that each repeat an ASCII class, such as `([0-9,.]+)|\s+`.
///
/// Looking up bytes in a table is several times faster than starting a regex search per token.
#[derive(Clone, Debug)]
pub(super) struct ByteRuns {
    /// One bit per alternative that contains the byte, the first one lowest.
    alternatives: Box<[u8; 256]>,
}

impl ByteRuns {
    pub(super) fn new(node: &Node) -> Option<Self> {
        let nodes = match node {
            Node::Alternate(nodes) if nodes.len() <= MAX_ALTERNATIVES => nodes.as_slice(),
            Node::Alternate(_) => return None,
            node => std::slice::from_ref(node),
        };

        let mut alternatives = Box::new([0; 256]);
        for (index, node) in nodes.iter().enumerate() {
            for &(lo, hi) in repeated_ascii(node)?.iter() {
                for byte in lo..=hi {
                    alternatives[byte as usize] |= 1 << index;
                }
            }
        }
        Some(Self { alternatives })
    }

    pub(super) fn find(&self, text: &str) -> Option<Range<usize>> {
        let bytes = text.as_bytes();
        let start = bytes
            .iter()
            .position(|&byte| self.alternatives[usize::from(byte)] != 0)?;

        let candidates = self.alternatives[usize::from(bytes[start])];
        let first = 1 << candidates.trailing_zeros();
        let length = bytes[start..]
            .iter()
            .position(|&byte| self.alternatives[usize::from(byte)] & first == 0);
        Some(start..length.map_or(bytes.len(), |length| start + length))
    }
}

/// The character ranges of a greedy `x+` whose `x` is ASCII only.
fn repeated_ascii(node: &Node) -> Option<Vec<(u32, u32)>> {
    const ONE_OR_MORE: Bounds = Bounds { min: 1, max: None };

    let ranges = match node {
        Node::Capture(node) => return repeated_ascii(node),
        Node::Repeat {
            node,
            bounds: ONE_OR_MORE,
            greedy: true,
        } => match **node {
            Node::Literal(code_point) => vec![(code_point, code_point)],
            Node::Class(ref class) => class.ranges().to_vec(),
            _ => return None,
        },
        _ => return None,
    };

    ranges.iter().all(|&(_, hi)| hi < 0x80).then_some(ranges)
}
