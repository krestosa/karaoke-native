// Diagnostic harness only; the distributed UI is the WinUI 3 shell in ui/.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[allow(dead_code)]
mod audio;
mod dsp;
#[allow(dead_code)]
mod lan;
mod wasapi;
use std::{sync::atomic::Ordering::Relaxed, time::Duration};
fn main() {
    if std::env::args().any(|a| a == "--period-test") {
        if let Err(e) = wasapi::probe() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--web-test-server" || a == "--web-test-server-fast") {
        if let Err(e) =
            lan::browser_test_server(std::env::args().any(|a| a == "--web-test-server-fast"))
        {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--lan-test") {
        if let Err(e) = lan::loopback_test() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| {
        a == "--audio-test"
            || a == "--audio-test-direct"
            || a == "--audio-test-gate"
            || a == "--audio-test-fast"
    }) {
        let gate = std::env::args().any(|a| a == "--audio-test-gate");
        let fast = std::env::args().any(|a| a == "--audio-test-fast");
        let threshold = if gate {
            1.
        } else if fast {
            0.007943282
        } else {
            0.
        };
        match audio::Monitor::start(None, None, 0., threshold) {
            Ok(mut m) => {
                // Exclude driver startup from steady-state counters.
                std::thread::sleep(Duration::from_millis(1500));
                let drop0 = m.metrics.dropped.load(Relaxed);
                let miss0 = m.metrics.underruns.load(Relaxed);
                let silence0 = m.metrics.output_silence.load(Relaxed);
                let mut queue = 0u64;
                let mut maxq = 0u32;
                let mut after = 0u64;
                for _ in 0..200 {
                    std::thread::sleep(Duration::from_millis(20));
                    let q = m.metrics.output_queue.load(Relaxed);
                    queue += q as u64;
                    maxq = maxq.max(q);
                    after += m.metrics.output_queue_after.load(Relaxed) as u64;
                }
                println!(
                    "quantum={} queue_mean_ms={:.2} queue_max_ms={:.2} queue_after_mean_ms={:.2}",
                    m.metrics.output_quantum.load(Relaxed),
                    queue as f64 / 9600.,
                    maxq as f64 / 48.,
                    after as f64 / 9600.
                );
                println!("output_frames={} silence={} capture_drop={} trim={} min_quantum={} max_quantum={}",m.metrics.output_frames.load(Relaxed),m.metrics.output_silence.load(Relaxed),m.metrics.capture_dropped.load(Relaxed),m.metrics.render_trimmed.load(Relaxed),m.metrics.min_quantum.load(Relaxed),m.metrics.max_quantum.load(Relaxed));
                println!(
                    "steady_dropped={} steady_underruns={} steady_silence={} startup_trimmed={}",
                    m.metrics.dropped.load(Relaxed) - drop0,
                    m.metrics.underruns.load(Relaxed) - miss0,
                    m.metrics.output_silence.load(Relaxed) - silence0,
                    m.metrics.startup_trimmed.load(Relaxed)
                );
                let frames = m.metrics.frames.load(Relaxed);
                let processed = m.metrics.processed.load(Relaxed);
                let errors = m.metrics.errors.load(Relaxed);
                let mut bars = 0;
                while m.history.pop().is_some() {
                    bars += 1;
                }
                println!("threshold={threshold} frames={frames} processed={processed} visual_bars={bars} errors={errors} underruns={} dropped={} queue_ms={}",m.metrics.underruns.load(Relaxed),m.metrics.dropped.load(Relaxed),m.metrics.output_queue.load(Relaxed)*1000/48000);
                if gate {
                    let raw = f32::from_bits(m.metrics.gate_input.load(Relaxed));
                    let filtered = f32::from_bits(m.metrics.gate_output.load(Relaxed));
                    println!(
                        "GATE_RAW={raw} GATE_OUT={filtered} GATE_OPEN={}",
                        m.metrics.gate_open.load(Relaxed)
                    );
                    if raw == 0. || filtered != 0. || m.metrics.gate_open.load(Relaxed) != 0 {
                        std::process::exit(1);
                    }
                }
                if frames == 0 || processed == 0 || bars == 0 || errors > 0 {
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    eprintln!("Diagnostic harness. Run Karaoke.exe (WinUI 3) for the application.");
}
