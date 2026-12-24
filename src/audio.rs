use crate::dsp::{LiveDsp, Resampler, FRAME, RATE};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
    Arc,
};

#[derive(Default)]
pub struct Metrics {
    pub gain: AtomicU32,
    pub noise: AtomicU32,
    pub threshold: AtomicU32,
    pub gate_input: AtomicU32,
    pub gate_output: AtomicU32,
    pub gate_open: AtomicU32,
    pub raw_rms: AtomicU32,
    pub filtered_rms: AtomicU32,
    pub frames: AtomicU64,
    pub processed: AtomicU64,
    pub underruns: AtomicU64,
    pub dropped: AtomicU64,
    pub errors: AtomicU64,
    pub received: AtomicU64,
    pub played: AtomicU64,
    pub arrival_gap_ms: AtomicU32,
    pub late: AtomicU64,
    pub missing: AtomicU64,
    pub jitter_frames: AtomicU32,
    pub output_queue: AtomicU32,
    pub output_quantum: AtomicU32,
    pub low_latency: AtomicU32,
    pub independent_sources: AtomicU32,
}
impl Metrics {
    pub fn set_gain(&self, v: f32) {
        self.gain.store(v.clamp(0.0, 1.0).to_bits(), Relaxed);
    }
}
pub fn devices(input: bool) -> Vec<Device> {
    let host = cpal::default_host();
    if input {
        host.input_devices()
            .map(|v| v.collect())
            .unwrap_or_default()
    } else {
        host.output_devices()
            .map(|v| v.collect())
            .unwrap_or_default()
    }
}
pub fn name(d: &Device) -> String {
    d.name().unwrap_or_else(|_| "Dispositivo de audio".into())
}

pub struct Monitor {
    _input: Stream,
    _output: Stream,
    pub metrics: Arc<Metrics>,
    pub history: HeapConsumer<f32>,
    pub rate: u32,
}
impl Monitor {
    pub fn start(
        input: Option<&Device>,
        output: Option<&Device>,
        gain: f32,
        noise: f32,
        threshold: f32,
    ) -> Result<Self, String> {
        let host = cpal::default_host();
        let i = input
            .cloned()
            .or_else(|| host.default_input_device())
            .ok_or("No hay micrófono")?;
        let o = output
            .cloned()
            .or_else(|| host.default_output_device())
            .ok_or("No hay salida")?;
        let ic = i.default_input_config().map_err(|e| e.to_string())?;
        let oc = o.default_output_config().map_err(|e| e.to_string())?;
        let or = oc.sample_rate().0;
        let (producer, consumer) = HeapRb::<f32>::new((RATE / 12) as usize).split();
        let (visual, history) = HeapRb::<f32>::new(512).split();
        let m = Arc::new(Metrics::default());
        m.set_gain(gain);
        m.noise.store(noise.to_bits(), Relaxed);
        m.threshold.store(threshold.to_bits(), Relaxed);
        let input = match ic.sample_format() {
            SampleFormat::F32 => capture::<f32>(&i, &ic.config(), producer, visual, m.clone()),
            SampleFormat::I16 => capture::<i16>(&i, &ic.config(), producer, visual, m.clone()),
            SampleFormat::U16 => capture::<u16>(&i, &ic.config(), producer, visual, m.clone()),
            SampleFormat::I32 => capture::<i32>(&i, &ic.config(), producer, visual, m.clone()),
            f => return Err(format!("Formato de entrada no soportado: {f:?}")),
        }?;
        let output = match oc.sample_format() {
            SampleFormat::F32 => {
                render::<f32>(&o, &oc.config(), consumer, m.clone(), RATE, or, false)
            }
            SampleFormat::I16 => {
                render::<i16>(&o, &oc.config(), consumer, m.clone(), RATE, or, false)
            }
            SampleFormat::U16 => {
                render::<u16>(&o, &oc.config(), consumer, m.clone(), RATE, or, false)
            }
            SampleFormat::I32 => {
                render::<i32>(&o, &oc.config(), consumer, m.clone(), RATE, or, false)
            }
            f => return Err(format!("Formato de salida no soportado: {f:?}")),
        }?;
        input.play().map_err(|e| e.to_string())?;
        output.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _input: input,
            _output: output,
            metrics: m,
            history,
            rate: or,
        })
    }
}
fn capture<T: SizedSample>(
    d: &Device,
    c: &StreamConfig,
    mut p: HeapProducer<f32>,
    mut visual: HeapProducer<f32>,
    m: Arc<Metrics>,
) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = c.channels as usize;
    let err = m.clone();
    let mut resampler = Resampler::new(c.sample_rate.0);
    let mut denoiser = LiveDsp::new();
    let mut power = 0.0f32;
    let mut raw_power = 0.0f32;
    let mut peak = 0.0f32;
    let mut count = 0usize;
    d.build_input_stream(
        c,
        move |data: &[T], _| {
            let mut dropped = 0u64;
            let mut processed = 0u64;
            let noise = f32::from_bits(m.noise.load(Relaxed));
            let threshold = f32::from_bits(m.threshold.load(Relaxed));
            for frame in data.chunks_exact(channels) {
                let s = frame.iter().map(|v| f32::from_sample(*v)).sum::<f32>() / channels as f32;
                let s = if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                resampler.push(s, |sample| {
                    processed += denoiser.gated(sample, noise, threshold, |raw, v| {
                        raw_power += raw * raw;
                        if p.push(v).is_err() {
                            dropped += 1;
                        }
                        power += v * v;
                        peak = peak.max(v.abs());
                        count += 1;
                        if count == 2 * FRAME {
                            let rms = (power / count as f32).sqrt();
                            m.raw_rms
                                .store((raw_power / count as f32).sqrt().to_bits(), Relaxed);
                            m.filtered_rms.store(rms.to_bits(), Relaxed);
                            raw_power = 0.0;
                            let _ = visual.push((rms * 0.7 + peak * 0.3).clamp(0.0, 1.0));
                            power = 0.0;
                            peak = 0.0;
                            count = 0;
                        }
                    }) as u64;
                });
            }
            let (a, b, open) = denoiser.gate_levels();
            m.gate_input.store(a.to_bits(), Relaxed);
            m.gate_output.store(b.to_bits(), Relaxed);
            m.gate_open.store(open as u32, Relaxed);
            m.frames.fetch_add((data.len() / channels) as u64, Relaxed);
            m.processed.fetch_add(processed, Relaxed);
            m.dropped.fetch_add(dropped, Relaxed);
        },
        move |_| {
            err.errors.fetch_add(1, Relaxed);
        },
        None,
    )
    .map_err(|e| e.to_string())
}
fn render<T: SizedSample + FromSample<f32>>(
    d: &Device,
    c: &StreamConfig,
    mut q: HeapConsumer<f32>,
    m: Arc<Metrics>,
    ir: u32,
    or: u32,
    output_clocked: bool,
) -> Result<Stream, String> {
    let channels = c.channels as usize;
    let target = (ir * 15 / 1000).max(1) as usize;
    let mut started = false;
    let (mut prev, mut next, mut frac) = (0.0f32, 0.0f32, 0.0f64);
    let mut gain = 0.0f32;
    let err = m.clone();
    d.build_output_stream(
        c,
        move |data: &mut [T], _| {
            let mut misses = 0;
            let mut dropped = 0;
            let quantum = ((data.len() / channels) as u64 * ir as u64).div_ceil(or as u64) as usize;
            m.output_quantum.store(quantum as u32, Relaxed);
            let target = target.max(quantum + 4);
            if q.len() > target * 3 {
                while q.len() > target * 2 {
                    q.pop();
                    dropped += 1;
                }
            }
            m.output_queue.store(q.len() as u32, Relaxed);
            let drift = if output_clocked {
                0.0
            } else {
                ((q.len() as f64 - target as f64) / target as f64 * 0.001).clamp(-0.004, 0.004)
            };
            let step = ir as f64 / or as f64 * (1.0 + drift);
            for frame in data.chunks_exact_mut(channels) {
                if !started && q.len() >= target {
                    prev = q.pop().unwrap_or(0.0);
                    next = q.pop().unwrap_or(0.0);
                    frac = 0.0;
                    started = true;
                }
                let sample = if started {
                    let s = prev + (next - prev) * frac as f32;
                    frac += step;
                    while frac >= 1.0 {
                        frac -= 1.0;
                        prev = next;
                        match q.pop() {
                            Some(v) => next = v,
                            None => {
                                started = false;
                                misses += 1;
                                break;
                            }
                        }
                    }
                    s
                } else {
                    0.0
                };
                gain += (f32::from_bits(m.gain.load(Relaxed)) - gain) * 0.002;
                let value = T::from_sample((sample * gain).clamp(-1.0, 1.0));
                for v in frame {
                    *v = value;
                }
            }
            m.underruns.fetch_add(misses, Relaxed);
            m.dropped.fetch_add(dropped, Relaxed);
        },
        move |_| {
            err.errors.fetch_add(1, Relaxed);
        },
        None,
    )
    .map_err(|e| e.to_string())
}

/// Playback stream for the LAN mixer; network and capture share the same output engine.
pub struct RemoteOutput {
    _output: Stream,
    pub metrics: Arc<Metrics>,
    pub rate: u32,
}
impl RemoteOutput {
    pub fn start(
        output: Option<&Device>,
        gain: f32,
        noise: f32,
        threshold: f32,
    ) -> Result<(Self, HeapProducer<f32>), String> {
        let host = cpal::default_host();
        let o = output
            .cloned()
            .or_else(|| host.default_output_device())
            .ok_or("No hay salida")?;
        let oc = o.default_output_config().map_err(|e| e.to_string())?;
        let or = oc.sample_rate().0;
        let (producer, consumer) = HeapRb::<f32>::new((RATE / 12) as usize).split();
        let m = Arc::new(Metrics::default());
        m.set_gain(gain);
        m.noise.store(noise.to_bits(), Relaxed);
        m.threshold.store(threshold.to_bits(), Relaxed);
        let output = match oc.sample_format() {
            SampleFormat::F32 => {
                render::<f32>(&o, &oc.config(), consumer, m.clone(), RATE, or, true)
            }
            SampleFormat::I16 => {
                render::<i16>(&o, &oc.config(), consumer, m.clone(), RATE, or, true)
            }
            SampleFormat::U16 => {
                render::<u16>(&o, &oc.config(), consumer, m.clone(), RATE, or, true)
            }
            SampleFormat::I32 => {
                render::<i32>(&o, &oc.config(), consumer, m.clone(), RATE, or, true)
            }
            f => return Err(format!("Formato de salida no soportado: {f:?}")),
        }?;
        output.play().map_err(|e| e.to_string())?;
        Ok((
            Self {
                _output: output,
                metrics: m,
                rate: or,
            },
            producer,
        ))
    }
}
