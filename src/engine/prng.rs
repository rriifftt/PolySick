/// Zero-allocation Xoshiro128++ PRNG for real-time audio thread use
#[derive(Clone, Copy, Debug)]
pub struct Xoshiro128PlusPlus {
    s: [u32; 4],
}

impl Xoshiro128PlusPlus {
    pub fn from_seed(mut seed: u64) -> Self {
        // SplitMix64 seeding
        let mut next_u32 = || -> u32 {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 32) as u32
        };
        let mut s = [next_u32(), next_u32(), next_u32(), next_u32()];
        if s == [0, 0, 0, 0] {
            s[0] = 0x1234_5678;
        }
        Self { s }
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let result = self.s[0]
            .wrapping_add(self.s[3])
            .rotate_left(7)
            .wrapping_add(self.s[0]);
        let t = self.s[1] << 9;

        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];

        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(11);

        result
    }

    /// Returns a value uniformly distributed in [0, bound)
    #[inline]
    pub fn next_bounded(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        ((self.next_u32() as u64 * bound as u64) >> 32) as usize
    }

    /// Returns true with 50% probability
    #[inline]
    pub fn next_bool(&mut self) -> bool {
        (self.next_u32() & 1) != 0
    }

    /// Returns true with probability pct / 100 (0 = never, 100 = always)
    #[inline]
    pub fn chance_pct(&mut self, pct: u8) -> bool {
        if pct == 0 {
            return false;
        }
        if pct >= 100 {
            return true;
        }
        self.next_bounded(100) < pct as usize
    }

    /// Returns signed integer in [-depth, +depth]
    #[inline]
    pub fn signed_range(&mut self, depth: u8) -> i32 {
        if depth == 0 {
            return 0;
        }
        let span = (depth as usize) * 2 + 1;
        self.next_bounded(span) as i32 - depth as i32
    }
}
