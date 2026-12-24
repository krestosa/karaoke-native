// Portable Rust audio engine, called on a single WinUI dispatcher thread.
#[allow(dead_code)]
mod audio;
mod dsp;
#[allow(dead_code)]
mod lan;
use audio::Metrics;
use serde_json::{json, Value};
use std::{ffi::CString, os::raw::c_char, sync::atomic::Ordering::Relaxed};

pub struct Engine {
    monitor: Option<audio::Monitor>,
    lan: Option<lan::Lan>,
    inputs: Vec<cpal::Device>,
    outputs: Vec<cpal::Device>,
    input: usize,
    output: usize,
    gain: f32,
    noise: f32,
    threshold: f32,
    fast: bool,
}
impl Engine {
    fn new() -> Self {
        Self {
            monitor: None,
            lan: None,
            inputs: audio::devices(true),
            outputs: audio::devices(false),
            input: 0,
            output: 0,
            gain: 0.2,
            noise: suppression(0.3),
            threshold: 0.3,
            fast: false,
        }
    }
    fn start_pc(&mut self) -> Result<(), String> {
        if self.monitor.is_some() {
            return Ok(());
        }
        self.monitor = Some(audio::Monitor::start(
            self.input.checked_sub(1).and_then(|n| self.inputs.get(n)),
            self.output.checked_sub(1).and_then(|n| self.outputs.get(n)),
            self.gain,
            self.noise,
            amplitude(self.threshold),
        )?);
        Ok(())
    }
    fn start_lan(&mut self) -> Result<(), String> {
        if self.lan.is_some() {
            return Ok(());
        }
        let l = lan::Lan::start(
            self.output.checked_sub(1).and_then(|n| self.outputs.get(n)),
            1.,
            suppression(0.3),
            amplitude(0.3),
        )?;
        l.output.metrics.independent_sources.store(1, Relaxed);
        l.output
            .metrics
            .low_latency
            .store(self.fast as u32, Relaxed);
        self.lan = Some(l);
        Ok(())
    }
    fn wave(&mut self, out: &mut [f32]) -> usize {
        let mut count = 0;
        if let Some(m) = &mut self.monitor {
            while count < out.len() {
                let Some(v) = m.history.pop() else {
                    break;
                };
                out[count] = v;
                count += 1;
            }
        }
        if let Some(l) = &mut self.lan {
            let mut i = 0;
            while i < out.len() {
                let Some(v) = l.history.pop() else {
                    break;
                };
                if i < count {
                    out[i] = out[i].max(v);
                } else {
                    out[i] = v;
                    count += 1;
                }
                i += 1;
            }
        }
        count
    }
    fn snapshot(&mut self) -> Value {
        let mut sources = vec![
            json!({"id":0,"name":"Micrófono PC","active":self.monitor.is_some(),"gain":self.gain,"noise":self.noise,"threshold":self.threshold,"raw":self.monitor.as_ref().map_or(0.,|m|level(&m.metrics,true)),"filtered":self.monitor.as_ref().map_or(0.,|m|level(&m.metrics,false))}),
        ];
        let mut metrics = json!({});
        if let Some(l) = &self.lan {
            if let Ok(map) = l.sources.lock() {
                for (id, s) in map.iter() {
                    let m = &s.metrics;
                    sources.push(json!({"id":id,"name":format!("Wi-Fi {id}"),"active":true,"gain":f32::from_bits(m.gain.load(Relaxed)),"noise":f32::from_bits(m.noise.load(Relaxed)),"threshold":normalized(f32::from_bits(m.threshold.load(Relaxed))),"raw":level(m,true),"filtered":level(m,false)}));
                }
            }
            let m = &l.output.metrics;
            metrics = json!({"jitter":m.jitter_frames.load(Relaxed)*10,"output":m.output_queue.load(Relaxed)*1000/48000,"missing":m.missing.load(Relaxed)+m.late.load(Relaxed),"underruns":m.underruns.load(Relaxed)});
        }
        json!({"sources":sources,"pc":self.monitor.is_some(),"lan":self.lan.is_some(),"metrics":metrics,"error":self.monitor.as_ref().is_some_and(|m|m.metrics.errors.load(Relaxed)>0)||self.lan.as_ref().is_some_and(|l|l.output.metrics.errors.load(Relaxed)>0)})
    }
    fn controls(&mut self, id: u64, gain: f32, threshold: f32) -> Result<(), String> {
        if ![gain, threshold]
            .iter()
            .all(|v| v.is_finite() && *v >= 0. && *v <= 1.)
        {
            return Err("Ajuste fuera de rango".into());
        }
        let noise = suppression(threshold);
        if id == 0 {
            self.gain = gain;
            self.noise = noise;
            self.threshold = threshold;
            if let Some(m) = &self.monitor {
                update(&m.metrics, gain, noise, threshold);
            }
            return Ok(());
        }
        let l = self.lan.as_ref().ok_or("Wi-Fi inactivo")?;
        let map = l.sources.lock().map_err(|_| "Mezclador no disponible")?;
        let s = map.get(&id).ok_or("Micrófono desconectado")?;
        update(&s.metrics, gain, noise, threshold);
        s.customized.store(true, Relaxed);
        Ok(())
    }
}
fn level(m: &Metrics, raw: bool) -> f32 {
    f32::from_bits(if raw {
        m.gate_input.load(Relaxed)
    } else {
        m.gate_output.load(Relaxed)
    })
}
// One slider: exact RMS gate threshold and monotonic neural suppression.
fn suppression(v: f32) -> f32 {
    1.0 - (1.0 - v).powi(3)
}
fn amplitude(v: f32) -> f32 {
    if v <= 0. {
        0.
    } else {
        10f32.powf((v * 60. - 60.) / 20.)
    }
}
fn normalized(v: f32) -> f32 {
    if v <= 0. {
        0.
    } else {
        ((20. * v.log10() + 60.) / 60.).clamp(0., 1.)
    }
}
fn update(m: &Metrics, g: f32, n: f32, t: f32) {
    m.set_gain(g);
    m.noise.store(n.to_bits(), Relaxed);
    m.threshold.store(amplitude(t).to_bits(), Relaxed);
}
fn string(v: Value) -> *mut c_char {
    CString::new(v.to_string()).unwrap().into_raw()
}
fn result(r: Result<(), String>) -> *mut c_char {
    string(match r {
        Ok(()) => json!({"ok":true}),
        Err(e) => json!({"ok":false,"error":e}),
    })
}
#[no_mangle]
pub extern "C" fn karaoke_new() -> *mut Engine {
    Box::into_raw(Box::new(Engine::new()))
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_free(p: *mut Engine) {
    if !p.is_null() {
        drop(Box::from_raw(p));
    }
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_string_free(p: *mut c_char) {
    if !p.is_null() {
        drop(CString::from_raw(p));
    }
}
// Caller owns the bounded output array; no JSON, allocation or mutex on this path.
#[no_mangle]
pub unsafe extern "C" fn karaoke_wave(p: *mut Engine, out: *mut f32, len: usize) -> usize {
    if p.is_null() || out.is_null() || len == 0 {
        return 0;
    }
    (&mut *p).wave(std::slice::from_raw_parts_mut(out, len.min(512)))
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_snapshot(p: *mut Engine) -> *mut c_char {
    string((&mut *p).snapshot())
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_pc(p: *mut Engine, on: i32) -> *mut c_char {
    let e = &mut *p;
    result(if on != 0 {
        e.start_pc()
    } else {
        e.monitor = None;
        Ok(())
    })
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_lan(p: *mut Engine, on: i32) -> *mut c_char {
    let e = &mut *p;
    result(if on != 0 {
        e.start_lan()
    } else {
        e.lan = None;
        Ok(())
    })
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_controls(p: *mut Engine, id: u64, g: f32, t: f32) -> *mut c_char {
    result((&mut *p).controls(id, g, t))
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_fast(p: *mut Engine, on: i32) {
    let e = &mut *p;
    e.fast = on != 0;
    if let Some(l) = &e.lan {
        l.output.metrics.low_latency.store(on as u32, Relaxed);
    }
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_devices(p: *mut Engine, refresh: i32) -> *mut c_char {
    let e = &mut *p;
    if refresh != 0 && e.monitor.is_none() && e.lan.is_none() {
        e.inputs = audio::devices(true);
        e.outputs = audio::devices(false);
        e.input = 0;
        e.output = 0;
    }
    string(
        json!({"inputs":e.inputs.iter().map(audio::name).collect::<Vec<_>>(),"outputs":e.outputs.iter().map(audio::name).collect::<Vec<_>>(),"input":e.input,"output":e.output}),
    )
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_select(p: *mut Engine, i: usize, o: usize) -> *mut c_char {
    let e = &mut *p;
    result(if e.monitor.is_some() || e.lan.is_some() {
        Err("Detené las entradas primero".into())
    } else if i > e.inputs.len() || o > e.outputs.len() {
        Err("Dispositivo inválido".into())
    } else {
        e.input = i;
        e.output = o;
        Ok(())
    })
}
#[no_mangle]
pub unsafe extern "C" fn karaoke_qr(p: *mut Engine) -> *mut c_char {
    let e = &mut *p;
    if let Some(l) = &e.lan {
        match qrcode::QrCode::new(l.url.as_bytes()) {
            Ok(q) => {
                let size = q.width();
                let bits = (0..size)
                    .flat_map(|y| (0..size).map(move |x| (x, y)))
                    .map(|(x, y)| {
                        if q[(x, y)] == qrcode::Color::Dark {
                            '1'
                        } else {
                            '0'
                        }
                    })
                    .collect::<String>();
                string(json!({"size":size,"bits":bits,"url":l.url}))
            }
            Err(_) => string(json!({"error":"QR inválido"})),
        }
    } else {
        string(json!({"error":"Wi-Fi inactivo"}))
    }
}

#[cfg(test)]
mod controls_tests {
    use super::*;
    #[test]
    fn single_noise_slider_is_monotonic_and_bypasses_at_zero() {
        assert_eq!(suppression(0.), 0.);
        assert_eq!(amplitude(0.), 0.);
        assert_eq!(suppression(1.), 1.);
        assert_eq!(amplitude(1.), 1.);
        assert!((suppression(0.3) - 0.657).abs() < 1e-6);
        for i in 1..=60 {
            let v = i as f32 / 60.;
            let previous = (i - 1) as f32 / 60.;
            assert!(suppression(v) >= suppression(previous));
            assert!(amplitude(v) > amplitude(previous));
            assert!((normalized(amplitude(v)) - v).abs() < 1e-6);
        }
    }
}
