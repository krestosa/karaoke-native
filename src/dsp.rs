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
        // Compute the expensive nonlinear gain only at frame boundaries.
        // Linear interpolation avoids per-sample powf and abrupt gain changes.
        let final_blend = target + (self.blend - target) * 0.998f32.powi(FRAME as i32);
        let gate_start = previous
            .max(0.012)
            .powf(((self.blend - 0.5) * 2.).clamp(0., 1.));
        let gate_end = self
            .attenuation
            .max(0.012)
            .powf(((final_blend - 0.5) * 2.).clamp(0., 1.));
        for i in 0..FRAME {
            self.blend += (target - self.blend) * 0.002;
            let dry = self.dry[i] / 32767.0;
            // In dB space the strength control gives an even progression in suppression.
            let wet = self.wet[i] / 32767.0;
            // Preserve music and sustained notes at low/medium strengths; strong voice gating only near maximum.
            let gate = gate_start + (gate_end - gate_start) * (i + 1) as f32 / FRAME as f32;
            // RNNoise supplies voice confidence. Use more of its denoised signal
            // during low-confidence frames without increasing the separate gate.
            let wet_mix =
                self.blend + self.blend * (1. - self.blend) * (1. - confidence.clamp(0., 1.));
            let sample = (dry + (wet - dry) * wet_mix) * gate;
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
pub const GATE_FRAME: usize = 240;

// Exact RMS gate, in the same dBFS units as the UI. Below threshold the
// entire 5 ms window is muted, including the release; no hidden hold or floor.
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
                (i as f32 / 48.).min(1.)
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
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }
}

pub struct LiveDsp {
    neural: Denoiser,
    position: usize,
    strength: f32,
    gate: NoiseGate,
}
impl LiveDsp {
    pub fn new() -> Self {
        Self {
            neural: Denoiser::new(),
            position: 0,
            strength: 0.0,
            gate: NoiseGate::new(),
        }
    }
    pub fn gated(
        &mut self,
        s: f32,
        strength: f32,
        threshold: f32,
        mut emit: impl FnMut(f32, f32),
    ) -> usize {
        let gate = &mut self.gate;
        let mut count = 0;
        Self::process(
            &mut self.neural,
            &mut self.position,
            &mut self.strength,
            s,
            strength,
            |a, b| {
                count += gate.push(a, b, threshold, &mut emit);
            },
        );
        count
    }
    pub fn gate_levels(&mut self) -> (f32, f32, bool) {
        self.gate.take_levels()
    }
    #[cfg(test)]
    pub fn push(&mut self, s: f32, strength: f32, emit: impl FnMut(f32, f32)) -> usize {
        Self::process(
            &mut self.neural,
            &mut self.position,
            &mut self.strength,
            s,
            strength,
            emit,
        )
    }
    fn process(
        neural: &mut Denoiser,
        position: &mut usize,
        active_strength: &mut f32,
        s: f32,
        strength: f32,
        mut emit: impl FnMut(f32, f32),
    ) -> usize {
        if *position == 0 {
            *active_strength = strength.clamp(0., 1.);
        }
        let direct = *active_strength == 0.;
        let mut produced = 0;
        if direct {
            let s = s.clamp(-1.0, 1.0);
            emit(s, s);
            produced = 1;
        }
        neural.push(s, *active_strength, |raw, filtered| {
            if !direct {
                emit(raw, filtered);
                produced += 1;
            }
        });
        *position = (*position + 1) % FRAME;
        produced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate_exact_threshold_and_aligned_meter() {
        let mut gate = NoiseGate::new();
        let mut out = Vec::new();
        for level in [0.01, 0.03, 0.005, 0.02, 0.0] {
            out.clear();
            for _ in 0..GATE_FRAME {
                gate.push(level, level, 0.015, |a, b| out.push((a, b)));
            }
            assert_eq!(out.len(), GATE_FRAME);
            assert!((gate.input - level).abs() < 1e-6);
            assert_eq!(gate.is_open(), level >= 0.015);
            if level < 0.015 {
                assert!(out.iter().all(|x| x.1 == 0.));
                assert_eq!(gate.output, 0.);
            } else {
                assert!((out.last().unwrap().1 - level).abs() < 1e-6);
            }
        }
    }
    #[test]
    fn gate_disabled_has_no_extra_delay() {
        let mut gate = NoiseGate::new();
        for i in 0..GATE_FRAME * 3 {
            let x = (i % 11) as f32 / 100.;
            let mut n = 0;
            assert_eq!(
                gate.push(x, x, 0., |a, b| {
                    assert_eq!((a, b), (x, x));
                    n += 1;
                }),
                1
            );
            assert_eq!(n, 1);
        }
    }
    #[test]
    fn gate_neural_path_mutes_noise() {
        let mut dsp = LiveDsp::new();
        let mut count = 0;
        for i in 0..FRAME * 20 {
            let sample = if i % 2 == 0 { 0.006 } else { -0.006 };
            count += dsp.gated(sample, 0.8, 0.015, |_, b| assert_eq!(b, 0.));
        }
        assert_eq!(count, FRAME * 20);
    }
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

#[cfg(test)]
mod comparison {
    use super::*;
    use sonora::config::{NoiseSuppression, NoiseSuppressionLevel};
    use sonora::{AudioProcessing, Config, StreamConfig};
    #[test]
    fn compare_existing_suppressors() {
        let mut apm = AudioProcessing::builder()
            .config(Config {
                noise_suppression: Some(NoiseSuppression {
                    level: NoiseSuppressionLevel::VeryHigh,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .capture_config(StreamConfig::new(48000, 1))
            .render_config(StreamConfig::new(48000, 1))
            .build();
        let mut rn = Denoiser::new();
        let mut rng = 27u32;
        let (mut a, mut b, mut input) = (0f64, 0f64, 0f64);
        let (mut rt, mut wt) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
        for f in 0..400 {
            let mut src = [0f32; FRAME];
            let mut out = [0f32; FRAME];
            for x in &mut src {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                *x = (rng as f64 / u32::MAX as f64 * 2. - 1.) as f32 * 0.025;
            }
            let begin = std::time::Instant::now();
            apm.process_capture_f32(&[&src], &mut [&mut out]).unwrap();
            wt += begin.elapsed();
            if f >= 200 {
                for (&x, &y) in src.iter().zip(out.iter()) {
                    input += (x * x) as f64;
                    b += (y * y) as f64;
                }
            }
            let begin = std::time::Instant::now();
            for x in src {
                rn.push(x, 1., |_, y| {
                    assert!(y.is_finite());
                    if f >= 200 {
                        a += (y * y) as f64;
                    }
                });
            }
            rt += begin.elapsed();
        }
        println!(
            "RNNoise {:.1} dB, {:.3} ms/frame; WebRTC NS {:.1} dB, {:.3} ms/frame",
            10. * (a / input).log10(),
            rt.as_secs_f64() * 1000. / 400.,
            10. * (b / input).log10(),
            wt.as_secs_f64() * 1000. / 400.
        );
        assert!(a.is_finite() && b.is_finite() && a < input && b < input);
    }
    #[test]
    fn voiced_signal_comparison() {
        let mut apm = AudioProcessing::builder()
            .config(Config {
                noise_suppression: Some(NoiseSuppression {
                    level: NoiseSuppressionLevel::VeryHigh,
                    ..Default::default()
                }),
                ..Default::default()
            })
            .capture_config(StreamConfig::new(48000, 1))
            .render_config(StreamConfig::new(48000, 1))
            .build();
        let mut rn = Denoiser::new();
        let mut rng = 27u32;
        let mut clean = Vec::new();
        let mut noisy = Vec::new();
        let mut r = Vec::new();
        let mut w = Vec::new();
        let mut phase = 0.0f64;
        for f in 0..400 {
            let mut src = [0f32; FRAME];
            let mut out = [0f32; FRAME];
            for (i, x) in src.iter_mut().enumerate() {
                let t = (f * FRAME + i) as f64 / 48000.;
                phase += std::f64::consts::TAU
                    * (170. + 20. * (t * std::f64::consts::TAU * 0.8).sin())
                    / 48000.;
                let signal = if f < 100 {
                    0.
                } else {
                    (0.085 * phase.sin()
                        + 0.045 * (phase * 2.).sin()
                        + 0.025 * (phase * 3.).sin()
                        + 0.016 * (phase * 5.).sin()
                        + 0.012 * (phase * 7.).sin()) as f32
                };
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                *x = signal + (rng as f64 / u32::MAX as f64 * 2. - 1.) as f32 * 0.055;
                clean.push(signal);
                noisy.push(*x);
            }
            apm.process_capture_f32(&[&src], &mut [&mut out]).unwrap();
            w.extend(out);
            for x in src {
                rn.push(x, 0.65, |_, y| r.push(y));
            }
        }
        fn measure(clean: &[f32], out: &[f32]) -> (usize, f64, f64) {
            let start = 96000;
            let end = clean.len() - 1440;
            let mut best = (0, 0.0f64, 0.0f64);
            let ce = clean[start..end]
                .iter()
                .map(|&x| (x * x) as f64)
                .sum::<f64>();
            for lag in 0..=1440 {
                let mut dot = 0.;
                let mut oe = 0.;
                for i in (start..end).step_by(8) {
                    let a = clean[i] as f64;
                    let b = out[i + lag] as f64;
                    dot += a * b;
                    oe += b * b;
                }
                let score = dot.abs() / (oe.max(1e-20) * (ce / 8.)).sqrt();
                if score > best.1 {
                    best = (lag, score, dot / (ce / 8.));
                }
            }
            let (lag, _, gain) = best;
            let mut noise = 0.;
            for i in start..end {
                let error = out[i + lag] as f64 - clean[i] as f64 * gain;
                noise += error * error;
            }
            (
                lag,
                20. * gain.abs().max(1e-10).log10(),
                10. * ((ce * gain * gain) / noise.max(1e-20)).log10(),
            )
        }
        println!(
            "voiced synthetic baseline {:?}; RNNoise 65% {:?}; WebRTC VeryHigh {:?}",
            measure(&clean, &noisy),
            measure(&clean, &r),
            measure(&clean, &w)
        );
        assert!(r.iter().chain(w.iter()).all(|x| x.is_finite()));
    }
    #[test]
    fn moderate_noise_reduction_is_effective() {
        let mut d = Denoiser::new();
        let (mut rng, mut input, mut output) = (27u32, 0f64, 0f64);
        for i in 0..RATE * 4 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (rng as f64 / u32::MAX as f64 * 2. - 1.) as f32 * 0.025;
            if i >= RATE * 2 {
                input += (x * x) as f64;
            }
            d.push(x, 0.65, |_, y| {
                if i >= RATE * 2 {
                    output += (y * y) as f64;
                }
            });
        }
        let db = 10. * (output / input).log10();
        println!("moderate noise reduction {db:.1} dB");
        assert!(db < -10.);
    }
}
