use nnnoiseless::DenoiseState;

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

// RNNoise output is one frame behind its input. Align the dry path to match,
// so toggling reduction never shifts the audio timeline.
pub struct Denoiser {
    state: Box<DenoiseState<'static>>,
    frame: [f32; FRAME],
    wet: [f32; FRAME],
    dry: [f32; FRAME],
    len: usize,
    blend: f32,
    attenuation: f32,
    hp_prev: f32,
    hp_state: f32,
    filtered: [f32; FRAME],
    delayed_vad: f32,
}
impl Denoiser {
    pub fn new() -> Self {
        let mut state = DenoiseState::new();
        state.process_frame(&mut [0.0; FRAME], &[0.0; FRAME]);
        Self {
            state,
            frame: [0.0; FRAME],
            wet: [0.0; FRAME],
            dry: [0.0; FRAME],
            len: 0,
            blend: 0.0,
            attenuation: 1.0,
            hp_prev: 0.0,
            hp_state: 0.0,
            filtered: [0.0; FRAME],
            delayed_vad: 0.0,
        }
    }
    pub fn push(&mut self, s: f32, strength: f32, mut emit: impl FnMut(f32, f32)) -> bool {
        self.frame[self.len] = s.clamp(-1.0, 1.0) * 32767.0;
        let raw = self.frame[self.len];
        self.hp_state = 0.99088 * (self.hp_state + raw - self.hp_prev);
        self.hp_prev = raw;
        self.filtered[self.len] = self.hp_state;
        self.len += 1;
        if self.len != FRAME {
            return false;
        }
        let vad = self.state.process_frame(&mut self.wet, &self.filtered);
        let target = strength.clamp(0.0, 1.0);
        // Soft postfilter, using both adjacent VAD frames to protect voice onsets.
        let confidence = vad.max(self.delayed_vad);
        self.delayed_vad = vad;
        let x = ((confidence - 0.18) / 0.52).clamp(0.0, 1.0);
        let desired = 0.012 + 0.988 * x * x * (3.0 - 2.0 * x);
        let previous = self.attenuation;
        self.attenuation += (desired - self.attenuation)
            * if desired > self.attenuation {
                0.80
            } else {
                0.16
            };
        for i in 0..FRAME {
            self.blend += (target - self.blend) * 0.002;
            let attenuation =
                previous + (self.attenuation - previous) * (i + 1) as f32 / FRAME as f32;
            let dry = self.dry[i] / 32767.0;
            // In dB space the strength control gives an even progression in suppression.
            let wet = self.wet[i] / 32767.0;
            // Preserve music and sustained notes at low/medium strengths; strong voice gating only near maximum.
            let gate_strength = ((self.blend - 0.5) * 2.0).clamp(0.0, 1.0);
            let gate = if gate_strength == 0.0 {
                1.0
            } else {
                attenuation.max(0.012).powf(gate_strength)
            };
            let sample = (dry + (wet - dry) * self.blend) * gate;
            emit(
                dry,
                if sample.is_finite() {
                    sample.clamp(-1.0, 1.0)
                } else {
                    0.0
                },
            );
        }
        self.dry.copy_from_slice(&self.frame);
        self.len = 0;
        true
    }
}

// The zero-strength monitor is sample-direct. The model runs in the background
// so switching to the neural filter does not start from uninitialized state.
// Changes latch at frame boundaries; enabling RNNoise changes the timeline.
pub struct LiveDsp {
    neural: Denoiser,
    position: usize,
    strength: f32,
}
impl LiveDsp {
    pub fn new() -> Self {
        Self {
            neural: Denoiser::new(),
            position: 0,
            strength: 0.0,
        }
    }
    pub fn push(&mut self, s: f32, strength: f32, mut emit: impl FnMut(f32, f32)) -> usize {
        if self.position == 0 {
            self.strength = strength.clamp(0.0, 1.0);
        }
        let direct = self.strength == 0.0;
        let mut produced = 0;
        if direct {
            let s = s.clamp(-1.0, 1.0);
            emit(s, s);
            produced = 1;
        }
        self.neural.push(s, self.strength, |raw, filtered| {
            if !direct {
                emit(raw, filtered);
                produced += 1;
            }
        });
        self.position = (self.position + 1) % FRAME;
        produced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_monitor_emits_current_sample_without_frame_delay() {
        let mut dsp = LiveDsp::new();
        for i in 0..FRAME * 3 {
            let s = if i % 2 == 0 { 0.125 } else { -0.25 };
            let mut calls = 0;
            assert_eq!(
                dsp.push(s, 0.0, |a, b| {
                    assert_eq!(a, s);
                    assert_eq!(b, s);
                    calls += 1;
                }),
                1
            );
            assert_eq!(calls, 1);
        }
        let mut produced = 0;
        for _ in 0..FRAME {
            produced += dsp.push(0.1, 1.0, |_, b| assert!(b.is_finite()));
        }
        assert_eq!(produced, FRAME);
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
    #[test]
    fn bypass_preserves_signal_with_fixed_delay() {
        let mut d = Denoiser::new();
        let mut output = Vec::new();
        for _ in 0..FRAME {
            d.push(0.25, 0.0, |_, s| output.push(s));
        }
        for _ in 0..FRAME {
            d.push(-0.25, 0.0, |_, s| output.push(s));
        }
        assert_eq!(output.len(), 2 * FRAME);
        assert!(output[..FRAME].iter().all(|&s| s == 0.0));
        assert!(output[FRAME..].iter().all(|&s| (s - 0.25).abs() < 1e-6));
    }
    #[test]
    fn reduces_deterministic_noise() {
        let mut d = Denoiser::new();
        let mut rng = 27u32;
        let mut in_energy = 0.0f64;
        let mut out_energy = 0.0f64;
        for i in 0..RATE * 2 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (rng as f64 / u32::MAX as f64 * 2.0 - 1.0) as f32 * 0.025;
            if i >= RATE {
                in_energy += (x * x) as f64;
            }
            d.push(x, 1.0, |_, s| {
                assert!(s.is_finite());
                if i >= RATE {
                    out_energy += (s * s) as f64;
                }
            });
        }
        let reduction = 10.0 * (out_energy / in_energy).log10();
        println!("synthetic noise: {reduction:.1} dB");
        assert!(reduction < -15.0);
    }
}
