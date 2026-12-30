//! Snowball stemmers for UTF-8 words.

#[rustfmt::skip]
#[allow(clippy::all, dead_code, unused_labels)]
mod snowball;

use snowball::{SnowballEnv, algorithms};

/// A stemming algorithm with a buffer that is reused between words.
pub struct Stemmer {
    algorithm: fn(&mut SnowballEnv) -> bool,
    env: SnowballEnv,
}

impl Stemmer {
    /// Looks up an algorithm by its name or one of its language codes, which are case-sensitive.
    pub fn new(name: &str) -> Option<Self> {
        let algorithm = algorithms::find(name)?;

        Some(Self {
            algorithm,
            env: SnowballEnv::create(),
        })
    }

    /// Stems a word, which should already be lowercase.
    pub fn stem(&mut self, word: &str) -> &str {
        self.env.set_current(word);

        // The algorithms use 32-bit positions; longer words are left as they are
        if i32::try_from(word.len()).is_ok() {
            (self.algorithm)(&mut self.env);
        }

        &self.env.current
    }
}

/// The names of all algorithms in alphabetical order, without the language codes.
pub fn algorithm_names() -> &'static [&'static str] {
    algorithms::NAMES
}

#[cfg(test)]
mod tests;
