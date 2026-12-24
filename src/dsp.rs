pub const RATE: u32 = 48_000;
pub const FRAME: usize = 480;

// Streaming linear interpolation with integer phase: no accumulated clock rounding.
pub struct Resampler {
    rate: u32,
    phase: u64,
    previous: Option<f32>,
}
impl Resampler {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate.max(1),
            phase: 0,
            previous: None,
        }
    }
    pub fn push(&mut self, sample: f32, mut emit: impl FnMut(f32)) {
        let prev = self.previous.replace(sample).unwrap_or(sample);
        self.phase += RATE as u64;
        while self.phase >= self.rate as u64 {
            self.phase -= self.rate as u64;
            let fraction = 1.0 - self.phase as f32 / RATE as f32;
            emit(prev + (sample - prev) * fraction);
        }
    }
}

#[cfg(test)]
#[test]
fn resampling_preserves_constant_and_duration() {
    for rate in [16000, 44100, 48000, 96000] {
        let mut r = Resampler::new(rate);
        let mut count = 0;
        for _ in 0..rate {
            r.push(0.25, |s| {
                assert!((s - 0.25).abs() < 1e-6);
                count += 1;
            });
        }
        assert_eq!(count, RATE);
    }
}
