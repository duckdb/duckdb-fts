//! `fts_render_highlight`: marks the matched spans of a text, or of a window of it for snippets.

use duckdb_neo::{
    DuckDBType, Result,
    data_chunk::VectorCollection,
    enums::FunctionProperty,
    extension::Extension,
    scalar::MicroScalar,
    types::List,
    vector::{Elements, RowReader, Vector},
};

use super::{TextReader, flatten_arguments, positional, signature};

/// A byte range of the text; every bound is on a character boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    start: usize,
    end: usize,
}

/// What surrounds the matches and the window.
#[derive(Clone, Copy, Debug)]
struct Markers<'a> {
    before: &'a str,
    after: &'a str,
    leading_ellipsis: &'a str,
    trailing_ellipsis: &'a str,
}

/// Overlapping or touching spans render as one, so a phrase and a term inside it are marked once.
fn merge_spans(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();

    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => merged.push(span),
        }
    }
    merged
}

/// The fragments of the rendered text, so that the caller copies them once.
fn render<'a>(text: &'a str, window: Span, spans: Vec<Span>, markers: Markers<'a>) -> Vec<&'a str> {
    let spans = merge_spans(spans);

    let mut parts = Vec::with_capacity(4 * spans.len() + 3);
    parts.push(markers.leading_ellipsis);

    let mut cursor = window.start;
    for span in spans {
        parts.extend([
            &text[cursor..span.start],
            markers.before,
            &text[span.start..span.end],
            markers.after,
        ]);
        cursor = span.end;
    }

    parts.extend([&text[cursor..window.end], markers.trailing_ellipsis]);
    parts
}

/// The part of the text to render. A bound inside a character moves to its start, which keeps the output valid UTF-8.
fn window(text: &str, from: u32, to: u32) -> Span {
    let end = text.floor_char_boundary(to as usize);
    let start = text.floor_char_boundary(from as usize).min(end);
    Span { start, end }
}

/// The non-empty parts of the spans inside the window; a span with a NULL bound marks nothing.
fn clip_spans<'a, R>(text: &str, window: Span, starts: Elements<'a, R>, ends: Elements<'a, R>) -> Vec<Span>
where
    R: RowReader<Item<'a> = &'a u32> + 'a,
{
    starts
        .iter()
        .zip(ends.iter())
        .filter_map(|(start, end)| {
            let span = Span {
                start: text.floor_char_boundary(*start? as usize).max(window.start),
                end: text.floor_char_boundary(*end? as usize).min(window.end),
            };
            (span.start < span.end).then_some(span)
        })
        .collect()
}

fn exec(vectors: &mut VectorCollection, output: &mut Vector<'_, String>) -> Result<()> {
    flatten_arguments(vectors)?;

    let texts = TextReader::new(vectors, 0)?;
    let start_lists = vectors.get_vector_at::<List<u32>>(1)?.list_reader()?;
    let end_lists = vectors.get_vector_at::<List<u32>>(2)?.list_reader()?;
    let befores = TextReader::new(vectors, 3)?;
    let afters = TextReader::new(vectors, 4)?;
    let window_froms = vectors.get_vector_at::<u32>(5)?.reader()?;
    let window_tos = vectors.get_vector_at::<u32>(6)?.reader()?;
    let leadings = vectors.get_vector_at::<bool>(7)?.reader()?;
    let trailings = vectors.get_vector_at::<bool>(8)?.reader()?;
    let ellipses = TextReader::new(vectors, 9)?;

    let mut writer = output.writer()?;
    for row in 0..writer.len() {
        let spans = (texts.get(row)?, start_lists.get(row)?, end_lists.get(row)?);
        let bounds = (window_froms.get(row)?, window_tos.get(row)?);
        let markers = (befores.get(row)?, afters.get(row)?, ellipses.get(row)?);
        let elided = (leadings.get(row)?, trailings.get(row)?);

        let (
            (Some(text), Some(starts), Some(ends)),
            (Some(&from), Some(&to)),
            (Some(before), Some(after), Some(ellipsis)),
            (Some(&leading), Some(&trailing)),
        ) = (spans, bounds, markers, elided)
        else {
            writer.set_null(row)?;
            continue;
        };

        let window = window(text, from, to);
        let markers = Markers {
            before,
            after,
            leading_ellipsis: if leading { ellipsis } else { "" },
            trailing_ellipsis: if trailing { ellipsis } else { "" },
        };
        let parts = render(text, window, clip_spans(text, window, starts, ends), markers);
        writer.set_parts(row, Some(&parts))?;
    }
    Ok(())
}

pub fn register(extension: &Extension) -> Result<()> {
    let signature = signature(
        "Surround the byte ranges of a text with markers, within a window of the text.",
        "fts_render_highlight('hello world', [6]::UINTEGER[], [11]::UINTEGER[], '<b>', '</b>', 0, 11, false, false, '...')",
    )
    .param(positional::<String>("text"))
    .param(positional::<List<u32>>("starts"))
    .param(positional::<List<u32>>("ends"))
    .param(positional::<String>("before"))
    .param(positional::<String>("after"))
    .param(positional::<u32>("window_from"))
    .param(positional::<u32>("window_to"))
    .param(positional::<bool>("leading"))
    .param(positional::<bool>("trailing"))
    .param(positional::<String>("ellipsis"))
    .return_type(String::logical_type(extension)?);

    MicroScalar::with_signature("fts_render_highlight", signature, |_context, vectors, mut output| {
        exec(vectors, &mut output)
    })
    .set_property(FunctionProperty::HasSpecialNullHandling(true))
    .register(extension)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const MARKERS: Markers<'_> = Markers {
        before: "<",
        after: ">",
        leading_ellipsis: "",
        trailing_ellipsis: "",
    };

    fn span(start: usize, end: usize) -> Span {
        Span { start, end }
    }

    fn rendered(text: &str, spans: &[(usize, usize)]) -> String {
        let spans = spans.iter().map(|&(start, end)| span(start, end)).collect();
        render(text, span(0, text.len()), spans, MARKERS).concat()
    }

    #[test]
    fn marks_spans_in_any_order() {
        assert_eq!(rendered("one two three", &[(8, 13), (0, 3)]), "<one> two <three>");
        assert_eq!(rendered("one", &[]), "one");
    }

    #[test]
    fn merges_overlapping_and_touching_spans() {
        assert_eq!(rendered("abcdef", &[(0, 2), (2, 4)]), "<abcd>ef");
        assert_eq!(rendered("abcdef", &[(0, 5), (1, 2), (4, 6)]), "<abcdef>");
    }

    #[test]
    fn renders_only_the_window() {
        let markers = Markers {
            leading_ellipsis: "...",
            trailing_ellipsis: "…",
            ..MARKERS
        };
        let parts = render("one two three", span(4, 7), vec![span(4, 7)], markers);
        assert_eq!(parts.concat(), "...<two>…");
    }

    #[test]
    fn window_bounds_are_clamped() {
        assert_eq!(window("abc", 1, 100), span(1, 3));
        assert_eq!(window("abc", 100, 2), span(2, 2));
    }

    #[test]
    fn window_never_splits_a_character() {
        assert_eq!(window("é", 1, 2), span(0, 2));
        assert_eq!(window("aé", 0, 2), span(0, 1));
    }

    proptest! {
        #[test]
        fn removing_the_markers_restores_the_window(
            text in "[a-zé日 ]{0,30}",
            from in 0u32..60,
            to in 0u32..60,
            spans in prop::collection::vec((0u32..60, 0u32..60), 0..8),
        ) {
            let window = window(&text, from, to);
            let spans = spans
                .into_iter()
                .map(|(start, end)| span(
                    text.floor_char_boundary(start as usize).max(window.start),
                    text.floor_char_boundary(end as usize).min(window.end),
                ))
                .filter(|span| span.start < span.end)
                .collect();

            let rendered = render(&text, window, spans, MARKERS).concat();
            prop_assert!(!rendered.contains("><"));
            prop_assert_eq!(rendered.replace(['<', '>'], ""), &text[window.start..window.end]);
        }
    }
}
