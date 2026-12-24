//! Event-driven WASAPI monitor (USB capture exclusive when supported). All COM objects live on one worker.
use crate::{
    audio::Metrics,
    dsp::{Resampler, FRAME, RATE},
};
use ringbuf::{traits::*, HeapCons, HeapProd, HeapRb};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    thread,
};
use windows::{
    core::{w, BSTR, GUID, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Media::Audio::*,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
                COINIT_MULTITHREADED, STGM_READ,
            },
            Threading::{
                AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
                WaitForMultipleObjects,
            },
        },
        UI::Shell::PropertiesSystem::PROPERTYKEY,
    },
};
type R<T> = Result<T, String>;
fn err(e: windows::core::Error) -> String {
    e.to_string()
}
struct Event(HANDLE);
impl Event {
    unsafe fn new() -> R<Self> {
        CreateEventW(None, false, false, PCWSTR::null())
            .map(Self)
            .map_err(err)
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct Mmcss(HANDLE);
impl Drop for Mmcss {
    fn drop(&mut self) {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(self.0);
        }
    }
}
struct Format(*mut WAVEFORMATEX);
impl Drop for Format {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}
struct Endpoint {
    client: IAudioClient3,
    event: Event,
    rate: u32,
    channels: usize,
    period: u32,
    capacity: u32,
    exclusive: bool,
    pcm16: bool,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
// Match the selected CPAL endpoint name only when it is unique. Duplicate
// or unavailable names fall back to CPAL's exact device identity.
unsafe fn select_device(
    e: &IMMDeviceEnumerator,
    flow: EDataFlow,
    selected: Option<&str>,
) -> R<IMMDevice> {
    let Some(name) = selected else {
        return e.GetDefaultAudioEndpoint(flow, eConsole).map_err(err);
    };
    let devices = e
        .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
        .map_err(err)?;
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    let mut found = None;
    for i in 0..devices.GetCount().map_err(err)? {
        let d = devices.Item(i).map_err(err)?;
        let store = d.OpenPropertyStore(STGM_READ).map_err(err)?;
        let value = store.GetValue(&key).map_err(err)?;
        let label = BSTR::try_from(&value).map_err(err)?.to_string();
        if label == name {
            if found.is_some() {
                return Err("Nombre de dispositivo ambiguo".into());
            }
            found = Some(d);
        }
    }
    found.ok_or_else(|| "Dispositivo seleccionado no disponible".into())
}
#[allow(dead_code)] // UI engine only; diagnostic executable has no device profiles.
pub fn input_id(selected: Option<&str>) -> Option<String> {
    unsafe {
        let _com = CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .ok()
            .map(|_| Com);
        let e: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = select_device(&e, eCapture, selected).ok()?;
        let id = device.GetId().ok()?;
        let value = id.to_string().ok();
        CoTaskMemFree(Some(id.0.cast()));
        value
    }
}
// USB capture requests exclusive mode; render mode is explicitly selected.
// A conservative friendly-name check avoids grabbing other microphones.
unsafe fn is_usb_capture(device: &IMMDevice) -> bool {
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    device
        .OpenPropertyStore(STGM_READ)
        .and_then(|s| s.GetValue(&key))
        .and_then(|v| BSTR::try_from(&v))
        .is_ok_and(|s| s.to_string().to_ascii_lowercase().contains("usb"))
}
unsafe fn exclusive_endpoint(device: &IMMDevice, flow: EDataFlow) -> R<Endpoint> {
    let probe: IAudioClient3 = device.Activate(CLSCTX_ALL, None).map_err(err)?;
    let (mut default, mut minimum) = (0i64, 0i64);
    probe
        .GetDevicePeriod(Some(&mut default), Some(&mut minimum))
        .map_err(err)?;
    if minimum <= 0 || minimum > 1_000_000 {
        return Err("Período exclusivo inválido".into());
    }
    // Prefer a directly supported PCM16 format (no engine conversions).
    let mut last = "Sin formato PCM16 exclusivo compatible".to_owned();
    for rate in [48000u32, 44100, 96000] {
        for channels in if flow == eRender {
            [2u16, 1]
        } else {
            [1u16, 2]
        } {
            let format = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * channels as u32 * 2,
                nBlockAlign: channels * 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            if probe
                .IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &format, None)
                .0
                != 0
            {
                continue;
            }
            let mut client: IAudioClient3 = device.Activate(CLSCTX_ALL, None).map_err(err)?;
            let mut duration = minimum;
            let mut result = client.Initialize(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                duration,
                duration,
                &format,
                None,
            );
            if result
                .as_ref()
                .is_err_and(|e| e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED)
            {
                let aligned = client.GetBufferSize().map_err(err)?;
                duration = ((aligned as u64 * 10_000_000 + rate as u64 / 2) / rate as u64) as i64;
                drop(client);
                client = device.Activate(CLSCTX_ALL, None).map_err(err)?;
                result = client.Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    duration,
                    duration,
                    &format,
                    None,
                );
            }
            if let Err(e) = result {
                last = e.to_string();
                if e.code() == AUDCLNT_E_DEVICE_IN_USE
                    || e.code() == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED
                {
                    return Err(last);
                }
                continue;
            }
            let event = Event::new()?;
            client.SetEventHandle(event.0).map_err(err)?;
            let capacity = client.GetBufferSize().map_err(err)?;
            if capacity == 0 || capacity > rate / 5 {
                return Err("Búfer exclusivo inválido".into());
            }
            return Ok(Endpoint {
                client,
                event,
                rate,
                channels: channels as usize,
                period: capacity,
                capacity,
                exclusive: true,
                pcm16: true,
            });
        }
    }
    Err(last)
}
unsafe fn endpoint(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
    selected: Option<&str>,
    exclusive_output: bool,
) -> R<Endpoint> {
    let device = select_device(enumerator, flow, selected)?;
    if flow == eRender && exclusive_output {
        return fast_output(&device);
    }
    if flow == eCapture
        && is_usb_capture(&device)
        && !std::env::args().any(|a| a == "--shared-capture")
    {
        match exclusive_endpoint(&device, eCapture) {
            Ok(endpoint) => return Ok(endpoint),
            Err(e) => {
                eprintln!("USB exclusivo no disponible: {e}");
            }
        }
    }
    let client: IAudioClient3 = device.Activate(CLSCTX_ALL, None).map_err(err)?;
    let format = Format(client.GetMixFormat().map_err(err)?);
    let f = std::ptr::read_unaligned(format.0);
    let rate = f.nSamplesPerSec;
    let float = f.wFormatTag == 3
        || (f.wFormatTag == 0xfffe
            && f.cbSize >= 22
            && std::ptr::read_unaligned(std::ptr::addr_of!(
                (*(format.0 as *const WAVEFORMATEXTENSIBLE)).SubFormat
            )) == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71));
    if !float
        || f.wBitsPerSample != 32
        || f.nChannels == 0
        || f.nChannels > 64
        || f.nBlockAlign as usize != f.nChannels as usize * 4
        || !(8000..=384000).contains(&rate)
    {
        return Err("Formato WASAPI nativo no compatible".into());
    }
    let (mut default, mut fundamental, mut minimum, mut maximum) = (0, 0, 0, 0);
    client
        .GetSharedModeEnginePeriod(
            format.0,
            &mut default,
            &mut fundamental,
            &mut minimum,
            &mut maximum,
        )
        .map_err(err)?;
    if minimum == 0 {
        return Err("Período WASAPI inválido".into());
    }
    let mut period = minimum;
    if client
        .InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, minimum, format.0, None)
        .is_err()
    {
        let mut current = 0;
        let mut current_fmt = std::ptr::null_mut();
        client
            .GetCurrentSharedModeEnginePeriod(&mut current_fmt, &mut current)
            .map_err(err)?;
        let _current_format = Format(current_fmt);
        if current == 0 {
            return Err("Período compartido no disponible".into());
        }
        client
            .InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, current, format.0, None)
            .map_err(err)?;
        period = current;
    }
    let event = Event::new()?;
    client.SetEventHandle(event.0).map_err(err)?;
    let capacity = client.GetBufferSize().map_err(err)?;
    if capacity == 0 || period > capacity || capacity > f.nSamplesPerSec {
        return Err("Búfer WASAPI inválido".into());
    }
    Ok(Endpoint {
        client,
        event,
        rate: f.nSamplesPerSec,
        channels: f.nChannels as usize,
        period,
        capacity,
        exclusive: false,
        pcm16: false,
    })
}
unsafe fn fast_output(device: &IMMDevice) -> R<Endpoint> {
    let output = exclusive_endpoint(device, eRender)?;
    if output.period as u64 * 1000 >= output.rate as u64 * 5 {
        return Err("La salida exclusiva no admite un período inferior a 5 ms".into());
    }
    Ok(output)
}

pub struct Native {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Native {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
impl Native {
    pub fn start(
        input: Option<String>,
        output: Option<String>,
        gain: f32,
        exclusive_output: bool,
    ) -> R<(Self, Arc<Metrics>, HeapCons<f32>, u32)> {
        let (visual, history) = HeapRb::<f32>::new(512).split();
        let m = Arc::new(Metrics::default());
        m.set_gain(gain);
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let s = stop.clone();
        let metrics = m.clone();
        let worker = thread::Builder::new()
            .name("karaoke-wasapi".into())
            .spawn(move || {
                let result = unsafe {
                    run(
                        &s,
                        &metrics,
                        visual,
                        &tx,
                        input.as_deref(),
                        output.as_deref(),
                        exclusive_output,
                    )
                };
                if let Err(e) = result {
                    let _ = tx.try_send(Err(e));
                    metrics.errors.fetch_add(1, Relaxed);
                }
            })
            .map_err(|e| e.to_string())?;
        let native = Self {
            stop,
            worker: Some(worker),
        };
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(rate)) => Ok((native, m, history, rate)),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.to_string()),
        }
    }
}
// Bound software FIFO; no per-packet allocations. The phase accumulator
// bridges independent device clocks, with a small adaptive rate correction.
struct Bridge {
    q: VecDeque<f32>,
    phase: f64,
    gain: f32,
}
impl Bridge {
    fn new() -> Self {
        Self {
            q: VecDeque::with_capacity(RATE as usize / 5),
            phase: 0.,
            gain: 0.,
        }
    }
    fn sample(&mut self, step: f64, gain: f32) -> Option<f32> {
        let a = *self.q.front()?;
        let b = self.q.get(1).copied().unwrap_or(a);
        let s = a + (b - a) * self.phase as f32;
        self.phase += step;
        while self.phase >= 1. {
            self.phase -= 1.;
            if self.q.pop_front().is_none() {
                self.phase = 0.;
                break;
            }
        }
        if self.q.is_empty() {
            self.phase = 0.;
        }
        self.gain += (gain - self.gain) * 0.004;
        Some((s * self.gain).clamp(-1., 1.))
    }
}
unsafe fn run(
    stop: &AtomicBool,
    m: &Metrics,
    mut visual: HeapProd<f32>,
    tx: &mpsc::SyncSender<R<u32>>,
    input_name: Option<&str>,
    output_name: Option<&str>,
    exclusive_output: bool,
) -> R<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED)
        .ok()
        .map_err(err)?;
    let _com = Com;
    let e: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
    let input = endpoint(&e, eCapture, input_name, false)?;
    let output = endpoint(&e, eRender, output_name, exclusive_output)?;
    let capture: IAudioCaptureClient = input.client.GetService().map_err(err)?;
    let render: IAudioRenderClient = output.client.GetService().map_err(err)?;
    let mut task = 0;
    let priority = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task)
        .or_else(|_| AvSetMmThreadCharacteristicsW(w!("Audio"), &mut task))
        .ok()
        .map(Mmcss);
    m.mmcss.store(priority.is_some() as u32, Relaxed);
    m.native_backend.store(1, Relaxed);
    m.exclusive_capture.store(input.exclusive as u32, Relaxed);
    m.exclusive_output.store(output.exclusive as u32, Relaxed);
    m.capture_rate.store(input.rate, Relaxed);
    m.input_period_us.store(
        (input.period as u64 * 1_000_000 / input.rate as u64) as u32,
        Relaxed,
    );
    m.output_period_us.store(
        (output.period as u64 * 1_000_000 / output.rate as u64) as u32,
        Relaxed,
    );
    m.endpoint_latency_us.store(
        ((input.client.GetStreamLatency().map_err(err)?
            + output.client.GetStreamLatency().map_err(err)?)
            / 10)
            .max(0) as u32,
        Relaxed,
    );
    let quantum = (output.period as u64 * RATE as u64).div_ceil(output.rate as u64) as usize;
    m.output_quantum.store(quantum as u32, Relaxed);
    m.min_quantum.store(quantum as u32, Relaxed);
    m.max_quantum.store(quantum as u32, Relaxed);
    let mut bridge = Bridge::new();
    let mut resampler = Resampler::new(input.rate);
    let mut guard = crate::dsp::FeedbackGuard::new();
    let (mut power, mut peak, mut count) = (0f32, 0f32, 0usize);
    let mut started = false;
    let mut settled = false;
    let mut last_event = std::time::Instant::now();
    let mut first_packet = true;
    let mut pending_render: Option<std::time::Instant> = None;
    let render_period =
        std::time::Duration::from_secs_f64(output.period as f64 / output.rate as f64);
    input.client.Start().map_err(err)?;
    let handles = [input.event.0, output.event.0];
    // Fill only one negotiated render period, not the entire endpoint buffer.
    // Leave roughly one capture period available to bridge asynchronous clocks.
    let input_q = (input.period as u64 * RATE as u64).div_ceil(input.rate as u64) as usize;
    let target = input_q.max(quantum)
        + if output.exclusive {
            input_q + (quantum / 10).clamp(4, 48)
        } else {
            (quantum / 10).clamp(4, 48)
        };
    let limit = (target + input_q + quantum).min(RATE as usize / 5 - 1);
    while !stop.load(Relaxed) {
        let status = WaitForMultipleObjects(&handles, false, 100);
        if status == WAIT_FAILED {
            return Err("Error de espera WASAPI".into());
        }
        if status == WAIT_TIMEOUT {
            if last_event.elapsed().as_secs() >= 2 {
                return Err("Dispositivo WASAPI sin eventos".into());
            }
            continue;
        }
        last_event = std::time::Instant::now();
        let render_signal = status.0 == WAIT_OBJECT_0.0 + 1;
        // The event announces space for the *next* engine period. If
        // capture is fractionally later, keep this request pending until
        // its event arrives rather than immediately inserting silence.
        let deadline_missed = started
            && render_signal
            && pending_render.is_some_and(|t| t.elapsed() >= render_period.mul_f64(0.75));
        if deadline_missed {
            if !output.exclusive {
                m.underruns.fetch_add(1, Relaxed);
            }
            pending_render = None;
        }
        if started && render_signal && pending_render.is_none() {
            pending_render = Some(last_event);
        }
        let mut exclusive_ready = input.exclusive && status == WAIT_OBJECT_0;
        while if input.exclusive {
            std::mem::take(&mut exclusive_ready)
        } else {
            capture.GetNextPacketSize().map_err(err)? > 0
        } {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .map_err(err)?;
            if frames == 0 {
                break;
            }
            m.capture_packet_min
                .try_update(Relaxed, Relaxed, |n| {
                    Some(if n == 0 { frames } else { n.min(frames) })
                })
                .ok();
            m.capture_packet_max.fetch_max(frames, Relaxed);
            if frames > input.capacity {
                capture.ReleaseBuffer(frames).map_err(err)?;
                return Err("Paquete WASAPI inválido".into());
            }
            if !first_packet && flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                m.capture_discontinuities.fetch_add(1, Relaxed);
            }
            first_packet = false;
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            if !silent && data.is_null() {
                capture.ReleaseBuffer(frames).map_err(err)?;
                return Err("Paquete WASAPI sin datos".into());
            }
            let mut processed = 0u64;
            let mut dropped = 0u64;
            for i in 0..frames as usize {
                let sample = if silent {
                    0.
                } else {
                    let mut sum = 0.;
                    for c in 0..input.channels {
                        let index = i * input.channels + c;
                        let v = if input.pcm16 {
                            std::ptr::read_unaligned(data.cast::<i16>().add(index)) as f32 / 32768.
                        } else {
                            std::ptr::read_unaligned(data.cast::<f32>().add(index))
                        };
                        if v.is_finite() {
                            sum += v.clamp(-1., 1.);
                        }
                    }
                    sum / input.channels as f32
                };
                resampler.push(sample, |v| {
                    let v = guard.process(v);
                    if bridge.q.len() >= limit {
                        bridge.q.pop_front();
                        dropped += 1;
                    }
                    bridge.q.push_back(v);
                    processed += 1;
                    power += v * v;
                    peak = peak.max(v.abs());
                    count += 1;
                    if count == 2 * FRAME {
                        let rms = (power / count as f32).sqrt();
                        m.raw_rms.store(rms.to_bits(), Relaxed);
                        m.filtered_rms.store(rms.to_bits(), Relaxed);
                        let _ = visual.try_push((rms * 0.7 + peak * 0.3).clamp(0., 1.));
                        power = 0.;
                        peak = 0.;
                        count = 0;
                    }
                });
            }
            m.processed.fetch_add(processed, Relaxed);
            if dropped != 0 {
                if settled {
                    m.dropped.fetch_add(dropped, Relaxed);
                    m.capture_dropped.fetch_add(dropped, Relaxed);
                } else {
                    m.startup_trimmed.fetch_add(dropped, Relaxed);
                }
            }
            m.frames.fetch_add(frames as u64, Relaxed);
            capture.ReleaseBuffer(frames).map_err(err)?;
        }
        if !started && bridge.q.len() < target {
            continue;
        }
        if output.exclusive && started && !render_signal {
            continue;
        }
        let padding = if output.exclusive {
            0
        } else {
            output.client.GetCurrentPadding().map_err(err)?
        };
        m.endpoint_padding_us.store(
            (padding as u64 * 1_000_000 / output.rate as u64) as u32,
            Relaxed,
        );
        let frames = output
            .period
            .saturating_sub(padding)
            .min(output.capacity.saturating_sub(padding));
        if frames == 0 {
            pending_render = None;
            continue;
        }
        // The driver may block during Start while the capture endpoint continues
        // producing data. Rebase once at the first live render opportunity.
        if !started || !settled {
            let mut stale = 0;
            while bridge.q.len() > target {
                bridge.q.pop_front();
                stale += 1;
            }
            m.startup_trimmed.fetch_add(stale, Relaxed);
        }
        let drift =
            ((bridge.q.len() as f64 - target as f64) / target as f64 * 0.002).clamp(-0.002, 0.002);
        let nominal = RATE as f64 / output.rate as f64;
        // Independent hardware clocks can differ by a few samples per period.
        // Avoid consuming the last sample early solely due to rounding/drift;
        // never conceal a large deficit by stretching the signal.
        let available = (bridge.q.len() as f64 - bridge.phase).max(0.) / frames as f64;
        if started && !output.exclusive && available < nominal * 0.99 && !deadline_missed {
            continue;
        }
        m.output_queue.store(bridge.q.len() as u32, Relaxed);
        let step = (nominal * (1. + drift)).min(available.max(nominal * 0.99));
        let gain = f32::from_bits(m.gain.load(Relaxed));
        let ptr = render.GetBuffer(frames).map_err(err)?;
        if ptr.is_null() {
            render
                .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                .map_err(err)?;
            return Err("Salida WASAPI sin búfer".into());
        }
        let mut silence = 0u64;
        for i in 0..frames as usize {
            let v = match bridge.sample(step, gain) {
                Some(x) => x,
                None => {
                    silence += 1;
                    0.
                }
            };
            for c in 0..output.channels {
                if output.pcm16 {
                    std::ptr::write_unaligned(
                        ptr.cast::<i16>().add(i * output.channels + c),
                        (v * 32767.).round() as i16,
                    );
                } else {
                    std::ptr::write_unaligned(ptr.cast::<f32>().add(i * output.channels + c), v);
                }
            }
        }
        render.ReleaseBuffer(frames, 0).map_err(err)?;
        pending_render = None;
        if started {
            settled = true;
        }
        m.endpoint_padding_us.store(
            ((padding + frames) as u64 * 1_000_000 / output.rate as u64) as u32,
            Relaxed,
        );
        m.output_frames.fetch_add(frames as u64, Relaxed);
        m.output_silence.fetch_add(silence, Relaxed);
        if silence > 0 && !deadline_missed {
            m.underruns.fetch_add(1, Relaxed);
        }
        m.output_queue_after.store(bridge.q.len() as u32, Relaxed);
        if !started {
            output.client.Start().map_err(err)?;
            tx.send(Ok(output.rate)).map_err(|e| e.to_string())?;
            started = true;
        }
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn bridge_direct_and_bounded() {
    let mut b = Bridge::new();
    b.gain = 1.;
    b.q.extend([0.25, -0.5, 0.125]);
    assert_eq!(b.sample(1., 1.), Some(0.25));
    assert_eq!(b.sample(1., 1.), Some(-0.5));
    assert_eq!(b.sample(1., 1.), Some(0.125));
    assert_eq!(b.sample(1., 1.), None);
}

impl Native {
    pub fn start_remote(
        output: Option<String>,
        m: Arc<Metrics>,
        exclusive: bool,
    ) -> R<(Self, Arc<Metrics>, HeapProd<f32>, u32)> {
        let (producer, consumer) = HeapRb::<f32>::new((RATE / 12) as usize).split();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let s = stop.clone();
        let metrics = m.clone();
        let worker = thread::Builder::new()
            .name("karaoke-native-render".into())
            .spawn(move || {
                let result = unsafe {
                    run_remote(&s, &metrics, consumer, &tx, output.as_deref(), exclusive)
                };
                if let Err(e) = result {
                    let _ = tx.try_send(Err(e));
                    metrics.errors.fetch_add(1, Relaxed);
                }
            })
            .map_err(|e| e.to_string())?;
        let native = Self {
            stop,
            worker: Some(worker),
        };
        match rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(rate)) => Ok((native, m, producer, rate)),
            Ok(Err(e)) => Err(e),
            Err(e) => Err(e.to_string()),
        }
    }
}
unsafe fn run_remote(
    stop: &AtomicBool,
    m: &Metrics,
    mut q: HeapCons<f32>,
    tx: &mpsc::SyncSender<R<u32>>,
    name: Option<&str>,
    exclusive: bool,
) -> R<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED)
        .ok()
        .map_err(err)?;
    let _com = Com;
    let e: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
    let output = endpoint(&e, eRender, name, exclusive)?;
    let render: IAudioRenderClient = output.client.GetService().map_err(err)?;
    let mut task = 0;
    let priority = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task)
        .or_else(|_| AvSetMmThreadCharacteristicsW(w!("Audio"), &mut task))
        .ok()
        .map(Mmcss);
    let frames = output.period;
    let period_us = (frames as u64 * 1_000_000 / output.rate as u64) as u32;
    m.native_backend.store(1, Relaxed);
    m.exclusive_output.store(output.exclusive as u32, Relaxed);
    m.mmcss.store(priority.is_some() as u32, Relaxed);
    m.output_period_us.store(period_us, Relaxed);
    m.endpoint_latency_us.store(
        (output.client.GetStreamLatency().map_err(err)? / 10).max(0) as u32,
        Relaxed,
    );
    let step = RATE as f64 / output.rate as f64;
    let quantum = (frames as u64 * RATE as u64).div_ceil(output.rate as u64) as u32;
    m.output_quantum.store(quantum, Relaxed);
    m.min_quantum.store(quantum, Relaxed);
    m.max_quantum.store(quantum, Relaxed);
    let _ = render.GetBuffer(frames).map_err(err)?;
    render
        .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
        .map_err(err)?;
    output.client.Start().map_err(err)?;
    tx.send(Ok(output.rate)).map_err(|e| e.to_string())?;
    let mut gain = 0f32;
    let mut playing = false;
    let mut phase = 0f64;
    let mut previous = 0f32;
    let mut next = 0f32;
    let mut primed = false;
    let mut last = std::time::Instant::now();
    while !stop.load(Relaxed) {
        let status = WaitForMultipleObjects(&[output.event.0], false, 100);
        if status == WAIT_FAILED {
            return Err("Espera exclusiva falló".into());
        }
        if status == WAIT_TIMEOUT {
            if last.elapsed().as_secs() >= 2 {
                return Err("Salida exclusiva sin eventos".into());
            }
            continue;
        }
        last = std::time::Instant::now();
        let padding = if output.exclusive {
            0
        } else {
            output.client.GetCurrentPadding().map_err(err)?
        };
        let frames = output
            .period
            .saturating_sub(padding)
            .min(output.capacity.saturating_sub(padding));
        if frames == 0 {
            continue;
        }
        let mut dropped = 0;
        let target = (frames as u64 * RATE as u64).div_ceil(output.rate as u64) as usize + 2;
        let limit = crate::lan::render_queue_limit(
            quantum as usize,
            m.low_latency.load(Relaxed) != 0,
            output.exclusive,
        );
        while q.occupied_len() > limit {
            q.try_pop();
            dropped += 1;
        }
        m.output_queue.store(q.occupied_len() as u32, Relaxed);
        m.output_queue_max
            .fetch_max(q.occupied_len() as u32, Relaxed);
        m.dropped.fetch_add(dropped, Relaxed);
        m.render_trimmed.fetch_add(dropped, Relaxed);
        let ready = q.occupied_len() >= target;
        if !ready && playing {
            m.underruns.fetch_add(1, Relaxed);
        }
        if !ready {
            primed = false;
            phase = 0.;
        }
        playing = ready;
        let ptr = render.GetBuffer(frames).map_err(err)?;
        if ptr.is_null() {
            render
                .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)
                .map_err(err)?;
            return Err("Salida exclusiva sin datos".into());
        }
        let requested = f32::from_bits(m.gain.load(Relaxed));
        for i in 0..frames as usize {
            let sample = if ready {
                if !primed {
                    previous = q.try_pop().unwrap_or(0.);
                    next = q.try_pop().unwrap_or(previous);
                    primed = true;
                }
                let sample = previous + (next - previous) * phase as f32;
                phase += step;
                while phase >= 1. {
                    phase -= 1.;
                    previous = next;
                    next = q.try_pop().unwrap_or(previous);
                }
                sample
            } else {
                0.
            };
            gain += (requested - gain) * 0.004;
            let v = (sample * gain).clamp(-1., 1.);
            for c in 0..output.channels {
                if output.pcm16 {
                    std::ptr::write_unaligned(
                        ptr.cast::<i16>().add(i * output.channels + c),
                        (v * 32767.).round() as i16,
                    );
                } else {
                    std::ptr::write_unaligned(ptr.cast::<f32>().add(i * output.channels + c), v);
                }
            }
        }
        render.ReleaseBuffer(frames, 0).map_err(err)?;
        m.endpoint_padding_us.store(
            ((padding + frames) as u64 * 1_000_000 / output.rate as u64) as u32,
            Relaxed,
        );
        m.output_queue_after.store(q.occupied_len() as u32, Relaxed);
        m.wake_mixer();
        m.output_frames.fetch_add(frames as u64, Relaxed);
        if !ready {
            m.output_silence.fetch_add(frames as u64, Relaxed);
        }
    }
    Ok(())
}
