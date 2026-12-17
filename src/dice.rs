use std::time::{SystemTime, UNIX_EPOCH};

/// Something to throw, so that not every day is the same.
pub struct Dice(u32);

impl Dice {
    pub fn new() -> Dice {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
        Dice(nanos | 1)
    }

    /// A number from lo to hi, both included.
    pub fn roll(&mut self, lo: i32, hi: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        lo + (self.0 % (hi - lo + 1).max(1) as u32) as i32
    }
}
