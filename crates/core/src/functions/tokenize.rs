//! `fts_tokenize` and `fts_tokenize_spans`, which normalize and split a text the way an index is configured, and
//! `fts_tokenize_opensearch_standard`, which only splits.

use std::{borrow::Cow, ops::Range};

use duckdb_neo::{
    AsDuckDB, DuckDBType, Result,
    connection::Context,
    data_chunk::VectorCollection,
    enums::FunctionProperty,
    error::Error,
    extension::Extension,
    scalar::{
        MicroScalar, ScalarCallbacks, ScalarExecInput, ScalarFunctionBuilder, ScalarInitCallbacks, ScalarInitInput,
    },
    types::{List, ListIndex},
    vector::{Unknown, Vector, VectorReader},
};

use super::{TextReader, flatten_arguments, last_used::LastUsed, positional, signature};
use crate::{
    index_sql::Tokenizer,
    tokenizer::{OpenSearchTokens, Splitter},
    unicode::Normalization,
};

/// A token and the bytes of the input it came from.
#[derive(AsDuckDB)]
#[duckdb(writer)]
struct TokenSpan {
    raw_term: String,
    start_offset: u32,
    end_offset: u32,
}

/// The arguments the two configurable functions share.
struct Arguments<'a> {
    texts: TextReader<'a>,
    tokenizers: TextReader<'a>,
    ignores: TextReader<'a>,
    strip_flags: VectorReader<'a, bool>,
    lower_flags: VectorReader<'a, bool>,
}

struct Row<'a> {
    text: &'a str,
    normalization: Normalization,
    /// `None` is the OpenSearch tokenizer.
    ignore: Option<&'a str>,
}

impl<'a> Arguments<'a> {
    fn new(vectors: &'a VectorCollection) -> Result<Self> {
        Ok(Self {
            texts: TextReader::new(vectors, 0)?,
            tokenizers: TextReader::new(vectors, 1)?,
            ignores: TextReader::new(vectors, 2)?,
            strip_flags: vectors.get_vector_at::<bool>(3)?.reader()?,
            lower_flags: vectors.get_vector_at::<bool>(4)?.reader()?,
        })
    }

    /// A row, or `None` when an argument is NULL.
    fn get(&self, row: usize) -> Result<Option<Row<'a>>> {
        let arguments = (
            self.texts.get(row)?,
            self.tokenizers.get(row)?,
            self.ignores.get(row)?,
            self.strip_flags.get(row)?,
            self.lower_flags.get(row)?,
        );
        let (Some(text), Some(tokenizer), Some(ignore), Some(&strip_accents), Some(&lowercase)) = arguments else {
            return Ok(None);
        };

        Ok(Some(Row {
            text,
            normalization: Normalization {
                strip_accents,
                lowercase,
            },
            ignore: (tokenizer != Tokenizer::OpenSearchStandard.as_str()).then_some(ignore),
        }))
    }
}

impl Row<'_> {
    fn splitter<'s>(&self, splitters: &'s mut LastUsed<Splitter>) -> Result<Option<&'s Splitter>> {
        match self.ignore {
            Some(ignore) => Ok(Some(splitters.get(ignore, Splitter::new)?)),
            None => Ok(None),
        }
    }
}

/// The tokens of the rows of a chunk. They are collected first, because the size of the result has to be set before
/// it is written.
#[derive(Default)]
struct TokenizedRows<'a> {
    /// The normalized text of a row and its part of `spans`; `None` is a NULL row.
    rows: Vec<Option<(Cow<'a, str>, Range<usize>)>>,
    spans: Vec<Range<usize>>,
}

impl<'a> TokenizedRows<'a> {
    /// Splits a text with the regex tokenizer if there is a splitter, else with the OpenSearch one.
    fn push(&mut self, text: Cow<'a, str>, splitter: Option<&Splitter>) {
        let start = self.spans.len();
        match splitter {
            Some(splitter) => self.spans.extend(splitter.split(&text)),
            None => self.spans.extend(OpenSearchTokens::new(&text)),
        }
        self.rows.push(Some((text, start..self.spans.len())));
    }

    fn write(&self, output: &mut Vector<'_, List<String>>) -> Result<()> {
        output.set_size(self.rows.len())?;
        output.set_child_size(self.spans.len())?;

        let mut writer = output.list_writer()?;
        for (index, row) in self.rows.iter().enumerate() {
            match row {
                Some((text, tokens)) => {
                    let tokens = &self.spans[tokens.clone()];
                    writer.set_elements(index, tokens.iter().map(|token| Some(&text[token.clone()])))?;
                }
                None => writer.set_null(index)?,
            }
        }
        Ok(())
    }

    /// `origins` holds the input bytes of each of `spans`.
    fn write_with_offsets(&self, origins: &[Range<usize>], output: &mut Vector<'_, List<TokenSpan>>) -> Result<()> {
        output.set_size(self.rows.len())?;
        output.set_child_size(self.spans.len())?;

        let mut writer = output.list_writer()?;
        for (index, row) in self.rows.iter().enumerate() {
            let Some((text, tokens)) = row else {
                writer.set_null(index)?;
                continue;
            };

            let elements = writer.elements();
            for token in tokens.clone() {
                let origin = &origins[token];
                elements.raw_term.set(token, &text[self.spans[token].clone()])?;
                elements.start_offset.set(token, &(origin.start as u32))?;
                elements.end_offset.set(token, &(origin.end as u32))?;
                elements.set_valid(token)?;
            }
            writer.set_entry(index, ListIndex::new(tokens.start as u64, tokens.len() as u64))?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Tokens,
    TokensWithOffsets,
}

struct Tokenize(Output);

fn tokenize(
    vectors: &VectorCollection,
    splitters: &mut LastUsed<Splitter>,
    output: &mut Vector<'_, List<String>>,
) -> Result<()> {
    let arguments = Arguments::new(vectors)?;
    let mut tokenized = TokenizedRows::default();

    for row in 0..vectors.row_count()? {
        let Some(row) = arguments.get(row)? else {
            tokenized.rows.push(None);
            continue;
        };

        let splitter = row.splitter(splitters)?;
        tokenized.push(row.normalization.apply(row.text), splitter);
    }
    tokenized.write(output)
}

fn tokenize_with_offsets(
    vectors: &VectorCollection,
    splitters: &mut LastUsed<Splitter>,
    output: &mut Vector<'_, List<TokenSpan>>,
) -> Result<()> {
    let arguments = Arguments::new(vectors)?;
    let mut tokenized = TokenizedRows::default();
    let mut origins = Vec::new();

    for row in 0..vectors.row_count()? {
        let Some(row) = arguments.get(row)? else {
            tokenized.rows.push(None);
            continue;
        };

        let splitter = row.splitter(splitters)?;
        let (text, offsets) = row.normalization.apply_with_offsets(row.text);
        tokenized.push(text, splitter);

        let new_spans = &tokenized.spans[origins.len()..];
        origins.extend(new_spans.iter().map(|span| offsets.original_span(span.clone())));
    }
    tokenized.write_with_offsets(&origins, output)
}

fn tokenize_opensearch(vectors: &mut VectorCollection, output: &mut Vector<'_, List<String>>) -> Result<()> {
    flatten_arguments(vectors)?;

    let texts = TextReader::new(vectors, 0)?;
    let mut tokenized = TokenizedRows::default();

    for row in 0..vectors.row_count()? {
        match texts.get(row)? {
            Some(text) => tokenized.push(Cow::Borrowed(text), None),
            None => tokenized.rows.push(None),
        }
    }
    tokenized.write(output)
}

impl ScalarInitCallbacks for Tokenize {
    fn init(&self, _context: &Context, _input: ScalarInitInput<'_, Self>) -> Result<LastUsed<Splitter>> {
        Ok(LastUsed::default())
    }
}

impl ScalarCallbacks for Tokenize {
    type BindData = ();
    type InitData = LastUsed<Splitter>;

    fn exec(
        &self,
        _context: &Context,
        _input: ScalarExecInput<'_, Self>,
        init_data: Option<&mut LastUsed<Splitter>>,
        vectors: &mut VectorCollection,
        output: Vector<'_, Unknown>,
    ) -> Result<()> {
        let splitters = init_data.ok_or_else(|| Error::internal("fts_tokenize: the state of the worker is missing"))?;
        flatten_arguments(vectors)?;

        match self.0 {
            Output::Tokens => tokenize(vectors, splitters, &mut output.cast()?),
            Output::TokensWithOffsets => tokenize_with_offsets(vectors, splitters, &mut output.cast()?),
        }
    }
}

fn register_tokenize(extension: &Extension, output: Output) -> Result<()> {
    let (name, description, return_type) = match output {
        Output::Tokens => (
            "fts_tokenize",
            "Normalize a text and split it into tokens with the 'regex' or 'opensearch_standard' tokenizer.",
            List::<String>::logical_type(extension)?,
        ),
        Output::TokensWithOffsets => (
            "fts_tokenize_spans",
            "Like fts_tokenize, with the bytes of the text that each token came from.",
            List::<TokenSpan>::logical_type(extension)?,
        ),
    };
    let signature = signature(
        description,
        &format!("{name}('Hello, world', 'regex', '[,]+', true, true)"),
    )
    .param(positional::<String>("input"))
    .param(positional::<String>("tokenizer"))
    .param(positional::<String>("ignore"))
    .param(positional::<bool>("strip_accents"))
    .param(positional::<bool>("lower"))
    .return_type(return_type);

    ScalarFunctionBuilder::new(name, signature, Tokenize(output))
        .set_property(FunctionProperty::HasSpecialNullHandling(true))
        .with_init()
        .register(extension)
}

pub fn register(extension: &Extension) -> Result<()> {
    register_tokenize(extension, Output::Tokens)?;
    register_tokenize(extension, Output::TokensWithOffsets)?;

    let signature = signature(
        "Split a text into tokens close to those of OpenSearch's standard tokenizer.",
        "fts_tokenize_opensearch_standard('Don''t panic!')",
    )
    .param(positional::<String>("input"))
    .return_type(List::<String>::logical_type(extension)?);

    MicroScalar::with_signature(
        "fts_tokenize_opensearch_standard",
        signature,
        |_context, vectors, mut output| tokenize_opensearch(vectors, &mut output),
    )
    .register(extension)
}
