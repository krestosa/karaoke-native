use crate::dsp::{Resampler, FRAME, RATE};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use ringbuf::{traits::*, HeapCons, HeapProd, HeapRb};
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
    Arc, OnceLock,
};

#[derive(Default)]
pub struct Metrics {
    pub gain: AtomicU32,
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
    pub output_queue_after: AtomicU32,
    pub output_queue_max: AtomicU32,
    pub capture_dropped: AtomicU64,
    pub render_trimmed: AtomicU64,
    pub output_frames: AtomicU64,
    pub output_silence: AtomicU64,
    pub startup_trimmed: AtomicU64,
    pub min_quantum: AtomicU32,
    pub max_quantum: AtomicU32,
    pub low_latency: AtomicU32,
    pub independent_sources: AtomicU32,
    pub capture_discontinuities: AtomicU64,
    pub native_backend: AtomicU32,
    pub exclusive_capture: AtomicU32,
    pub exclusive_output: AtomicU32,
    pub capture_rate: AtomicU32,
    pub capture_packet_min: AtomicU32,
    pub capture_packet_max: AtomicU32,
    pub mmcss: AtomicU32,
    pub input_period_us: AtomicU32,
    pub output_period_us: AtomicU32,
    pub endpoint_latency_us: AtomicU32,
    pub endpoint_padding_us: AtomicU32,
    pub(crate) mixer: OnceLock<std::thread::Thread>,
}
impl Metrics {
    pub(crate) fn wake_mixer(&self) {
        if let Some(thread) = self.mixer.get() {
            thread.unpark();
        }
    }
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
    _input: Option<Stream>,
    _output: Option<Stream>,
    _native: Option<crate::native_audio::Native>,
    pub metrics: Arc<Metrics>,
    pub history: HeapCons<f32>,
    pub rate: u32,
}
impl Monitor {
    pub fn start(
        input: Option<&Device>,
        output: Option<&Device>,
        gain: f32,
    ) -> Result<Self, String> {
        Self::start_mode(
            input,
            output,
            gain,
            std::env::args().any(|a| a == "--exclusive-output"),
        )
    }
    pub fn start_mode(
        input: Option<&Device>,
        output: Option<&Device>,
        gain: f32,
        exclusive: bool,
    ) -> Result<Self, String> {
        if exclusive || !std::env::args().any(|a| a == "--legacy-audio") {
            let input_name = input.map(|d| d.name()).transpose();
            let output_name = output.map(|d| d.name()).transpose();
            if let (Ok(i), Ok(o)) = (input_name, output_name) {
                let result = crate::native_audio::Native::start(i, o, gain, exclusive);
                if exclusive && result.is_err() {
                    return Err(result.err().unwrap());
                }
                if let Ok((native, metrics, history, rate)) = result {
                    return Ok(Self {
                        _input: None,
                        _output: None,
                        _native: Some(native),
                        metrics,
                        history,
                        rate,
                    });
                }
            }
        }
        if exclusive {
            return Err("Salida exclusiva no disponible".into());
        }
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
            _input: Some(input),
            _output: Some(output),
            _native: None,
            metrics: m,
            history,
            rate: or,
        })
    }
}
fn capture<T: SizedSample>(
    d: &Device,
    c: &StreamConfig,
    mut p: HeapProd<f32>,
    mut visual: HeapProd<f32>,
    m: Arc<Metrics>,
) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = c.channels as usize;
    let err = m.clone();
    let mut resampler = Resampler::new(c.sample_rate.0);
    let mut guard = crate::dsp::FeedbackGuard::new();
    let mut power = 0.0f32;
    let mut peak = 0.0f32;
    let mut count = 0usize;
    d.build_input_stream(
        c,
        move |data: &[T], _| {
            let mut dropped = 0u64;
            let mut processed = 0u64;
            for frame in data.chunks_exact(channels) {
                let s = frame.iter().map(|v| f32::from_sample(*v)).sum::<f32>() / channels as f32;
                let s = if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                resampler.push(s, |sample| {
                    processed += 1;
                    let v = guard.process(sample);
                    {
                        if p.try_push(v).is_err() {
                            dropped += 1;
                        }
                        power += v * v;
                        peak = peak.max(v.abs());
                        count += 1;
                        if count == 2 * FRAME {
                            let rms = (power / count as f32).sqrt();
                            m.raw_rms.store(rms.to_bits(), Relaxed);
                            m.filtered_rms.store(rms.to_bits(), Relaxed);
                            let _ = visual.try_push((rms * 0.7 + peak * 0.3).clamp(0.0, 1.0));
                            power = 0.0;
                            peak = 0.0;
                            count = 0;
                        }
                    }
                });
            }
            m.frames.fetch_add((data.len() / channels) as u64, Relaxed);
            m.processed.fetch_add(processed, Relaxed);
            m.dropped.fetch_add(dropped, Relaxed);
            m.capture_dropped.fetch_add(dropped, Relaxed);
        },
        move |_| {
            err.errors.fetch_add(1, Relaxed);
        },
        None,
    )
    .map_err(|e| e.to_string())
}
// Shared WASAPI needs one callback of ready audio plus a small clock margin.
// Keep LAN buffering independent from the local monitor.
fn local_target(quantum: usize) -> usize {
    quantum + (quantum / 10).max(4)
}

#[cfg(test)]
#[test]
fn local_queue_target_is_one_period_plus_margin() {
    assert_eq!(local_target(480), 528);
    assert_eq!(local_target(48), 52);
    assert_eq!(local_target(1), 5);
}
fn render<T: SizedSample + FromSample<f32>>(
    d: &Device,
    c: &StreamConfig,
    mut q: HeapCons<f32>,
    m: Arc<Metrics>,
    ir: u32,
    or: u32,
    output_clocked: bool,
) -> Result<Stream, String> {
    let channels = c.channels as usize;
    let network_target = (ir * 15 / 1000).max(1) as usize;
    let mut started = false;
    let mut primed = false;
    let mut callbacks = 0u32;
    let mut local_extra = 0usize;
    let (mut prev, mut next, mut frac) = (0.0f32, 0.0f32, 0.0f64);
    let mut gain = 0.0f32;
    let err = m.clone();
    d.build_output_stream(
        c,
        move |data: &mut [T], _| {
            callbacks = callbacks.saturating_add(1);
            let mut misses = 0;
            let mut dropped = 0;
            let quantum = ((data.len() / channels) as u64 * ir as u64).div_ceil(or as u64) as usize;
            m.output_quantum.store(quantum as u32, Relaxed);
            if output_clocked {
                m.output_period_us.store(
                    (data.len() as u64 / channels as u64 * 1_000_000 / or as u64) as u32,
                    Relaxed,
                );
            }
            m.max_quantum.fetch_max(quantum as u32, Relaxed);
            let _ = m.min_quantum.try_update(Relaxed, Relaxed, |n| {
                Some(if n == 0 {
                    quantum as u32
                } else {
                    n.min(quantum as u32)
                })
            });
            let period = quantum.max((ir / 100) as usize);
            let mut silent = 0u64;
            let target = if output_clocked {
                if m.low_latency.load(Relaxed) != 0 {
                    quantum + 4
                } else {
                    network_target.max(quantum + 4)
                }
            } else {
                local_target(period) + local_extra
            };
            let limit = if output_clocked {
                target * 3
            } else {
                target + period * 2
            };
            // WASAPI's first writable buffer can be several engine periods.
            // Prime on the first regular callback; don't inherit its backlog.
            let regular = quantum <= (ir as usize / 100) * 3 / 2;
            if !output_clocked && !primed {
                if (regular || callbacks >= 3) && q.occupied_len() >= target {
                    let mut stale = 0;
                    while q.occupied_len() > target {
                        q.try_pop();
                        stale += 1;
                    }
                    m.startup_trimmed.fetch_add(stale, Relaxed);
                    primed = true;
                }
            } else if q.occupied_len() > limit {
                let keep = if output_clocked {
                    target * 2
                } else {
                    target + period
                };
                while q.occupied_len() > keep {
                    q.try_pop();
                    dropped += 1;
                }
            }
            m.output_queue.store(q.occupied_len() as u32, Relaxed);
            let drift = if output_clocked {
                0.0
            } else {
                ((q.occupied_len() as f64 - target as f64) / target as f64 * 0.01)
                    .clamp(-0.004, 0.004)
            };
            let step = ir as f64 / or as f64 * (1.0 + drift);
            for frame in data.chunks_exact_mut(channels) {
                if !started && (output_clocked || primed) && q.occupied_len() >= target {
                    prev = q.try_pop().unwrap_or(0.0);
                    next = q.try_pop().unwrap_or(0.0);
                    frac = 0.0;
                    started = true;
                }
                let sample = if started {
                    let s = prev + (next - prev) * frac as f32;
                    frac += step;
                    while frac >= 1.0 {
                        frac -= 1.0;
                        prev = next;
                        match q.try_pop() {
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
                    silent += 1;
                    0.0
                };
                gain += (f32::from_bits(m.gain.load(Relaxed)) - gain) * 0.002;
                let value = T::from_sample((sample * gain).clamp(-1.0, 1.0));
                for v in frame {
                    *v = value;
                }
            }
            if !output_clocked && misses > 0 {
                // Compatibility path: grow the reserve only after starvation.
                // Do not repeatedly re-prime an endpoint with an insufficient margin.
                local_extra = (local_extra + (period / 2).max(4)).min(period * 2);
            }
            m.output_queue_after.store(q.occupied_len() as u32, Relaxed);
            if output_clocked {
                m.wake_mixer();
            }
            m.output_frames
                .fetch_add((data.len() / channels) as u64, Relaxed);
            m.output_silence.fetch_add(silent, Relaxed);
            m.render_trimmed.fetch_add(dropped, Relaxed);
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
    _output: Option<Stream>,
    _native: Option<crate::native_audio::Native>,
    pub metrics: Arc<Metrics>,
    pub rate: u32,
}
impl RemoteOutput {
    pub fn start(
        output: Option<&Device>,
        gain: f32,
        exclusive: bool,
    ) -> Result<(Self, HeapProd<f32>), String> {
        let m = Arc::new(Metrics::default());
        m.set_gain(gain);
        Self::start_with_metrics(output, exclusive, m)
    }
    pub fn release(&mut self) {
        self._output = None;
        self._native = None;
    }
    pub fn running(&self) -> bool {
        self._output.is_some() || self._native.is_some()
    }
    pub fn start_with_metrics(
        output: Option<&Device>,
        exclusive: bool,
        m: Arc<Metrics>,
    ) -> Result<(Self, HeapProd<f32>), String> {
        m.exclusive_output.store(0, Relaxed);
        m.native_backend.store(0, Relaxed);
        m.output_quantum.store(0, Relaxed);
        m.output_period_us.store(0, Relaxed);
        if exclusive || !std::env::args().any(|a| a == "--legacy-audio") {
            let name = output
                .map(|d| d.name())
                .transpose()
                .map_err(|e| e.to_string())?;
            match crate::native_audio::Native::start_remote(name, m.clone(), exclusive) {
                Ok((native, metrics, producer, rate)) => {
                    return Ok((
                        Self {
                            _output: None,
                            _native: Some(native),
                            metrics,
                            rate,
                        },
                        producer,
                    ))
                }
                Err(e) if exclusive => return Err(e),
                Err(e) => {
                    eprintln!("Salida nativa compartida no disponible: {e}");
                    m.errors.store(0, Relaxed);
                    m.native_backend.store(0, Relaxed);
                }
            }
        }
        let host = cpal::default_host();
        let o = output
            .cloned()
            .or_else(|| host.default_output_device())
            .ok_or("No hay salida")?;
        let oc = o.default_output_config().map_err(|e| e.to_string())?;
        let or = oc.sample_rate().0;
        let (producer, consumer) = HeapRb::<f32>::new((RATE / 12) as usize).split();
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
                _output: Some(output),
                _native: None,
                metrics: m,
                rate: or,
            },
            producer,
        ))
    }
}
