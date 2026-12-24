#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod audio;
mod dsp;
mod fluent;
mod lan;
mod wasapi;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};
use std::{
    collections::VecDeque,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

use fluent::ACCENT;
const MUTED: Color32 = Color32::from_rgb(160, 165, 174);
const TEXT: Color32 = Color32::from_rgb(235, 238, 241);
const PERIOD: f32 = 0.020;
const PITCH: f32 = 4.0;
const PLAYHEAD: f32 = 0.80;

struct History {
    bars: VecDeque<(Instant, f32)>,
    next: Option<Instant>,
}
impl History {
    fn new() -> Self {
        Self {
            bars: VecDeque::with_capacity(256),
            next: None,
        }
    }
    fn drain(&mut self, input: &mut ringbuf::HeapConsumer<f32>) {
        let n = input.len();
        if n == 0 {
            return;
        }
        let period = Duration::from_secs_f32(PERIOD);
        let now = Instant::now();
        let first = now
            .checked_sub(period.saturating_mul(n.saturating_sub(1) as u32))
            .unwrap_or(now);
        let mut time = self
            .next
            .filter(|t| {
                now.saturating_duration_since(*t) < Duration::from_millis(250)
                    && t.saturating_duration_since(now) < Duration::from_millis(250)
            })
            .unwrap_or(first);
        for _ in 0..n {
            let Some(v) = input.pop() else { break };
            if self.bars.len() == 256 {
                self.bars.pop_front();
            }
            self.bars.push_back((time, v));
            time += period;
        }
        self.next = Some(time);
    }
    fn draw(&self, ui: &mut egui::Ui, running: bool) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 112.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 8., Color32::from_black_alpha(28));
        let mid = rect.center().y;
        let head = rect.left() + rect.width() * PLAYHEAD;
        p.line_segment(
            [Pos2::new(head, mid - 54.), Pos2::new(head, mid + 54.)],
            Stroke::new(1.0f32, Color32::from_white_alpha(27)),
        );
        if !running {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Sin señal",
                egui::FontId::proportional(13.),
                MUTED,
            );
            return;
        }
        let now = Instant::now();
        for &(time, v) in self.bars.iter().rev() {
            if time > now {
                continue;
            }
            let age = now.duration_since(time).as_secs_f32();
            let x = head - age / PERIOD * PITCH - 2.;
            if x < rect.left() + 2. {
                break;
            }
            let db = 20.0 * v.max(1e-6).log10();
            let normalized = ((db + 60.) / 60.).clamp(0., 1.);
            if normalized <= 0.01 {
                continue;
            }
            let height = (normalized.powf(1.7) * 108.).max(3.);
            let alpha =
                (0.32 + 0.68 * ((x - rect.left()) / (head - rect.left())).clamp(0., 1.)) * 220.;
            let color = Color32::from_rgba_unmultiplied(96, 205, 255, alpha as u8);
            p.rect_filled(
                Rect::from_center_size(Pos2::new(x, mid), Vec2::new(2.2, height)),
                1.1,
                color,
            );
        }
    }
}
struct App {
    monitor: Option<audio::Monitor>,
    inputs: Vec<cpal::Device>,
    outputs: Vec<cpal::Device>,
    input: usize,
    output: usize,
    gain: f32,
    noise: f32,
    threshold: f32,
    gate_open: bool,
    low_latency: bool,
    raw: f32,
    filtered: f32,
    settings: bool,
    mica: bool,
    error: Option<String>,
    history: History,
    startup: Instant,
    lan: Option<lan::Lan>,
    qr: Option<qrcode::QrCode>,
    lan_open: bool,
}
fn floating(cc: &impl raw_window_handle::HasWindowHandle) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if let Ok(handle) = cc.window_handle() {
        if let RawWindowHandle::Win32(h) = handle.as_raw() {
            let hwnd = h.hwnd.get() as windows_sys::Win32::Foundation::HWND;
            unsafe {
                let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let required = (WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as isize;
                if old & required == required && old & WS_EX_APPWINDOW as isize == 0 {
                    return;
                }
                // Tool-window semantics advertise a floating utility to Windows and DeskPilot.
                SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    (old | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize),
                );
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
}
fn db(v: f32) -> f32 {
    20.0 * v.max(0.000001).log10()
}
fn meter(v: f32) -> f32 {
    ((db(v) + 60.0) / 60.0).clamp(0.0, 1.0)
}
fn threshold_amplitude(value: f32) -> f32 {
    if value <= 0. {
        0.
    } else {
        10.0f32.powf((value * 60. - 60.) / 20.)
    }
}
fn noise_control(
    ui: &mut egui::Ui,
    strength: &mut f32,
    threshold: &mut f32,
    raw: f32,
    filtered: f32,
    open: bool,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Umbral de micrófono").size(14.).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(if *threshold == 0. {
                    "Desactivado".into()
                } else {
                    format!("{:.0} dBFS", *threshold * 60. - 60.)
                })
                .color(MUTED)
                .size(13.),
            );
        });
    });
    let width = ui.available_width();
    let (area, r) = ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click_and_drag());
    let track = fluent::track(area, true);
    if r.clicked() || r.dragged() {
        if let Some(pos) = r.interact_pointer_pos() {
            *threshold =
                (((pos.x - track.left()) / track.width()).clamp(0.0, 1.0) * 60.).round() / 60.;
            r.request_focus();
        }
    }
    if r.has_focus() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) {
                *threshold = (*threshold - 1. / 60.).max(0.0);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                *threshold = (*threshold + 1. / 60.).min(1.0);
            }
        });
    }
    let p = ui.painter();
    p.rect_filled(track, 4., Color32::from_white_alpha(28));
    let x = |v: f32| track.left() + track.width() * v;
    let a = meter(raw);
    let b = meter(filtered);
    if a > 0.0 {
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(x(a), track.bottom())),
            4.,
            Color32::from_rgb(114, 119, 128),
        );
    }
    if b > 0.0 {
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(x(b), track.bottom())),
            4.,
            ACCENT,
        );
    }
    let center = Pos2::new(x(*threshold), track.center().y);
    fluent::thumb(p, center, &r);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("● Entrada  {:.0} dB", db(raw).max(-60.0)))
                .color(MUTED)
                .size(11.),
        );
        ui.label(
            RichText::new(format!("● Filtrada  {:.0} dB", db(filtered).max(-60.0)))
                .color(ACCENT)
                .size(11.),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let gate_label = if *threshold == 0. {
                "Desactivado"
            } else if open {
                "Abierto"
            } else {
                "Cerrado"
            };
            ui.label(
                RichText::new(gate_label)
                    .color(if open && *threshold > 0. {
                        ACCENT
                    } else {
                        MUTED
                    })
                    .size(12.),
            );
        });
    });
    r.on_hover_text("Umbral real RMS de 5 ms. Bajo el umbral la salida es cero. Gris: entrada. Azul: salida filtrada. Extremo izquierdo: desactivado.");
    ui.horizontal(|ui| {
        ui.label(RichText::new("Reducción RNNoise").size(13.));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(format!("{:.0}%", *strength * 100.));
            fluent::slider(ui, strength, 142.);
        });
    });
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        floating(cc);
        let mica = window_vibrancy::apply_mica(cc, Some(true)).is_ok();
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(windows) = std::env::var("WINDIR") {
            if let Ok(bytes) = std::fs::read(
                std::path::Path::new(&windows)
                    .join("Fonts")
                    .join("segoeui.ttf"),
            ) {
                fonts
                    .font_data
                    .insert("Segoe UI".into(), egui::FontData::from_owned(bytes).into());
                fonts
                    .families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, "Segoe UI".into());
                cc.egui_ctx.set_fonts(fonts);
            }
        }
        fluent::apply(&cc.egui_ctx);
        Self {
            monitor: None,
            inputs: audio::devices(true),
            outputs: audio::devices(false),
            input: 0,
            output: 0,
            gain: 0.2,
            noise: 0.65,
            threshold: 0.3,
            gate_open: false,
            low_latency: false,
            raw: 0.0,
            filtered: 0.0,
            settings: false,
            mica,
            error: None,
            history: History::new(),
            startup: Instant::now(),
            lan: None,
            qr: None,
            lan_open: false,
        }
    }
    fn start_stop(&mut self) {
        self.error = None;
        self.history = History::new();
        self.raw = 0.0;
        self.filtered = 0.0;
        if self.monitor.is_some() {
            self.monitor = None;
            return;
        }
        let i = self.input.checked_sub(1).and_then(|n| self.inputs.get(n));
        let o = self.output.checked_sub(1).and_then(|n| self.outputs.get(n));
        match audio::Monitor::start(
            i,
            o,
            self.gain,
            self.noise,
            threshold_amplitude(self.threshold),
        ) {
            Ok(m) => self.monitor = Some(m),
            Err(e) => self.error = Some(e),
        }
    }
    fn picker(ui: &mut egui::Ui, id: &str, devices: &[cpal::Device], selected: &mut usize) {
        let label = selected
            .checked_sub(1)
            .and_then(|n| devices.get(n))
            .map(audio::name)
            .unwrap_or_else(|| "Predeterminado de Windows".into());
        egui::ComboBox::from_id_salt(id)
            .selected_text(label)
            .width((ui.available_width() - 8.).min(390.))
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, 0, "Predeterminado de Windows");
                for (i, d) in devices.iter().enumerate() {
                    ui.selectable_value(selected, i + 1, audio::name(d));
                }
            });
    }
    fn wifi(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Micrófonos Wi-Fi").size(16.).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(lan) = &self.lan {
                    ui.label(
                        RichText::new(format!("{}/4 conectados", lan.peers.load(Relaxed)))
                            .color(ACCENT)
                            .size(12.),
                    );
                }
            });
        });
        if self.lan.is_none() {
            ui.label(
                RichText::new("Conectá celulares desde el navegador, en la misma red Wi-Fi.")
                    .color(MUTED)
                    .size(12.),
            );
            if ui.button("Activar servidor local").clicked() {
                self.error = None;
                let out = self.output.checked_sub(1).and_then(|n| self.outputs.get(n));
                match lan::Lan::start(
                    out,
                    self.gain,
                    self.noise,
                    threshold_amplitude(self.threshold),
                ) {
                    Ok(l) => {
                        self.qr = qrcode::QrCode::new(l.url.as_bytes()).ok();
                        self.lan = Some(l);
                        self.history = History::new();
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        } else {
            if let Some(qr) = &self.qr {
                ui.vertical_centered(|ui| {
                    let width = qr.width();
                    let step = 4.0;
                    let side = (width + 8) as f32 * step;
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(r, 4., Color32::WHITE);
                    for y in 0..width {
                        for x in 0..width {
                            if qr[(x, y)] == qrcode::Color::Dark {
                                let pos =
                                    r.min + Vec2::new((x + 4) as f32 * step, (y + 4) as f32 * step);
                                p.rect_filled(
                                    Rect::from_min_size(pos, Vec2::splat(step)),
                                    0.,
                                    Color32::BLACK,
                                );
                            }
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button("Copiar enlace").clicked() {
                    if let Some(l) = &self.lan {
                        ui.ctx().copy_text(l.url.clone());
                    }
                }
                if ui.button("Detener servidor").clicked() {
                    self.lan = None;
                    self.qr = None;
                    self.history = History::new();
                    self.raw = 0.;
                    self.filtered = 0.;
                }
            });
            ui.label(
                RichText::new(
                    "Escaneá con Brave o Chrome actualizado. Permití micrófono y acceso a la red local.",
                )
                .color(MUTED)
                .size(12.),
            );

            ui.checkbox(
                &mut self.low_latency,
                "Priorizar baja latencia (puede generar cortes)",
            );
            if let Some(l) = &self.lan {
                let m = &l.output.metrics;
                ui.small(format!(
                    "Cola LAN {} ms · salida {} ms · {} bloques perdidos",
                    m.jitter_frames.load(Relaxed) * 10,
                    m.output_queue.load(Relaxed) * 1000 / 48000,
                    m.missing.load(Relaxed)
                ));
                ui.small(format!(
                    "PCM 48 kHz · Salida {} Hz · Usá auriculares.",
                    l.output.rate
                ));
            }
        }
    }
    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        let running = self.monitor.is_some() || self.lan.is_some();
        ui.add_enabled_ui(!running, |ui| {
            ui.label(RichText::new("Micrófono").color(MUTED).size(12.));
            Self::picker(ui, "input", &self.inputs, &mut self.input);
            ui.label(RichText::new("Auriculares / salida").color(MUTED).size(12.));
            Self::picker(ui, "output", &self.outputs, &mut self.output);
            if ui.button("Actualizar dispositivos").clicked() {
                self.inputs = audio::devices(true);
                self.outputs = audio::devices(false);
                self.input = 0;
                self.output = 0;
            }
        });
        if running {
            ui.small("Detené el monitor para cambiar dispositivos.");
        }
        if let Some(m) = &self.monitor {
            ui.small(format!(
                "WASAPI · {} Hz · {} interrupciones · {} descartes",
                m.rate,
                m.metrics.underruns.load(Relaxed),
                m.metrics.dropped.load(Relaxed)
            ));
        }
        ui.label(
            RichText::new("Usá auriculares con cable para evitar acoples y reducir la latencia.")
                .color(MUTED)
                .size(12.),
        );
    }
}
impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        if self.mica {
            [0., 0., 0., 0.]
        } else {
            [0.09, 0.10, 0.12, 1.]
        }
    }
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        floating(frame);
        if self.lan.is_some() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        if self.startup.elapsed() < Duration::from_secs(2) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(m) = &mut self.monitor {
            self.history.drain(&mut m.history);
            let raw = f32::from_bits(m.metrics.gate_input.load(Relaxed));
            let filtered = f32::from_bits(m.metrics.gate_output.load(Relaxed));
            self.raw = raw;
            self.filtered = filtered;
            self.gate_open = m.metrics.gate_open.load(Relaxed) != 0;
            if m.metrics.errors.load(Relaxed) > 0 {
                self.error =
                    Some("El dispositivo de audio dejó de responder. Volvé a iniciarlo.".into());
                self.monitor = None;
                self.history = History::new();
                self.raw = 0.0;
                self.filtered = 0.0;
            }
        }
        if let Some(l) = &mut self.lan {
            if l.output.metrics.errors.load(Relaxed) > 0 {
                self.lan = None;
                self.qr = None;
                self.error = Some("Error de salida o servidor Wi-Fi".into());
            } else {
                l.output.metrics.set_gain(self.gain);
                l.output
                    .metrics
                    .low_latency
                    .store(self.low_latency as u32, Relaxed);
                l.output.metrics.noise.store(self.noise.to_bits(), Relaxed);
                l.output
                    .metrics
                    .threshold
                    .store(threshold_amplitude(self.threshold).to_bits(), Relaxed);
                if self.monitor.is_none() {
                    self.history.drain(&mut l.history);
                    let raw = f32::from_bits(l.output.metrics.gate_input.load(Relaxed));
                    let filtered = f32::from_bits(l.output.metrics.gate_output.load(Relaxed));
                    self.raw = raw;
                    self.filtered = filtered;
                    self.gate_open = l.output.metrics.gate_open.load(Relaxed) != 0;
                } else {
                    while l.history.pop().is_some() {}
                }
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(24))
            .show(ctx, |ui| {
                let running = self.monitor.is_some();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Monitor de voz").size(20.).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(if self.settings {
                                    "Cerrar ajustes"
                                } else {
                                    "Ajustes"
                                })
                                .frame(false),
                            )
                            .clicked()
                        {
                            self.settings = !self.settings;
                            self.lan_open = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                                480.,
                                if self.settings { 640. } else { 460. },
                            )));
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            self.lan_open,
                            if self.lan.is_some() {
                                "Wi-Fi · activo"
                            } else {
                                "Wi-Fi"
                            },
                        )
                        .clicked()
                    {
                        self.lan_open = !self.lan_open;
                        self.settings = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                            480.,
                            if self.lan_open { 800. } else { 460. },
                        )));
                    }
                    ui.label(
                        RichText::new(if self.monitor.is_some() {
                            "PC activo"
                        } else {
                            "PC inactivo"
                        })
                        .color(MUTED)
                        .size(12.),
                    );
                });
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(8.), egui::Sense::hover());
                    ui.painter().circle_filled(
                        r.center(),
                        3.4,
                        if running || self.lan.is_some() {
                            ACCENT
                        } else {
                            MUTED
                        },
                    );
                    ui.label(
                        RichText::new(if running && self.lan.is_some() {
                            "PC + Wi-Fi · medidor PC"
                        } else if running {
                            "En directo · PC"
                        } else if self.lan.is_some() {
                            "En directo · Wi-Fi"
                        } else {
                            "Desactivado"
                        })
                        .size(12.)
                        .color(MUTED),
                    );
                });
                self.history.draw(ui, running || self.lan.is_some());
                ui.horizontal(|ui| {
                    let text = if running {
                        RichText::new("Detener PC").color(TEXT)
                    } else {
                        RichText::new("Activar PC")
                            .color(Color32::from_rgb(0, 38, 58))
                            .strong()
                    };
                    let b = egui::Button::new(text)
                        .fill(if running {
                            Color32::from_white_alpha(14)
                        } else {
                            ACCENT
                        })
                        .corner_radius(4.);
                    if ui.add_sized([100., 36.], b).clicked() {
                        self.start_stop();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{:02.0}%", self.gain * 100.))
                                .size(12.)
                                .color(MUTED),
                        );
                        fluent::slider(ui, &mut self.gain, 142.);
                    });
                });
                ui.add_space(10.);
                noise_control(
                    ui,
                    &mut self.noise,
                    &mut self.threshold,
                    self.raw,
                    self.filtered,
                    self.gate_open,
                );
                ui.small(if self.noise == 0.0 {
                    "Directo · sin retardo RNNoise"
                } else {
                    "RNNoise activo · mayor supresión, añade retardo"
                });
                if let Some(e) = &self.error {
                    ui.label(
                        RichText::new(e)
                            .size(12.)
                            .color(Color32::from_rgb(244, 150, 137)),
                    );
                }
                if self.lan_open {
                    egui::ScrollArea::vertical().show(ui, |ui| self.wifi(ui));
                }
                if self.settings {
                    egui::ScrollArea::vertical().show(ui, |ui| self.settings(ui));
                }
            });
        if let Some(m) = &self.monitor {
            m.metrics.set_gain(self.gain);
            m.metrics.noise.store(self.noise.to_bits(), Relaxed);
            m.metrics
                .threshold
                .store(threshold_amplitude(self.threshold).to_bits(), Relaxed);
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}
fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--period-test") {
        if let Err(e) = wasapi::probe() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--web-test-server" || a == "--web-test-server-fast") {
        if let Err(e) =
            lan::browser_test_server(std::env::args().any(|a| a == "--web-test-server-fast"))
        {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--lan-test") {
        if let Err(e) = lan::loopback_test() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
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
        return Ok(());
    }
    eframe::run_native(
        "Karaoke",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([460., 460.])
                .with_min_inner_size([420., 450.])
                .with_always_on_top()
                .with_taskbar(false)
                .with_maximize_button(false)
                .with_minimize_button(false)
                .with_transparent(true),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
