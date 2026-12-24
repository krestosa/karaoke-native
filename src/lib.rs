// Portable Rust audio engine, called on a single WinUI dispatcher thread.
#[allow(dead_code)]
mod audio;
mod dsp;
#[allow(dead_code)]
mod lan;
mod native_audio;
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
    fast: bool,
    exclusive_output: bool,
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
            fast: true,
            exclusive_output: true,
        }
    }
    fn start_pc(&mut self) -> Result<(), String> {
        if self.monitor.is_some() {
            return Ok(());
        }
        if self.exclusive_output && self.lan.is_some() {
            return Err("Detené LAN antes de usar la salida exclusiva con USB, o seleccioná salida compartida.".into());
        }
        let monitor = audio::Monitor::start_mode(
            self.input.checked_sub(1).and_then(|n| self.inputs.get(n)),
            self.output.checked_sub(1).and_then(|n| self.outputs.get(n)),
            self.gain,
            self.exclusive_output,
        )?;
        self.monitor = Some(monitor);
        Ok(())
    }
    fn start_lan(&mut self) -> Result<(), String> {
        if self.lan.is_some() {
            return Ok(());
        }
        if self.exclusive_output && self.monitor.is_some() {
            return Err("Detené USB antes de usar la salida exclusiva con LAN, o seleccioná salida compartida.".into());
        }
        let l = lan::Lan::start_mode(
            self.output.checked_sub(1).and_then(|n| self.outputs.get(n)),
            1.,
            self.exclusive_output,
        )?;
        l.output.metrics.independent_sources.store(1, Relaxed);
        l.output
            .metrics
            .low_latency
            .store((self.fast || self.exclusive_output) as u32, Relaxed);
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
            json!({"id":0,"name":"Micrófono PC","active":self.monitor.is_some(),"gain":self.gain,"raw":self.monitor.as_ref().map_or(0.,|m|f32::from_bits(m.metrics.raw_rms.load(Relaxed))),"filtered":self.monitor.as_ref().map_or(0.,|m|f32::from_bits(m.metrics.filtered_rms.load(Relaxed)))}),
        ];
        let mut metrics = json!({});
        if let Some(l) = &self.lan {
            if let Ok(map) = l.sources.lock() {
                for (id, s) in map.iter() {
                    let m = &s.metrics;
                    sources.push(json!({"id":id,"name":format!("Wi-Fi {id}"),"active":true,"gain":f32::from_bits(m.gain.load(Relaxed)),"raw":f32::from_bits(m.raw_rms.load(Relaxed)),"filtered":f32::from_bits(m.filtered_rms.load(Relaxed))}));
                }
            }
            let m = &l.output.metrics;
            metrics = json!({"exclusive_output":m.exclusive_output.load(Relaxed),"output_period_us":m.output_period_us.load(Relaxed),"output_after_us":m.output_queue_after.load(Relaxed)*1000/48,"jitter":m.jitter_frames.load(Relaxed)*lan::FRAME_MS,"output":m.output_queue.load(Relaxed)*1000/48000,"missing":m.missing.load(Relaxed)+m.late.load(Relaxed),"underruns":m.underruns.load(Relaxed)});
        }
        if let Some(m) = &self.monitor {
            metrics["pc_output_exclusive"] = json!(m.metrics.exclusive_output.load(Relaxed));
            metrics["pc_output_us"] = json!(m.metrics.output_period_us.load(Relaxed));
            metrics["pc_native"] = json!(m.metrics.native_backend.load(Relaxed));
            metrics["pc_exclusive"] = json!(m.metrics.exclusive_capture.load(Relaxed));
            metrics["pc_input_us"] = json!(m.metrics.input_period_us.load(Relaxed));
            metrics["pc_padding_us"] = json!(m.metrics.endpoint_padding_us.load(Relaxed));
            metrics["pc_queue"] = json!(m.metrics.output_queue.load(Relaxed) * 1000 / 48000);
            metrics["pc_quantum"] = json!(m.metrics.output_quantum.load(Relaxed) * 1000 / 48000);
            metrics["pc_underruns"] = json!(m.metrics.underruns.load(Relaxed));
        }
        json!({"sources":sources,"pc":self.monitor.is_some(),"lan":self.lan.is_some(),"metrics":metrics,"error":self.monitor.as_ref().is_some_and(|m|m.metrics.errors.load(Relaxed)>0)||self.lan.as_ref().is_some_and(|l|l.output.metrics.errors.load(Relaxed)>0)})
    }
    fn controls(&mut self, id: u64, gain: f32) -> Result<(), String> {
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err("Ajuste fuera de rango".into());
        }
        if id == 0 {
            self.gain = gain;
            if let Some(m) = &self.monitor {
                m.metrics.set_gain(gain);
            }
            return Ok(());
        }
        let l = self.lan.as_ref().ok_or("Wi-Fi inactivo")?;
        let map = l.sources.lock().map_err(|_| "Mezclador no disponible")?;
        let s = map.get(&id).ok_or("Micrófono desconectado")?;
        s.metrics.set_gain(gain);
        s.customized.store(true, Relaxed);
        Ok(())
    }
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
/// # Safety
/// `p` must be null or a live engine returned by `karaoke_new`, released only once.
#[no_mangle]
pub unsafe extern "C" fn karaoke_free(p: *mut Engine) {
    if !p.is_null() {
        drop(Box::from_raw(p));
    }
}
/// # Safety
/// `p` must be null or an owned result string returned by this library, released only once.
#[no_mangle]
pub unsafe extern "C" fn karaoke_string_free(p: *mut c_char) {
    if !p.is_null() {
        drop(CString::from_raw(p));
    }
}
// Caller owns the bounded output array; no JSON, allocation or mutex on this path.
/// # Safety
/// `p` must be null or a live, exclusively accessed engine; non-null `out` must be writable for `len.min(512)` floats.
#[no_mangle]
pub unsafe extern "C" fn karaoke_wave(p: *mut Engine, out: *mut f32, len: usize) -> usize {
    if p.is_null() || out.is_null() || len == 0 {
        return 0;
    }
    (&mut *p).wave(std::slice::from_raw_parts_mut(out, len.min(512)))
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_snapshot(p: *mut Engine) -> *mut c_char {
    string((&mut *p).snapshot())
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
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
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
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
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_controls(p: *mut Engine, id: u64, g: f32) -> *mut c_char {
    result((&mut *p).controls(id, g))
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_fast(p: *mut Engine, on: i32) {
    let e = &mut *p;
    e.fast = on != 0;
    if let Some(l) = &e.lan {
        l.output
            .metrics
            .low_latency
            .store((on != 0 || e.exclusive_output) as u32, Relaxed);
    }
}
/// # Safety
/// `p` must be a live, exclusively accessed engine.
#[no_mangle]
pub unsafe extern "C" fn karaoke_exclusive_output(p: *mut Engine, on: i32) -> *mut c_char {
    let e = &mut *p;
    result(if e.monitor.is_some() || e.lan.is_some() {
        Err("Detené las entradas antes de cambiar el modo de salida".into())
    } else {
        e.exclusive_output = on != 0;
        Ok(())
    })
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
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
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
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
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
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
