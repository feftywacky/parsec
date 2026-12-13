//! Jittered exponential backoff, 0.5 s -> 30 s. The jitter keeps clients that lost the venue
//! at the same moment from retrying in lockstep.
pub const BASE_MS: u64 = 500;
pub const MAX_MS: u64 = 30_000;

#[derive(Debug)]
pub struct Backoff {
    attempt: u32,
    state: u64,
}

impl Default for Backoff {
    fn default() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as u64);
        Self {
            attempt: 0,
            state: seed | 1,
        }
    }
}

impl Backoff {
    /// The next delay: `500ms * 2^attempt` capped at 30 s, scaled by a factor in [0.5, 1.0].
    pub fn next_ms(&mut self) -> u64 {
        let ceiling = (BASE_MS << self.attempt.min(6)).min(MAX_MS);
        self.attempt = self.attempt.saturating_add(1);
        // xorshift64: plenty for jitter, and no RNG dependency.
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        ceiling / 2 + self.state % (ceiling / 2)
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_to_the_cap_within_jitter_bounds_and_resets() {
        let mut backoff = Backoff::default();
        for i in 0..12u32 {
            let ceiling = (BASE_MS << i.min(6)).min(MAX_MS);
            let ms = backoff.next_ms();
            assert!(ms >= ceiling / 2 && ms <= ceiling, "attempt {i}: {ms} vs {ceiling}");
        }
        backoff.reset();
        assert!(backoff.next_ms() <= BASE_MS);
    }
}
