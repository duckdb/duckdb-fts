use std::ops::Range;

/// Part of a normalized text and the part of the original it came from.
///
/// Neighbours whose lengths did not change are merged, so inside a piece of equal lengths positions map one to one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Piece {
    pub normalized_start: usize,
    pub normalized_len: usize,
    pub original_start: usize,
    pub original_len: usize,
}

impl Piece {
    fn is_one_to_one(&self) -> bool {
        self.normalized_len == self.original_len
    }
}

/// Maps byte ranges of a normalized text back to the original text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetMap {
    pub(super) pieces: Vec<Piece>,
    pub(super) original_len: usize,
}

impl OffsetMap {
    pub(super) fn identity(len: usize) -> Self {
        let whole = Piece {
            normalized_start: 0,
            normalized_len: len,
            original_start: 0,
            original_len: len,
        };
        Self {
            pieces: if len > 0 { vec![whole] } else { Vec::new() },
            original_len: len,
        }
    }

    /// The original bytes that `span`, a range of characters of the normalized text, came from.
    ///
    /// Marks that were removed belong to the character before them. An empty span maps to an empty span.
    #[inline]
    pub fn original_span(&self, span: Range<usize>) -> Range<usize> {
        if span.is_empty() {
            let position = self.original_position(span.start);
            return position..position;
        }

        let first = self.piece_at(span.start);
        let last = self.piece_at(span.end - 1);

        // A character that changed length can only be mapped as a whole.
        let start = if first.is_one_to_one() {
            first.original_start + (span.start - first.normalized_start)
        } else {
            first.original_start
        };
        let end = if last.is_one_to_one() {
            last.original_start + (span.end - last.normalized_start)
        } else {
            last.original_start + last.original_len
        };
        start..end
    }

    fn original_position(&self, position: usize) -> usize {
        let normalized_len = self
            .pieces
            .last()
            .map_or(0, |piece| piece.normalized_start + piece.normalized_len);
        if position >= normalized_len {
            return self.original_len;
        }

        self.original_span(position..position + 1).start
    }

    fn piece_at(&self, position: usize) -> &Piece {
        let following = self.pieces.partition_point(|piece| piece.normalized_start <= position);
        &self.pieces[following - 1]
    }
}

/// Receives the origin of every piece of text that normalization writes, in order.
pub(super) trait OffsetRecorder {
    fn push_ascii(&mut self, original: Range<usize>);

    fn push_char(&mut self, normalized_len: usize, original: Range<usize>);

    /// Makes the original up to `original_end` part of the last character.
    fn extend_last_char(&mut self, original_end: usize);
}

/// Records nothing, for callers that only need the text.
impl OffsetRecorder for () {
    #[inline]
    fn push_ascii(&mut self, _: Range<usize>) {}

    #[inline]
    fn push_char(&mut self, _: usize, _: Range<usize>) {}

    #[inline]
    fn extend_last_char(&mut self, _: usize) {}
}

/// Keeps the last character out of `pieces`, because a mark after it can still extend it.
#[derive(Default)]
pub(super) struct OffsetMapBuilder {
    pieces: Vec<Piece>,
    last_char: Option<Piece>,
    normalized_len: usize,
}

impl OffsetMapBuilder {
    pub fn finish(mut self, original_len: usize) -> OffsetMap {
        self.flush();
        OffsetMap {
            pieces: self.pieces,
            original_len,
        }
    }

    #[inline]
    fn flush(&mut self) {
        let Some(next) = self.last_char.take() else {
            return;
        };

        match self.pieces.last_mut() {
            Some(piece) if piece.is_one_to_one() && next.is_one_to_one() => {
                piece.normalized_len += next.normalized_len;
                piece.original_len += next.original_len;
            }
            _ => self.pieces.push(next),
        }
    }
}

impl OffsetRecorder for OffsetMapBuilder {
    #[inline]
    fn push_ascii(&mut self, original: Range<usize>) {
        if original.is_empty() {
            return;
        }

        let last = original.end - 1;
        if original.start < last {
            self.push_char(last - original.start, original.start..last);
        }
        self.push_char(1, last..original.end);
    }

    #[inline]
    fn push_char(&mut self, normalized_len: usize, original: Range<usize>) {
        self.flush();
        self.last_char = Some(Piece {
            normalized_start: self.normalized_len,
            normalized_len,
            original_start: original.start,
            original_len: original.len(),
        });
        self.normalized_len += normalized_len;
    }

    #[inline]
    fn extend_last_char(&mut self, original_end: usize) {
        if let Some(last) = &mut self.last_char {
            last.original_len = original_end - last.original_start;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(normalized_start: usize, normalized_len: usize, original_start: usize, original_len: usize) -> Piece {
        Piece {
            normalized_start,
            normalized_len,
            original_start,
            original_len,
        }
    }

    #[test]
    fn neighbours_of_unchanged_length_are_merged() {
        let mut builder = OffsetMapBuilder::default();
        builder.push_ascii(0..3);
        builder.push_char(2, 3..5);
        builder.push_char(1, 5..7);
        builder.push_ascii(7..9);

        let map = builder.finish(9);
        assert_eq!(map.pieces, [piece(0, 5, 0, 5), piece(5, 1, 5, 2), piece(6, 2, 7, 2)]);
    }

    #[test]
    fn extending_splits_the_last_character_off() {
        let mut builder = OffsetMapBuilder::default();
        builder.push_ascii(0..3);
        builder.extend_last_char(5);
        builder.push_ascii(5..6);

        let map = builder.finish(6);
        assert_eq!(map.pieces, [piece(0, 2, 0, 2), piece(2, 1, 2, 3), piece(3, 1, 5, 1)]);
        assert_eq!(map.original_span(0..2), 0..2);
        assert_eq!(map.original_span(1..3), 1..5);
        assert_eq!(map.original_span(3..4), 5..6);
    }

    #[test]
    fn extending_nothing_is_ignored() {
        let mut builder = OffsetMapBuilder::default();
        builder.extend_last_char(2);
        builder.push_ascii(2..3);

        assert_eq!(builder.finish(3).pieces, [piece(0, 1, 2, 1)]);
    }

    #[test]
    fn empty_spans_map_to_a_position() {
        let mut builder = OffsetMapBuilder::default();
        builder.push_ascii(0..2);
        builder.push_char(1, 2..4);

        let map = builder.finish(6);
        assert_eq!(map.original_span(1..1), 1..1);
        assert_eq!(map.original_span(2..2), 2..2);
        assert_eq!(map.original_span(3..3), 6..6);
        assert_eq!(OffsetMap::identity(0).original_span(0..0), 0..0);
    }
}
