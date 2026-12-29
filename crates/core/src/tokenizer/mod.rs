//! Splitting normalized text into tokens.

mod opensearch;
mod regex_split;

pub use opensearch::OpenSearchTokens;
pub use regex_split::{Splitter, SplitterCache};
