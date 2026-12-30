//! Text normalization and character properties.
//!
//! Normalization is pinned to Unicode 15.1 because persisted indexes contain terms normalized with that version.
//! Changing it, or using the standard library's case mapping, would make existing indexes miss matches.

mod char_map;
mod char_table;
mod normalize;
mod offset_map;
mod properties;
#[rustfmt::skip]
mod tables;

pub use normalize::Normalization;
pub use properties::{CharProperties, Script};
