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

// No lookahead: DC rejection, startup fade and sustained-tone attenuation.
pub struct FeedbackGuard {
    last: f32,
    hp: f32,
    startup: u32,
    level: f32,
    envelope: f32,
    stable_samples: u32,
    period: f32,
    consistency: f32,
    since: u32,
    previous_positive: bool,
    hold: u32,
    attenuation: f32,
}
impl FeedbackGuard {
    pub fn new() -> Self {
        Self {
            last: 0.,
            hp: 0.,
            startup: 0,
            level: 0.,
            envelope: 0.,
            stable_samples: 0,
            period: 0.,
            consistency: 0.,
            since: 0,
            previous_positive: false,
            hold: 0,
            attenuation: 1.,
        }
    }
    pub fn process(&mut self, x: f32) -> f32 {
        let x = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
        self.hp = x - self.last + 0.994 * self.hp;
        self.last = x;
        let a = self.hp.abs();
        self.envelope += (a - self.envelope) * if a > self.envelope { 0.002 } else { 0.0002 };
        self.level += (a - self.level) * 0.0005;
        self.since = self.since.saturating_add(1);
        let positive = self.hp >= 0.;
        if positive && !self.previous_positive {
            let p = self.since as f32;
            self.since = 0;
            if (8. ..=320.).contains(&p) {
                let stable = (p - self.period).abs() <= (self.period * 0.025).max(1.);
                self.consistency += ((if stable { 1. } else { 0. }) - self.consistency) * 0.08;
                self.period += (p - self.period) * 0.15;
                if stable {
                    self.stable_samples = self.stable_samples.saturating_add(p as u32);
                } else {
                    self.stable_samples = 0;
                }
                if self.consistency > 0.94 && self.stable_samples > RATE / 8 && self.level > 0.035 {
                    self.hold = RATE / 2;
                }
            } else {
                self.stable_samples = 0;
                self.consistency = 0.;
                self.period = p;
            }
        }
        self.previous_positive = positive;
        if self.hold > 0 {
            self.hold -= 1;
        }
        let target = if self.hold > 0 { 0.06 } else { 1. };
        self.attenuation += (target - self.attenuation)
            * if target < self.attenuation {
                0.004
            } else {
                0.00002
            };
        self.startup = (self.startup + 1).min(RATE * 15 / 100);
        let fade = self.startup as f32 / (RATE * 15 / 100) as f32;
        let limit = (0.65 / self.envelope.max(0.65)).min(1.);
        (self.hp * self.attenuation * fade * limit).clamp(-0.75, 0.75)
    }
}
#[cfg(test)]
#[test]
fn feedback_guard_dampens_tone_and_startup() {
    let mut g = FeedbackGuard::new();
    assert!(g.process(1.).abs() < 0.001);
    let mut peak = 0f32;
    for i in 0..RATE {
        let x = 0.5 * (i as f32 * std::f32::consts::TAU * 1000. / RATE as f32).sin();
        let y = g.process(x);
        if i > RATE / 2 {
            peak = peak.max(y.abs());
        }
    }
    assert!(peak < 0.05, "tone peak {peak}");
    let mut g = FeedbackGuard::new();
    let mut power = 0.;
    let mut rng = 1u32;
    for i in 0..RATE {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = (rng as f32 / u32::MAX as f32 - 0.5) * 0.4;
        let y = g.process(x);
        if i > RATE / 2 {
            power += y * y;
        }
    }
    assert!(power > 150.);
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
