/// Deterministic PRNG for reproducible property-based and fuzz-corpus testing without network deps.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    pub fn gen_bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.gen_range(max_len + 1);
        (0..len).map(|_| (self.next_u64() & 0xff) as u8).collect()
    }

    pub fn gen_unicode_text(&mut self, max_chars: usize) -> String {
        const POOL: &[char] = &[
            'a', 'Z', '0', ' ', '\n', '\t', '.', ',', '!', '?', ':', ';', '/', '\\', '"', '\'',
            '🦀', '✅', '世', '界', 'é', 'ñ', 'ü', 'α', 'ب', '-', '_', '=', '+', '(', ')',
        ];
        let len = self.gen_range(max_chars + 1);
        (0..len).map(|_| POOL[self.gen_range(POOL.len())]).collect()
    }
}
