use super::tables::{CASE_FOLDS, Fold};

pub(super) const MAX_CODE_POINT: u32 = 0x10FFFF;

/// Sorted inclusive code point ranges that neither overlap nor touch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CharClass {
    ranges: Vec<(u32, u32)>,
}

impl CharClass {
    pub(super) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    pub(super) fn contains(&self, code_point: u32) -> bool {
        let next = self.ranges.partition_point(|&(_, hi)| hi < code_point);

        self.ranges.get(next).is_some_and(|&(lo, _)| lo <= code_point)
    }

    /// The only member, if there is exactly one.
    pub(super) fn single(&self) -> Option<u32> {
        match self.ranges[..] {
            [(lo, hi)] if lo == hi => Some(lo),
            _ => None,
        }
    }

    /// Returns false if the range was already covered.
    pub(super) fn add(&mut self, lo: u32, hi: u32) -> bool {
        let first = self.ranges.partition_point(|&(_, end)| end + 1 < lo);
        let last = self.ranges.partition_point(|&(start, _)| start <= hi + 1);

        if first == last {
            self.ranges.insert(first, (lo, hi));
            return true;
        }

        let merged = (lo.min(self.ranges[first].0), hi.max(self.ranges[last - 1].1));
        if last - first == 1 && merged == self.ranges[first] {
            return false;
        }

        self.ranges.splice(first..last, [merged]);
        true
    }

    /// Adds a range along with everything that is equal to it when case is ignored.
    pub(super) fn add_folded(&mut self, mut lo: u32, hi: u32) {
        if !self.add(lo, hi) {
            return;
        }

        let next = CASE_FOLDS.partition_point(|&(_, end, _)| end < lo);
        for &(fold_lo, fold_hi, ref fold) in &CASE_FOLDS[next..] {
            if fold_lo > hi {
                break;
            }

            lo = lo.max(fold_lo);
            let end = hi.min(fold_hi);
            let (folded_lo, folded_hi) = match fold {
                Fold::Delta(delta) => (lo.saturating_add_signed(*delta), end.saturating_add_signed(*delta)),
                Fold::EvenOdd => (lo & !1, end | 1),
                Fold::OddEven => ((lo - 1) | 1, (end + 1) & !1),
            };
            self.add_folded(folded_lo, folded_hi);
        }
    }

    pub(super) fn add_group(&mut self, ranges: &[(u32, u32)], negated: bool, fold_case: bool) {
        if negated {
            let mut group = CharClass::default();
            group.add_group(ranges, false, fold_case);
            group.negate();
            group.ranges.iter().for_each(|&(lo, hi)| {
                self.add(lo, hi);
            });
        } else if fold_case {
            ranges.iter().for_each(|&(lo, hi)| self.add_folded(lo, hi));
        } else {
            ranges.iter().for_each(|&(lo, hi)| {
                self.add(lo, hi);
            });
        }
    }

    pub(super) fn negate(&mut self) {
        let mut negated = Vec::with_capacity(self.ranges.len() + 1);
        let mut next = 0;

        for &(lo, hi) in &self.ranges {
            if next < lo {
                negated.push((next, lo - 1));
            }
            next = hi + 1;
        }
        if next <= MAX_CODE_POINT {
            negated.push((next, MAX_CODE_POINT));
        }

        self.ranges = negated;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(ranges: &[(u32, u32)]) -> CharClass {
        let mut class = CharClass::default();
        class.add_group(ranges, false, false);
        class
    }

    #[test]
    fn adding_merges_overlapping_and_touching_ranges() {
        let mut class = class(&[(10, 20), (40, 50), (30, 35)]);
        assert_eq!(class.ranges(), [(10, 20), (30, 35), (40, 50)]);

        assert!(!class.add(12, 20));
        assert!(class.add(21, 29));
        assert_eq!(class.ranges(), [(10, 35), (40, 50)]);

        assert!(class.add(0, 100));
        assert_eq!(class.ranges(), [(0, 100)]);
    }

    #[test]
    fn negation_covers_the_rest() {
        let mut class = class(&[(0, 9), (20, 29)]);
        class.negate();
        assert_eq!(class.ranges(), [(10, 19), (30, MAX_CODE_POINT)]);

        class.negate();
        assert_eq!(class.ranges(), [(0, 9), (20, 29)]);
    }

    #[test]
    fn folding_adds_the_whole_cycle() {
        let folded = |c: char| {
            let mut class = CharClass::default();
            class.add_folded(c.into(), c.into());
            class.ranges().to_vec()
        };

        assert_eq!(folded('k'), [(0x4B, 0x4B), (0x6B, 0x6B), (0x212A, 0x212A)]);
        assert_eq!(folded('ā'), [(0x100, 0x101)]);
        assert_eq!(folded('ĺ'), [(0x139, 0x13A)]);
        assert_eq!(folded('1'), [(0x31, 0x31)]);
    }
}
