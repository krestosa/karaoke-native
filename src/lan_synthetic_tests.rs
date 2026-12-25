//! Deterministic LAN stress: production jitter buffer and render reserve, virtual clock.
use super::*;

const RUN_MS: u64 = 60_000;
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    sources: usize,
    quantum: usize,
    jitter: u64,
    loss: u32,
    burst: u32,
    stall: u32,
    drift: i64,
}
#[derive(Default)]
struct Stats {
    played: u64,
    missing: u64,
    unready: u64,
    silent: u64,
    late: u64,
    evicted: u64,
    max_queue: usize,
    longest_gap: u64,
    gap: u64,
}
struct Input {
    events: Vec<(u64, u32)>,
    cursor: usize,
    peer: Option<Peer>,
    stats: Stats,
}
fn signal(seq: u32, source: usize) -> [i16; FRAME] {
    std::array::from_fn(|i| {
        // Two nonstationary components, no external audio or recorded microphone.
        let t = (seq as f64 * FRAME as f64 + i as f64) / 48000.;
        let a = (std::f64::consts::TAU * (170. + source as f64 * 23.) * t).sin();
        let b = (std::f64::consts::TAU * (311. * t + 0.7 * (2.7 * t).sin())).sin();
        ((a * 0.65 + b * 0.35) * 9000.) as i16
    })
}
fn input(c: Case, source: usize) -> Input {
    let mut events = Vec::new();
    let mut rng = 123456789u64 + source as u64 * 911;
    let ppm = if source.is_multiple_of(2) {
        c.drift
    } else {
        -c.drift
    };
    for seq in 0..(RUN_MS / 3 + 20) as u32 {
        if c.loss > 0 && seq > 500 && seq % c.loss < c.burst {
            continue;
        }
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let jitter = if c.jitter == 0 {
            0
        } else {
            (rng >> 32) % (c.jitter + 1)
        };
        let nominal = seq as i64 * 3000;
        let mut at = (nominal + nominal * ppm / 1_000_000).max(0) as u64;
        at += jitter * 1000 + source as u64 * 500;
        // A short Wi-Fi stall holds a batch, then releases it together.
        if c.stall > 0 && seq > 500 && seq % 1000 < 8 {
            at = at.max(((seq / 1000) * 1000 * 3 + c.stall) as u64 * 1000);
        }
        events.push((at, seq));
    }
    events.sort_unstable();
    Input {
        events,
        cursor: 0,
        peer: None,
        stats: Stats::default(),
    }
}
fn run(c: Case) -> Vec<Stats> {
    let now = Instant::now();
    let mut inputs: Vec<_> = (0..c.sources).map(|i| input(c, i)).collect();
    let reserve = render_reserve(c.quantum, true, false);
    let limit = render_queue_limit(c.quantum, true, false);
    let mut output = reserve.div_ceil(FRAME) * FRAME;
    let mut render_underruns = 0;
    let mut max_output = output;
    for ms in 0..RUN_MS {
        let measured = (500..RUN_MS - 500).contains(&ms);
        for (i, input) in inputs.iter_mut().enumerate() {
            while let Some(&(at, seq)) = input.events.get(input.cursor) {
                if at > ms * 1000 {
                    break;
                }
                input.cursor += 1;
                for block in 0..3 {
                    let n = seq * 3 + block;
                    let p = Packet {
                        identity: None,
                        id: i as u64 + 1,
                        seq: n,
                        samples: signal(n, i),
                        arrived: now + Duration::from_micros(at),
                    };
                    let peer = input.peer.get_or_insert_with(|| Peer::new(&p));
                    peer.set_low_latency(true);
                    if !peer.accept(p) && measured {
                        input.stats.late += 1;
                    }
                    if measured {
                        input.stats.evicted += std::mem::take(&mut peer.evicted);
                    } else {
                        peer.evicted = 0;
                    }
                    input.stats.max_queue = input.stats.max_queue.max(peer.packets.len());
                }
            }
        }
        if ms > 0 && ms % (c.quantum / FRAME) as u64 == 0 {
            if output < c.quantum {
                render_underruns += 1;
            }
            output = output.saturating_sub(c.quantum);
        }
        // Same production reserve and per-source tick cadence as network().
        while output < reserve {
            for input in &mut inputs {
                let mut frame = [0.; FRAME];
                let state = input.peer.as_mut().and_then(|p| p.tick(&mut frame));
                if !measured {
                    continue;
                }
                let s = &mut input.stats;
                match state {
                    Some(true) => {
                        s.played += 1;
                        s.gap = 0;
                    }
                    Some(false) => {
                        s.missing += 1;
                        s.gap += 1;
                    }
                    None => {
                        s.unready += 1;
                        s.gap += 1;
                    }
                }
                if frame.iter().all(|v| v.abs() < 1e-7) {
                    s.silent += 1;
                }
                s.longest_gap = s.longest_gap.max(s.gap);
                if let Some(peer) = input.peer.as_mut() {
                    s.evicted += std::mem::take(&mut peer.evicted);
                }
            }
            output += FRAME;
            max_output = max_output.max(output);
        }
    }
    assert_eq!(render_underruns, 0);
    assert!(max_output <= limit);
    let stats: Vec<_> = inputs.into_iter().map(|i| i.stats).collect();
    for s in &stats {
        assert!(s.max_queue <= FAST_MAX + 20);
        assert!(s.played + s.missing + s.unready >= 58_900);
    }
    println!("{} sources={} quantum_ms={} played={} missing={} rebuffer={} silent={} late={} trim={} max_jitter_ms={} longest_missing_ms={} output_queue_ms={:.2}",
        c.name,c.sources,c.quantum/FRAME,
        stats.iter().map(|s|s.played).sum::<u64>(),stats.iter().map(|s|s.missing).sum::<u64>(),
        stats.iter().map(|s|s.unready).sum::<u64>(),stats.iter().map(|s|s.silent).sum::<u64>(),
        stats.iter().map(|s|s.late).sum::<u64>(),stats.iter().map(|s|s.evicted).sum::<u64>(),
        stats.iter().map(|s|s.max_queue).max().unwrap(),stats.iter().map(|s|s.longest_gap).max().unwrap(),
        max_output as f64/FRAME as f64);
    stats
}
#[test]
#[ignore = "60-second virtual stress scenarios; run explicitly with --ignored --nocapture"]
fn synthetic_lan_matrix() {
    let cases = [
        Case {
            name: "clean",
            sources: 1,
            quantum: 144,
            jitter: 0,
            loss: 0,
            burst: 0,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "jitter4",
            sources: 1,
            quantum: 144,
            jitter: 4,
            loss: 0,
            burst: 0,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "four_jitter4",
            sources: 4,
            quantum: 144,
            jitter: 4,
            loss: 0,
            burst: 0,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "shared10_jitter4",
            sources: 4,
            quantum: 480,
            jitter: 4,
            loss: 0,
            burst: 0,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "drift200",
            sources: 4,
            quantum: 144,
            jitter: 4,
            loss: 0,
            burst: 0,
            stall: 0,
            drift: 200,
        },
        Case {
            name: "loss_one",
            sources: 4,
            quantum: 144,
            jitter: 4,
            loss: 500,
            burst: 1,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "loss_two",
            sources: 4,
            quantum: 144,
            jitter: 4,
            loss: 500,
            burst: 2,
            stall: 0,
            drift: 0,
        },
        Case {
            name: "stall25",
            sources: 4,
            quantum: 144,
            jitter: 4,
            loss: 0,
            burst: 0,
            stall: 25,
            drift: 0,
        },
    ];
    for c in cases {
        let stats = run(c);
        if matches!(
            c.name,
            "clean" | "jitter4" | "four_jitter4" | "shared10_jitter4"
        ) {
            for s in stats {
                assert_eq!(
                    (s.missing, s.unready, s.silent, s.late, s.evicted),
                    (0, 0, 0, 0, 0),
                    "{}",
                    c.name
                );
            }
        }
    }
}

// The actual UDP receiver and mixer, with a synthetic render consumer instead of WASAPI.
// The only socket is bound to loopback, and no microphone or speaker is opened.
#[test]
#[ignore = "wall-clock loopback stress; run explicitly"]
fn synthetic_udp_to_mixer() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(25)))
        .unwrap();
    let (tx, rx) = mpsc::sync_channel(256);
    let stop = Arc::new(AtomicBool::new(false));
    let count = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let m = Arc::new(Metrics::default());
    m.low_latency.store(1, Relaxed);
    m.output_quantum.store(144, Relaxed);
    let key = [42; 32];
    let revocations = Arc::new(Revocations::default());
    let state = Shared {
        stop: stop.clone(),
        key,
        tx,
        active: active.clone(),
        ids: Arc::new(AtomicU64::new(1)),
        metrics: m.clone(),
        revocations: revocations.clone(),
    };
    let (p, mut consumer) = HeapRb::<f32>::new(4000).split();
    let (visual, _history) = HeapRb::<f32>::new(512).split();
    let (_replace, incoming) = mpsc::channel();
    let registry: Sources = Arc::new(Mutex::new(BTreeMap::new()));
    let volume_controls = registry.clone();
    let (s, c, metrics) = (stop.clone(), count.clone(), m.clone());
    let mixer = thread::spawn(move || {
        network(
            rx,
            s,
            c,
            metrics,
            (p, incoming),
            visual,
            (registry, revocations),
        )
    });
    m.mixer.set(mixer.thread().clone()).unwrap();
    let udp = thread::spawn(move || native_udp(socket, state));
    struct Cleanup {
        stop: Arc<AtomicBool>,
        metrics: Arc<Metrics>,
        workers: Vec<JoinHandle<()>>,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed);
            self.metrics.wake_mixer();
            for worker in self.workers.drain(..) {
                let _ = worker.join();
            }
        }
    }
    let _cleanup = Cleanup {
        stop: stop.clone(),
        metrics: m.clone(),
        workers: vec![mixer, udp],
    };
    let cipher = cipher(&key);
    let mut clients = Vec::new();
    for i in 0..4u8 {
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.connect(addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut hello = b"KMH2".to_vec();
        hello.extend([i; 8]);
        client.send(&hello).unwrap();
        let mut reply = [0; 128];
        assert_eq!(client.recv(&mut reply).unwrap(), 20);
        assert_eq!(&reply[..12], &[b"KMC2".as_slice(), &[i; 8]].concat());
        let challenge: [u8; 8] = reply[12..20].try_into().unwrap();
        let mut auth = b"KMA2".to_vec();
        auth.extend(challenge);
        auth.extend(encrypt(&cipher, &challenge, u32::MAX, &[]));
        client.send(&auth).unwrap();
        assert_eq!(client.recv(&mut reply).unwrap(), 28);
        assert_eq!(&reply[..4], b"KMO2");
        assert_eq!(
            open(&cipher, &challenge, u32::MAX - 1, &reply[12..28]).as_deref(),
            Some(&[][..])
        );
        clients.push((client, challenge));
    }
    assert_eq!(active.load(Relaxed), 4);
    const DURATION_MS: u64 = 8000;
    let mut events = Vec::new();
    for (source, (_, challenge)) in clients.iter().enumerate() {
        for seq in 0..(DURATION_MS / 3) as u32 {
            let mut pcm = Vec::with_capacity(288);
            for block in 0..3 {
                for sample in signal(seq * 3 + block, source) {
                    pcm.extend(sample.to_le_bytes());
                }
            }
            let mut wire = b"KMD2".to_vec();
            wire.extend(challenge);
            wire.extend(seq.to_be_bytes());
            wire.extend(encrypt(&cipher, challenge, seq, &pcm));
            let delay = if seq % 2 == 0 { 0 } else { 4000 };
            events.push((
                seq as u64 * 3000 + delay + source as u64 * 250,
                source,
                wire,
            ));
        }
    }
    events.sort_unstable_by_key(|e| e.0);
    fn wait_until(t: Instant) {
        loop {
            let remaining = t.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if remaining > Duration::from_micros(250) {
                thread::sleep(remaining - Duration::from_micros(200));
            } else {
                std::hint::spin_loop();
            }
        }
    }
    let start = Instant::now() + Duration::from_millis(150);
    let sink_m = m.clone();
    let sink = thread::spawn(move || {
        let _timing = RealtimeTiming::new();
        let mut underruns = 0u64;
        let mut silent = 0u64;
        let mut max_queue = 0usize;
        let mut snapshot = [0u64; 4];
        let mut muted_callbacks = 0;
        let read = || {
            [
                sink_m.received.load(Relaxed),
                sink_m.played.load(Relaxed),
                sink_m.missing.load(Relaxed),
                sink_m.late.load(Relaxed),
            ]
        };
        for tick in 0..(DURATION_MS / 3) {
            let ms = tick * 3;
            wait_until(start + Duration::from_millis(ms));
            if tick == 167 {
                snapshot = read();
            }
            if tick == 2450 {
                let sources = volume_controls.lock().unwrap();
                assert_eq!(sources.len(), 4);
                sources
                    .values()
                    .next()
                    .unwrap()
                    .volume
                    .store(0f32.to_bits(), Relaxed);
            }
            if tick == 2500 {
                for source in volume_controls.lock().unwrap().values() {
                    source.volume.store(0f32.to_bits(), Relaxed);
                }
                let end = read();
                for (total, before) in snapshot.iter_mut().zip(end) {
                    *total = before.saturating_sub(*total);
                }
            }
            let measure = (167..2500).contains(&tick);
            let mut peak = 0f32;
            let mut empty = 0;
            max_queue = max_queue.max(consumer.occupied_len());
            for _ in 0..144 {
                if let Some(x) = consumer.try_pop() {
                    assert!(x.is_finite());
                    peak = peak.max(x.abs());
                } else {
                    empty += 1;
                }
            }
            sink_m.wake_mixer();
            if (2510..2650).contains(&tick) {
                assert_eq!(empty, 0);
                assert_eq!(peak, 0., "mute must silence actual mixed PCM");
                muted_callbacks += 1;
            }
            if measure {
                underruns += empty;
                if peak < 1e-7 {
                    silent += 1;
                }
            }
        }
        assert_eq!(muted_callbacks, 140);
        println!("LAN_VOLUME_MUTE_PCM=PASS callbacks={muted_callbacks}");
        (snapshot, underruns, silent, max_queue)
    });
    let _timing = RealtimeTiming::new();
    for (at, i, wire) in events {
        wait_until(start + Duration::from_micros(at));
        clients[i].0.send(&wire).unwrap();
    }
    let (s, underruns, silent, max_queue) = sink.join().unwrap();
    println!("LOOPBACK_4 sources=4 measure_ms=6999 received={} played={} missing={} late={} underrun_samples={} silent_callbacks={} render_dropped={} max_output_samples={} active={}",s[0],s[1],s[2],s[3],underruns,silent,m.dropped.load(Relaxed),max_queue,count.load(Relaxed));
    // The wall-clock stress is diagnostic; host scheduling itself can cause jitter.
    assert!(s[0] > 26_000 && s[1] > 25_000, "audio path failed");
    assert_eq!(m.dropped.load(Relaxed), 0);
    assert!(max_queue <= render_queue_limit(144, true, false));
}
