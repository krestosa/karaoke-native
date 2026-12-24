use crate::{
    audio::{Metrics, RemoteOutput},
    dsp::{Denoiser, Resampler, FRAME},
};
use rand::{rngs::OsRng, RngCore};
use ringbuf::{HeapConsumer, HeapProducer, HeapRb};
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    ServerConfig, ServerConnection, StreamOwned,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{protocol::WebSocketConfig, Message, WebSocket};
const MAX_PEERS: usize = 4;
const PORT: u16 = 43822;
const BOOT_PORT: u16 = 43823;
const PAGE: &[u8] = include_bytes!("../web/index.html");
const CSS: &[u8] = include_bytes!("../web/style.css");
const JS: &[u8] = include_bytes!("../web/mic.js");
const WORKLET: &[u8] = include_bytes!("../web/worklet.js");
fn lan_address() -> Result<Ipv4Addr, String> {
    let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    s.connect("192.0.2.1:9").map_err(|e| e.to_string())?;
    match s.local_addr().map_err(|e| e.to_string())? {
        SocketAddr::V4(a) if a.ip().is_private() => Ok(*a.ip()),
        _ => Err("Conectá la PC a una red LAN privada.".into()),
    }
}
struct Identity {
    root: Vec<u8>,
    config: Arc<ServerConfig>,
    expires: i64,
    cached: bool,
}
// Only the IP-bound server key is saved, protected by Windows DPAPI for the
// current user. The ephemeral CA signing key is destroyed after issuing it.
fn dpapi(bytes: &[u8], protect: bool) -> std::io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
fn cache_path(ip: Ipv4Addr) -> Option<std::path::PathBuf> {
    if ip.is_loopback() {
        return None;
    }
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("KaraokeNative")
            .join(format!("identity-{ip}.bin")),
    )
}
#[allow(deprecated)] // The ring provider uses standard TLS 1.3/1.2, without PQ KEMs.
fn server_config(
    root: &[u8],
    leaf: &[u8],
    key: Vec<u8>,
) -> Result<Arc<ServerConfig>, rustls::Error> {
    Ok(Arc::new(
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![
                    CertificateDer::from(leaf.to_vec()),
                    CertificateDer::from(root.to_vec()),
                ],
                PrivatePkcs8KeyDer::from(key).into(),
            )?,
    ))
}
fn load_identity(path: &std::path::Path, ip: Ipv4Addr, now: i64) -> Option<Identity> {
    if std::fs::metadata(path).ok()?.len() > 16384 {
        return None;
    }
    let bytes = dpapi(&std::fs::read(path).ok()?, false).ok()?;
    if bytes.get(..4)? != b"KWC1" || bytes.get(4..8)? != ip.octets() {
        return None;
    }
    let expires = i64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?);
    if expires <= now + 86400 {
        return None;
    }
    let mut offset = 16usize;
    let mut take = || -> Option<Vec<u8>> {
        let n = u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize;
        offset += 4;
        if n == 0 || n > 8192 {
            return None;
        }
        let result = bytes.get(offset..offset + n)?.to_vec();
        offset += n;
        Some(result)
    };
    let root = take()?;
    let leaf = take()?;
    let key = take()?;
    if offset != bytes.len() {
        return None;
    }
    let config = server_config(&root, &leaf, key).ok()?;
    Some(Identity {
        root,
        config,
        expires,
        cached: true,
    })
}
fn save_identity(
    path: &std::path::Path,
    ip: Ipv4Addr,
    expires: i64,
    root: &[u8],
    leaf: &[u8],
    key: &[u8],
) -> std::io::Result<()> {
    let mut blob = b"KWC1".to_vec();
    blob.extend_from_slice(&ip.octets());
    blob.extend_from_slice(&expires.to_be_bytes());
    for bytes in [root, leaf, key] {
        blob.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        blob.extend_from_slice(bytes);
    }
    let encrypted = dpapi(&blob, true)?;
    blob.fill(0);
    std::fs::create_dir_all(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    let mut nonce = [0; 8];
    OsRng.fill_bytes(&mut nonce);
    let temp = path.with_extension(format!("{}.tmp", hex::encode(nonce)));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&encrypted)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
fn identity(ip: Ipv4Addr) -> Result<Arc<Identity>, String> {
    static CACHE: OnceLock<Mutex<HashMap<Ipv4Addr, Arc<Identity>>>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map_err(|_| "Certificado bloqueado")?;
    let now = time::OffsetDateTime::now_utc();
    if let Some(id) = cache
        .get(&ip)
        .filter(|x| x.expires > now.unix_timestamp() + 86400)
    {
        return Ok(id.clone());
    }
    let path = cache_path(ip);
    if let Some(id) = path
        .as_ref()
        .and_then(|p| load_identity(p, ip, now.unix_timestamp()))
    {
        let id = Arc::new(id);
        cache.insert(ip, id.clone());
        return Ok(id);
    }
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
        IsCa, KeyPair, KeyUsagePurpose,
    };
    let result = (|| -> Result<Identity, Box<dyn std::error::Error>> {
        let expires = now + time::Duration::days(365);
        let root_key = KeyPair::generate()?;
        let mut ca = CertificateParams::new(Vec::<String>::new())?;
        ca.distinguished_name = DistinguishedName::new();
        ca.distinguished_name
            .push(DnType::CommonName, format!("Karaoke LAN {ip}"));
        ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        ca.not_before = now - time::Duration::days(1);
        ca.not_after = expires;
        let ca = ca.self_signed(&root_key)?;
        let leaf_key = KeyPair::generate()?;
        let mut leaf = CertificateParams::new(vec![ip.to_string()])?;
        leaf.distinguished_name = DistinguishedName::new();
        leaf.distinguished_name
            .push(DnType::CommonName, ip.to_string());
        leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        leaf.not_before = now - time::Duration::days(1);
        leaf.not_after = expires;
        let cert = leaf.signed_by(&leaf_key, &ca, &root_key)?;
        drop(root_key);
        let root = ca.der().to_vec();
        let leaf = cert.der().to_vec();
        let key = leaf_key.serialize_der();
        let cached = path.as_ref().is_some_and(|p| {
            save_identity(p, ip, expires.unix_timestamp(), &root, &leaf, &key).is_ok()
        });
        let config = server_config(&root, &leaf, key)?;
        Ok(Identity {
            root,
            config,
            expires: expires.unix_timestamp(),
            cached,
        })
    })()
    .map_err(|e| format!("HTTPS: {e}"))?;
    let result = Arc::new(result);
    cache.insert(ip, result.clone());
    Ok(result)
}
fn fingerprint(root: &[u8]) -> String {
    hex::encode_upper(Sha256::digest(root))
        .as_bytes()
        .chunks(4)
        .map(|x| std::str::from_utf8(x).unwrap())
        .collect::<Vec<_>>()
        .join(" ")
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

fn read_header(s: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut b = [0];
    let until = Instant::now() + Duration::from_secs(5);
    while bytes.len() < 8192 && Instant::now() < until {
        s.read_exact(&mut b)?;
        bytes.push(b[0]);
        if bytes.ends_with(b"\r\n\r\n") {
            return Ok(bytes);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "header too large or slow",
    ))
}
fn respond(
    s: &mut impl Write,
    status: &str,
    mime: &str,
    body: &[u8],
    extra: &str,
) -> std::io::Result<()> {
    write!(s,"HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self' wss:; worker-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\nPermissions-Policy: microphone=(self), camera=()\r\n{extra}\r\n",body.len())?;
    s.write_all(body)?;
    s.flush()
}
struct Replay<S> {
    prefix: std::io::Cursor<Vec<u8>>,
    inner: S,
}
impl<S: Read> Read for Replay<S> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.prefix.read(b)?;
        if n > 0 {
            Ok(n)
        } else {
            self.inner.read(b)
        }
    }
}
impl<S: Write> Write for Replay<S> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.inner.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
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
    key: String,
    tx: SyncSender<Packet>,
    active: Arc<AtomicUsize>,
    ids: Arc<AtomicU64>,
    origin: String,
}
fn ws_audio<S: Read + Write>(mut ws: WebSocket<S>, state: &Shared) {
    let Ok(Message::Text(token)) = ws.read() else {
        return;
    };
    if token.as_str() != state.key {
        let _ = ws.send(Message::text("QR vencido o inválido."));
        return;
    }
    let Some(_slot) = slot(&state.active, MAX_PEERS) else {
        let _ = ws.send(Message::text("Hay cuatro micrófonos conectados."));
        return;
    };
    let id = state.ids.fetch_add(1, Relaxed);
    let _ = ws.send(Message::text("ok"));
    let mut last = None;
    let mut ack = Instant::now();
    let mut budget = Instant::now();
    let mut frames = 0;
    while !state.stop.load(Relaxed) {
        match ws.read() {
            Ok(Message::Binary(bytes)) if bytes.len() == 964 => {
                let seq = u32::from_be_bytes(bytes[..4].try_into().unwrap());
                if last.is_some_and(|n| seq <= n) {
                    continue;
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
                let samples = bytes[4..]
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
fn serve_tls(stream: TcpStream, identity: Arc<Identity>, state: Shared) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let Ok(conn) = ServerConnection::new(identity.config.clone()) else {
        return;
    };
    let mut tls = StreamOwned::new(conn, stream);
    let Ok(header) = read_header(&mut tls) else {
        return;
    };
    let request = String::from_utf8_lossy(&header);
    let path = request
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>();
    if path.len() != 3 || path[0] != "GET" {
        return;
    }
    if path[1] == "/audio" {
        let stream = Replay {
            prefix: std::io::Cursor::new(header),
            inner: tls,
        };
        let origin = state.origin.clone();
        let config = WebSocketConfig::default()
            .max_message_size(Some(4096))
            .max_frame_size(Some(4096))
            .max_write_buffer_size(65536)
            .write_buffer_size(4096);
        let callback =
            move |request: &tungstenite::handshake::server::Request,
                  response: tungstenite::handshake::server::Response| {
                if request.uri().path() == "/audio"
                    && request
                        .headers()
                        .get("Origin")
                        .and_then(|v| v.to_str().ok())
                        == Some(origin.as_str())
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
        return;
    }
    let (mime, body) = match path[1] {
        "/" => ("text/html; charset=utf-8", PAGE),
        "/style.css" => ("text/css; charset=utf-8", CSS),
        "/mic.js" => ("text/javascript; charset=utf-8", JS),
        "/worklet.js" => ("text/javascript; charset=utf-8", WORKLET),
        _ => {
            let _ = respond(&mut tls, "404 Not Found", "text/plain", b"Not found", "");
            return;
        }
    };
    let _ = respond(&mut tls, "200 OK", mime, body, "");
    tls.conn.send_close_notify();
    let _ = tls.flush();
}
fn bootstrap(mut stream: TcpStream, root: &[u8]) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let Ok(h) = read_header(&mut stream) else {
        return;
    };
    let request = String::from_utf8_lossy(&h);
    if request.starts_with("GET /karaoke-ca.cer ") {
        let _ = respond(
            &mut stream,
            "200 OK",
            "application/x-x509-ca-cert",
            root,
            "Content-Disposition: attachment; filename=\"karaoke-ca.cer\"\r\n",
        );
    } else {
        let _ = respond(&mut stream, "404 Not Found", "text/plain", b"Not found", "");
    }
}
pub struct Lan {
    pub output: RemoteOutput,
    pub history: HeapConsumer<f32>,
    pub url: String,
    pub trust_url: String,
    pub fingerprint: String,
    pub certificate_cached: bool,
    pub peers: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    http: Option<JoinHandle<()>>,
    trust: Option<JoinHandle<()>>,
}
impl Lan {
    pub fn start(output: Option<&cpal::Device>, gain: f32, noise: f32) -> Result<Self, String> {
        Self::bind(lan_address()?, PORT, BOOT_PORT, output, gain, noise)
    }
    fn bind(
        ip: Ipv4Addr,
        port: u16,
        boot: u16,
        output: Option<&cpal::Device>,
        gain: f32,
        noise: f32,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(ip, port))
            .map_err(|e| format!("HTTPS local: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let trust_listener = TcpListener::bind(SocketAddrV4::new(ip, boot))
            .map_err(|e| format!("Certificado local: {e}"))?;
        let boot = trust_listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        trust_listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        let identity = identity(ip)?;
        let fingerprint = fingerprint(&identity.root);
        let certificate_cached = identity.cached;
        let (output, p) = RemoteOutput::start(output, gain, noise)?;
        let (visual, history) = HeapRb::new(512).split();
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        let key = hex::encode(key);
        let origin = format!("https://{ip}:{port}");
        let url = format!("{origin}/#{key}");
        let trust_url = format!("http://{ip}:{boot}/karaoke-ca.cer");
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
            origin,
        };
        let root = identity.root.clone();
        let http = thread::spawn(move || {
            let connections = Arc::new(AtomicUsize::new(0));
            let mut jobs: Vec<(TcpStream, JoinHandle<()>)> = Vec::new();
            while !state.stop.load(Relaxed) {
                jobs.retain(|(_, j)| !j.is_finished());
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Some(guard) = slot(&connections, 16) {
                            let identity = identity.clone();
                            let state = state.clone();
                            if let Ok(handle) = stream.try_clone() {
                                jobs.push((
                                    handle,
                                    thread::spawn(move || {
                                        let _guard = guard;
                                        serve_tls(stream, identity, state);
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
        let s = stop.clone();
        let trust = thread::spawn(move || {
            while !s.load(Relaxed) {
                match trust_listener.accept() {
                    Ok((stream, _)) => bootstrap(stream, &root),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20))
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            output,
            history,
            url,
            trust_url,
            fingerprint,
            certificate_cached,
            peers,
            stop,
            worker: Some(worker),
            http: Some(http),
            trust: Some(trust),
        })
    }
}
impl Drop for Lan {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        if let Some(h) = self.http.take() {
            let _ = h.join();
        }
        if let Some(h) = self.trust.take() {
            let _ = h.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jitter_rejects_replay_and_bounds() {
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
        assert!(p.tick(0., &mut a, &mut b));
        assert!(p.tick(0., &mut a, &mut b));
    }
    #[test]
    fn dpapi_roundtrip_and_tamper() {
        let original = b"Karaoke test data";
        let mut encrypted = dpapi(original, true).unwrap();
        assert_ne!(encrypted.as_slice(), original);
        assert_eq!(dpapi(&encrypted, false).unwrap(), original);
        let n = encrypted.len();
        encrypted[n / 2] ^= 1;
        assert!(dpapi(&encrypted, false).is_err());
    }
    #[test]
    fn connection_limit() {
        let c = Arc::new(AtomicUsize::new(0));
        let a = slot(&c, 1).unwrap();
        assert!(slot(&c, 1).is_none());
        drop(a);
        assert!(slot(&c, 1).is_some());
    }
}
#[allow(deprecated)]
fn client(
    addr: &str,
    root: &[u8],
) -> Result<StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(root.to_vec()))
        .map_err(|e| e.to_string())?;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let ip = addr.parse::<SocketAddr>().map_err(|e| e.to_string())?.ip();
    let name = rustls::pki_types::ServerName::IpAddress(ip.into());
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    let stream = TcpStream::connect(addr).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    Ok(StreamOwned::new(conn, stream))
}
pub fn loopback_test() -> Result<(), String> {
    let mut lan = Lan::bind(Ipv4Addr::LOCALHOST, 0, 0, None, 0., 0.)?;
    let (origin, key) = lan.url.split_once("/#").ok_or("URL")?;
    let addr = origin.strip_prefix("https://").ok_or("URL")?;
    let root = identity(Ipv4Addr::LOCALHOST)?.root.clone();
    let mut tls = client(addr, &root)?;
    tls.write_all(
        format!("GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    let mut page = Vec::new();
    let _ = tls.read_to_end(&mut page);
    if !page.starts_with(b"HTTP/1.1 200") || !page.ends_with(PAGE) {
        return Err("HTTPS page mismatch".into());
    }
    use tungstenite::client::IntoClientRequest;
    let mut sockets = Vec::new();
    for i in 0..5 {
        let mut request = format!("wss://{addr}/audio")
            .into_client_request()
            .map_err(|e| e.to_string())?;
        request
            .headers_mut()
            .insert("Origin", origin.parse().unwrap());
        let (mut socket, _) =
            tungstenite::client(request, client(addr, &root)?).map_err(|e| e.to_string())?;
        socket
            .send(Message::text(if i == 0 { "invalid" } else { key }))
            .map_err(|e| e.to_string())?;
        let response = socket.read().map_err(|e| e.to_string())?;
        if i == 0 {
            if response == Message::text("ok") {
                return Err("accepted invalid key".into());
            }
            continue;
        }
        if response != Message::text("ok") {
            return Err("failed auth".into());
        }
        sockets.push(socket);
    }
    for seq in 0u32..60 {
        for socket in &mut sockets {
            let mut bytes = seq.to_be_bytes().to_vec();
            bytes.extend_from_slice(&[5; 960]);
            socket
                .send(Message::binary(bytes))
                .map_err(|e| e.to_string())?;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut bars = 0;
    let mut max = 0.0f32;
    while let Some(v) = lan.history.pop() {
        bars += 1;
        max = max.max(v);
    }
    let count = lan.peers.load(Relaxed);
    let errors = lan.output.metrics.errors.load(Relaxed);
    let frames = lan.output.metrics.processed.load(Relaxed);
    if count != 4 || errors != 0 || bars == 0 || max == 0. {
        return Err(format!(
            "test failed peers={count} errors={errors} bars={bars} max={max}"
        ));
    }
    println!("HTTPS=ok WSS=ok auth=ok peers={count} frames={frames} bars={bars} errors={errors}");
    Ok(())
}

pub fn browser_test_server() -> Result<(), String> {
    let lan = Lan::bind(Ipv4Addr::LOCALHOST, 0, 0, None, 0.0, 0.0)?;
    println!("URL={} CERT={}", lan.url, lan.trust_url);
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    // Harness sends a line after its checks. A closed pipe also stops the server.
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

pub fn address_test() -> Result<(), String> {
    let ip = lan_address()?;
    let lan = Lan::start(None, 0.0, 0.0)?;
    let addr = lan
        .url
        .split_once("/#")
        .ok_or("URL")?
        .0
        .strip_prefix("https://")
        .ok_or("URL")?
        .to_owned();
    let root = identity(ip)?.root.clone();
    let mut tls = client(&addr, &root)?;
    tls.write_all(
        format!("GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    let mut page = Vec::new();
    tls.read_to_end(&mut page).map_err(|e| e.to_string())?;
    if !page.starts_with(b"HTTP/1.1 200") || !page.ends_with(PAGE) {
        return Err("LAN HTTPS page mismatch".into());
    }
    let boot = lan
        .trust_url
        .strip_prefix("http://")
        .ok_or("URL")?
        .split('/')
        .next()
        .ok_or("URL")?
        .to_owned();
    let mut stream = TcpStream::connect(&boot).map_err(|e| e.to_string())?;
    stream
        .write_all(
            format!("GET /karaoke-ca.cer HTTP/1.1\r\nHost: {boot}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|e| e.to_string())?;
    if !response.starts_with(b"HTTP/1.1 200") || !response.ends_with(&root) {
        return Err("CA download mismatch".into());
    }
    let cached = lan.certificate_cached;
    let hash = hex::encode(Sha256::digest(&root));
    drop(lan);
    if TcpStream::connect(&addr).is_ok() || TcpStream::connect(&boot).is_ok() {
        return Err("Listener not closed".into());
    }
    println!("LAN HTTPS=ok CA=ok closed=ok cached={cached} fingerprint={hash}");
    Ok(())
}
