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

pub const GATE_FRAME: usize = 48;

// Exact RMS gate, in the same dBFS units as the UI. Below threshold the
// entire 1 ms window is muted, including the release; no hidden hold or floor.
pub struct NoiseGate {
    raw: [f32; GATE_FRAME],
    wet: [f32; GATE_FRAME],
    len: usize,
    open: bool,
    threshold: f32,
    peak_input: f32,
    peak_output: f32,
    any_open: bool,
    pub input: f32,
    pub output: f32,
}
impl NoiseGate {
    pub fn new() -> Self {
        Self {
            raw: [0.; GATE_FRAME],
            wet: [0.; GATE_FRAME],
            len: 0,
            open: false,
            threshold: 0.,
            peak_input: 0.,
            peak_output: 0.,
            any_open: false,
            input: 0.,
            output: 0.,
        }
    }
    pub fn push(
        &mut self,
        raw: f32,
        wet: f32,
        threshold: f32,
        mut emit: impl FnMut(f32, f32),
    ) -> usize {
        if self.len == 0 {
            self.threshold = if threshold.is_finite() {
                threshold.max(0.)
            } else {
                1.
            };
        }
        let bypass = self.threshold == 0.;
        self.raw[self.len] = raw;
        self.wet[self.len] = wet;
        self.len += 1;
        if bypass {
            emit(raw, wet);
        }
        if self.len != GATE_FRAME {
            return bypass as usize;
        }
        self.len = 0;
        self.input = (self.raw.iter().map(|x| x * x).sum::<f32>() / GATE_FRAME as f32).sqrt();
        let open = bypass || self.input >= self.threshold;
        let mut sum = 0.;
        for i in 0..GATE_FRAME {
            let gain = if !open {
                0.
            } else if !self.open && !bypass {
                ((i + 1) as f32 / 12.).min(1.)
            } else {
                1.
            };
            let value = self.wet[i] * gain;
            sum += value * value;
            if !bypass {
                emit(self.raw[i], value);
            }
        }
        self.output = (sum / GATE_FRAME as f32).sqrt();
        self.open = open;
        self.peak_input = self.peak_input.max(self.input);
        self.peak_output = self.peak_output.max(self.output);
        self.any_open |= open;
        if bypass {
            1
        } else {
            GATE_FRAME
        }
    }
    pub fn take_levels(&mut self) -> (f32, f32, bool) {
        (
            std::mem::take(&mut self.peak_input),
            std::mem::take(&mut self.peak_output),
            std::mem::take(&mut self.any_open),
        )
    }
}

pub struct LiveDsp {
    gate: NoiseGate,
}
impl LiveDsp {
    pub fn new() -> Self {
        Self {
            gate: NoiseGate::new(),
        }
    }
    pub fn gated(&mut self, s: f32, threshold: f32, emit: impl FnMut(f32, f32)) -> usize {
        let s = if s.is_finite() { s.clamp(-1., 1.) } else { 0. };
        self.gate.push(s, s, threshold, emit)
    }
    pub fn gate_levels(&mut self) -> (f32, f32, bool) {
        self.gate.take_levels()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_path_is_sample_exact_without_waiting() {
        let mut d = LiveDsp::new();
        for i in 0..FRAME * 4 {
            let x = if i % 2 == 0 { 0.125 } else { -0.25 };
            let mut calls = 0;
            assert_eq!(
                d.gated(x, 0., |a, b| {
                    assert_eq!((a, b), (x, x));
                    calls += 1;
                }),
                1
            );
            assert_eq!(calls, 1);
        }
    }
    #[test]
    fn one_millisecond_gate_is_exact_and_bounded() {
        assert_eq!(GATE_FRAME as u32 * 1000 / RATE, 1);
        let mut d = LiveDsp::new();
        for level in [0.01, 0.03, 0.005, 0.02, 0.0] {
            let mut out = Vec::new();
            for i in 0..GATE_FRAME {
                let n = d.gated(level, 0.015, |a, b| {
                    assert_eq!(a, level);
                    out.push(b);
                });
                assert_eq!(n, if i + 1 == GATE_FRAME { GATE_FRAME } else { 0 });
            }
            let (raw, filtered, open) = d.gate_levels();
            assert_eq!(out.len(), GATE_FRAME);
            assert!((raw - level).abs() < 1e-6);
            assert_eq!(open, level >= 0.015);
            if !open {
                assert_eq!(filtered, 0.);
                assert!(out.iter().all(|x| *x == 0.));
            } else {
                assert_eq!(*out.last().unwrap(), level);
            }
        }
    }
    #[test]
    fn rates_preserve_duration_and_amplitude() {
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
}
