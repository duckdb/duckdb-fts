/// A value per character. Ranges of characters with equal values share a block, and characters past the end of the
/// table have the default value.
pub(super) struct CharTable<T: 'static> {
    /// The binary logarithm of the block size.
    pub shift: u32,
    pub index: &'static [u8],
    pub blocks: &'static [T],
}

impl<T: Copy + Default> CharTable<T> {
    #[inline]
    pub fn get(&self, c: char) -> T {
        let codepoint = c as usize;
        let Some(&block) = self.index.get(codepoint >> self.shift) else {
            return T::default();
        };

        let offset = codepoint & ((1 << self.shift) - 1);
        self.blocks[(usize::from(block) << self.shift) | offset]
    }
}
