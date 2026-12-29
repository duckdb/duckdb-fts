//! Counts the instructions RE2 compiles a pattern to, as RE2 rejects patterns that need too many.
//!
//! Exact for patterns without groups. Alternatives with common prefixes and nested repetitions
//! can come out slightly larger, because RE2 merges some of them.

use std::collections::HashMap;

use super::{
    ast::{Bounds, Node},
    char_class::{CharClass, MAX_CODE_POINT},
};

/// What RE2's default memory budget of 8 MiB leaves for the forward program.
const MAX_INSTRUCTIONS: u64 = 698_996;

/// The failure instruction, the final match and the loop that skips to the start of a match.
const FIXED_INSTRUCTIONS: u64 = 4;

pub(super) fn is_too_large(node: &Node) -> bool {
    instruction_count(node) > MAX_INSTRUCTIONS
}

fn instruction_count(node: &Node) -> u64 {
    Size::of(node).instructions.saturating_add(FIXED_INSTRUCTIONS)
}

#[derive(Clone, Copy)]
struct Size {
    instructions: u64,
    matches_empty: bool,
}

impl Size {
    fn of(node: &Node) -> Self {
        let instructions = match node {
            Node::Capture(node) => {
                let inner = Self::of(node);
                return Self {
                    instructions: inner.instructions + 2,
                    ..inner
                };
            }
            Node::Repeat { node, bounds, .. } => return Self::of(node).repeat(*bounds),
            Node::Concat(nodes) => return Self::of_concat(nodes),
            Node::Alternate(nodes) => return Self::of_alternate(nodes),
            Node::Empty | Node::Assertion(_) => {
                return Self {
                    instructions: 1,
                    matches_empty: true,
                };
            }
            Node::AnyByte => 1,
            Node::Literal(code_point) => utf8_length(*code_point),
            Node::Class(class) => class_instructions(class),
        };

        Self {
            instructions,
            matches_empty: false,
        }
    }

    fn of_concat(nodes: &[Node]) -> Self {
        let mut total = Self {
            instructions: 0,
            matches_empty: true,
        };
        let mut add = |size: Self| {
            total.instructions = total.instructions.saturating_add(size.instructions);
            total.matches_empty &= size.matches_empty;
        };

        let mut pending: Option<Run> = None;
        for node in nodes {
            if pending.as_mut().is_some_and(|run| run.absorb(node)) {
                continue;
            }

            if let Some(run) = pending.take() {
                add(run.size());
            }
            pending = Run::start(node);
            if pending.is_none() {
                add(Self::of(node));
            }
        }
        if let Some(run) = pending {
            add(run.size());
        }

        total
    }

    fn of_alternate(nodes: &[Node]) -> Self {
        let branches = nodes.len() as u64 - 1;

        nodes.iter().map(Self::of).fold(
            Self {
                instructions: branches,
                matches_empty: false,
            },
            |total, size| Self {
                instructions: total.instructions.saturating_add(size.instructions),
                matches_empty: total.matches_empty || size.matches_empty,
            },
        )
    }

    /// Counted repetitions copy the program: `x{2,4}` is compiled as `xx(x(x)?)?` and `x{2,}` as `xx+`.
    fn repeat(self, Bounds { min, max }: Bounds) -> Self {
        let copy = self.instructions;
        let instructions = match (u64::from(min), max.map(u64::from)) {
            (0, None) => copy + 1 + u64::from(self.matches_empty),
            (min, None) => copy.saturating_mul(min) + 1,
            (_, Some(0)) => 1,
            (min, Some(max)) => copy.saturating_mul(max).saturating_add(max - min),
        };

        Self {
            instructions,
            matches_empty: self.matches_empty || min == 0,
        }
    }
}

/// Adjacent repetitions of the same character, such as `a*a{2}a`, which RE2 merges.
struct Run<'n> {
    character: &'n Node,
    bounds: Bounds,
    greedy: bool,
}

impl<'n> Run<'n> {
    fn start(node: &'n Node) -> Option<Self> {
        match node {
            Node::Repeat { node, bounds, greedy } => match **node {
                Node::Literal(_) | Node::Class(_) | Node::AnyByte => Some(Self {
                    character: node,
                    bounds: *bounds,
                    greedy: *greedy,
                }),
                _ => None,
            },
            _ => None,
        }
    }

    fn absorb(&mut self, next: &Node) -> bool {
        let added = match next {
            Node::Repeat { node, bounds, greedy } if **node == *self.character && *greedy == self.greedy => *bounds,
            node if node == self.character => Bounds { min: 1, max: Some(1) },
            _ => return false,
        };

        self.bounds = Bounds {
            min: self.bounds.min.saturating_add(added.min),
            max: self
                .bounds
                .max
                .zip(added.max)
                .map(|(max, added)| max.saturating_add(added)),
        };
        true
    }

    fn size(&self) -> Size {
        Size::of(self.character).repeat(self.bounds)
    }
}

fn utf8_length(code_point: u32) -> u64 {
    match code_point {
        0..0x80 => 1,
        0x80..0x800 => 2,
        0x800..0x10000 => 3,
        _ => 4,
    }
}

fn class_instructions(class: &CharClass) -> u64 {
    let ignores_case = (b'A'..=b'Z')
        .map(u32::from)
        .all(|upper| class.contains(upper) == class.contains(upper + 32));

    let mut program = ClassProgram::default();
    for &(lo, hi) in class.ranges() {
        // Case-insensitive instructions for the lowercase letters cover these.
        if ignores_case && 'A' as u32 <= lo && hi <= 'Z' as u32 {
            continue;
        }
        program.add(lo, hi);
    }

    program.instructions.len() as u64
}

/// Index into the instructions, `None` for the end of the character.
type Target = Option<usize>;

#[derive(Clone, Copy)]
enum Instruction {
    Bytes {
        lo: u8,
        hi: u8,
        next: Target,
    },
    /// Tries earlier branches before the latest one.
    Split {
        latest: usize,
    },
}

/// RE2's program for the UTF-8 encodings of a character class: a trie that shares suffixes.
#[derive(Default)]
struct ClassProgram {
    instructions: Vec<Instruction>,
    root: Target,
    shared: HashMap<(u8, u8, Target), usize>,
}

impl ClassProgram {
    fn add(&mut self, lo: u32, hi: u32) {
        // RE2 shortens this range by letting it match invalid encodings as well.
        if (lo, hi) == (0x80, MAX_CODE_POINT) {
            let mut next = None;
            for lead in [(0xC2, 0xDF), (0xE0, 0xEF), (0xF0, 0xF4)] {
                next = Some(self.bytes(0x80, 0xBF, next));
                let start = self.bytes(lead.0, lead.1, next);
                self.add_encoding(start);
            }
            return;
        }

        if let Some(middle) = split_point(lo, hi) {
            self.add(lo, middle);
            self.add(middle + 1, hi);
            return;
        }

        let (lo, length) = encode(lo);
        let (hi, _) = encode(hi);
        let mut next = None;
        for index in (0..length).rev() {
            let (lo, hi) = (lo[index], hi[index]);
            let share = length > 1 && (index == length - 1 || (lo < hi && index != 0));
            next = Some(if share {
                self.shared_bytes(lo, hi, next)
            } else {
                self.bytes(lo, hi, next)
            });
        }

        if let Some(start) = next {
            self.add_encoding(start);
        }
    }

    fn push(&mut self, instruction: Instruction) -> usize {
        self.instructions.push(instruction);
        self.instructions.len() - 1
    }

    fn bytes(&mut self, lo: u8, hi: u8, next: Target) -> usize {
        self.push(Instruction::Bytes { lo, hi, next })
    }

    fn shared_bytes(&mut self, lo: u8, hi: u8, next: Target) -> usize {
        if let Some(&index) = self.shared.get(&(lo, hi, next)) {
            return index;
        }

        let index = self.bytes(lo, hi, next);
        self.shared.insert((lo, hi, next), index);
        index
    }

    fn add_encoding(&mut self, start: usize) {
        self.root = Some(match self.root {
            None => start,
            Some(root) => self.insert(root, start),
        });
    }

    /// Adds an encoding to the trie below `root` and returns the new root.
    fn insert(&mut self, root: usize, start: usize) -> usize {
        let Instruction::Bytes { lo, hi, next } = self.instructions[start] else {
            unreachable!("encodings start with a byte");
        };

        // Ranges arrive in order, so only the most recent branch can have the same first byte.
        let (parent, branch) = match self.instructions[root] {
            Instruction::Split { latest } => (Some(root), latest),
            Instruction::Bytes { .. } => (None, root),
        };
        let (branch_next, equal) = match self.instructions[branch] {
            Instruction::Bytes { lo: l, hi: h, next } => (next, (l, h) == (lo, hi)),
            Instruction::Split { .. } => (None, false),
        };
        let (true, Some(branch_next), Some(next_start)) = (equal, branch_next, next) else {
            return self.push(Instruction::Split { latest: start });
        };

        // A shared instruction must not change, so the trie gets its own copy.
        let is_shared = self.shared.contains_key(&(lo, hi, Some(branch_next)));
        let owned = if is_shared { self.bytes(lo, hi, None) } else { branch };
        if !self.shared.contains_key(&(lo, hi, next)) {
            self.instructions.pop();
        }

        let next = Some(self.insert(branch_next, next_start));
        self.instructions[owned] = Instruction::Bytes { lo, hi, next };
        match parent {
            Some(parent) => {
                self.instructions[parent] = Instruction::Split { latest: owned };
                root
            }
            None => owned,
        }
    }
}

/// Where to split a range whose encodings are not a plain sequence of byte ranges.
fn split_point(lo: u32, hi: u32) -> Option<u32> {
    if let Some(max) = [0x7F, 0x7FF, 0xFFFF].into_iter().find(|&max| lo <= max && max < hi) {
        return Some(max);
    }
    if hi < 0x80 {
        return None;
    }

    [0x3F, 0xFFF, 0x3FFFF].into_iter().find_map(|mask| {
        if lo & !mask == hi & !mask {
            None
        } else if lo & mask != 0 {
            Some(lo | mask)
        } else if hi & mask != mask {
            Some((hi & !mask) - 1)
        } else {
            None
        }
    })
}

/// UTF-8, extended to surrogates.
fn encode(code_point: u32) -> ([u8; 4], usize) {
    let continuation = |shift: u32| 0x80 | (code_point >> shift & 0x3F) as u8;
    let lead = |marker: u8, shift: u32| marker | (code_point >> shift) as u8;

    match code_point {
        0..0x80 => ([code_point as u8, 0, 0, 0], 1),
        0x80..0x800 => ([lead(0xC0, 6), continuation(0), 0, 0], 2),
        0x800..0x10000 => ([lead(0xE0, 12), continuation(6), continuation(0), 0], 3),
        _ => ([lead(0xF0, 18), continuation(12), continuation(6), continuation(0)], 4),
    }
}
