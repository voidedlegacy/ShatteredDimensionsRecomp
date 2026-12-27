//! The 256 KB local store of an SPU: big-endian, and addresses wrap.

/// Bytes in a local store.
pub const SIZE: usize = 0x4_0000;
/// Sixteen bytes as they are in memory.
pub type Quad = [u8; 16];

/// A local store. Every access is masked like on the SPU, so none can be outside.
pub struct LocalStore<'a>(pub &'a mut [u8; SIZE]);

impl LocalStore<'_> {
    /// The aligned 16 bytes at `at`.
    #[inline(always)]
    pub fn quad(&self, at: u32) -> Quad {
        let at = at as usize & (SIZE - 16);
        self.0[at..at + 16].try_into().unwrap()
    }
    /// Stores the aligned 16 bytes at `at`.
    #[inline(always)]
    pub fn set_quad(&mut self, at: u32, value: Quad) {
        let at = at as usize & (SIZE - 16);
        self.0[at..at + 16].copy_from_slice(&value);
    }
    /// The 16 bytes from any address on.
    #[inline(always)]
    pub fn unaligned_quad(&self, at: u32) -> Quad {
        let at = at as usize & (SIZE - 1);
        match self.0.get(at..at + 16) {
            Some(quad) => quad.try_into().unwrap(),
            None => std::array::from_fn(|k| self.0[(at + k) & (SIZE - 1)]),
        }
    }
    /// The four bytes of the word at `at`, in memory order.
    #[inline(always)]
    pub fn raw_word(&self, at: u32) -> [u8; 4] {
        let at = at as usize & (SIZE - 4);
        self.0[at..at + 4].try_into().unwrap()
    }
    /// Stores the four bytes of the word at `at`, in memory order.
    #[inline(always)]
    pub fn set_raw_word(&mut self, at: u32, value: [u8; 4]) {
        let at = at as usize & (SIZE - 4);
        self.0[at..at + 4].copy_from_slice(&value);
    }
    /// The word at `at`.
    #[inline(always)]
    pub fn word(&self, at: u32) -> u32 {
        u32::from_be_bytes(self.raw_word(at))
    }
    /// Stores the word at `at`.
    #[inline(always)]
    pub fn set_word(&mut self, at: u32, value: u32) {
        self.set_raw_word(at, value.to_be_bytes());
    }
    /// The halfword at `at`.
    #[inline(always)]
    pub fn half(&self, at: u32) -> u16 {
        let at = at as usize & (SIZE - 2);
        u16::from_be_bytes([self.0[at], self.0[at + 1]])
    }
    /// Stores the halfword at `at`.
    #[inline(always)]
    pub fn set_half(&mut self, at: u32, value: u16) {
        let at = at as usize & (SIZE - 2);
        self.0[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
    /// The byte at `at`.
    #[inline(always)]
    pub fn byte(&self, at: u32) -> u8 {
        self.0[at as usize & (SIZE - 1)]
    }
    /// Four words in a row, as numbers.
    pub fn words4(&self, at: u32) -> [u32; 4] {
        [0, 4, 8, 12].map(|k| self.word(at + k))
    }
    /// Stores words in a row.
    #[inline(always)]
    pub fn set_words(&mut self, at: u32, values: &[u32]) {
        for (k, value) in values.iter().enumerate() {
            self.set_word(at + 4 * k as u32, *value);
        }
    }
    /// The three quads of a group of four vectors: x x x x, y y y y, z z z z.
    #[inline(always)]
    pub fn group(&self, at: u32) -> [Quad; 3] {
        [self.quad(at), self.quad(at + 16), self.quad(at + 32)]
    }
    /// Stores such a group.
    #[inline(always)]
    pub fn set_group(&mut self, at: u32, value: [Quad; 3]) {
        for (k, quad) in value.into_iter().enumerate() {
            self.set_quad(at + 16 * k as u32, quad);
        }
    }
    /// Copies `size` bytes. `None` if a range is not inside the store.
    pub fn copy(&mut self, from: u32, to: u32, size: u32) -> Option<()> {
        let (from, to, size) = (from as usize, to as usize, size as usize);
        (from + size <= SIZE && to + size <= SIZE).then(|| self.0.copy_within(from..from + size, to))
    }
}

/// Rounds up to 16.
#[inline(always)]
pub const fn a16(x: u32) -> u32 {
    x.wrapping_add(15) & !15
}
/// Rounds up to 128.
#[inline(always)]
pub const fn a128(x: u32) -> u32 {
    x.wrapping_add(127) & !127
}
