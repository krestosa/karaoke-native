// Diagnostic harness only; the distributed UI is the WinUI 3 shell in ui/.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[allow(dead_code)]
mod audio;
mod dsp;
use ringbuf::traits::Consumer;
#[allow(dead_code)]
mod lan;
mod native_audio;
mod wasapi;
use std::{sync::atomic::Ordering::Relaxed, time::Duration};
fn main() {
    if std::env::args().any(|a| a == "--native-test-server") {
        if let Err(e) = lan::native_test_server() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--period-modes") {
        if let Err(e) = wasapi::probe_modes() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--period-test") {
        if let Err(e) = wasapi::probe() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        use cpal::traits::{DeviceTrait, HostTrait};
        let host = cpal::default_host();
        for (label, d) in [
            ("input", host.default_input_device()),
            ("output", host.default_output_device()),
        ] {
            if let Some(d) = d {
                println!("{label} device={}", d.name().unwrap_or_default());
            }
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
    if std::env::args().any(|a| a == "--lan-test" || a == "--lan-test-fast") {
        if let Err(e) = lan::loopback_test() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().any(|a| a == "--audio-test" || a == "--audio-test-direct") {
        use cpal::traits::HostTrait;
        let host = cpal::default_host();
        let explicit = std::env::args().any(|a| a == "--explicit-devices");
        let input = if explicit {
            host.default_input_device()
        } else {
            None
        };
        let output = if explicit {
            host.default_output_device()
        } else {
            None
        };
        match audio::Monitor::start(input.as_ref(), output.as_ref(), 0.) {
            Ok(mut m) => {
                // Exclude driver startup from steady-state counters.
                std::thread::sleep(Duration::from_millis(1500));
                let drop0 = m.metrics.dropped.load(Relaxed);
                let miss0 = m.metrics.underruns.load(Relaxed);
                let silence0 = m.metrics.output_silence.load(Relaxed);
                println!("backend={} mmcss={} input_period_us={} output_period_us={} endpoint_latency_us={}",m.metrics.native_backend.load(Relaxed),m.metrics.mmcss.load(Relaxed),m.metrics.input_period_us.load(Relaxed),m.metrics.output_period_us.load(Relaxed),m.metrics.endpoint_latency_us.load(Relaxed));
                println!("exclusive_capture={} capture_rate={} capture_packet_min={} capture_packet_max={}",m.metrics.exclusive_capture.load(Relaxed),m.metrics.capture_rate.load(Relaxed),m.metrics.capture_packet_min.load(Relaxed),m.metrics.capture_packet_max.load(Relaxed));
                let mut queue = 0u64;
                let mut maxq = 0u32;
                let mut after = 0u64;
                let mut padding = 0u64;
                let discontinuity0 = m.metrics.capture_discontinuities.load(Relaxed);
                for _ in 0..200 {
                    std::thread::sleep(Duration::from_millis(20));
                    let q = m.metrics.output_queue.load(Relaxed);
                    queue += q as u64;
                    maxq = maxq.max(q);
                    after += m.metrics.output_queue_after.load(Relaxed) as u64;
                    padding += m.metrics.endpoint_padding_us.load(Relaxed) as u64;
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
                println!(
                    "padding_after_mean_ms={:.3} steady_capture_discontinuities={}",
                    padding as f64 / 200000.,
                    m.metrics.capture_discontinuities.load(Relaxed) - discontinuity0
                );
                let frames = m.metrics.frames.load(Relaxed);
                let processed = m.metrics.processed.load(Relaxed);
                let errors = m.metrics.errors.load(Relaxed);
                let mut bars = 0;
                while m.history.try_pop().is_some() {
                    bars += 1;
                }
                println!("frames={frames} processed={processed} visual_bars={bars} errors={errors} underruns={} dropped={} queue_ms={}",m.metrics.underruns.load(Relaxed),m.metrics.dropped.load(Relaxed),m.metrics.output_queue.load(Relaxed)*1000/48000);
                if frames == 0
                    || processed == 0
                    || bars == 0
                    || errors > 0
                    || m.metrics.output_frames.load(Relaxed) == 0
                    || m.metrics.underruns.load(Relaxed) != miss0
                    || m.metrics.dropped.load(Relaxed) != drop0
                    || m.metrics.output_silence.load(Relaxed) != silence0
                    || m.metrics.capture_discontinuities.load(Relaxed) != discontinuity0
                    || (std::env::args().any(|a| a == "--require-exclusive")
                        && m.metrics.exclusive_capture.load(Relaxed) != 1)
                    || (std::env::args().any(|a| a == "--require-native")
                        && m.metrics.native_backend.load(Relaxed) != 1)
                {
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
