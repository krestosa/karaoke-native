use crate::audio::{Metrics, RemoteOutput};
#[path = "media.rs"]
pub mod media;
#[path = "pairing.rs"]
mod pairing;
#[path = "profiles.rs"]
pub mod profiles;
use aes_gcm::{
    aead::{Aead, AeadInPlace},
    Aes256Gcm, KeyInit, Nonce, Tag,
};
use rand::{rngs::OsRng, RngCore};
use ringbuf::{traits::*, HeapCons, HeapProd, HeapRb};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{protocol::WebSocketConfig, Message, WebSocket};
const FRAME: usize = 48;
pub(crate) fn render_reserve(quantum: usize, low: bool, exclusive: bool) -> usize {
    if low || exclusive {
        (quantum.max(FRAME * 2) + if exclusive { 4 } else { FRAME }).min(FRAME * 40)
    } else {
        (quantum + FRAME * 5).clamp(FRAME * 15, FRAME * 50)
    }
}
pub(crate) fn render_queue_limit(quantum: usize, low: bool, exclusive: bool) -> usize {
    // One final whole producer block may cross the target by at most FRAME-1.
    render_reserve(quantum, low, exclusive) + FRAME - 1
}
#[cfg(test)]
#[test]
fn render_limit_accepts_all_valid_producer_reserves() {
    for quantum in [96, 144, 160, 480, 960] {
        for low in [false, true] {
            for exclusive in [false, true] {
                let target = render_reserve(quantum, low, exclusive);
                let limit = render_queue_limit(quantum, low, exclusive);
                assert!(limit >= target - 1 + FRAME);
                assert!(target >= quantum);
                assert!(limit < 4000);
            }
        }
    }
}
pub const FRAME_MS: u32 = 1;
const FAST_MIN: usize = 6;
const FAST_MAX: usize = 20;
const NORMAL_MAX: usize = 120;
const MAX_BACKLOG: usize = 140;
const MAX_PEERS: usize = 4;
const PORT: u16 = 43822;
const ORIGIN: &str = "https://krestosa.github.io";
const PAGE: &str = "https://krestosa.github.io/karaoke-mic/";
pub(crate) fn lan_address() -> Result<Ipv4Addr, String> {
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

#[derive(Default)]
struct Revocations {
    keys: Mutex<BTreeSet<String>>,
    epoch: AtomicU64,
}
impl Revocations {
    fn block(&self, key: String) -> Result<(), String> {
        let mut keys = self
            .keys
            .lock()
            .map_err(|_| "Control de acceso no disponible")?;
        if keys.len() >= 256 && !keys.contains(&key) {
            return Err("Límite de bloqueos de sesión".into());
        }
        if keys.insert(key) {
            self.epoch
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }
    fn refresh(&self, epoch: &mut u64, keys: &mut BTreeSet<String>) -> bool {
        let current = self.epoch.load(std::sync::atomic::Ordering::Acquire);
        if current == *epoch {
            return false;
        }
        if let Ok(blocked) = self.keys.lock() {
            keys.clone_from(&blocked);
            *epoch = current;
            true
        } else {
            false
        }
    }
}
fn blocked(identity: Option<&profiles::Identity>, keys: &BTreeSet<String>) -> bool {
    identity.is_some_and(|d| keys.contains(&d.key))
}
struct AuthBudget {
    start: Instant,
    used: u8,
}
impl AuthBudget {
    fn allow(&mut self, now: Instant) -> bool {
        if now.saturating_duration_since(self.start) >= Duration::from_secs(1) {
            self.start = now;
            self.used = 0;
        }
        if self.used >= 8 {
            return false;
        }
        self.used += 1;
        true
    }
}
struct Packet {
    identity: Option<Arc<profiles::Identity>>,
    id: u64,
    seq: u32,
    samples: [i16; FRAME],
    arrived: Instant,
}
pub struct Source {
    pub identity: Option<Arc<profiles::Identity>>,
    pub metrics: Metrics,
    pub customized: AtomicBool,
    pub volume: AtomicU32,
}
pub type Sources = Arc<Mutex<BTreeMap<u64, Arc<Source>>>>;
impl Source {
    fn new(m: &Metrics, identity: Option<Arc<profiles::Identity>>) -> Self {
        let metrics = Metrics::default();
        metrics.set_gain(identity.as_ref().map_or(0.2, |d| profiles::get(&d.key).1));
        let volume = identity.as_ref().map_or(1., |d| profiles::volume(&d.key));
        Self {
            identity,
            metrics,
            volume: AtomicU32::new(volume.to_bits()),
            customized: AtomicBool::new(m.independent_sources.load(Relaxed) != 0),
        }
    }
}
struct Peer {
    id: u64,
    last: Instant,
    last_activity: Instant,
    next: u32,
    started: bool,
    primed: bool,
    empty_ticks: u8,
    packets: VecDeque<(u32, [i16; FRAME])>,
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
    guard: crate::dsp::FeedbackGuard,
    volume: f32,
}
impl Peer {
    fn new(p: &Packet) -> Self {
        Self {
            id: p.id,
            last: p.arrived,
            last_activity: p.arrived,
            next: p.seq,
            started: false,
            primed: false,
            empty_ticks: 0,
            packets: VecDeque::with_capacity(MAX_BACKLOG + 1),
            last_sample: 0.0,
            discontinuity: true,
            evicted: 0,
            target: 30,
            gap_ms: 0,
            recent_gap: 0,
            adjust_at: p.arrived,
            excess_ticks: 0,
            low_latency: false,
            source: None,
            guard: crate::dsp::FeedbackGuard::new(),
            volume: 1.,
        }
    }
    fn set_low_latency(&mut self, low: bool) {
        if self.low_latency != low {
            self.low_latency = low;
            self.target = if low { FAST_MIN } else { 30 };
            self.excess_ticks = 0;
        }
    }
    fn accept(&mut self, p: Packet) -> bool {
        // The transport already authenticated this packet. Even late audio proves liveness.
        self.last_activity = self.last_activity.max(p.arrived);
        if !self.primed
            && p.seq < self.next
            && self.next - p.seq <= 20
            && p.arrived.saturating_duration_since(self.last) <= Duration::from_millis(20)
        {
            self.next = p.seq;
        }
        if p.seq < self.next
            || self
                .packets
                .binary_search_by_key(&p.seq, |(seq, _)| *seq)
                .is_ok()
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
            let desired = ((self.recent_gap as usize).div_ceil(FRAME_MS as usize) + 1)
                .clamp(FAST_MIN, NORMAL_MAX);
            if desired < self.target {
                self.target = desired.max(self.target.div_ceil(3));
            } else {
                self.target = desired;
            }
            self.recent_gap = gap;
            self.adjust_at = p.arrived;
        }
        if gap > 2 * FRAME_MS {
            self.target = self
                .target
                .max(((gap as usize).div_ceil(FRAME_MS as usize) + 1).clamp(FAST_MIN, NORMAL_MAX));
        }
        if p.seq.saturating_sub(self.next) > 500 {
            self.evicted += self.packets.len() as u64;
            self.packets.clear();
            self.next = p.seq;
            self.started = false;
            self.discontinuity = true;
        }
        let index = self
            .packets
            .binary_search_by_key(&p.seq, |(seq, _)| *seq)
            .unwrap_or_else(|i| i);
        self.packets.insert(index, (p.seq, p.samples));
        if self.low_latency {
            self.target = self.target.clamp(FAST_MIN, FAST_MAX);
        }
        let cap = if self.low_latency {
            self.target + 20
        } else {
            (self.target + 20).clamp(35, MAX_BACKLOG)
        };
        let trimmed = self.packets.len() > cap;
        while self.packets.len() > cap {
            self.packets.pop_front();
            self.evicted += 1;
            self.discontinuity = true;
        }
        if trimmed {
            if let Some((first, _)) = self.packets.front() {
                self.next = self.next.max(*first);
            }
        }
        true
    }
    fn take_next(&mut self) -> Option<[i16; FRAME]> {
        if self
            .packets
            .front()
            .is_some_and(|(seq, _)| *seq == self.next)
        {
            self.packets.pop_front().map(|(_, pcm)| pcm)
        } else {
            None
        }
    }
    fn tick(&mut self, frame: &mut [f32; FRAME]) -> Option<bool> {
        if self.low_latency {
            let trimmed = self.packets.len() > self.target + 20;
            while self.packets.len() > self.target + 20 {
                self.packets.pop_front();
                self.evicted += 1;
                self.discontinuity = true;
            }
            if trimmed {
                if let Some((first, _)) = self.packets.front() {
                    self.next = self.next.max(*first);
                }
            }
        }
        if !self.started {
            if self.packets.len() < self.target {
                return None;
            }
            if let Some((first, _)) = self.packets.front() {
                self.next = *first;
            }
            self.started = true;
            self.primed = true;
            self.empty_ticks = 0;
        }
        // Trim sustained excess one block at a time, not transient bursts.
        if self.packets.len() > self.target + 5 {
            self.excess_ticks += 1;
        } else {
            self.excess_ticks = 0;
        }
        if self.excess_ticks >= 60 {
            if self.take_next().is_some() {
                self.evicted += 1;
                self.next = self.next.saturating_add(1);
                self.discontinuity = true;
            }
            self.excess_ticks = 0;
        }
        let packet = self.take_next();
        self.next = self.next.saturating_add(1);
        if packet.is_some() || !self.packets.is_empty() {
            self.empty_ticks = 0;
        } else {
            self.empty_ticks = self.empty_ticks.saturating_add(1);
            // A single late 1 ms block must not force another full prebuffer.
            if self.empty_ticks >= 3 {
                self.started = false;
                self.target = (self.target + 3).min(if self.low_latency {
                    FAST_MAX
                } else {
                    NORMAL_MAX
                });
            }
        }
        let previous = self.last_sample;
        let missing = packet.is_none();
        let crossfade = self.discontinuity;
        self.discontinuity = missing;
        if let Some(pcm) = packet {
            for (out, sample) in frame.iter_mut().zip(pcm) {
                *out = sample as f32 * (1. / 32768.);
            }
            if crossfade {
                for (n, out) in frame[..32].iter_mut().enumerate() {
                    *out = previous + (*out - previous) * (n + 1) as f32 / 32.;
                }
            }
        } else {
            // Bridge up to one lost 3 ms datagram when its successor is already queued.
            // No additional lookahead or waiting: otherwise fade safely toward silence.
            let end = self
                .packets
                .front()
                .and_then(|(seq, pcm)| {
                    let ahead = seq.checked_sub(self.next)?;
                    (ahead < 3).then(|| {
                        previous + (pcm[0] as f32 / 32768. - previous) / (ahead + 1) as f32
                    })
                })
                .unwrap_or(0.);
            for (n, out) in frame.iter_mut().enumerate() {
                *out = previous + (end - previous) * n as f32 / (FRAME - 1) as f32;
            }
        }
        self.last_sample = frame[FRAME - 1];
        Some(!missing)
    }
}

fn network(
    rx: Receiver<Packet>,
    stop: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
    m: Arc<Metrics>,
    (mut out, replacements): (HeapProd<f32>, Receiver<HeapProd<f32>>),
    mut history: HeapProd<f32>,
    (sources, revocations): (Sources, Arc<Revocations>),
) {
    let _timing = RealtimeTiming::new();
    let mut peers: Vec<Peer> = Vec::with_capacity(MAX_PEERS);
    let (mut epoch, mut denied) = (0, BTreeSet::new());

    let mut rms_raw = 0.0;
    let mut rms_filtered = 0.0;
    let mut peak = 0.0f32;
    let mut n = 0;
    while !stop.load(Relaxed) {
        while let Ok(next) = replacements.try_recv() {
            out = next;
        }
        let low = m.low_latency.load(Relaxed) != 0;
        let now = Instant::now();
        revocations.refresh(&mut epoch, &mut denied);
        peers.retain(|p| {
            let keep = now.saturating_duration_since(p.last_activity) < Duration::from_secs(2)
                && !blocked(
                    p.source.as_ref().and_then(|s| s.identity.as_deref()),
                    &denied,
                );
            if !keep {
                if let Ok(mut map) = sources.lock() {
                    map.remove(&p.id);
                }
            }
            keep
        });
        for _ in 0..256 {
            let p = match rx.try_recv() {
                Ok(p) => p,
                Err(_) => break,
            };
            if p.arrived.elapsed() > Duration::from_millis(if low { 30 } else { 100 }) {
                m.late.fetch_add(1, Relaxed);
                continue;
            }
            let peer = if let Some(i) = peers.iter().position(|s| s.id == p.id) {
                &mut peers[i]
            } else {
                if peers.len() >= MAX_PEERS || blocked(p.identity.as_deref(), &denied) {
                    continue;
                }
                let mut peer = Peer::new(&p);
                let source = Arc::new(Source::new(&m, p.identity.clone()));
                if let Ok(mut map) = sources.lock() {
                    map.insert(p.id, source.clone());
                }
                peer.volume = f32::from_bits(source.volume.load(Relaxed));
                peer.source = Some(source);
                peers.push(peer);
                peers.last_mut().unwrap()
            };
            peer.set_low_latency(low);
            if peer.accept(p) {
                m.received.fetch_add(1, Relaxed);
                m.late.fetch_add(std::mem::take(&mut peer.evicted), Relaxed);
                m.arrival_gap_ms.fetch_max(peer.gap_ms, Relaxed);
            } else {
                m.late.fetch_add(1, Relaxed);
            }
        }
        count.store(peers.len(), Relaxed);
        // Drive production from the WASAPI consumption clock, not an independent
        // wall timer. Keep one callback plus half a block ready; never free-run.
        let quantum = m.output_quantum.load(Relaxed) as usize;
        let desired = render_reserve(quantum, low, m.exclusive_output.load(Relaxed) != 0);
        if out.occupied_len() < desired {
            let mut raw = [0.0; FRAME];
            let mut filtered = [0.0; FRAME];
            let mut active = 0usize;
            for p in &mut peers {
                p.set_low_latency(low);
                let controls = p.source.as_ref().filter(|s| s.customized.load(Relaxed));
                let gain = controls.map_or(1., |s| f32::from_bits(s.metrics.gain.load(Relaxed)));
                let volume = p
                    .source
                    .as_ref()
                    .map_or(1., |s| f32::from_bits(s.volume.load(Relaxed)));
                let step = (volume - p.volume) / FRAME as f32;
                let mut frame = [0.; FRAME];
                if let Some(valid) = p.tick(&mut frame) {
                    for i in 0..FRAME {
                        raw[i] += frame[i];
                        p.volume += step;
                        filtered[i] += p.guard.process(frame[i]) * gain * p.volume;
                    }
                    p.volume = volume;
                    active += 1;
                    if let Some(s) = p.source.as_ref() {
                        let level =
                            (frame.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
                        s.metrics.raw_rms.store(level.to_bits(), Relaxed);
                        s.metrics
                            .filtered_rms
                            .store((level * gain * volume).to_bits(), Relaxed);
                    }
                    m.late.fetch_add(std::mem::take(&mut p.evicted), Relaxed);
                    if !valid {
                        m.missing.fetch_add(1, Relaxed);
                    } else {
                        m.played.fetch_add(1, Relaxed);
                    }
                } else if let Some(s) = p.source.as_ref() {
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
                if out.try_push(b).is_err() {
                    dropped += 1;
                }
            }
            m.dropped.fetch_add(dropped, Relaxed);
            m.frames.fetch_add(FRAME as u64, Relaxed);
            m.processed.fetch_add(FRAME as u64, Relaxed);
            if n >= 20 * FRAME {
                let rms = (rms_filtered / n as f32).sqrt();
                m.raw_rms
                    .store((rms_raw / n as f32).sqrt().to_bits(), Relaxed);
                m.filtered_rms.store(rms.to_bits(), Relaxed);
                let _ = history.try_push((rms * 0.7 + peak * 0.3).clamp(0., 1.));
                rms_raw = 0.;
                rms_filtered = 0.;
                peak = 0.;
                n = 0;
            }
        } else {
            // The output consumer and packet receiver both signal this thread.
            thread::park();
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
    revocations: Arc<Revocations>,
}
fn open(c: &Aes256Gcm, challenge: &[u8; 8], seq: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    c.decrypt(Nonce::from_slice(&nonce(challenge, seq)), bytes)
        .ok()
}
// Native clients use authenticated UDP datagrams; no web page, TCP
// retransmission or Internet service is involved. The receiver issues a
// fresh challenge, preventing a replay from creating a new session.
#[derive(Default)]
struct ReplayWindow {
    highest: Option<u32>,
    seen: u64,
}
impl ReplayWindow {
    fn allows(&self, seq: u32) -> bool {
        match self.highest {
            None => true,
            Some(high) if seq > high => true,
            Some(high) => {
                let age = high - seq;
                age < 64 && (self.seen & (1u64 << age)) == 0
            }
        }
    }
    fn mark(&mut self, seq: u32) {
        match self.highest {
            Some(high) if seq <= high => self.seen |= 1u64 << (high - seq),
            Some(high) => {
                self.seen = self.seen.checked_shl(seq - high).unwrap_or(0) | 1;
                self.highest = Some(seq);
            }
            None => {
                self.highest = Some(seq);
                self.seen = 1;
            }
        }
    }
}
struct UdpPeer {
    identity: Option<Arc<profiles::Identity>>,
    auth_wire: Option<Vec<u8>>,
    challenge: [u8; 8],
    hello: [u8; 8],
    seen: Instant,
    slot: Option<Slot>,
    id: u64,
    replay: ReplayWindow,
    budget: Instant,
    samples: usize,
    ack: Instant,
    wire_blocks: Option<u32>,
}
fn decode_pcm(pcm: &[u8; FRAME * 2]) -> [i16; FRAME] {
    std::array::from_fn(|i| i16::from_le_bytes([pcm[i * 2], pcm[i * 2 + 1]]))
}
fn decode_udp<'a>(
    c: &Aes256Gcm,
    challenge: &[u8; 8],
    seq: u32,
    wire: &'a mut [u8],
) -> Option<&'a [u8]> {
    let data_len = wire.len().checked_sub(16)?;
    if !matches!(data_len, 96 | 288 | 480) {
        return None;
    }
    let (pcm, tag) = wire.split_at_mut(data_len);
    c.decrypt_in_place_detached(
        Nonce::from_slice(&nonce(challenge, seq)),
        b"",
        pcm,
        Tag::from_slice(tag),
    )
    .ok()?;
    Some(pcm)
}
fn native_udp(socket: UdpSocket, state: Shared) {
    let _timing = RealtimeTiming::new();
    let c = cipher(&state.key);
    let mut peers: BTreeMap<SocketAddr, UdpPeer> = BTreeMap::new();
    let (mut epoch, mut denied) = (0, BTreeSet::new());
    let mut budget = AuthBudget {
        start: Instant::now(),
        used: 0,
    };
    let mut buf = [0u8; 1024];
    while !state.stop.load(Relaxed) {
        let now = Instant::now();
        state.revocations.refresh(&mut epoch, &mut denied);
        peers.retain(|_, p| {
            now.saturating_duration_since(p.seen) < Duration::from_secs(2)
                && !blocked(p.identity.as_deref(), &denied)
        });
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
            if peers.get(&addr).is_some_and(|p| p.slot.is_some()) {
                continue;
            }
            // A client may restart a pending handshake on the same UDP endpoint.
            // Never let an unauthenticated hello evict an active session.
            if peers.get(&addr).is_some_and(|p| p.hello != hello) {
                peers.remove(&addr);
            }
            let p = peers.entry(addr).or_insert_with(|| {
                let mut challenge = [0; 8];
                OsRng.fill_bytes(&mut challenge);
                UdpPeer {
                    identity: None,
                    auth_wire: None,
                    challenge,
                    hello,
                    seen: now,
                    slot: None,
                    id: 0,
                    replay: ReplayWindow::default(),
                    budget: now,
                    samples: 0,
                    ack: now,
                    wire_blocks: None,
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
        if (28..=512).contains(&n) && &buf[..4] == b"KMA2" {
            if p.slot.is_some() {
                // An exact retransmission needs no additional public-key verification.
                if p.auth_wire.as_deref() != Some(&buf[12..n]) {
                    continue;
                }
            } else {
                let Some(auth) = open(&c, &p.challenge, u32::MAX, &buf[12..n]) else {
                    continue;
                };
                if state.active.load(Relaxed) >= MAX_PEERS {
                    continue;
                }
                if !auth.is_empty() && !budget.allow(now) {
                    continue;
                }
                let identity = if auth.is_empty() {
                    None
                } else {
                    let Some(d) =
                        profiles::authenticated_phone(&auth, &state.key, &p.hello, &p.challenge)
                    else {
                        continue;
                    };
                    Some(Arc::new(d))
                };
                if blocked(identity.as_deref(), &denied) {
                    continue;
                }
                let Some(guard) = slot(&state.active, MAX_PEERS) else {
                    continue;
                };
                p.auth_wire = Some(buf[12..n].to_vec());
                p.slot = Some(guard);
                p.identity = identity;
                p.id = state.ids.fetch_add(1, Relaxed);
                p.seen = now;
            }
            // Retransmit the acknowledgement, but an authentication replay is not audio.
            let mut reply = b"KMO2".to_vec();
            reply.extend(p.challenge);
            reply.extend(encrypt(&c, &p.challenge, u32::MAX - 1, &[]));
            let _ = socket.send_to(&reply, addr);
            continue;
        }
        if !matches!(n, 128 | 320 | 512) || &buf[..4] != b"KMD2" || p.slot.is_none() {
            continue;
        }
        let seq = u32::from_be_bytes(buf[12..16].try_into().unwrap());
        if seq >= 0x7fff_fffe || !p.replay.allows(seq) {
            continue;
        }
        let Some(pcm) = decode_udp(&c, &p.challenge, seq, &mut buf[16..n]) else {
            continue;
        };
        let blocks = (pcm.len() / (FRAME * 2)) as u32;
        if p.wire_blocks.is_some_and(|v| v != blocks) {
            continue;
        }
        let Some(base) = seq.checked_mul(blocks) else {
            continue;
        };
        if base.checked_add(blocks - 1).is_none() {
            continue;
        }
        p.wire_blocks = Some(blocks);
        p.replay.mark(seq);
        if now.saturating_duration_since(p.budget) >= Duration::from_secs(1) {
            p.budget = now;
            p.samples = 0;
        }
        p.samples += pcm.len() / 2;
        if p.samples > 76800 {
            continue;
        }
        p.seen = now;
        for (index, chunk) in pcm.as_chunks::<{ FRAME * 2 }>().0.iter().enumerate() {
            if state
                .tx
                .try_send(Packet {
                    identity: p.identity.clone(),
                    id: p.id,
                    seq: base + index as u32,
                    samples: decode_pcm(chunk),
                    arrived: now,
                })
                .is_err()
            {
                state.metrics.late.fetch_add(1, Relaxed);
            }
        }
        state.metrics.wake_mixer();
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
                for (index, chunk) in pcm.as_chunks::<{ FRAME * 2 }>().0.iter().enumerate() {
                    let samples = decode_pcm(chunk);
                    if state
                        .tx
                        .try_send(Packet {
                            identity: None,
                            id,
                            seq: base + index as u32,
                            samples,
                            arrived,
                        })
                        .is_err()
                    {
                        state.metrics.late.fetch_add(1, Relaxed);
                    }
                }
                state.metrics.wake_mixer();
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
    pub(crate) bound_ip: Ipv4Addr,
    pub output: RemoteOutput,
    pub history: HeapCons<f32>,
    pub url: String,
    pub pairing_url: String,
    web_url: String,
    pub peers: Arc<AtomicUsize>,
    pub sources: Sources,
    pub media: media::Feed,
    revocations: Arc<Revocations>,
    replacements: mpsc::Sender<HeapProd<f32>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
    udp: Option<JoinHandle<()>>,
}
impl Lan {
    pub fn start(output: Option<&cpal::Device>, gain: f32) -> Result<Self, String> {
        Self::start_mode(
            output,
            gain,
            std::env::args().any(|a| a == "--exclusive-output"),
        )
    }
    pub fn start_mode(
        output: Option<&cpal::Device>,
        gain: f32,
        exclusive: bool,
    ) -> Result<Self, String> {
        Self::bind(lan_address()?, PORT, output, gain, false, exclusive)
    }
    pub fn revoke(&self, id: u64) -> Result<(), String> {
        let key = self
            .sources
            .lock()
            .map_err(|_| "Mezclador no disponible")?
            .get(&id)
            .and_then(|s| s.identity.as_ref())
            .map(|d| d.key.clone())
            .ok_or("Micrófono no disponible")?;
        if !key.starts_with("android-key:") {
            return Err("El dispositivo no tiene una identidad firmada".into());
        }
        self.revocations.block(key)?;
        self.output.metrics.wake_mixer();
        Ok(())
    }
    pub fn replace_output(
        &mut self,
        device: Option<&cpal::Device>,
        exclusive: bool,
    ) -> Result<(), String> {
        self.output.release();
        let m = self.output.metrics.clone();
        let (output, producer) = RemoteOutput::start_with_metrics(device, exclusive, m.clone())?;
        self.replacements
            .send(producer)
            .map_err(|_| "Mezclador no disponible")?;
        m.errors.store(0, Relaxed);
        self.output = output;
        m.wake_mixer();
        Ok(())
    }
    fn bind(
        ip: Ipv4Addr,
        port: u16,
        output: Option<&cpal::Device>,
        gain: f32,
        web_diagnostic: bool,
        exclusive: bool,
    ) -> Result<Self, String> {
        let udp = UdpSocket::bind(SocketAddrV4::new(ip, port))
            .map_err(|e| format!("Servidor UDP LAN: {e}"))?;
        let port = udp.local_addr().map_err(|e| e.to_string())?.port();
        let listener = {
            let s = TcpListener::bind(SocketAddrV4::new(ip, port))
                .map_err(|e| format!("Servidor de diagnóstico: {e}"))?;
            s.set_nonblocking(true).map_err(|e| e.to_string())?;
            s
        };
        udp.set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| e.to_string())?;
        let (output, p) = RemoteOutput::start(output, gain, exclusive)?;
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
        let pairing_url = format!("http://{ip}:{port}/join#{}", hex::encode(key));
        let stop = Arc::new(AtomicBool::new(false));
        let peers = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel(256);
        let (s, c, m) = (stop.clone(), peers.clone(), output.metrics.clone());
        let sources: Sources = Arc::new(Mutex::new(BTreeMap::new()));
        let registry = sources.clone();
        let (replacements, incoming) = mpsc::channel();
        let revocations = Arc::new(Revocations::default());
        let access = revocations.clone();
        let worker =
            thread::spawn(move || network(rx, s, c, m, (p, incoming), visual, (registry, access)));
        let _ = output.metrics.mixer.set(worker.thread().clone());
        let state = Shared {
            stop: stop.clone(),
            key,
            tx,
            active: Arc::new(AtomicUsize::new(0)),
            ids: Arc::new(AtomicU64::new(1)),
            metrics: output.metrics.clone(),
            revocations: revocations.clone(),
        };
        let udp_state = state.clone();
        let udp = thread::spawn(move || native_udp(udp, udp_state));
        let media: media::Feed = Arc::new(Mutex::new(b"{}".to_vec()));
        let feed = media.clone();
        let server = Some(thread::spawn(move || {
            let connections = Arc::new(AtomicUsize::new(0));
            let mut jobs: Vec<(TcpStream, JoinHandle<()>)> = Vec::new();
            while !state.stop.load(Relaxed) {
                jobs.retain(|(_, j)| !j.is_finished());
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Some(guard) = slot(&connections, 16) {
                            let state = state.clone();
                            let feed = feed.clone();
                            if let Ok(handle) = stream.try_clone() {
                                jobs.push((
                                    handle,
                                    thread::spawn(move || {
                                        let _guard = guard;
                                        if web_diagnostic {
                                            serve(stream, state);
                                        } else {
                                            pairing::serve(stream, &state.key, &feed);
                                        }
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
        }));
        Ok(Self {
            bound_ip: ip,
            output,
            history,
            url,
            pairing_url,
            web_url,
            peers,
            sources,
            media,
            revocations,
            replacements,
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
            w.thread().unpark();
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
pub fn loopback_test() -> Result<(), String> {
    let fast = std::env::args().any(|a| a == "--lan-test-fast");
    let mut lan = Lan::bind(
        Ipv4Addr::LOCALHOST,
        0,
        None,
        0.,
        true,
        std::env::args().any(|a| a == "--exclusive-output"),
    )?;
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
    while let Some(v) = lan.history.try_pop() {
        max = max.max(v);
    }
    let count = lan.peers.load(Relaxed);
    let errors = lan.output.metrics.errors.load(Relaxed);
    let frames = lan.output.metrics.processed.load(Relaxed);
    if count != 4 || errors != 0 || max == 0. {
        return Err(format!("peers={count} errors={errors} max={max} frames={frames} received={} played={} missing={} late={} queue={} after={} underruns={} drops={} output_frames={} quantum={}",lan.output.metrics.received.load(Relaxed),lan.output.metrics.played.load(Relaxed),lan.output.metrics.missing.load(Relaxed),lan.output.metrics.late.load(Relaxed),lan.output.metrics.output_queue.load(Relaxed),lan.output.metrics.output_queue_after.load(Relaxed),lan.output.metrics.underruns.load(Relaxed),lan.output.metrics.dropped.load(Relaxed),lan.output.metrics.output_frames.load(Relaxed),lan.output.metrics.output_quantum.load(Relaxed)));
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
    println!(
        "EXCLUSIVE_OUTPUT={} PERIOD_US={} ENDPOINT_LATENCY_US={} QUEUE_AFTER_US={} QUEUE_MAX_US={}",
        m.exclusive_output.load(Relaxed),
        m.output_period_us.load(Relaxed),
        m.endpoint_latency_us.load(Relaxed),
        m.output_queue_after.load(Relaxed) * 1000 / 48,
        m.output_queue_max.load(Relaxed) * 1000 / 48
    );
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
    let lan = Lan::bind(lan_address()?, PORT, None, 0., true, false)?;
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
    println!("PAIRING_URL={}", lan.pairing_url);
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let m = &lan.output.metrics;
    println!(
        "EXCLUSIVE_OUTPUT={} PERIOD_US={} ENDPOINT_LATENCY_US={} QUEUE_AFTER_US={} QUEUE_MAX_US={}",
        m.exclusive_output.load(Relaxed),
        m.output_period_us.load(Relaxed),
        m.endpoint_latency_us.load(Relaxed),
        m.output_queue_after.load(Relaxed) * 1000 / 48,
        m.output_queue_max.load(Relaxed) * 1000 / 48
    );
    println!("PEERS={} RECEIVED={} PLAYED={} MISSING={} LATE={} UNDERRUNS={} DROPPED={} JITTER_MS={} OUTPUT_MS={} GAP_MAX_MS={} ERRORS={}",lan.peers.load(Relaxed),m.received.load(Relaxed),m.played.load(Relaxed),m.missing.load(Relaxed),m.late.load(Relaxed),m.underruns.load(Relaxed),m.dropped.load(Relaxed),m.jitter_frames.load(Relaxed)*FRAME_MS,m.output_queue.load(Relaxed)*1000/48000,m.arrival_gap_ms.load(Relaxed),m.errors.load(Relaxed));
    Ok(())
}

#[cfg(test)]
#[path = "lan_synthetic_tests.rs"]
mod synthetic_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "release microbenchmark, run with --ignored --nocapture"]
    fn bench_lan_packet_path() {
        use std::hint::black_box;
        let c = cipher(&[19; 32]);
        let challenge = [21; 8];
        let payload = [7u8; 288];
        let wire: [u8; 304] = encrypt(&c, &challenge, 0, &payload).try_into().unwrap();
        let mut times = Vec::new();
        for _ in 0..5 {
            let now = Instant::now();
            let mut peer = Peer::new(&Packet {
                identity: None,
                id: 1,
                seq: 0,
                samples: [1799; FRAME],
                arrived: now,
            });
            peer.set_low_latency(true);
            let start = Instant::now();
            for seq in 0..100_000u32 {
                let mut encrypted = *black_box(&wire);
                let pcm = decode_udp(&c, &challenge, 0, &mut encrypted).unwrap();
                for (index, chunk) in pcm.as_chunks::<{ FRAME * 2 }>().0.iter().enumerate() {
                    assert!(peer.accept(Packet {
                        identity: None,
                        id: 1,
                        seq: seq * 3 + index as u32,
                        samples: decode_pcm(chunk),
                        arrived: now + Duration::from_millis(seq as u64 * 3)
                    }));
                }
                for _ in 0..3 {
                    let mut frame = [0.; FRAME];
                    black_box(peer.tick(&mut frame));
                    black_box(frame);
                }
            }
            times.push(start.elapsed().as_nanos() / 100_000);
        }
        times.sort_unstable();
        println!("LAN_3MS_PACKET_NS_MEDIAN={} samples={:?}", times[2], times);
    }

    #[test]
    fn replay_window_accepts_reordering_once() {
        let mut w = ReplayWindow::default();
        for seq in [10, 12, 11, 8, 75, 74, 13] {
            assert!(w.allows(seq), "{seq}");
            w.mark(seq);
            assert!(!w.allows(seq));
        }
        assert!(!w.allows(11));
        assert!(!w.allows(0));
        assert!(w.allows(76));
    }
    #[test]
    fn authorization_budget_and_revocations() {
        let now = Instant::now();
        let mut b = AuthBudget {
            start: now,
            used: 0,
        };
        for _ in 0..8 {
            assert!(b.allow(now));
        }
        assert!(!b.allow(now + Duration::from_millis(999)));
        assert!(b.allow(now + Duration::from_secs(1)));
        let r = Revocations::default();
        let (mut e, mut keys) = (0, BTreeSet::new());
        assert!(!r.refresh(&mut e, &mut keys));
        r.block("android-key:test".into()).unwrap();
        assert!(r.refresh(&mut e, &mut keys));
        assert!(keys.contains("android-key:test"));
        assert!(!r.refresh(&mut e, &mut keys));
    }
    #[test]
    fn jitter_reorder_and_short_loss_do_not_reprime() {
        let now = Instant::now();
        let mk = |seq| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [10000; FRAME],
            arrived: now,
        };
        let mut p = Peer::new(&mk(3));
        p.set_low_latency(true);
        for seq in [3, 4, 5, 0, 1, 2, 7, 8] {
            assert!(p.accept(mk(seq)));
        }
        let mut frame = [0.; FRAME];
        for _ in 0..6 {
            assert_eq!(p.tick(&mut frame), Some(true));
        }
        assert_eq!(p.tick(&mut frame), Some(false));
        assert!(frame.iter().all(|x| (*x - 10000. / 32768.).abs() < 1e-6));
        assert_eq!(p.tick(&mut frame), Some(true));
        assert_eq!(p.tick(&mut frame), Some(true));
        assert_eq!(p.tick(&mut frame), Some(false));
        assert!(p.started);
        assert!(p.accept(mk(10)));
        assert_eq!(p.tick(&mut frame), Some(true));
        assert!(p.started);
        assert_eq!(p.target, FAST_MIN);
    }
    #[test]
    fn missing_datagram_bridges_three_blocks_without_rebuffering() {
        let now = Instant::now();
        let mk = |seq| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [10000; FRAME],
            arrived: now,
        };
        let mut peer = Peer::new(&mk(0));
        peer.set_low_latency(true);
        for seq in (0..6).chain(9..15) {
            assert!(peer.accept(mk(seq)));
        }
        let mut frame = [0.; FRAME];
        for _ in 0..6 {
            assert_eq!(peer.tick(&mut frame), Some(true));
        }
        for _ in 0..3 {
            assert_eq!(peer.tick(&mut frame), Some(false));
            assert!(frame.iter().all(|x| (*x - 10000. / 32768.).abs() < 1e-6));
        }
        assert_eq!(peer.tick(&mut frame), Some(true));
        assert!(peer.started);
        assert_eq!(peer.target, FAST_MIN);
    }
    #[test]
    fn steady_three_ms_jitter_has_no_playout_loss() {
        let now = Instant::now();
        let mut arrivals = Vec::new();
        for seq in 0..4000u32 {
            // Alternating 0/4 ms variation produces adjacent packet reordering.
            let at = seq as u64 * 3 + if seq % 2 == 0 { 0 } else { 4 };
            for i in 0..3 {
                arrivals.push((at, seq * 3 + i));
            }
        }
        arrivals.sort_unstable();
        let mut arrivals = arrivals.into_iter().peekable();
        let mut peer = Peer::new(&Packet {
            identity: None,
            id: 1,
            seq: 0,
            samples: [1234; FRAME],
            arrived: now,
        });
        peer.set_low_latency(true);
        let mut rendered = 0;
        let mut lost = 0;
        let mut maximum = 0;
        for ms in 0..11994u64 {
            while arrivals.peek().is_some_and(|(at, _)| *at <= ms) {
                let (at, seq) = arrivals.next().unwrap();
                assert!(peer.accept(Packet {
                    identity: None,
                    id: 1,
                    seq,
                    samples: [1234; FRAME],
                    arrived: now + Duration::from_millis(at)
                }));
            }
            maximum = maximum.max(peer.packets.len());
            let mut frame = [0.; FRAME];
            match peer.tick(&mut frame) {
                Some(true) => rendered += 1,
                Some(false) => lost += 1,
                None => {}
            }
        }
        assert!(rendered > 11970);
        assert_eq!(lost, 0);
        assert_eq!(peer.evicted, 0);
        assert!(maximum <= 12, "maximum={maximum}");
    }
    #[test]
    fn native_udp_auth_replay_and_limit() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(25)))
            .unwrap();
        let (tx, rx) = mpsc::sync_channel(64);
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
            revocations: Arc::new(Revocations::default()),
        };
        let revocations = state.revocations.clone();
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
        for (index, (client, ch)) in clients.iter().enumerate() {
            let size = [96, 288, 480, 96][index];
            let mut msg = b"KMD2".to_vec();
            msg.extend(ch);
            msg.extend(0u32.to_be_bytes());
            msg.extend(encrypt(&c, ch, 0, &vec![7; size]));
            client.send(&msg).unwrap();
            client.send(&msg).unwrap();
            let mut corrupt = b"KMD2".to_vec();
            corrupt.extend(ch);
            corrupt.extend(1u32.to_be_bytes());
            let mut tag = encrypt(&c, ch, 1, &vec![9; size]);
            tag[0] ^= 1;
            corrupt.extend(tag);
            client.send(&corrupt).unwrap();
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut counts = BTreeMap::new();
        for _ in 0..10 {
            let p = rx.recv_timeout(Duration::from_secs(1)).unwrap();
            let next = counts.entry(p.id).or_insert(0);
            assert_eq!(p.seq, *next);
            *next += 1;
            assert_eq!(p.samples, [1799; FRAME]);
            ids.insert(p.id);
        }
        assert_eq!(ids.len(), 4);
        assert_eq!(counts.values().filter(|n| **n == 1).count(), 2);
        assert_eq!(counts.values().filter(|n| **n == 3).count(), 1);
        assert_eq!(counts.values().filter(|n| **n == 5).count(), 1);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        // Retransmitted authentication is allowed during handshake, not a lease renewal.
        let (client, ch) = &clients[0];
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(2350) {
            let _ = auth(client, ch, true);
            thread::sleep(Duration::from_millis(80));
        }
        assert_eq!(active.load(Relaxed), 0, "auth replay extended an idle slot");
        // Restart on a reused endpoint; supersede an unauthenticated pending hello.
        let mut req = b"KMH2".to_vec();
        req.extend([77; 8]);
        client.send(&req).unwrap();
        let mut response = [0; 128];
        assert_eq!(client.recv(&mut response).unwrap(), 20);
        let old_ch: [u8; 8] = response[12..20].try_into().unwrap();
        req[4..].copy_from_slice(&[78; 8]);
        client.send(&req).unwrap();
        assert_eq!(client.recv(&mut response).unwrap(), 20);
        let new_ch: [u8; 8] = response[12..20].try_into().unwrap();
        assert_ne!(old_ch, new_ch);
        assert!(!auth(client, &old_ch, true));
        assert!(auth(client, &new_ch, true));
        // Signed identity is checked by the actual UDP handshake, not just the parser.
        use p256::ecdsa::{signature::Signer, Signature, SigningKey};
        let (signed, challenge) = connect(80);
        let signing = SigningKey::from_bytes((&[7u8; 32]).into()).unwrap();
        let id = "12345678-1234-1234-1234-123456789abc";
        let name = "QA signed phone";
        let signature: Signature = signing.sign(&profiles::proof_message(
            &key, &[80; 8], &challenge, id, name,
        ));
        let identity = serde_json::json!({"id":id,"name":name,"pk":hex::encode(signing.verifying_key().to_sec1_point(false).as_bytes()),"sig":hex::encode(signature.to_der().as_bytes())});
        let mut wire = b"KMA2".to_vec();
        wire.extend(challenge);
        wire.extend(encrypt(
            &c,
            &challenge,
            u32::MAX,
            identity.to_string().as_bytes(),
        ));
        signed.send(&wire).unwrap();
        assert_eq!(signed.recv(&mut response).unwrap(), 28);
        assert_eq!(&response[..4], b"KMO2");
        assert_eq!(
            open(&c, &challenge, u32::MAX - 1, &response[12..28]).as_deref(),
            Some(&[][..])
        );
        signed.send(&wire).unwrap();
        assert_eq!(signed.recv(&mut response).unwrap(), 28);
        let mut audio = b"KMD2".to_vec();
        audio.extend(challenge);
        audio.extend(0u32.to_be_bytes());
        audio.extend(encrypt(&c, &challenge, 0, &[0; 96]));
        signed.send(&audio).unwrap();
        let packet = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let identity = packet.identity.unwrap();
        assert!(identity.key.starts_with("android-key:"));
        assert_eq!(identity.name, name);
        // Out-of-order packets are accepted once, then blocked by the replay bitmap.
        for seq in [2u32, 1, 2, 1] {
            let mut audio = b"KMD2".to_vec();
            audio.extend(challenge);
            audio.extend(seq.to_be_bytes());
            audio.extend(encrypt(&c, &challenge, seq, &[0; 96]));
            signed.send(&audio).unwrap();
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().seq, 2);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().seq, 1);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        revocations.block(identity.key.clone()).unwrap();
        thread::sleep(Duration::from_millis(80));
        let mut audio = b"KMD2".to_vec();
        audio.extend(challenge);
        audio.extend(3u32.to_be_bytes());
        audio.extend(encrypt(&c, &challenge, 3, &[0; 96]));
        signed.send(&audio).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        let (again, new_ch) = connect(81);
        let signature: Signature =
            signing.sign(&profiles::proof_message(&key, &[81; 8], &new_ch, id, name));
        let identity = serde_json::json!({"id":id,"name":name,"pk":hex::encode(signing.verifying_key().to_sec1_point(false).as_bytes()),"sig":hex::encode(signature.to_der().as_bytes())});
        let mut wire = b"KMA2".to_vec();
        wire.extend(new_ch);
        wire.extend(encrypt(
            &c,
            &new_ch,
            u32::MAX,
            identity.to_string().as_bytes(),
        ));
        again.send(&wire).unwrap();
        assert!(
            again.recv(&mut response).is_err(),
            "revoked key reauthenticated"
        );
    }
    #[test]
    fn late_authenticated_packet_keeps_peer_alive_without_rewinding() {
        let now = Instant::now();
        let packet = |seq, arrived| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [0; FRAME],
            arrived,
        };
        let mut peer = Peer::new(&packet(100, now));
        peer.primed = true;
        let later = now + Duration::from_secs(3);
        assert!(!peer.accept(packet(99, later)));
        assert_eq!(peer.last_activity, later);
        assert_eq!(peer.last, now);
        assert_eq!(peer.next, 100);
    }
    #[test]
    fn pcm_direct_preserves_samples_and_fades_after_loss() {
        let now = Instant::now();
        let pcm = std::array::from_fn(|i| if i % 2 == 0 { i16::MIN } else { i16::MAX });
        let p = |seq| Packet {
            identity: None,
            id: 1,
            seq,
            samples: pcm,
            arrived: now + Duration::from_millis(seq as u64 * 5),
        };
        let mut peer = Peer::new(&p(0));
        peer.set_low_latency(true);
        for seq in 0..FAST_MIN as u32 {
            assert!(peer.accept(p(seq)));
        }
        let mut frame = [0.; FRAME];
        assert_eq!(peer.tick(&mut frame), Some(true));
        assert_eq!(frame[0], -1. / 32.);
        assert_eq!(peer.tick(&mut frame), Some(true));
        assert_eq!(frame, pcm.map(|v| v as f32 / 32768.));
        for _ in 2..FAST_MIN {
            assert_eq!(peer.tick(&mut frame), Some(true));
        }
        assert_eq!(peer.tick(&mut frame), Some(false));
        assert_eq!(frame[0], 32767. / 32768.);
        assert_eq!(frame[FRAME - 1], 0.);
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
            identity: None,
            id: 1,
            seq,
            samples: [seq as i16; FRAME],
            arrived: Instant::now(),
        };
        let mut p = Peer::new(&mk(0));
        for seq in 0..500 {
            assert!(p.accept(mk(seq)));
            assert!(p.packets.len() <= MAX_BACKLOG);
        }
        assert_eq!(p.packets.back().unwrap().0, 499);
        assert!(p.packets.front().unwrap().0 >= 360);
        assert!(p.evicted >= 360);
        let mut a = [0.; FRAME];
        assert_eq!(p.tick(&mut a), Some(true));
        assert!(p.next >= 361);
        assert!(!p.accept(mk(1)));
    }
    #[test]
    fn low_latency_keeps_at_most_forty_ms_queued() {
        let now = Instant::now();
        let mk = |seq| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [2000; FRAME],
            arrived: now + Duration::from_millis(seq as u64 * 50),
        };
        let mut p = Peer::new(&mk(0));
        p.set_low_latency(true);
        for i in 0..100 {
            assert!(p.accept(mk(i)));
            assert!(p.packets.len() <= FAST_MAX + 20);
            assert!(p.target <= FAST_MAX);
        }
        let mut a = [0.; FRAME];
        assert_eq!(p.tick(&mut a), Some(true));
        assert!(p.packets.len() < FAST_MAX + 20);
    }
    #[test]
    fn jitter_recovers_after_transient_stall() {
        let now = Instant::now();
        let mk = |seq, ms| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [2000; FRAME],
            arrived: now + Duration::from_millis(ms),
        };
        let mut p = Peer::new(&mk(0, 0));
        assert!(p.accept(mk(0, 0)));
        assert!(p.accept(mk(1, 100)));
        assert!(p.target >= 10);
        let mut a = [0.; FRAME];
        for i in 2..8500u32 {
            p.accept(mk(i, 100 + i as u64));
            p.tick(&mut a);
        }
        assert!(p.target <= 10, "target={}", p.target);
    }
    #[test]
    fn jitter_rejects_replay() {
        let mk = |seq| Packet {
            identity: None,
            id: 1,
            seq,
            samples: [2000; FRAME],
            arrived: Instant::now(),
        };
        let mut p = Peer::new(&mk(0));
        p.target = 2;
        assert!(p.accept(mk(0)));
        assert!(!p.accept(mk(0)));
        assert!(p.accept(mk(2)));
        assert!(p.accept(mk(1)));
        let mut a = [0.; FRAME];
        assert_eq!(p.tick(&mut a), Some(true));
        assert!(!p.accept(mk(0)));
    }
}
