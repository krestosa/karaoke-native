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
    if std::env::args()
        .any(|a| a == "--audio-test" || a == "--audio-test-direct" || a == "--audio-test-gate")
    {
        let gate = std::env::args().any(|a| a == "--audio-test-gate");
        let strength = if std::env::args().any(|a| a == "--audio-test-direct") {
            0.0
        } else {
            1.0
        };
        match audio::Monitor::start(None, None, 0.0, strength, if gate { 1. } else { 0. }) {
            Ok(mut m) => {
                std::thread::sleep(Duration::from_millis(1000));
                let frames = m.metrics.frames.load(Relaxed);
                let processed = m.metrics.processed.load(Relaxed);
                let errors = m.metrics.errors.load(Relaxed);
                let mut bars = 0;
                while m.history.pop().is_some() {
                    bars += 1;
                }
                println!("strength={strength} frames={frames} processed={processed} visual_bars={bars} errors={errors} underruns={} dropped={} queue_ms={}",m.metrics.underruns.load(Relaxed),m.metrics.dropped.load(Relaxed),m.metrics.output_queue.load(Relaxed)*1000/48000);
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
