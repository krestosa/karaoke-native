use crate::{
    audio::{Metrics, RemoteOutput},
    dsp::{Denoiser, Resampler, FRAME},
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
        Arc,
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
struct Packet {
    id: u64,
    seq: u32,
    rate: u32,
    samples: Vec<i16>,
}
struct Peer {
    id: u64,
    last: Instant,
    rate: u32,
    next: u32,
    started: bool,
    packets: BTreeMap<u32, Vec<i16>>,
    resample: Resampler,
    denoise: Denoiser,
    misses: u8,
}
impl Peer {
    fn new(p: &Packet) -> Self {
        Self {
            id: p.id,
            last: Instant::now(),
            rate: p.rate,
            next: p.seq,
            started: false,
            packets: BTreeMap::new(),
            resample: Resampler::new(p.rate),
            denoise: Denoiser::new(),
            misses: 0,
        }
    }
    fn accept(&mut self, p: Packet) -> bool {
        if p.rate != self.rate || p.seq < self.next || self.packets.contains_key(&p.seq) {
            return false;
        }
        // A long discontinuity resets the playout queue, rather than building latency.
        if p.seq - self.next > 24 {
            self.packets.clear();
            self.next = p.seq;
            self.started = false;
            self.misses = 0;
            self.resample = Resampler::new(self.rate);
            self.denoise = Denoiser::new();
        }
        if self.packets.len() >= 12 {
            return false;
        }
        self.last = Instant::now();
        self.packets.insert(p.seq, p.samples);
        true
    }
    fn tick(&mut self, strength: f32, raw: &mut [f32; FRAME], filtered: &mut [f32; FRAME]) -> bool {
        if !self.started {
            if self.packets.len() < 3 {
                return false;
            }
            if let Some((&first, _)) = self.packets.first_key_value() {
                self.next = first;
            }
            self.started = true;
            self.misses = 0;
        }
        let packet = self.packets.remove(&self.next);
        if packet.is_some() {
            self.misses = 0;
            self.next = self.next.saturating_add(1);
        } else if self.packets.is_empty() {
            self.misses += 1;
            if self.misses >= 3 {
                self.started = false;
                self.misses = 0;
            }
        } else {
            self.next = self.next.saturating_add(1);
        }
        let mut k = 0usize;
        for n in 0..self.rate as usize / 100 {
            let s = packet.as_ref().map(|v| v[n] as f32 / 32768.).unwrap_or(0.0);
            self.resample.push(s, |x| {
                self.denoise.push(x, strength, |a, b| {
                    if k < FRAME {
                        raw[k] += a;
                        filtered[k] += b;
                        k += 1;
                    }
                });
            });
        }
        true
    }
}

fn network(
    rx: Receiver<Packet>,
    stop: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
    m: Arc<Metrics>,
    mut out: HeapProducer<f32>,
    mut history: HeapProducer<f32>,
) {
    let mut peers: Vec<Peer> = Vec::new();
    let period = Duration::from_millis(10);
    let mut next_tick = Instant::now();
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
            let peer = if let Some(i) = peers.iter().position(|s| s.id == p.id) {
                &mut peers[i]
            } else {
                if peers.len() >= MAX_PEERS {
                    continue;
                }
                peers.push(Peer::new(&p));
                peers.last_mut().unwrap()
            };
            peer.accept(p);
        }
        let now = Instant::now();
        peers.retain(|p| now.saturating_duration_since(p.last) < Duration::from_secs(2));
        count.store(peers.len(), Relaxed);
        if now >= next_tick {
            if now.duration_since(next_tick) > period * 3 {
                next_tick = now;
            }
            next_tick += period;
            let strength = f32::from_bits(m.noise.load(Relaxed)).clamp(0., 1.);
            let mut raw = [0.0; FRAME];
            let mut filtered = [0.0; FRAME];
            let mut active = 0usize;
            for p in &mut peers {
                if p.tick(strength, &mut raw, &mut filtered) {
                    active += 1;
                }
            }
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
                let _ = state.tx.try_send(Packet {
                    id,
                    seq,
                    rate: 48000,
                    samples,
                });
                if ack.elapsed() > Duration::from_millis(250) {
                    if ws.send(Message::text("ack")).is_err() {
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
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let config = WebSocketConfig::default()
        .max_message_size(Some(4096))
        .max_frame_size(Some(4096))
        .max_write_buffer_size(65536)
        .write_buffer_size(4096);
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
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    server: Option<JoinHandle<()>>,
}
impl Lan {
    pub fn start(output: Option<&cpal::Device>, gain: f32, noise: f32) -> Result<Self, String> {
        Self::bind(lan_address()?, PORT, output, gain, noise)
    }
    fn bind(
        ip: Ipv4Addr,
        port: u16,
        output: Option<&cpal::Device>,
        gain: f32,
        noise: f32,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(ip, port))
            .map_err(|e| format!("Servidor LAN: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let (output, p) = RemoteOutput::start(output, gain, noise)?;
        let (visual, history) = HeapRb::new(512).split();
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        let url = format!("{PAGE}#host={ip}:{port}&key={}", hex::encode(key));
        let stop = Arc::new(AtomicBool::new(false));
        let peers = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel(128);
        let (s, c, m) = (stop.clone(), peers.clone(), output.metrics.clone());
        let worker = thread::spawn(move || network(rx, s, c, m, p, visual));
        let state = Shared {
            stop: stop.clone(),
            key,
            tx,
            active: Arc::new(AtomicUsize::new(0)),
            ids: Arc::new(AtomicU64::new(1)),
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
    fn jitter_rejects_replay() {
        let mk = |seq| Packet {
            id: 1,
            seq,
            rate: 48000,
            samples: vec![2000; 480],
        };
        let mut p = Peer::new(&mk(0));
        assert!(p.accept(mk(0)));
        assert!(!p.accept(mk(0)));
        assert!(p.accept(mk(2)));
        assert!(p.accept(mk(1)));
        let (mut a, mut b) = ([0.; FRAME], [0.; FRAME]);
        assert!(p.tick(0., &mut a, &mut b));
        assert!(!p.accept(mk(0)));
    }
}
pub fn loopback_test() -> Result<(), String> {
    let mut lan = Lan::bind(Ipv4Addr::LOCALHOST, 0, None, 0., 0.)?;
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
    let host = host.to_owned();
    drop(lan);
    if TcpStream::connect(host).is_ok() {
        return Err("listener open".into());
    }
    println!("WS=ok AES-GCM=ok auth=ok peers={count} frames={frames} errors={errors} closed=ok");
    Ok(())
}
pub fn browser_test_server() -> Result<(), String> {
    let lan = Lan::start(None, 0.0, 0.0)?;
    println!("URL={}", lan.url);
    use std::io::Write;
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    println!(
        "PEERS={} FRAMES={} FILTERED={} ERRORS={}",
        lan.peers.load(Relaxed),
        lan.output.metrics.processed.load(Relaxed),
        f32::from_bits(lan.output.metrics.filtered_rms.load(Relaxed)),
        lan.output.metrics.errors.load(Relaxed)
    );
    Ok(())
}
