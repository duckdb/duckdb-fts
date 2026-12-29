//! `fts_near_tf`: how often the terms of a `near` query occur close together in one field.

use duckdb_neo::{
    DuckDBType, Result,
    data_chunk::VectorCollection,
    extension::Extension,
    scalar::MicroScalar,
    types::List,
    vector::{Elements, RowReader, Vector},
};

use super::{flatten_arguments, positional, signature};

/// One occurrence of a query term.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Posting {
    position: i64,
    term_id: i64,
}

/// Counts, for the rarest term, the occurrences that lie within `width` positions of the end of a match.
/// A match holds every term; fewer distinct terms than `slot_count` means the field has no match.
fn near_tf(mut postings: Vec<Posting>, slot_count: i64, width: i64) -> i64 {
    if slot_count <= 0 || width < 0 {
        return 0;
    }
    postings.sort_unstable();

    let (slots, term_count) = assign_slots(&postings);
    if (term_count as i64) < slot_count {
        return 0;
    }

    let ends = match_ends(&postings, &slots, term_count, width);
    count_matched(&postings, &slots, term_count, &ends, width)
}

/// Numbers the terms in order of first occurrence and returns the number of each posting.
/// A query has few terms, so a linear search beats hashing.
fn assign_slots(postings: &[Posting]) -> (Vec<usize>, usize) {
    let mut term_ids: Vec<i64> = Vec::new();
    let slots = postings
        .iter()
        .map(|posting| {
            term_ids
                .iter()
                .position(|&term_id| term_id == posting.term_id)
                .unwrap_or_else(|| {
                    term_ids.push(posting.term_id);
                    term_ids.len() - 1
                })
        })
        .collect();

    (slots, term_ids.len())
}

/// The positions, ascending, at which a window of `width` positions back holds every term.
fn match_ends(postings: &[Posting], slots: &[usize], term_count: usize, width: i64) -> Vec<i64> {
    let mut last_seen: Vec<Option<i64>> = vec![None; term_count];
    let mut ends = Vec::new();

    for (posting, &slot) in postings.iter().zip(slots) {
        last_seen[slot] = Some(posting.position);

        // `None` orders before every position: a term that has not occurred yet keeps the window open.
        let oldest = last_seen.iter().copied().min().flatten();
        if oldest.is_some_and(|oldest| oldest >= posting.position.saturating_sub(width)) {
            ends.push(posting.position);
        }
    }
    ends
}

fn count_matched(postings: &[Posting], slots: &[usize], term_count: usize, ends: &[i64], width: i64) -> i64 {
    let mut matched = vec![0; term_count];
    let mut remaining_ends = ends;
    let mut next_end = None;

    for (posting, &slot) in postings.iter().zip(slots).rev() {
        while let Some((&end, rest)) = remaining_ends.split_last()
            && end >= posting.position
        {
            next_end = Some(end);
            remaining_ends = rest;
        }

        if next_end.is_some_and(|end| end.saturating_sub(posting.position) <= width) {
            matched[slot] += 1;
        }
    }
    matched.into_iter().min().unwrap_or(0)
}

/// Pairs the elements of two parallel lists; `None` when their lengths differ or an element is NULL.
fn zip_postings<'a, R>(positions: Elements<'a, R>, term_ids: Elements<'a, R>) -> Option<Vec<Posting>>
where
    R: RowReader<Item<'a> = &'a i64> + 'a,
{
    if positions.len() != term_ids.len() {
        return None;
    }

    positions
        .iter()
        .zip(term_ids.iter())
        .map(|(position, term_id)| {
            Some(Posting {
                position: *position?,
                term_id: *term_id?,
            })
        })
        .collect()
}

fn exec(vectors: &mut VectorCollection, output: &mut Vector<'_, i64>) -> Result<()> {
    flatten_arguments(vectors)?;

    let position_lists = vectors.get_vector_at::<List<i64>>(0)?.list_reader()?;
    let term_id_lists = vectors.get_vector_at::<List<i64>>(1)?.list_reader()?;
    let slot_counts = vectors.get_vector_at::<i64>(2)?.reader()?;
    let widths = vectors.get_vector_at::<i64>(3)?.reader()?;

    let mut writer = output.writer()?;
    for row in 0..writer.len() {
        let arguments = (
            position_lists.get(row)?,
            term_id_lists.get(row)?,
            slot_counts.get(row)?,
            widths.get(row)?,
        );
        let (Some(positions), Some(term_ids), Some(&slot_count), Some(&width)) = arguments else {
            writer.set_null(row)?;
            continue;
        };

        let tf = zip_postings(positions, term_ids).map(|postings| near_tf(postings, slot_count, width));
        writer.set_option(row, tf.as_ref())?;
    }
    Ok(())
}

pub fn register(extension: &Extension) -> Result<()> {
    let signature = signature(
        "Count the occurrences of the rarest term that are part of a match within width positions.",
        "fts_near_tf([3, 5], [1, 2], 2, 10)",
    )
    .param(positional::<List<i64>>("positions"))
    .param(positional::<List<i64>>("term_ids"))
    .param(positional::<i64>("slot_count"))
    .param(positional::<i64>("width"))
    .return_type(i64::logical_type(extension)?);

    MicroScalar::with_signature("fts_near_tf", signature, |_context, vectors, mut output| {
        exec(vectors, &mut output)
    })
    .register(extension)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn tf(postings: &[(i64, i64)], slot_count: i64, width: i64) -> i64 {
        let postings = postings
            .iter()
            .map(|&(position, term_id)| Posting { position, term_id })
            .collect();
        near_tf(postings, slot_count, width)
    }

    /// Tries every window that ends at a posting.
    fn brute_force(postings: &[(i64, i64)], slot_count: i64, width: i64) -> i64 {
        let mut term_ids: Vec<i64> = postings.iter().map(|posting| posting.1).collect();
        term_ids.sort_unstable();
        term_ids.dedup();
        if (term_ids.len() as i64) < slot_count {
            return 0;
        }

        let in_window = |end: i64, position: i64| position <= end && end - position <= width;
        let ends: Vec<i64> = postings
            .iter()
            .map(|posting| posting.0)
            .filter(|&end| {
                term_ids.iter().all(|&id| {
                    postings
                        .iter()
                        .any(|&(position, term)| term == id && in_window(end, position))
                })
            })
            .collect();

        term_ids
            .iter()
            .map(|&id| {
                postings
                    .iter()
                    .filter(|&&(position, term)| term == id && ends.iter().any(|&end| in_window(end, position)))
                    .count() as i64
            })
            .min()
            .unwrap_or(0)
    }

    #[test]
    fn counts_the_rarest_term() {
        assert_eq!(tf(&[(1, 10), (2, 20)], 2, 1), 1);
        assert_eq!(tf(&[(1, 10), (2, 20), (3, 10)], 2, 1), 1);
        assert_eq!(tf(&[(1, 10), (2, 20), (3, 10), (4, 20)], 2, 1), 2);
    }

    #[test]
    fn order_of_the_postings_does_not_matter() {
        assert_eq!(tf(&[(4, 20), (1, 10), (3, 10), (2, 20)], 2, 1), 2);
    }

    #[test]
    fn terms_too_far_apart_do_not_match() {
        assert_eq!(tf(&[(1, 10), (5, 20)], 2, 3), 0);
        assert_eq!(tf(&[(1, 10), (5, 20)], 2, 4), 1);
    }

    #[test]
    fn missing_terms_do_not_match() {
        assert_eq!(tf(&[(1, 10), (2, 10)], 2, 10), 0);
        assert_eq!(tf(&[], 1, 10), 0);
    }

    #[test]
    fn invalid_limits_do_not_match() {
        assert_eq!(tf(&[(1, 10)], 0, 10), 0);
        assert_eq!(tf(&[(1, 10)], -1, 10), 0);
        assert_eq!(tf(&[(1, 10)], 1, -1), 0);
    }

    #[test]
    fn terms_at_one_position_match_with_zero_width() {
        assert_eq!(tf(&[(7, 10), (7, 20)], 2, 0), 1);
    }

    #[test]
    fn extreme_positions_do_not_overflow() {
        assert_eq!(tf(&[(i64::MIN, 1), (i64::MAX, 2)], 2, 5), 0);
        assert_eq!(tf(&[(i64::MIN, 1), (i64::MIN + 1, 2)], 2, i64::MAX), 1);
    }

    proptest! {
        #[test]
        fn agrees_with_brute_force(
            postings in prop::collection::vec((0i64..30, 0i64..4), 0..25),
            slot_count in 1i64..5,
            width in 0i64..12,
        ) {
            prop_assert_eq!(tf(&postings, slot_count, width), brute_force(&postings, slot_count, width));
        }
    }
}
