use crate::{
    audio::{Metrics, RemoteOutput},
    dsp::{LiveDsp, Resampler, FRAME},
};
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use rand::{rngs::OsRng, RngCore};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{protocol::WebSocketConfig, Message, WebSocket};
const MAX_PEERS: usize = 4;
const PORT: u16 = 43822;
const ORIGIN: &str = "https://krestosa.github.io";
const PAGE: &str = "https://krestosa.github.io/karaoke-mic/";
fn lan_address() -> Result<Ipv4Addr, String> {
    let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    s.connect("192.0.2.1:9").map_err(|e| e.to_string())?;
    match s.local_addr().map_err(|e| e.to_string())? {
        SocketAddr::V4(a) if a.ip().is_private() => Ok(*a.ip()),
        _ => Err("Conectá la PC a una red LAN privada.".into()),
    }
}
fn nonce(challenge: &[u8; 8], seq: u32) -> [u8; 12] {
    let mut n = [0; 12];
    n[..8].copy_from_slice(challenge);
    n[8..].copy_from_slice(&seq.to_be_bytes());
    n
}
fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).unwrap()
}
// Scoped Windows multimedia scheduling. Restored on thread exit.
struct RealtimeTiming {
    timer: bool,
    task: *mut std::ffi::c_void,
}
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}
#[link(name = "avrt")]
unsafe extern "system" {
    fn AvSetMmThreadCharacteristicsW(name: *const u16, index: *mut u32) -> *mut std::ffi::c_void;
    fn AvRevertMmThreadCharacteristics(handle: *mut std::ffi::c_void) -> i32;
}
impl RealtimeTiming {
    fn new() -> Self {
        unsafe {
            let timer = timeBeginPeriod(1) == 0;
            let name: [u16; 6] = [65, 117, 100, 105, 111, 0];
            let mut index = 0;
            let task = AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index);
            Self { timer, task }
        }
    }
}
impl Drop for RealtimeTiming {
    fn drop(&mut self) {
        unsafe {
            if !self.task.is_null() {
                AvRevertMmThreadCharacteristics(self.task);
            }
            if self.timer {
                timeEndPeriod(1);
            }
        }
    }
}

struct Packet {
    id: u64,
    seq: u32,
    rate: u32,
    samples: Vec<i16>,
    arrived: Instant,
}
pub struct Source {
    pub metrics: Metrics,
    pub customized: AtomicBool,
}
pub type Sources = Arc<Mutex<BTreeMap<u64, Arc<Source>>>>;
impl Source {
    fn new(m: &Metrics) -> Self {
        let metrics = Metrics::default();
        metrics.set_gain(0.2);
        metrics.noise.store(m.noise.load(Relaxed), Relaxed);
        metrics.threshold.store(m.threshold.load(Relaxed), Relaxed);
        Self {
            metrics,
            customized: AtomicBool::new(m.independent_sources.load(Relaxed) != 0),
        }
    }
}
struct Peer {
    id: u64,
    last: Instant,
    rate: u32,
    next: u32,
    started: bool,
    packets: BTreeMap<u32, Vec<i16>>,
    resample: Resampler,
    denoise: LiveDsp,
    misses: u8,
    last_sample: f32,
    discontinuity: bool,
    evicted: u64,
    target: usize,
    gap_ms: u32,
    recent_gap: u32,
    adjust_at: Instant,
    excess_ticks: u32,
    low_latency: bool,
    source: Option<Arc<Source>>,
}
impl Peer {
    fn new(p: &Packet) -> Self {
        Self {
            id: p.id,
            last: p.arrived,
            rate: p.rate,
            next: p.seq,
            started: false,
            packets: BTreeMap::new(),
            resample: Resampler::new(p.rate),
            denoise: LiveDsp::new(),
            misses: 0,
            last_sample: 0.0,
            discontinuity: true,
            evicted: 0,
            target: 4,
            gap_ms: 0,
            recent_gap: 0,
            adjust_at: p.arrived,
            excess_ticks: 0,
            low_latency: false,
            source: None,
        }
    }
    fn set_low_latency(&mut self, low: bool) {
        if self.low_latency != low {
            self.low_latency = low;
            self.target = if low { 2 } else { 4 };
            self.excess_ticks = 0;
        }
    }
    fn accept(&mut self, p: Packet) -> bool {
        if p.rate != self.rate || p.seq < self.next || self.packets.contains_key(&p.seq) {
            return false;
        }
        // Preserve short arrival bursts, but never accumulate an unbounded queue.
        let gap = p
            .arrived
            .saturating_duration_since(self.last)
            .as_millis()
            .min(1000) as u32;
        self.last = p.arrived;
        self.gap_ms = self.gap_ms.max(gap);
        self.recent_gap = self.recent_gap.max(gap);
        // A one-off Wi-Fi stall must not permanently increase the playout delay.
        if p.arrived.saturating_duration_since(self.adjust_at) >= Duration::from_secs(2) {
            let desired = ((self.recent_gap as usize + 9) / 10 + 1).clamp(3, 12);
            if desired < self.target {
                self.target -= 1;
            } else {
                self.target = desired;
            }
            self.recent_gap = gap;
            self.adjust_at = p.arrived;
        }
        if gap > 20 {
            self.target = self.target.max(((gap as usize + 9) / 10 + 1).clamp(3, 12));
        }
        if p.seq.saturating_sub(self.next) > 100 {
            self.evicted += self.packets.len() as u64;
            self.packets.clear();
            self.next = p.seq;
            self.started = false;
            self.discontinuity = true;
        }
        self.packets.insert(p.seq, p.samples);
        if self.low_latency {
            self.target = self.target.clamp(2, 3);
        }
        let cap = if self.low_latency {
            4
        } else {
            (self.target + 4).clamp(7, 16)
        };
        while self.packets.len() > cap {
            self.packets.pop_first();
            self.evicted += 1;
            self.discontinuity = true;
        }
        if self.discontinuity {
            if let Some((&first, _)) = self.packets.first_key_value() {
                self.next = self.next.max(first);
            }
        }
        true
    }
    fn tick(
        &mut self,
        strength: f32,
        threshold: f32,
        raw: &mut [f32; FRAME],
        filtered: &mut [f32; FRAME],
    ) -> Option<bool> {
        if self.low_latency {
            while self.packets.len() > 3 {
                self.packets.pop_first();
                self.evicted += 1;
                self.discontinuity = true;
            }
            if let Some((&first, _)) = self.packets.first_key_value() {
                if first > self.next && self.discontinuity {
                    self.next = first;
                }
            }
        }
        if !self.started {
            if self.packets.len() < self.target {
                return None;
            }
            if let Some((&first, _)) = self.packets.first_key_value() {
                self.next = first;
            }
            self.started = true;
            self.misses = 0;
        }
        // Trim sustained excess one block at a time, not transient bursts.
        if self.packets.len() > self.target + 1 {
            self.excess_ticks += 1;
        } else {
            self.excess_ticks = 0;
        }
        if self.excess_ticks >= 12 {
            if self.packets.remove(&self.next).is_some() {
                self.evicted += 1;
                self.next = self.next.saturating_add(1);
                self.discontinuity = true;
            }
            self.excess_ticks = 0;
        }
        let packet = self.packets.remove(&self.next);
        if packet.is_some() {
            self.misses = 0;
            self.next = self.next.saturating_add(1);
        } else if self.packets.is_empty() {
            self.misses += 1;
            if self.misses >= 1 {
                self.started = false;
                self.target = (self.target + 1).min(if self.low_latency { 3 } else { 12 });
                self.misses = 0;
            }
        } else {
            self.next = self.next.saturating_add(1);
        }
        let mut k = 0usize;
        let previous = self.last_sample;
        let missing = packet.is_none();
        let crossfade = self.discontinuity;
        self.discontinuity = missing;
        for n in 0..self.rate as usize / 100 {
            let s = packet
                .as_ref()
                .map(|v| {
                    let x = v[n] as f32 / 32768.;
                    // Short crossfade at a discontinuity; never replay a stale block.
                    if crossfade && n < 32 {
                        previous + (x - previous) * (n + 1) as f32 / 32.
                    } else {
                        x
                    }
                })
                .unwrap_or_else(|| previous * (1.0 - (n as f32 / 64.0)).max(0.0));
            self.last_sample = s;
            self.resample.push(s, |x| {
                self.denoise.gated(x, strength, threshold, |a, b| {
                    if k < FRAME {
                        raw[k] += a;
                        filtered[k] += b;
                        k += 1;
                    }
                });
            });
        }
        Some(!missing)
    }
}

fn network(
    rx: Receiver<Packet>,
    stop: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
    m: Arc<Metrics>,
    mut out: HeapProducer<f32>,
    mut history: HeapProducer<f32>,
    sources: Sources,
) {
    let _timing = RealtimeTiming::new();
    let mut peers: Vec<Peer> = Vec::new();

    let mut rms_raw = 0.0;
    let mut rms_filtered = 0.0;
    let mut peak = 0.0f32;
    let mut n = 0;
    while !stop.load(Relaxed) {
        for _ in 0..64 {
            let p = match rx.try_recv() {
                Ok(p) => p,
                Err(_) => break,
            };
            if p.arrived.elapsed() > Duration::from_millis(100) {
                m.late.fetch_add(1, Relaxed);
                continue;
            }
            let peer = if let Some(i) = peers.iter().position(|s| s.id == p.id) {
                &mut peers[i]
            } else {
                if peers.len() >= MAX_PEERS {
                    continue;
                }
                let mut peer = Peer::new(&p);
                let source = Arc::new(Source::new(&m));
                if let Ok(mut map) = sources.lock() {
                    map.insert(p.id, source.clone());
                }
                peer.source = Some(source);
                peers.push(peer);
                peers.last_mut().unwrap()
            };
            peer.set_low_latency(m.low_latency.load(Relaxed) != 0);
            if peer.accept(p) {
                m.received.fetch_add(1, Relaxed);
                m.late.fetch_add(std::mem::take(&mut peer.evicted), Relaxed);
                m.arrival_gap_ms.fetch_max(peer.gap_ms, Relaxed);
            } else {
                m.late.fetch_add(1, Relaxed);
            }
        }
        let now = Instant::now();
        peers.retain(|p| {
            let keep = now.saturating_duration_since(p.last) < Duration::from_secs(2);
            if !keep {
                if let Ok(mut map) = sources.lock() {
                    map.remove(&p.id);
                }
            }
            keep
        });
        count.store(peers.len(), Relaxed);
        // Drive production from the WASAPI consumption clock, not an independent
        // wall timer. Keep one callback plus half a block ready; never free-run.
        let quantum = m.output_quantum.load(Relaxed) as usize;
        let desired = (quantum + FRAME / 2).max(FRAME * 3 / 2).min(FRAME * 5);
        if out.len() < desired {
            let strength = f32::from_bits(m.noise.load(Relaxed)).clamp(0., 1.);
            let mut raw = [0.0; FRAME];
            let mut filtered = [0.0; FRAME];
            let threshold = f32::from_bits(m.threshold.load(Relaxed));
            let mut gate_raw = 0.0f32;
            let mut gate_out = 0.0f32;
            let mut gate_open = false;
            let mut active = 0usize;
            for p in &mut peers {
                p.set_low_latency(m.low_latency.load(Relaxed) != 0);
                let source = p.source.clone();
                let controls = source.as_ref().filter(|s| s.customized.load(Relaxed));
                let strength =
                    controls.map_or(strength, |s| f32::from_bits(s.metrics.noise.load(Relaxed)));
                let threshold = controls.map_or(threshold, |s| {
                    f32::from_bits(s.metrics.threshold.load(Relaxed))
                });
                let gain = controls.map_or(1., |s| f32::from_bits(s.metrics.gain.load(Relaxed)));
                let mut a_frame = [0.; FRAME];
                let mut b_frame = [0.; FRAME];
                if let Some(valid) = p.tick(strength, threshold, &mut a_frame, &mut b_frame) {
                    for i in 0..FRAME {
                        raw[i] += a_frame[i];
                        filtered[i] += b_frame[i] * gain;
                    }
                    active += 1;
                    let (a, b, open) = p.denoise.gate_levels();
                    if let Some(s) = source.as_ref() {
                        s.metrics.gate_input.store(a.to_bits(), Relaxed);
                        s.metrics.gate_output.store(b.to_bits(), Relaxed);
                        s.metrics.filtered_rms.store((b * gain).to_bits(), Relaxed);
                        s.metrics.gate_open.store(open as u32, Relaxed);
                    }
                    gate_raw = gate_raw.max(a);
                    gate_out = gate_out.max(b);
                    gate_open |= open;
                    m.late.fetch_add(std::mem::take(&mut p.evicted), Relaxed);
                    if !valid {
                        m.missing.fetch_add(1, Relaxed);
                    } else {
                        m.played.fetch_add(1, Relaxed);
                    }
                } else if let Some(s) = source.as_ref() {
                    s.metrics.gate_input.store(0, Relaxed);
                    s.metrics.gate_output.store(0, Relaxed);
                    s.metrics.filtered_rms.store(0, Relaxed);
                    s.metrics.gate_open.store(0, Relaxed);
                }
            }
            m.gate_input.store(gate_raw.to_bits(), Relaxed);
            m.gate_output.store(gate_out.to_bits(), Relaxed);
            m.gate_open.store(gate_open as u32, Relaxed);
            m.jitter_frames.store(
                peers
                    .iter()
                    .map(|p| p.packets.len() as u32)
                    .max()
                    .unwrap_or(0),
                Relaxed,
            );
            let mix = 1.0 / (active.max(1) as f32).sqrt();
            let mut dropped = 0;
            for i in 0..FRAME {
                let a = (raw[i] * mix).clamp(-1., 1.);
                let b = (filtered[i] * mix).clamp(-1., 1.);
                rms_raw += a * a;
                rms_filtered += b * b;
                peak = peak.max(b.abs());
                n += 1;
                if out.push(b).is_err() {
                    dropped += 1;
                }
            }
            m.dropped.fetch_add(dropped, Relaxed);
            m.frames.fetch_add(FRAME as u64, Relaxed);
            m.processed.fetch_add(FRAME as u64, Relaxed);
            if n >= 2 * FRAME {
                let rms = (rms_filtered / n as f32).sqrt();
                m.raw_rms
                    .store((rms_raw / n as f32).sqrt().to_bits(), Relaxed);
                m.filtered_rms.store(rms.to_bits(), Relaxed);
                let _ = history.push((rms * 0.7 + peak * 0.3).clamp(0., 1.));
                rms_raw = 0.;
                rms_filtered = 0.;
                peak = 0.;
                n = 0;
            }
        } else {
            thread::sleep(Duration::from_millis(1));
        }
    }
    count.store(0, Relaxed);
}

struct Slot(Arc<AtomicUsize>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}
fn slot(count: &Arc<AtomicUsize>, limit: usize) -> Option<Slot> {
    count
        .try_update(Relaxed, Relaxed, |n| (n < limit).then_some(n + 1))
        .ok()?;
    Some(Slot(count.clone()))
}
#[derive(Clone)]
struct Shared {
    stop: Arc<AtomicBool>,
    key: [u8; 32],
    tx: SyncSender<Packet>,
    active: Arc<AtomicUsize>,
    ids: Arc<AtomicU64>,
    metrics: Arc<Metrics>,
}
fn open(c: &Aes256Gcm, challenge: &[u8; 8], seq: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    c.decrypt(Nonce::from_slice(&nonce(challenge, seq)), bytes)
        .ok()
}
fn ws_audio(mut ws: WebSocket<TcpStream>, state: &Shared) {
    let c = cipher(&state.key);
    let mut challenge = [0; 8];
    OsRng.fill_bytes(&mut challenge);
    if ws.send(Message::text(hex::encode(challenge))).is_err() {
        return;
    }
    let Ok(Message::Binary(auth)) = ws.read() else {
        return;
    };
    if auth.len() != 16 || open(&c, &challenge, u32::MAX, &auth).as_deref() != Some(&[]) {
        let _ = ws.send(Message::text("QR inválido o vencido"));
        return;
    }
    let Some(_slot) = slot(&state.active, MAX_PEERS) else {
        let _ = ws.send(Message::text("Hay cuatro micrófonos conectados"));
        return;
    };
    let id = state.ids.fetch_add(1, Relaxed);
    if ws.send(Message::text("ok")).is_err() {
        return;
    }
    let mut last = None;
    let mut ack = Instant::now();
    let mut budget = Instant::now();
    let mut frames = 0;
    while !state.stop.load(Relaxed) {
        match ws.read() {
            Ok(Message::Binary(bytes)) if bytes.len() == 980 => {
                let seq = u32::from_be_bytes(bytes[..4].try_into().unwrap());
                if seq == u32::MAX || last.is_some_and(|n| seq <= n) {
                    continue;
                }
                let Some(pcm) = open(&c, &challenge, seq, &bytes[4..]) else {
                    break;
                };
                if pcm.len() != 960 {
                    break;
                }
                last = Some(seq);
                if budget.elapsed() >= Duration::from_secs(1) {
                    budget = Instant::now();
                    frames = 0;
                }
                frames += 1;
                if frames > 160 {
                    break;
                }
                let samples = pcm
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]))
                    .collect();
                if state
                    .tx
                    .try_send(Packet {
                        id,
                        seq,
                        rate: 48000,
                        samples,
                        arrived: Instant::now(),
                    })
                    .is_err()
                {
                    state.metrics.late.fetch_add(1, Relaxed);
                }
                if ack.elapsed() > Duration::from_millis(100) {
                    let m = &state.metrics;
                    let report = format!(
                        "ack:{seq}:{}:{}:{}:{}:{}",
                        m.jitter_frames.load(Relaxed) * 10,
                        m.output_queue.load(Relaxed) * 1000 / 48000,
                        m.missing.load(Relaxed),
                        m.received.load(Relaxed),
                        m.late.load(Relaxed)
                    );
                    if ws.send(Message::text(report)).is_err() {
                        break;
                    }
                    ack = Instant::now();
                }
            }
            Ok(Message::Ping(_)) => {
                let _ = ws.flush();
            }
            Ok(Message::Pong(_)) => {}
            _ => break,
        }
    }
    let _ = ws.close(None);
}
fn serve(stream: TcpStream, state: Shared) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let config = WebSocketConfig::default()
        .max_message_size(Some(4096))
        .max_frame_size(Some(4096))
        .max_write_buffer_size(65536)
        .write_buffer_size(0);
    let callback = |request: &tungstenite::handshake::server::Request,
                    response: tungstenite::handshake::server::Response| {
        if request.uri().path() == "/audio"
            && request
                .headers()
                .get("Origin")
                .and_then(|v| v.to_str().ok())
                == Some(ORIGIN)
        {
            Ok(response)
        } else {
            Err(tungstenite::http::Response::builder()
                .status(403)
                .body(Some("Origin no autorizado".into()))
                .unwrap())
        }
    };
    if let Ok(ws) = tungstenite::accept_hdr_with_config(stream, callback, Some(config)) {
        ws_audio(ws, &state);
    }
}
pub struct Lan {
    pub output: RemoteOutput,
    pub history: HeapConsumer<f32>,
    pub url: String,
    pub peers: Arc<AtomicUsize>,
    pub sources: Sources,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
}
impl Lan {
    pub fn start(
        output: Option<&cpal::Device>,
        gain: f32,
        noise: f32,
        threshold: f32,
    ) -> Result<Self, String> {
        Self::bind(lan_address()?, PORT, output, gain, noise, threshold)
    }
    fn bind(
        ip: Ipv4Addr,
        port: u16,
        output: Option<&cpal::Device>,
        gain: f32,
        noise: f32,
        threshold: f32,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(ip, port))
            .map_err(|e| format!("Servidor LAN: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let (output, p) = RemoteOutput::start(output, gain, noise, threshold)?;
        let (visual, history) = HeapRb::new(512).split();
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        let url = format!("{PAGE}#host={ip}:{port}&key={}", hex::encode(key));
        let stop = Arc::new(AtomicBool::new(false));
        let peers = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel(64);
        let (s, c, m) = (stop.clone(), peers.clone(), output.metrics.clone());
        let sources: Sources = Arc::new(Mutex::new(BTreeMap::new()));
        let registry = sources.clone();
        let worker = thread::spawn(move || network(rx, s, c, m, p, visual, registry));
        let state = Shared {
            stop: stop.clone(),
            key,
            tx,
            active: Arc::new(AtomicUsize::new(0)),
            ids: Arc::new(AtomicU64::new(1)),
            metrics: output.metrics.clone(),
        };
        let server = thread::spawn(move || {
            let connections = Arc::new(AtomicUsize::new(0));
            let mut jobs: Vec<(TcpStream, JoinHandle<()>)> = Vec::new();
            while !state.stop.load(Relaxed) {
                jobs.retain(|(_, j)| !j.is_finished());
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Some(guard) = slot(&connections, 16) {
                            let state = state.clone();
                            if let Ok(handle) = stream.try_clone() {
                                jobs.push((
                                    handle,
                                    thread::spawn(move || {
                                        let _guard = guard;
                                        serve(stream, state);
                                    }),
                                ));
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(_) => break,
                }
            }
            drop(listener);
            for (socket, _) in &jobs {
                let _ = socket.shutdown(Shutdown::Both);
            }
            for (_, job) in jobs {
                let _ = job.join();
            }
        });
        Ok(Self {
            output,
            history,
            url,
            peers,
            sources,
            stop,
            worker: Some(worker),
            server: Some(server),
        })
    }
}
impl Drop for Lan {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Some(w) = self.server.take() {
            let _ = w.join();
        }
    }
}
fn encrypt(c: &Aes256Gcm, n: &[u8; 8], seq: u32, pcm: &[u8]) -> Vec<u8> {
    c.encrypt(Nonce::from_slice(&nonce(n, seq)), pcm).unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_audio() {
        let c = cipher(&[1; 32]);
        let n = [2; 8];
        let mut p = encrypt(&c, &n, 1, &[5; 960]);
        assert_eq!(open(&c, &n, 1, &p).unwrap(), vec![5; 960]);
        assert!(open(&c, &n, 2, &p).is_none());
        p[0] ^= 1;
        assert!(open(&c, &n, 1, &p).is_none());
    }
    #[test]
    fn bounded_backlog_keeps_newest() {
        let mk = |seq| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![seq as i16; FRAME],
            arrived: Instant::now(),
        };
        let mut p = Peer::new(&mk(0));
        for seq in 0..100 {
            assert!(p.accept(mk(seq)));
            assert!(p.packets.len() <= 16);
        }
        assert_eq!(p.packets.last_key_value().unwrap().0, &99);
        assert!(p.packets.first_key_value().unwrap().0 >= &84);
        assert!(p.evicted >= 84);
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(0., 0., &mut a, &mut b), Some(true));
        assert!(p.next >= 85);
        assert!(!p.accept(mk(1)));
    }
    #[test]
    fn low_latency_keeps_at_most_four_queued_blocks() {
        let now = Instant::now();
        let mk = |seq| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![2000; FRAME],
            arrived: now + Duration::from_millis(seq as u64 * 50),
        };
        let mut p = Peer::new(&mk(0));
        p.set_low_latency(true);
        for i in 0..100 {
            assert!(p.accept(mk(i)));
            assert!(p.packets.len() <= 4);
            assert!(p.target <= 3);
        }
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(0., 0., &mut a, &mut b), Some(true));
        assert!(p.packets.len() <= 2);
    }
    #[test]
    fn jitter_recovers_after_transient_stall() {
        let now = Instant::now();
        let mk = |seq, ms| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![2000; FRAME],
            arrived: now + Duration::from_millis(ms),
        };
        let mut p = Peer::new(&mk(0, 0));
        assert!(p.accept(mk(0, 0)));
        assert!(p.accept(mk(1, 100)));
        assert!(p.target >= 10);
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        for i in 2..1700u32 {
            p.accept(mk(i, 100 + i as u64 * 10));
            p.tick(0., 0., &mut a, &mut b);
        }
        assert!(p.target <= 5, "target={}", p.target);
    }
    #[test]
    fn jitter_rejects_replay() {
        let mk = |seq| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![2000; 480],
            arrived: Instant::now(),
        };
        let mut p = Peer::new(&mk(0));
        p.target = 2;
        assert!(p.accept(mk(0)));
        assert!(!p.accept(mk(0)));
        assert!(p.accept(mk(2)));
        assert!(p.accept(mk(1)));
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(0., 0., &mut a, &mut b), Some(true));
        assert!(!p.accept(mk(0)));
    }
}
pub fn loopback_test() -> Result<(), String> {
    let mut lan = Lan::bind(Ipv4Addr::LOCALHOST, 0, None, 0., 0., 0.)?;
    let (_, fragment) = lan.url.split_once('#').ok_or("URL")?;
    let (host, key) = fragment
        .strip_prefix("host=")
        .ok_or("URL")?
        .split_once("&key=")
        .ok_or("URL")?;
    let key: [u8; 32] = hex::decode(key)
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "key")?;
    use tungstenite::client::IntoClientRequest;
    let c = cipher(&key);
    let mut sockets = Vec::new();
    for i in 0..6 {
        let mut req = format!("ws://{host}/audio")
            .into_client_request()
            .map_err(|e| e.to_string())?;
        req.headers_mut().insert("Origin", ORIGIN.parse().unwrap());
        let (mut ws, _) = tungstenite::connect(req).map_err(|e| e.to_string())?;
        let challenge: [u8; 8] = hex::decode(
            ws.read()
                .map_err(|e| e.to_string())?
                .into_text()
                .map_err(|e| e.to_string())?
                .as_str(),
        )
        .map_err(|e| e.to_string())?
        .try_into()
        .map_err(|_| "challenge")?;
        let auth = if i == 0 {
            vec![0; 16]
        } else {
            encrypt(&c, &challenge, u32::MAX, &[])
        };
        ws.send(Message::binary(auth)).map_err(|e| e.to_string())?;
        let r = ws.read().map_err(|e| e.to_string())?;
        if i == 0 || i == 5 {
            if r == Message::text("ok") {
                return Err("invalid key or fifth client accepted".into());
            }
            continue;
        }
        if r != Message::text("ok") {
            return Err("valid auth rejected".into());
        }
        sockets.push((ws, challenge));
    }
    for seq in 0u32..60 {
        for (ws, n) in &mut sockets {
            let mut msg = seq.to_be_bytes().to_vec();
            msg.extend(encrypt(&c, n, seq, &[5; 960]));
            ws.send(Message::binary(msg)).map_err(|e| e.to_string())?;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut max = 0.0f32;
    while let Some(v) = lan.history.pop() {
        max = max.max(v);
    }
    let count = lan.peers.load(Relaxed);
    let errors = lan.output.metrics.errors.load(Relaxed);
    let frames = lan.output.metrics.processed.load(Relaxed);
    if count != 4 || errors != 0 || max == 0. {
        return Err(format!("peers={count} errors={errors} max={max}"));
    }
    // Test threshold through the actual LAN mixing path, not only the DSP unit.
    for (threshold, expected_open) in [(0.2f32, false), (0.001f32, true)] {
        lan.output
            .metrics
            .threshold
            .store(threshold.to_bits(), Relaxed);
        let first: u32 = if expected_open { 100 } else { 60 };
        for seq in first..first + 40 {
            for (ws, n) in &mut sockets {
                let mut msg = seq.to_be_bytes().to_vec();
                msg.extend(encrypt(&c, n, seq, &[5; 960]));
                ws.send(Message::binary(msg)).map_err(|e| e.to_string())?;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let gate_input = f32::from_bits(lan.output.metrics.gate_input.load(Relaxed));
        let gate_out = f32::from_bits(lan.output.metrics.gate_output.load(Relaxed));
        let gate_open = lan.output.metrics.gate_open.load(Relaxed) != 0;
        if gate_input <= 0.
            || gate_open != expected_open
            || (!expected_open && gate_out != 0.)
            || (expected_open && gate_out <= 0.)
        {
            return Err(format!(
                "LAN gate threshold={threshold} input={gate_input} out={gate_out} open={gate_open}"
            ));
        }
        println!(
            "LAN_GATE threshold={threshold} input={gate_input} output={gate_out} open={gate_open}"
        );
    }
    // Distinct per-source controls: one source gated, one source at 0 volume,
    // one source bypassed. Confirm actual independently computed levels.
    {
        let map = lan.sources.lock().unwrap();
        if map.len() != 4 {
            return Err("source registry mismatch".into());
        }
        for (index, source) in map.values().enumerate() {
            let m = &source.metrics;
            m.set_gain(if index == 1 { 0. } else { 0.5 });
            m.noise.store(0f32.to_bits(), Relaxed);
            m.threshold.store(
                (if index == 0 { 0.2f32 } else { 0.001f32 }).to_bits(),
                Relaxed,
            );
            source.customized.store(true, Relaxed);
        }
    }
    for seq in 140u32..180 {
        for (ws, n) in &mut sockets {
            let mut msg = seq.to_be_bytes().to_vec();
            msg.extend(encrypt(&c, n, seq, &[5; 960]));
            ws.send(Message::binary(msg)).map_err(|e| e.to_string())?;
        }
        thread::sleep(Duration::from_millis(10));
    }
    {
        let map = lan.sources.lock().unwrap();
        for (index, source) in map.values().enumerate() {
            let m = &source.metrics;
            let a = f32::from_bits(m.gate_input.load(Relaxed));
            let b = f32::from_bits(m.gate_output.load(Relaxed));
            let post = f32::from_bits(m.filtered_rms.load(Relaxed));
            if a <= 0.
                || (index == 0 && b != 0.)
                || (index != 0 && b <= 0.)
                || (index <= 1 && post != 0.)
                || (index >= 2 && (post - b * 0.5).abs() > 1e-6)
            {
                return Err(format!("source {index}: raw={a} filtered={b}"));
            }
        }
    }
    println!("Independent source controls: verified for four sources");
    let host = host.to_owned();
    drop(lan);
    if TcpStream::connect(host).is_ok() {
        return Err("listener open".into());
    }
    println!("WS=ok AES-GCM=ok auth=ok peers={count} frames={frames} errors={errors} closed=ok");
    Ok(())
}
pub fn browser_test_server(low_latency: bool) -> Result<(), String> {
    let lan = Lan::start(None, 0.0, 0.0, 0.)?;
    lan.output
        .metrics
        .low_latency
        .store(low_latency as u32, Relaxed);
    println!("URL={}", lan.url);
    use std::io::Write;
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    println!(
        "PEERS={} FRAMES={} FILTERED={} ERRORS={} RECEIVED={} MISSING={} LATE={} UNDERRUNS={} DROPPED={} JITTER_MS={} OUTPUT_MS={} PLAYED={} GAP_MAX_MS={}",
        lan.peers.load(Relaxed),
        lan.output.metrics.processed.load(Relaxed),
        f32::from_bits(lan.output.metrics.filtered_rms.load(Relaxed)),
        lan.output.metrics.errors.load(Relaxed),
        lan.output.metrics.received.load(Relaxed),lan.output.metrics.missing.load(Relaxed),lan.output.metrics.late.load(Relaxed),lan.output.metrics.underruns.load(Relaxed),lan.output.metrics.dropped.load(Relaxed),lan.output.metrics.jitter_frames.load(Relaxed)*10,lan.output.metrics.output_queue.load(Relaxed)*1000/48000,lan.output.metrics.played.load(Relaxed),lan.output.metrics.arrival_gap_ms.load(Relaxed)
    );
    Ok(())
}
