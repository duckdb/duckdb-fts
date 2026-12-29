use std::mem;

use super::{
    ast::{Assertion, Bounds, Node},
    char_class::{CharClass, MAX_CODE_POINT},
    error::{Error, ErrorKind},
    tables::{Group, PERL_GROUPS, POSIX_GROUPS, UNICODE_GROUPS},
};

/// Largest repetition count, also for the product of nested counts.
const MAX_REPEAT: u32 = 1000;

/// Length of the longest text that can be a counted repetition: `{999999999,999999999}`.
const MAX_COUNTS_LENGTH: usize = 21;

/// Bounds the recursion over the parsed tree.
pub(super) const MAX_DEPTH: u32 = 250;

/// General categories allowed in the name of a capture group.
const NAME_CATEGORIES: [&str; 10] = ["Lu", "Ll", "Lt", "Lm", "Lo", "Nl", "Mn", "Mc", "Nd", "Pc"];

pub(super) fn parse(pattern: &str) -> Result<Node, Error> {
    let mut parser = Parser {
        pattern,
        position: 0,
        flags: Flags::default(),
        scope: Scope::default(),
        outer: Vec::new(),
    };

    parser.parse_all()?;
    parser.finish()
}

#[derive(Clone, Copy, Default)]
struct Flags {
    fold_case: bool,
    multi_line: bool,
    dot_all: bool,
    swap_greed: bool,
}

/// What has been parsed since the innermost open parenthesis.
#[derive(Default)]
struct Scope {
    captures: bool,
    outer_flags: Flags,
    branches: Vec<Term>,
    sequence: Vec<Term>,
}

struct Term {
    node: Node,
    depth: u32,
    /// How often nested counted repetitions copy the innermost node.
    copies: u32,
}

struct Parser<'p> {
    pattern: &'p str,
    position: usize,
    flags: Flags,
    scope: Scope,
    outer: Vec<Scope>,
}

impl From<Node> for Term {
    fn from(node: Node) -> Self {
        Self {
            node,
            depth: 1,
            copies: 1,
        }
    }
}

impl Term {
    /// Merges terms into one node, splicing in the children of nodes that `flatten` takes apart.
    fn merge(mut terms: Vec<Self>, flatten: fn(Node) -> Result<Vec<Node>, Node>, build: fn(Vec<Node>) -> Node) -> Self {
        if terms.len() == 1 {
            return terms.swap_remove(0);
        }

        let depth = 1 + terms.iter().map(|term| term.depth).max().unwrap_or(0);
        let copies = terms.iter().map(|term| term.copies).max().unwrap_or(1);
        let mut nodes = Vec::with_capacity(terms.len());
        for term in terms {
            match flatten(term.node) {
                Ok(children) => nodes.extend(children),
                Err(node) => nodes.push(node),
            }
        }

        Self {
            node: build(nodes),
            depth,
            copies,
        }
    }

    fn concat(terms: Vec<Self>) -> Self {
        if terms.is_empty() {
            return Node::Empty.into();
        }

        let flatten = |node| match node {
            Node::Concat(nodes) => Ok(nodes),
            node => Err(node),
        };
        Self::merge(terms, flatten, Node::Concat)
    }

    fn alternate(terms: Vec<Self>) -> Self {
        let flatten = |node| match node {
            Node::Alternate(nodes) => Ok(nodes),
            node => Err(node),
        };
        Self::merge(terms, flatten, Node::Alternate)
    }
}

impl Scope {
    fn end_branch(&mut self) {
        let sequence = mem::take(&mut self.sequence);
        self.branches.push(Term::concat(sequence));
    }

    fn into_term(mut self) -> Term {
        self.end_branch();
        let term = Term::alternate(self.branches);

        if self.captures {
            Term {
                node: Node::Capture(Box::new(term.node)),
                depth: term.depth + 1,
                ..term
            }
        } else {
            term
        }
    }
}

impl<'p> Parser<'p> {
    fn rest(&self) -> &'p str {
        &self.pattern[self.position..]
    }

    fn since(&self, start: usize) -> &'p str {
        &self.pattern[start..self.position]
    }

    fn error<T>(&self, kind: ErrorKind, start: usize) -> Result<T, Error> {
        Err(Error::new(kind, self.since(start)))
    }

    fn next(&mut self) -> Option<char> {
        let next = self.rest().chars().next()?;
        self.position += next.len_utf8();
        Some(next)
    }

    fn eat(&mut self, prefix: &str) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.position += prefix.len();
        }

        found
    }

    fn parse_all(&mut self) -> Result<(), Error> {
        let mut previous_repetition = None;

        while let Some(next) = self.rest().chars().next() {
            let start = self.position;
            let bounds = match next {
                '*' => Some(Bounds { min: 0, max: None }),
                '+' => Some(Bounds { min: 1, max: None }),
                '?' => Some(Bounds { min: 0, max: Some(1) }),
                '{' => self.counted_repetition(),
                _ => None,
            };

            if let Some(bounds) = bounds {
                if next != '{' {
                    self.position += 1;
                }
                self.repeat(bounds, start, previous_repetition)?;
                previous_repetition = Some(start);
            } else {
                self.parse_atom(next)?;
                previous_repetition = None;
            }
        }

        Ok(())
    }

    fn parse_atom(&mut self, next: char) -> Result<(), Error> {
        match next {
            '(' if self.rest().starts_with("(?") => return self.perl_group(),
            '[' => {
                let class = self.char_class()?;
                self.push_class(class);
                return Ok(());
            }
            '\\' => return self.escape_sequence(),
            _ => self.position += next.len_utf8(),
        }

        match next {
            '(' => self.open(true, self.flags),
            ')' => self.close()?,
            '|' => self.scope.end_branch(),
            '^' if self.flags.multi_line => self.push(Node::Assertion(Assertion::LineStart)),
            '^' => self.push(Node::Assertion(Assertion::TextStart)),
            '$' if self.flags.multi_line => self.push(Node::Assertion(Assertion::LineEnd)),
            '$' => self.push(Node::Assertion(Assertion::TextEnd)),
            '.' => self.push_dot(),
            _ => self.push_literal(next.into()),
        }

        Ok(())
    }

    fn finish(mut self) -> Result<Node, Error> {
        if !self.outer.is_empty() {
            return Err(Error::new(ErrorKind::MissingParen, self.pattern));
        }

        let term = mem::take(&mut self.scope).into_term();
        check_depth(&term)?;
        Ok(term.node)
    }

    fn push(&mut self, node: Node) {
        self.scope.sequence.push(node.into());
    }

    fn push_literal(&mut self, code_point: u32) {
        if !self.flags.fold_case {
            return self.push(Node::Literal(code_point));
        }

        let mut class = CharClass::default();
        class.add_folded(code_point, code_point);
        self.push_class(class);
    }

    fn push_class(&mut self, class: CharClass) {
        let node = class.single().map_or_else(|| Node::Class(class), Node::Literal);
        self.push(node);
    }

    fn push_dot(&mut self) {
        let mut class = CharClass::default();
        if !self.flags.dot_all {
            class.add('\n'.into(), '\n'.into());
        }
        class.negate();
        self.push_class(class);
    }

    fn open(&mut self, captures: bool, inner_flags: Flags) {
        let scope = Scope {
            captures,
            outer_flags: self.flags,
            ..Scope::default()
        };
        self.outer.push(mem::replace(&mut self.scope, scope));
        self.flags = inner_flags;
    }

    fn close(&mut self) -> Result<(), Error> {
        let Some(outer) = self.outer.pop() else {
            return Err(Error::new(ErrorKind::UnexpectedParen, self.pattern));
        };

        let closed = mem::replace(&mut self.scope, outer);
        self.flags = closed.outer_flags;

        let term = closed.into_term();
        check_depth(&term)?;
        self.scope.sequence.push(term);
        Ok(())
    }

    fn repeat(&mut self, bounds: Bounds, start: usize, previous: Option<usize>) -> Result<(), Error> {
        let lazy = self.eat("?");
        if let Some(previous) = previous {
            return self.error(ErrorKind::RepeatOp, previous);
        }

        let Bounds { min, max } = bounds;
        if max.is_some_and(|max| max < min) || max.unwrap_or(min) > MAX_REPEAT {
            return self.error(ErrorKind::RepeatSize, start);
        }

        let Some(term) = self.scope.sequence.pop() else {
            return self.error(ErrorKind::RepeatArgument, start);
        };

        let copies = term.copies * max.unwrap_or(min).max(1);
        if copies > MAX_REPEAT {
            return self.error(ErrorKind::RepeatSize, start);
        }

        let term = Term {
            node: Node::Repeat {
                node: Box::new(term.node),
                bounds,
                greedy: lazy == self.flags.swap_greed,
            },
            depth: term.depth + 1,
            copies,
        };
        check_depth(&term)?;
        self.scope.sequence.push(term);
        Ok(())
    }

    /// Consumes `{2}`, `{2,}` or `{2,4}`; other text after a brace is literal.
    fn counted_repetition(&mut self) -> Option<Bounds> {
        let rest = self.rest();
        let end = rest.bytes().take(MAX_COUNTS_LENGTH).position(|byte| byte == b'}')?;
        let counts = &rest[1..end];
        let bounds = match counts.split_once(',') {
            None => {
                let count = repeat_count(counts)?;
                Bounds {
                    min: count,
                    max: Some(count),
                }
            }
            Some((min, "")) => Bounds {
                min: repeat_count(min)?,
                max: None,
            },
            Some((min, max)) => Bounds {
                min: repeat_count(min)?,
                max: Some(repeat_count(max)?),
            },
        };

        self.position += counts.len() + 2;
        Some(bounds)
    }

    /// Parses `(?flags)`, `(?flags:` and `(?P<name>`.
    fn perl_group(&mut self) -> Result<(), Error> {
        let start = self.position;
        self.position += 2;
        if self.rest().len() > 2 && self.eat("P<") {
            return self.named_group(start);
        }

        let mut flags = self.flags;
        let mut enable = true;
        let mut dangling_minus = false;
        loop {
            match self.next() {
                Some('i') => flags.fold_case = enable,
                Some('m') => flags.multi_line = enable,
                Some('s') => flags.dot_all = enable,
                Some('U') => flags.swap_greed = enable,
                Some('-') if enable => {
                    enable = false;
                    dangling_minus = true;
                    continue;
                }
                Some(':') if !dangling_minus => {
                    self.open(false, flags);
                    return Ok(());
                }
                Some(')') if !dangling_minus => {
                    self.flags = flags;
                    return Ok(());
                }
                _ => return self.error(ErrorKind::BadPerlOp, start),
            }
            dangling_minus = false;
        }
    }

    fn named_group(&mut self, start: usize) -> Result<(), Error> {
        let Some(length) = self.rest().find('>') else {
            self.position = self.pattern.len();
            return self.error(ErrorKind::BadNamedCapture, start);
        };

        let name = &self.rest()[..length];
        self.position += length + 1;
        if name.is_empty() || !name.chars().all(is_name_char) {
            return self.error(ErrorKind::BadNamedCapture, start);
        }

        self.open(true, self.flags);
        Ok(())
    }

    /// Parses a backslash outside of a character class.
    fn escape_sequence(&mut self) -> Result<(), Error> {
        let assertion = match self.rest().as_bytes().get(1) {
            Some(b'b') => Some(Assertion::WordBoundary),
            Some(b'B') => Some(Assertion::NotWordBoundary),
            Some(b'A') => Some(Assertion::TextStart),
            Some(b'z') => Some(Assertion::TextEnd),
            _ => None,
        };

        if let Some(assertion) = assertion {
            self.position += 2;
            self.push(Node::Assertion(assertion));
        } else if self.eat("\\C") {
            self.push(Node::AnyByte);
        } else if self.eat("\\Q") {
            while !self.eat("\\E")
                && let Some(next) = self.next()
            {
                self.push_literal(next.into());
            }
        } else {
            let mut class = CharClass::default();
            if self.unicode_group(&mut class)? || self.perl_class(&mut class) {
                self.push_class(class);
            } else {
                let code_point = self.escaped_code_point()?;
                self.push_literal(code_point);
            }
        }

        Ok(())
    }

    fn escaped_code_point(&mut self) -> Result<u32, Error> {
        let start = self.position;
        self.position += 1;

        match self.next() {
            None => Err(Error::new(ErrorKind::TrailingBackslash, "")),
            Some('a') => Ok(0x07),
            Some('f') => Ok(0x0C),
            Some('n') => Ok(0x0A),
            Some('r') => Ok(0x0D),
            Some('t') => Ok(0x09),
            Some('v') => Ok(0x0B),
            Some('x') => self.hex_escape(start),
            Some(digit @ '0'..='7') => self.octal_escape(start, digit),
            Some(punctuation) if punctuation.is_ascii() && !punctuation.is_ascii_alphanumeric() => {
                Ok(punctuation.into())
            }
            Some(_) => self.error(ErrorKind::BadEscape, start),
        }
    }

    /// Up to three digits; a single nonzero digit would be a backreference.
    fn octal_escape(&mut self, start: usize, first: char) -> Result<u32, Error> {
        let digits = start + 1;
        while self.position < digits + 3 && self.rest().starts_with(|c| matches!(c, '0'..='7')) {
            self.position += 1;
        }

        let digits = self.since(digits);
        if digits.len() == 1 && first != '0' {
            return self.error(ErrorKind::BadEscape, start);
        }

        Ok(digits
            .bytes()
            .fold(0, |value, digit| value * 8 + u32::from(digit - b'0')))
    }

    fn hex_escape(&mut self, start: usize) -> Result<u32, Error> {
        if !self.eat("{") {
            let mut digit = || self.next().map(|c| c.to_digit(16));
            return match (digit(), digit()) {
                (Some(Some(high)), Some(Some(low))) => Ok(high * 16 + low),
                _ => self.error(ErrorKind::BadEscape, start),
            };
        }

        if self.rest().is_empty() {
            return Err(Error::new(ErrorKind::BadUtf8, ""));
        }

        let mut code_point = None;
        loop {
            let next = self.next();
            match (next.and_then(|c| c.to_digit(16)), code_point) {
                (Some(digit), _) => {
                    let value = code_point.unwrap_or(0) * 16 + digit;
                    if value > MAX_CODE_POINT {
                        return self.error(ErrorKind::BadEscape, start);
                    }
                    code_point = Some(value);
                }
                (None, Some(value)) if next == Some('}') => return Ok(value),
                _ => return self.error(ErrorKind::BadEscape, start),
            }
        }
    }

    /// Parses `\d`, `\s`, `\w` and their negations.
    fn perl_class(&mut self, class: &mut CharClass) -> bool {
        let Some(name) = self.rest().strip_prefix('\\').and_then(|rest| rest.get(..1)) else {
            return false;
        };
        let Some(ranges) = find_group(PERL_GROUPS, &name.to_ascii_lowercase()) else {
            return false;
        };

        let negated = name.starts_with(|c: char| c.is_ascii_uppercase());
        class.add_group(ranges, negated, self.flags.fold_case);
        self.position += 2;
        true
    }

    /// Parses `\pN`, `\p{Name}`, `\p{^Name}` and the negated `\P`.
    fn unicode_group(&mut self, class: &mut CharClass) -> Result<bool, Error> {
        let start = self.position;
        let mut negated = self.rest().starts_with("\\P");
        if !self.eat("\\p") && !self.eat("\\P") {
            return Ok(false);
        }

        let mut name = if self.eat("{") {
            let Some(length) = self.rest().find('}') else {
                self.position = self.pattern.len();
                return self.error(ErrorKind::BadCharRange, start);
            };
            let name = &self.rest()[..length];
            self.position += length + 1;
            name
        } else {
            let name_start = self.position;
            self.next();
            self.since(name_start)
        };

        if let Some(rest) = name.strip_prefix('^') {
            negated = !negated;
            name = rest;
        }

        let ranges = match name {
            "Any" => &[(0, MAX_CODE_POINT)],
            _ => match find_group(UNICODE_GROUPS, name) {
                Some(ranges) => ranges,
                None => return self.error(ErrorKind::BadCharRange, start),
            },
        };
        class.add_group(ranges, negated, self.flags.fold_case);
        Ok(true)
    }

    fn char_class(&mut self) -> Result<CharClass, Error> {
        let start = self.position;
        self.position += 1;
        let negated = self.eat("^");
        let mut class = CharClass::default();
        let mut first = true;

        while first || !self.rest().starts_with(']') {
            if self.rest().is_empty() {
                return self.error(ErrorKind::MissingBracket, start);
            }
            first = false;
            self.class_member(&mut class, start)?;
        }

        self.position += 1;
        if negated {
            class.negate();
        }
        Ok(class)
    }

    fn class_member(&mut self, class: &mut CharClass, class_start: usize) -> Result<(), Error> {
        // A trailing `\p` is an invalid escape instead of an unknown group.
        if self.posix_class(class)? || (self.rest().len() > 2 && self.unicode_group(class)?) || self.perl_class(class) {
            return Ok(());
        }

        let start = self.position;
        let lo = self.class_code_point(class_start)?;
        let mut hi = lo;
        if let [b'-', end, ..] = self.rest().as_bytes()
            && *end != b']'
        {
            self.position += 1;
            hi = self.class_code_point(class_start)?;
        }

        if hi < lo {
            return self.error(ErrorKind::BadCharRange, start);
        }
        if self.flags.fold_case {
            class.add_folded(lo, hi);
        } else {
            class.add(lo, hi);
        }
        Ok(())
    }

    fn class_code_point(&mut self, class_start: usize) -> Result<u32, Error> {
        if self.rest().starts_with('\\') {
            return self.escaped_code_point();
        }

        match self.next() {
            Some(next) => Ok(next.into()),
            None => self.error(ErrorKind::MissingBracket, class_start),
        }
    }

    /// Parses `[:name:]` and `[:^name:]`; without the closing `:]` the bracket is literal.
    fn posix_class(&mut self, class: &mut CharClass) -> Result<bool, Error> {
        let start = self.position;
        let Some((name, _)) = self.rest().strip_prefix("[:").and_then(|rest| rest.split_once(":]")) else {
            return Ok(false);
        };

        self.position += name.len() + 4;
        let (name, negated) = name.strip_prefix('^').map_or((name, false), |name| (name, true));
        let Some(ranges) = find_group(POSIX_GROUPS, name) else {
            return self.error(ErrorKind::BadCharRange, start);
        };

        class.add_group(ranges, negated, self.flags.fold_case);
        Ok(true)
    }
}

fn check_depth(term: &Term) -> Result<(), Error> {
    if term.depth > MAX_DEPTH {
        return Err(Error::new(ErrorKind::PatternTooLarge, ""));
    }

    Ok(())
}

/// A decimal count without leading zeros, limited to nine digits.
fn repeat_count(digits: &str) -> Option<u32> {
    let valid = matches!(digits.len(), 1..=9)
        && digits.bytes().all(|digit| digit.is_ascii_digit())
        && (digits.len() == 1 || !digits.starts_with('0'));

    valid.then(|| digits.parse().ok()).flatten()
}

fn find_group(groups: &'static [Group], name: &str) -> Option<&'static [(u32, u32)]> {
    let index = groups.binary_search_by_key(&name, |&(name, _)| name).ok()?;

    Some(groups[index].1)
}

fn is_name_char(c: char) -> bool {
    let in_group = |&(lo, hi): &(u32, u32)| (lo..=hi).contains(&c.into());

    c.is_ascii_alphanumeric()
        || c == '_'
        || NAME_CATEGORIES
            .iter()
            .filter_map(|name| find_group(UNICODE_GROUPS, name))
            .any(|ranges| ranges.iter().any(in_group))
}
