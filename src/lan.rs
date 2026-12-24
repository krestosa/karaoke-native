use crate::{
    audio::{Metrics, RemoteOutput},
    dsp::Resampler,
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
const FRAME: usize = 240;
pub const FRAME_MS: u32 = 5;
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
            misses: 0,
            last_sample: 0.0,
            discontinuity: true,
            evicted: 0,
            target: 6,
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
            self.target = if low { 2 } else { 6 };
            self.excess_ticks = 0;
        }
    }
    fn accept(&mut self, p: Packet) -> bool {
        if p.rate != self.rate
            || p.samples.len() != FRAME
            || p.seq < self.next
            || self.packets.contains_key(&p.seq)
        {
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
            let desired = ((self.recent_gap as usize).div_ceil(FRAME_MS as usize) + 1).clamp(2, 24);
            if desired < self.target {
                self.target = desired.max(self.target.div_ceil(2));
            } else {
                self.target = desired;
            }
            self.recent_gap = gap;
            self.adjust_at = p.arrived;
        }
        if gap > 2 * FRAME_MS {
            self.target = self
                .target
                .max(((gap as usize).div_ceil(FRAME_MS as usize) + 1).clamp(2, 24));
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
            self.target = self.target.clamp(2, 4);
        }
        let cap = if self.low_latency {
            self.target + 4
        } else {
            (self.target + 4).clamp(7, 28)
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
    fn tick(&mut self, raw: &mut [f32; FRAME], filtered: &mut [f32; FRAME]) -> Option<bool> {
        if self.low_latency {
            while self.packets.len() > self.target + 4 {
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
                self.target = (self.target + 1).min(if self.low_latency { 4 } else { 24 });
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
        for n in 0..FRAME {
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
                if k < FRAME {
                    raw[k] += x;
                    filtered[k] += x;
                    k += 1;
                }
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
            if p.arrived.elapsed()
                > Duration::from_millis(if m.low_latency.load(Relaxed) != 0 {
                    30
                } else {
                    100
                })
            {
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
        let desired = if m.low_latency.load(Relaxed) != 0 {
            (quantum.max(FRAME * 2) + 48).min(FRAME * 8)
        } else {
            (quantum + FRAME).max(FRAME * 3).min(FRAME * 10)
        };
        if out.len() < desired {
            let mut raw = [0.0; FRAME];
            let mut filtered = [0.0; FRAME];
            let mut active = 0usize;
            for p in &mut peers {
                p.set_low_latency(m.low_latency.load(Relaxed) != 0);
                let source = p.source.clone();
                let controls = source.as_ref().filter(|s| s.customized.load(Relaxed));
                let gain = controls.map_or(1., |s| f32::from_bits(s.metrics.gain.load(Relaxed)));
                let mut a_frame = [0.; FRAME];
                let mut b_frame = [0.; FRAME];
                if let Some(valid) = p.tick(&mut a_frame, &mut b_frame) {
                    for i in 0..FRAME {
                        raw[i] += a_frame[i];
                        filtered[i] += b_frame[i] * gain;
                    }
                    active += 1;
                    if let Some(s) = source.as_ref() {
                        let level =
                            (a_frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
                        s.metrics.raw_rms.store(level.to_bits(), Relaxed);
                        s.metrics
                            .filtered_rms
                            .store((level * gain).to_bits(), Relaxed);
                    }
                    m.late.fetch_add(std::mem::take(&mut p.evicted), Relaxed);
                    if !valid {
                        m.missing.fetch_add(1, Relaxed);
                    } else {
                        m.played.fetch_add(1, Relaxed);
                    }
                } else if let Some(s) = source.as_ref() {
                    s.metrics.raw_rms.store(0, Relaxed);
                    s.metrics.filtered_rms.store(0, Relaxed);
                }
            }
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
            if n >= 4 * FRAME {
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
// Native clients use authenticated UDP datagrams; no web page, TCP
// retransmission or Internet service is involved. The receiver issues a
// fresh challenge, preventing a replay from creating a new session.
struct UdpPeer {
    challenge: [u8; 8],
    hello: [u8; 8],
    seen: Instant,
    slot: Option<Slot>,
    id: u64,
    last: Option<u32>,
    budget: Instant,
    samples: usize,
    ack: Instant,
}
fn native_udp(socket: UdpSocket, state: Shared) {
    let _timing = RealtimeTiming::new();
    let c = cipher(&state.key);
    let mut peers: BTreeMap<SocketAddr, UdpPeer> = BTreeMap::new();
    let mut buf = [0u8; 1024];
    while !state.stop.load(Relaxed) {
        let now = Instant::now();
        peers.retain(|_, p| now.saturating_duration_since(p.seen) < Duration::from_secs(2));
        let (n, addr) = match socket.recv_from(&mut buf) {
            Ok(v) => v,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(_) => break,
        };
        let now = Instant::now();
        if !matches!(addr.ip(),std::net::IpAddr::V4(ip) if ip.is_private()||ip.is_loopback()) {
            continue;
        }
        if n == 12 && &buf[..4] == b"KMH2" {
            let hello: [u8; 8] = buf[4..12].try_into().unwrap();
            if !peers.contains_key(&addr) && peers.len() >= 16 {
                continue;
            }
            if peers
                .get(&addr)
                .is_some_and(|p| p.slot.is_some() || p.hello != hello)
            {
                continue;
            }
            let p = peers.entry(addr).or_insert_with(|| {
                let mut challenge = [0; 8];
                OsRng.fill_bytes(&mut challenge);
                UdpPeer {
                    challenge,
                    hello,
                    seen: now,
                    slot: None,
                    id: 0,
                    last: None,
                    budget: now,
                    samples: 0,
                    ack: now,
                }
            });
            let mut reply = [0u8; 20];
            reply[..4].copy_from_slice(b"KMC2");
            reply[4..12].copy_from_slice(&hello);
            reply[12..].copy_from_slice(&p.challenge);
            let _ = socket.send_to(&reply, addr);
            continue;
        }
        let Some(p) = peers.get_mut(&addr) else {
            continue;
        };
        if n < 12 || buf[4..12] != p.challenge {
            continue;
        }
        if n == 28 && &buf[..4] == b"KMA2" {
            if open(&c, &p.challenge, u32::MAX, &buf[12..n]).as_deref() != Some(&[]) {
                continue;
            }
            if p.slot.is_none() {
                let Some(guard) = slot(&state.active, MAX_PEERS) else {
                    continue;
                };
                p.slot = Some(guard);
                p.id = state.ids.fetch_add(1, Relaxed);
            }
            p.seen = now;
            let mut reply = b"KMO2".to_vec();
            reply.extend(p.challenge);
            reply.extend(encrypt(&c, &p.challenge, u32::MAX - 1, &[]));
            let _ = socket.send_to(&reply, addr);
            continue;
        }
        if n != 16 + FRAME * 2 + 16 || &buf[..4] != b"KMD2" || p.slot.is_none() {
            continue;
        }
        let seq = u32::from_be_bytes(buf[12..16].try_into().unwrap());
        if seq >= 0x7fff_fffe || p.last.is_some_and(|s| seq <= s) {
            continue;
        }
        let Some(pcm) = open(&c, &p.challenge, seq, &buf[16..n]) else {
            continue;
        };
        if pcm.len() != FRAME * 2 {
            continue;
        }
        p.last = Some(seq);
        p.seen = now;
        if now.saturating_duration_since(p.budget) >= Duration::from_secs(1) {
            p.budget = now;
            p.samples = 0;
        }
        p.samples += FRAME;
        if p.samples > 76800 {
            continue;
        }
        let samples = pcm
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        if state
            .tx
            .try_send(Packet {
                id: p.id,
                seq,
                rate: 48000,
                samples,
                arrived: now,
            })
            .is_err()
        {
            state.metrics.late.fetch_add(1, Relaxed);
        }
        if now.saturating_duration_since(p.ack) >= Duration::from_millis(100) {
            let mut reply = b"KMF2".to_vec();
            reply.extend(p.challenge);
            reply.extend(seq.to_be_bytes());
            reply.extend(encrypt(&c, &p.challenge, seq | 0x8000_0000, &[]));
            let _ = socket.send_to(&reply, addr);
            p.ack = now;
        }
    }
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
    let mut wire_size = None;
    while !state.stop.load(Relaxed) {
        match ws.read() {
            Ok(Message::Binary(bytes)) if bytes.len() == 980 || bytes.len() == 500 => {
                let seq = u32::from_be_bytes(bytes[..4].try_into().unwrap());
                if seq == u32::MAX || last.is_some_and(|n| seq <= n) {
                    continue;
                }
                let Some(pcm) = open(&c, &challenge, seq, &bytes[4..]) else {
                    break;
                };
                if !matches!(pcm.len(), 480 | 960) || wire_size.is_some_and(|n| n != pcm.len()) {
                    break;
                }
                wire_size = Some(pcm.len());
                last = Some(seq);
                if budget.elapsed() >= Duration::from_secs(1) {
                    budget = Instant::now();
                    frames = 0;
                }
                frames += pcm.len() / 2;
                if frames > 76800 {
                    break;
                }
                // Old clients send 10 ms. Normalize both formats to 5 ms
                // independently of the authenticated on-wire sequence.
                let blocks = pcm.len() / (FRAME * 2);
                let Some(base) = seq.checked_mul(blocks as u32) else {
                    break;
                };
                if base.checked_add(blocks as u32 - 1).is_none() {
                    break;
                }
                let arrived = Instant::now();
                for (index, chunk) in pcm.chunks_exact(FRAME * 2).enumerate() {
                    let samples = chunk
                        .chunks_exact(2)
                        .map(|b| i16::from_le_bytes([b[0], b[1]]))
                        .collect();
                    if state
                        .tx
                        .try_send(Packet {
                            id,
                            seq: base + index as u32,
                            rate: 48000,
                            samples,
                            arrived,
                        })
                        .is_err()
                    {
                        state.metrics.late.fetch_add(1, Relaxed);
                    }
                }
                if ack.elapsed() > Duration::from_millis(100) {
                    let m = &state.metrics;
                    let report = format!(
                        "ack:{seq}:{}:{}:{}:{}:{}",
                        m.jitter_frames.load(Relaxed) * FRAME_MS,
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
    web_url: String,
    pub peers: Arc<AtomicUsize>,
    pub sources: Sources,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
    udp: Option<JoinHandle<()>>,
}
impl Lan {
    pub fn start(output: Option<&cpal::Device>, gain: f32) -> Result<Self, String> {
        Self::bind(lan_address()?, PORT, output, gain, false)
    }
    fn bind(
        ip: Ipv4Addr,
        port: u16,
        output: Option<&cpal::Device>,
        gain: f32,
        web_diagnostic: bool,
    ) -> Result<Self, String> {
        let udp = UdpSocket::bind(SocketAddrV4::new(ip, port))
            .map_err(|e| format!("Servidor UDP LAN: {e}"))?;
        let port = udp.local_addr().map_err(|e| e.to_string())?.port();
        let listener = if web_diagnostic {
            let s = TcpListener::bind(SocketAddrV4::new(ip, port))
                .map_err(|e| format!("Servidor de diagnóstico: {e}"))?;
            s.set_nonblocking(true).map_err(|e| e.to_string())?;
            Some(s)
        } else {
            None
        };
        udp.set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        let (output, p) = RemoteOutput::start(output, gain)?;
        let (visual, history) = HeapRb::new(512).split();
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        let web_url = format!(
            "{PAGE}?v=019#host={ip}:{port}&frame=240&key={}",
            hex::encode(key)
        );
        let url = format!(
            "karaokemic://join?host={ip}&port={port}&key={}",
            hex::encode(key)
        );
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
        let udp_state = state.clone();
        let udp = thread::spawn(move || native_udp(udp, udp_state));
        let server = listener.map(|listener| {
            thread::spawn(move || {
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
            })
        });
        Ok(Self {
            output,
            history,
            url,
            web_url,
            peers,
            sources,
            stop,
            worker: Some(worker),
            server,
            udp: Some(udp),
        })
    }
}
impl Drop for Lan {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Some(w) = self.udp.take() {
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
    fn native_udp_auth_replay_and_limit() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(25)))
            .unwrap();
        let (tx, rx) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let key = [13; 32];
        let state = Shared {
            stop: stop.clone(),
            key,
            tx,
            active: active.clone(),
            ids: Arc::new(AtomicU64::new(1)),
            metrics: Arc::new(Metrics::default()),
        };
        let worker = thread::spawn(move || native_udp(socket, state));
        struct Cleanup(Arc<AtomicBool>, Option<JoinHandle<()>>);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                self.0.store(true, Relaxed);
                if let Some(w) = self.1.take() {
                    w.join().unwrap();
                }
            }
        }
        let _cleanup = Cleanup(stop, Some(worker));
        let c = cipher(&key);
        let mut clients = Vec::new();
        let connect = |hello: u8| {
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            client.connect(addr).unwrap();
            client
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let mut req = b"KMH2".to_vec();
            req.extend([hello; 8]);
            client.send(&req).unwrap();
            let mut buf = [0; 128];
            assert_eq!(client.recv(&mut buf).unwrap(), 20);
            assert_eq!(&buf[..4], b"KMC2");
            assert_eq!(&buf[4..12], &[hello; 8]);
            let challenge: [u8; 8] = buf[12..20].try_into().unwrap();
            (client, challenge)
        };
        let auth = |client: &UdpSocket, challenge: &[u8; 8], valid: bool| {
            let mut msg = b"KMA2".to_vec();
            msg.extend(challenge);
            let tag = if valid {
                encrypt(&c, challenge, u32::MAX, &[])
            } else {
                vec![0; 16]
            };
            msg.extend(tag);
            client.send(&msg).unwrap();
            let mut buf = [0; 128];
            match client.recv(&mut buf) {
                Ok(28) => {
                    &buf[..4] == b"KMO2"
                        && open(&c, challenge, u32::MAX - 1, &buf[12..28]).as_deref() == Some(&[])
                }
                _ => false,
            }
        };
        let (bad, ch) = connect(99);
        assert!(!auth(&bad, &ch, false));
        assert_eq!(active.load(Relaxed), 0);
        for i in 0..4 {
            let (client, ch) = connect(i);
            assert!(auth(&client, &ch, true));
            clients.push((client, ch));
        }
        assert_eq!(active.load(Relaxed), 4);
        let (fifth, ch) = connect(5);
        assert!(!auth(&fifth, &ch, true));
        for (client, ch) in &clients {
            let mut msg = b"KMD2".to_vec();
            msg.extend(ch);
            msg.extend(0u32.to_be_bytes());
            msg.extend(encrypt(&c, ch, 0, &[7; FRAME * 2]));
            client.send(&msg).unwrap();
            client.send(&msg).unwrap();
            let mut corrupt = b"KMD2".to_vec();
            corrupt.extend(ch);
            corrupt.extend(1u32.to_be_bytes());
            let mut tag = encrypt(&c, ch, 1, &[9; FRAME * 2]);
            tag[0] ^= 1;
            corrupt.extend(tag);
            client.send(&corrupt).unwrap();
        }
        let mut ids = std::collections::BTreeSet::new();
        for _ in 0..4 {
            let p = rx.recv_timeout(Duration::from_secs(1)).unwrap();
            assert_eq!(p.seq, 0);
            assert_eq!(p.samples, vec![1799; FRAME]);
            ids.insert(p.id);
        }
        assert_eq!(ids.len(), 4);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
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
            assert!(p.packets.len() <= 28);
        }
        assert_eq!(p.packets.last_key_value().unwrap().0, &99);
        assert!(p.packets.first_key_value().unwrap().0 >= &72);
        assert!(p.evicted >= 72);
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(&mut a, &mut b), Some(true));
        assert!(p.next >= 73);
        assert!(!p.accept(mk(1)));
    }
    #[test]
    fn low_latency_keeps_at_most_eight_queued_blocks() {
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
            assert!(p.packets.len() <= 8);
            assert!(p.target <= 4);
        }
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(&mut a, &mut b), Some(true));
        assert!(p.packets.len() <= 7);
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
            p.accept(mk(i, 100 + i as u64 * 5));
            p.tick(&mut a, &mut b);
        }
        assert!(p.target <= 5, "target={}", p.target);
    }
    #[test]
    fn jitter_rejects_replay() {
        let mk = |seq| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![2000; FRAME],
            arrived: Instant::now(),
        };
        let mut p = Peer::new(&mk(0));
        p.target = 2;
        assert!(p.accept(mk(0)));
        assert!(!p.accept(mk(0)));
        assert!(p.accept(mk(2)));
        assert!(p.accept(mk(1)));
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert_eq!(p.tick(&mut a, &mut b), Some(true));
        assert!(!p.accept(mk(0)));
    }
}
pub fn loopback_test() -> Result<(), String> {
    let fast = std::env::args().any(|a| a == "--lan-test-fast");
    let mut lan = Lan::bind(Ipv4Addr::LOCALHOST, 0, None, 0., true)?;
    lan.output.metrics.low_latency.store(fast as u32, Relaxed);
    let (_, fragment) = lan.web_url.split_once('#').ok_or("URL")?;
    let (host, key) = fragment
        .strip_prefix("host=")
        .ok_or("URL")?
        .split_once("&frame=240&key=")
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
        if let tungstenite::stream::MaybeTlsStream::Plain(tcp) = ws.get_ref() {
            tcp.set_nodelay(true).map_err(|e| e.to_string())?;
        }
        sockets.push((ws, challenge));
    }
    let send = |sockets: &mut Vec<(
        WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>,
        [u8; 8],
    )>,
                start: u32,
                end: u32|
     -> Result<(), String> {
        let begin = Instant::now();
        for seq in start..end {
            for (index, (ws, n)) in sockets.iter_mut().enumerate() {
                let legacy = index % 2 == 0;
                if legacy && seq % 2 != 0 {
                    continue;
                }
                let wire_seq = if legacy { seq / 2 } else { seq };
                let mut msg = wire_seq.to_be_bytes().to_vec();
                let pcm = if legacy { vec![5; 960] } else { vec![5; 480] };
                msg.extend(encrypt(&c, n, wire_seq, &pcm));
                ws.send(Message::binary(msg)).map_err(|e| e.to_string())?;
            }
            let deadline = begin + Duration::from_millis((seq - start + 1) as u64 * 5);
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
        Ok(())
    };
    send(&mut sockets, 0, 120)?;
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
    // Independent gain and mute through the actual LAN path.
    {
        let map = lan.sources.lock().unwrap();
        if map.len() != 4 {
            return Err("source registry mismatch".into());
        }
        for (index, source) in map.values().enumerate() {
            let m = &source.metrics;
            m.set_gain(if index == 1 { 0. } else { 0.5 });
            source.customized.store(true, Relaxed);
        }
    }
    send(&mut sockets, 120, 240)?;
    {
        let map = lan.sources.lock().unwrap();
        for (index, source) in map.values().enumerate() {
            let m = &source.metrics;
            let a = f32::from_bits(m.raw_rms.load(Relaxed));
            let post = f32::from_bits(m.filtered_rms.load(Relaxed));
            if a <= 0.
                || (index == 1 && post != 0.)
                || (index != 1 && (post - a * 0.5).abs() > 1e-6)
            {
                return Err(format!("source {index}: raw={a} output={post}"));
            }
        }
    }
    println!("Independent source controls: verified for four sources (5 and 10 ms wire modes), fast={fast}");
    let m = &lan.output.metrics;
    println!("RECEIVED={} PLAYED={} MISSING={} LATE={} JITTER_MS={} OUTPUT_MS={} UNDERRUNS={} DROPPED={}",m.received.load(Relaxed),m.played.load(Relaxed),m.missing.load(Relaxed),m.late.load(Relaxed),m.jitter_frames.load(Relaxed)*FRAME_MS,m.output_queue.load(Relaxed)*1000/48000,m.underruns.load(Relaxed),m.dropped.load(Relaxed));
    let host = host.to_owned();
    drop(lan);
    if TcpStream::connect(host).is_ok() {
        return Err("listener open".into());
    }
    println!("WS=ok AES-GCM=ok auth=ok peers={count} frames={frames} errors={errors} closed=ok");
    Ok(())
}
pub fn browser_test_server(low_latency: bool) -> Result<(), String> {
    let lan = Lan::bind(lan_address()?, PORT, None, 0., true)?;
    lan.output
        .metrics
        .low_latency
        .store(low_latency as u32, Relaxed);
    println!("URL={}", lan.web_url);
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
        lan.output.metrics.received.load(Relaxed),lan.output.metrics.missing.load(Relaxed),lan.output.metrics.late.load(Relaxed),lan.output.metrics.underruns.load(Relaxed),lan.output.metrics.dropped.load(Relaxed),lan.output.metrics.jitter_frames.load(Relaxed)*FRAME_MS,lan.output.metrics.output_queue.load(Relaxed)*1000/48000,lan.output.metrics.played.load(Relaxed),lan.output.metrics.arrival_gap_ms.load(Relaxed)
    );
    Ok(())
}

pub fn native_test_server() -> Result<(), String> {
    let lan = Lan::start(None, 0.)?;
    lan.output.metrics.low_latency.store(1, Relaxed);
    use std::io::Write;
    println!("URL={}", lan.url);
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let m = &lan.output.metrics;
    println!("PEERS={} RECEIVED={} PLAYED={} MISSING={} LATE={} UNDERRUNS={} DROPPED={} JITTER_MS={} OUTPUT_MS={} GAP_MAX_MS={} ERRORS={}",lan.peers.load(Relaxed),m.received.load(Relaxed),m.played.load(Relaxed),m.missing.load(Relaxed),m.late.load(Relaxed),m.underruns.load(Relaxed),m.dropped.load(Relaxed),m.jitter_frames.load(Relaxed)*FRAME_MS,m.output_queue.load(Relaxed)*1000/48000,m.arrival_gap_ms.load(Relaxed),m.errors.load(Relaxed));
    Ok(())
}
