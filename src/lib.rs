// Portable Rust audio engine, called on a single WinUI dispatcher thread.
#[allow(dead_code)]
mod audio;
mod dsp;
use ringbuf::traits::Consumer;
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
    volume: f32,
    local: lan::profiles::Identity,
    fast: bool,
    exclusive_output: bool,
}
impl Engine {
    fn new() -> Self {
        let mut e = Self {
            monitor: None,
            lan: None,
            inputs: audio::devices(true),
            outputs: audio::devices(false),
            input: 0,
            output: 0,
            gain: 0.2,
            volume: 1.,
            local: lan::profiles::Identity {
                key: String::new(),
                name: String::new(),
            },
            fast: true,
            exclusive_output: false,
        };
        for (key, devices, index) in [
            ("selection:input", &e.inputs, &mut e.input),
            ("selection:output", &e.outputs, &mut e.output),
        ] {
            if let Some(name) = lan::profiles::get(key).0 {
                *index = devices
                    .iter()
                    .position(|d| audio::name(d) == name)
                    .map_or(0, |i| i + 1);
            }
        }
        e.local = e.local_identity();
        e.gain = lan::profiles::get(&e.local.key).1;
        e.volume = lan::profiles::volume(&e.local.key);
        e
    }
    fn local_identity(&self) -> lan::profiles::Identity {
        use cpal::traits::HostTrait;
        let device = self
            .input
            .checked_sub(1)
            .and_then(|i| self.inputs.get(i))
            .cloned()
            .or_else(|| cpal::default_host().default_input_device());
        let name = device
            .as_ref()
            .map(audio::name)
            .unwrap_or_else(|| "Micrófono PC".into());
        let selected = self
            .input
            .checked_sub(1)
            .and_then(|i| self.inputs.get(i))
            .map(audio::name);
        let key = native_audio::input_id(selected.as_deref()).unwrap_or_else(|| name.clone());
        lan::profiles::Identity {
            key: format!("pc:{key}"),
            name,
        }
    }
    fn configure(
        &mut self,
        pc: bool,
        wifi: bool,
        input: usize,
        output: usize,
        exclusive: bool,
    ) -> Result<(), String> {
        if input > self.inputs.len() || output > self.outputs.len() {
            return Err("Dispositivo inválido".into());
        }
        let previous = (
            self.monitor.is_some(),
            self.lan.is_some(),
            self.input,
            self.output,
            self.exclusive_output,
        );
        if let Err(error) = self.apply_config(pc, wifi, input, output, exclusive) {
            let (pc, wifi, input, output, exclusive) = previous;
            return match self.apply_config(pc, wifi, input, output, exclusive) {
                Ok(()) => Err(error),
                Err(restore) => Err(format!(
                    "{error}. No se pudo restaurar la salida anterior: {restore}"
                )),
            };
        }
        Ok(())
    }
    fn apply_config(
        &mut self,
        pc: bool,
        wifi: bool,
        input: usize,
        output: usize,
        exclusive: bool,
    ) -> Result<(), String> {
        let effective = exclusive && !(pc && wifi);
        let output_changed = output != self.output;
        if self.monitor.as_ref().is_some_and(|m| {
            !pc || input != self.input
                || m.metrics.errors.load(Relaxed) != 0
                || output_changed
                || (m.metrics.exclusive_output.load(Relaxed) != 0) != effective
        }) {
            self.monitor = None;
        }
        if !wifi {
            self.lan = None;
        }
        let replace_lan = self.lan.as_ref().is_some_and(|l| {
            output_changed
                || l.output.metrics.errors.load(Relaxed) != 0
                || !l.output.running()
                || (l.output.metrics.exclusive_output.load(Relaxed) != 0) != effective
        });
        if replace_lan {
            if let Some(l) = &mut self.lan {
                l.output.release();
            }
        }
        let input_changed = self.input != input || (pc && self.monitor.is_none());
        self.input = input;
        self.output = output;
        if input_changed {
            self.local = self.local_identity();
            self.gain = lan::profiles::get(&self.local.key).1;
            self.volume = lan::profiles::volume(&self.local.key);
        }
        self.exclusive_output = exclusive;
        let out = output.checked_sub(1).and_then(|n| self.outputs.get(n));
        if wifi {
            if let Some(l) = &mut self.lan {
                if replace_lan {
                    l.replace_output(out, effective)?;
                }
            } else {
                let l = lan::Lan::start_mode(out, 1., effective)?;
                l.output.metrics.independent_sources.store(1, Relaxed);
                self.lan = Some(l);
            }
            if let Some(l) = &self.lan {
                l.output
                    .metrics
                    .low_latency
                    .store(self.fast as u32, Relaxed);
                l.output.metrics.wake_mixer();
            }
        }
        if pc && self.monitor.is_none() {
            self.monitor = Some(audio::Monitor::start_mode(
                input.checked_sub(1).and_then(|n| self.inputs.get(n)),
                out,
                self.gain * self.volume,
                effective,
            )?);
        }
        Ok(())
    }
    fn wave(&mut self, out: &mut [f32]) -> usize {
        let mut count = 0;
        if let Some(m) = &mut self.monitor {
            while count < out.len() {
                let Some(v) = m.history.try_pop() else {
                    break;
                };
                out[count] = v;
                count += 1;
            }
        }
        if let Some(l) = &mut self.lan {
            let mut i = 0;
            while i < out.len() {
                let Some(v) = l.history.try_pop() else {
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
        let local = &self.local;
        let alias = lan::profiles::get(&local.key)
            .0
            .unwrap_or_else(|| local.name.clone());
        let mut sources = vec![
            json!({"id":0,"name":alias,"device":local.name,"key":local.key,"active":self.monitor.is_some(),"gain":self.gain,"volume":self.volume,"raw":self.monitor.as_ref().map_or(0.,|m|f32::from_bits(m.metrics.raw_rms.load(Relaxed))),"filtered":self.monitor.as_ref().map_or(0.,|m|f32::from_bits(m.metrics.filtered_rms.load(Relaxed)))}),
        ];
        let mut metrics = json!({});
        if let Some(l) = &self.lan {
            // Do not hold the mixer registry lock while resolving profile names or serializing JSON.
            let entries = l
                .sources
                .lock()
                .map(|map| {
                    map.iter()
                        .map(|(id, s)| (*id, s.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            {
                for (id, s) in entries {
                    let m = &s.metrics;
                    let device = s
                        .identity
                        .as_ref()
                        .map_or_else(|| format!("Wi-Fi {id}"), |d| d.name.clone());
                    let key = s.identity.as_ref().map_or("", |d| d.key.as_str());
                    let alias = s
                        .identity
                        .as_ref()
                        .and_then(|d| lan::profiles::get(&d.key).0)
                        .unwrap_or_else(|| device.clone());
                    sources.push(json!({"id":id,"name":alias,"device":device,"key":key,"active":true,"gain":f32::from_bits(m.gain.load(Relaxed)),"volume":f32::from_bits(s.volume.load(Relaxed)),"raw":f32::from_bits(m.raw_rms.load(Relaxed)),"filtered":f32::from_bits(m.filtered_rms.load(Relaxed))}));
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
    fn set_volume(&mut self, id: u64, volume: f32) -> Result<(), String> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err("Volumen fuera de rango".into());
        }
        if id == 0 {
            lan::profiles::stage_volume(&self.local.key, volume)?;
            self.volume = volume;
            if let Some(m) = &self.monitor {
                m.metrics.set_gain(self.gain * volume);
            }
            return Ok(());
        }
        let l = self.lan.as_ref().ok_or("Wi-Fi inactivo")?;
        let s = l
            .sources
            .lock()
            .map_err(|_| "Mezclador no disponible")?
            .get(&id)
            .cloned()
            .ok_or("Micrófono desconectado")?;
        if let Some(d) = &s.identity {
            lan::profiles::stage_volume(&d.key, volume)?;
        }
        s.volume.store(volume.to_bits(), Relaxed);
        Ok(())
    }
    fn controls(&mut self, id: u64, gain: f32, deferred: bool) -> Result<(), String> {
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err("Ajuste fuera de rango".into());
        }
        let save = |key: &str| {
            if deferred {
                lan::profiles::stage_gain(key, gain)
            } else {
                lan::profiles::update(key, None, Some(gain))
            }
        };
        if id == 0 {
            save(&self.local.key)?;
            self.gain = gain;
            if let Some(m) = &self.monitor {
                m.metrics.set_gain(gain * self.volume);
            }
            return Ok(());
        }
        let l = self.lan.as_ref().ok_or("Wi-Fi inactivo")?;
        let map = l.sources.lock().map_err(|_| "Mezclador no disponible")?;
        let s = map.get(&id).cloned().ok_or("Micrófono desconectado")?;
        drop(map);
        if let Some(d) = &s.identity {
            save(&d.key)?;
        }
        s.metrics.set_gain(gain);
        s.customized.store(true, Relaxed);
        Ok(())
    }
}
/// # Safety
/// The engine must be live and exclusively accessed.
#[no_mangle]
pub unsafe extern "C" fn karaoke_revoke(p: *mut Engine, id: u64) -> *mut c_char {
    result(
        (&mut *p)
            .lan
            .as_ref()
            .ok_or_else(|| "Wi-Fi inactivo".to_owned())
            .and_then(|l| l.revoke(id)),
    )
}
/// # Safety
/// The engine must be live and exclusively accessed; data must be valid for len bytes.
#[no_mangle]
pub unsafe extern "C" fn karaoke_rename(
    p: *mut Engine,
    id: u64,
    data: *const u8,
    len: usize,
) -> *mut c_char {
    result((|| {
        if p.is_null() || data.is_null() || len > 160 {
            return Err("Nombre inválido".into());
        }
        let alias = std::str::from_utf8(std::slice::from_raw_parts(data, len))
            .map_err(|_| "Nombre inválido")?
            .trim();
        if alias.chars().any(char::is_control) {
            return Err("Nombre inválido".into());
        }
        let e = &mut *p;
        let key = if id == 0 {
            e.local.key.clone()
        } else {
            let l = e.lan.as_ref().ok_or("Wi-Fi inactivo")?;
            let map = l.sources.lock().map_err(|_| "Mezclador no disponible")?;
            map.get(&id)
                .and_then(|s| s.identity.as_ref())
                .map(|d| d.key.clone())
                .ok_or("Actualiza la APK para identificar el dispositivo")?
        };
        lan::profiles::update(&key, Some(alias), None)
    })())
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
/// # Safety
/// The engine must be live and exclusively accessed; data points to len readable bytes.
#[no_mangle]
pub unsafe extern "C" fn karaoke_media(p: *mut Engine, data: *const u8, len: usize) {
    if p.is_null() || data.is_null() || len > lan::media::LIMIT {
        return;
    }
    if let Some(l) = &(*p).lan {
        if let Ok(mut feed) = l.media.lock() {
            *feed = std::slice::from_raw_parts(data, len).to_vec();
        }
    }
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
    result(e.configure(
        on != 0,
        e.lan.is_some(),
        e.input,
        e.output,
        e.exclusive_output,
    ))
}
// Recheck only on a network-change notification, not on the render path.
fn lan_recheck_needed(bound: std::net::Ipv4Addr, selected: Option<std::net::Ipv4Addr>) -> bool {
    selected != Some(bound)
}
#[test]
fn lan_recheck_on_changed_or_missing_private_ip() {
    use std::net::Ipv4Addr;
    let old = Ipv4Addr::new(192, 168, 1, 3);
    assert!(!lan_recheck_needed(old, Some(old)));
    assert!(lan_recheck_needed(old, Some(Ipv4Addr::new(192, 168, 1, 4))));
    assert!(lan_recheck_needed(old, None));
}
/// # Safety
/// Same live, exclusively accessed engine contract as karaoke_lan.
#[no_mangle]
pub unsafe extern "C" fn karaoke_lan_recheck(p: *mut Engine) -> *mut c_char {
    let e = &mut *p;
    let Some(old) = e.lan.as_ref() else {
        return string(json!({"ok":true,"changed":false}));
    };
    let selected = lan::lan_address();
    if !lan_recheck_needed(old.bound_ip, selected.as_ref().ok().copied()) {
        return string(json!({"ok":true,"changed":false}));
    }
    // Invalidate the previous key and close its sockets before creating another session.
    e.lan = None;
    let result = selected.and_then(|_| {
        e.configure(
            e.monitor.is_some(),
            true,
            e.input,
            e.output,
            e.exclusive_output,
        )
    });
    string(match result {
        Ok(()) => json!({"ok":true,"changed":true}),
        Err(error) => json!({"ok":false,"changed":true,"error":error}),
    })
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_lan(p: *mut Engine, on: i32) -> *mut c_char {
    let e = &mut *p;
    result(e.configure(
        e.monitor.is_some(),
        on != 0,
        e.input,
        e.output,
        e.exclusive_output,
    ))
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_controls(p: *mut Engine, id: u64, g: f32) -> *mut c_char {
    result((&mut *p).controls(id, g, false))
}
/// # Safety
/// Same live, exclusively accessed engine contract as karaoke_controls.
#[no_mangle]
pub unsafe extern "C" fn karaoke_controls_live(p: *mut Engine, id: u64, g: f32) -> *mut c_char {
    result((&mut *p).controls(id, g, true))
}
/// # Safety
/// Same live, exclusively accessed engine contract as karaoke_controls.
#[no_mangle]
pub unsafe extern "C" fn karaoke_volume(p: *mut Engine, id: u64, v: f32) -> *mut c_char {
    result((&mut *p).set_volume(id, v))
}
// No engine pointer: safe to run on a dedicated worker.
#[no_mangle]
pub extern "C" fn karaoke_profiles_flush() -> *mut c_char {
    result(lan::profiles::flush())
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
            .store((on != 0) as u32, Relaxed);
    }
}
/// # Safety
/// `p` must be a live, exclusively accessed engine.
#[no_mangle]
pub unsafe extern "C" fn karaoke_exclusive_output(p: *mut Engine, on: i32) -> *mut c_char {
    let e = &mut *p;
    result(e.configure(
        e.monitor.is_some(),
        e.lan.is_some(),
        e.input,
        e.output,
        on != 0,
    ))
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_devices(p: *mut Engine, refresh: i32) -> *mut c_char {
    let e = &mut *p;
    if refresh != 0 && e.monitor.is_none() && e.lan.is_none() {
        let selected_input = e
            .input
            .checked_sub(1)
            .and_then(|i| e.inputs.get(i))
            .map(audio::name);
        let selected_output = e
            .output
            .checked_sub(1)
            .and_then(|i| e.outputs.get(i))
            .map(audio::name);
        e.inputs = audio::devices(true);
        e.outputs = audio::devices(false);
        e.input = selected_input
            .as_ref()
            .and_then(|name| e.inputs.iter().position(|d| audio::name(d) == *name))
            .map_or(0, |i| i + 1);
        e.output = selected_output
            .as_ref()
            .and_then(|name| e.outputs.iter().position(|d| audio::name(d) == *name))
            .map_or(0, |i| i + 1);
        e.local = e.local_identity();
        e.gain = lan::profiles::get(&e.local.key).1;
        e.volume = lan::profiles::volume(&e.local.key);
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
    result((|| {
        e.configure(
            e.monitor.is_some(),
            e.lan.is_some(),
            i,
            o,
            e.exclusive_output,
        )?;
        let input = i
            .checked_sub(1)
            .and_then(|i| e.inputs.get(i))
            .map(audio::name)
            .unwrap_or_default();
        let output = o
            .checked_sub(1)
            .and_then(|i| e.outputs.get(i))
            .map(audio::name)
            .unwrap_or_default();
        lan::profiles::update_selection(&input, &output)
            .map_err(|e| format!("Dispositivos aplicados, no se pudo guardar: {e}"))
    })())
}
/// # Safety
/// `p` must point to a live engine returned by `karaoke_new`, with exclusive access for the call.
#[no_mangle]
pub unsafe extern "C" fn karaoke_qr(p: *mut Engine) -> *mut c_char {
    let e = &mut *p;
    if let Some(l) = &e.lan {
        match qrcode::QrCode::new(l.pairing_url.as_bytes()) {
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
                string(json!({"size":size,"bits":bits,"url":l.pairing_url}))
            }
            Err(_) => string(json!({"error":"QR inválido"})),
        }
    } else {
        string(json!({"error":"Wi-Fi inactivo"}))
    }
}
