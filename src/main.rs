#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod audio;
mod dsp;
mod lan;
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};
use std::{
    collections::VecDeque,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

const ACCENT: Color32 = Color32::from_rgb(96, 205, 255);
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
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 132.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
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
    qr_certificate: bool,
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
fn noise_control(ui: &mut egui::Ui, strength: &mut f32, raw: f32, filtered: f32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Supresión de ruido").size(14.).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.0}%", *strength * 100.0))
                    .color(MUTED)
                    .size(13.),
            );
        });
    });
    let width = ui.available_width();
    let (area, r) = ui.allocate_exact_size(Vec2::new(width, 30.0), egui::Sense::click_and_drag());
    let track = Rect::from_min_max(
        Pos2::new(area.left() + 10.0, area.center().y - 4.0),
        Pos2::new(area.right() - 10.0, area.center().y + 4.0),
    );
    if r.clicked() || r.dragged() {
        if let Some(pos) = r.interact_pointer_pos() {
            *strength = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            r.request_focus();
        }
    }
    if r.has_focus() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) {
                *strength = (*strength - 0.05).max(0.0);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                *strength = (*strength + 0.05).min(1.0);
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
    let center = Pos2::new(x(*strength), track.center().y);
    p.circle_filled(center, 9., Color32::from_rgb(46, 48, 52));
    p.circle_filled(center, 5.4, ACCENT);
    if r.has_focus() {
        p.circle_stroke(center, 11., Stroke::new(1.0f32, ACCENT));
    }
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
            let reduction = if raw > 0.0001 {
                (db(raw) - db(filtered)).clamp(0.0, 60.0)
            } else {
                0.0
            };
            ui.label(
                RichText::new(format!("−{reduction:.0} dB"))
                    .color(TEXT)
                    .size(12.),
            );
        });
    });
    r.on_hover_text("Arrastrá para ajustar la intensidad. Gris: entrada original. Azul: señal filtrada. Escala de nivel: −60 a 0 dBFS.");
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
        let mut v = egui::Visuals::dark();
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(28, 30, 34);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0f32, Color32::from_rgb(25, 50, 44));
        v.widgets.inactive.bg_fill = Color32::from_white_alpha(12);
        v.widgets.inactive.weak_bg_fill = Color32::from_white_alpha(12);
        v.widgets.hovered.bg_fill = Color32::from_white_alpha(24);
        v.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(24);
        v.widgets.active.bg_fill = Color32::from_white_alpha(30);
        v.widgets.active.weak_bg_fill = Color32::from_white_alpha(30);
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        cc.egui_ctx.set_visuals(v);
        cc.egui_ctx.style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(10., 8.);
            s.spacing.button_padding = Vec2::new(12., 7.);
            s.spacing.slider_width = 190.;
        });
        Self {
            monitor: None,
            inputs: audio::devices(true),
            outputs: audio::devices(false),
            input: 0,
            output: 0,
            gain: 0.2,
            noise: 0.85,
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
            qr_certificate: false,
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
        match audio::Monitor::start(i, o, self.gain, self.noise) {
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
                match lan::Lan::start(out, self.gain, self.noise) {
                    Ok(l) => {
                        self.qr_certificate = false;
                        self.qr = qrcode::QrCode::new(l.url.as_bytes()).ok();
                        self.lan = Some(l);
                        self.history = History::new();
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        } else {
            if let Some(l) = &self.lan {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(!self.qr_certificate, "Micrófono")
                        .clicked()
                    {
                        self.qr_certificate = false;
                        self.qr = qrcode::QrCode::new(l.url.as_bytes()).ok();
                    }
                    if ui
                        .selectable_label(self.qr_certificate, "Certificado · primera vez")
                        .clicked()
                    {
                        self.qr_certificate = true;
                        self.qr = qrcode::QrCode::new(l.trust_url.as_bytes()).ok();
                    }
                });
            }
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
                        ui.ctx().copy_text(if self.qr_certificate {
                            l.trust_url.clone()
                        } else {
                            l.url.clone()
                        });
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
                RichText::new(if self.qr_certificate {
                    "Descargá y verificá el certificado. Después volvé al QR Micrófono."
                } else {
                    "Escaneá el QR y activá el micrófono en el navegador."
                })
                .color(MUTED)
                .size(12.),
            );
            if let Some(l) = &self.lan {
                ui.collapsing("Primera conexión · certificado HTTPS", |ui| {
                    ui.small("Descargá el certificado y verificá su huella antes de confiar en él. No ignores advertencias de seguridad. Si cambia la IP o vence el certificado, repetí este paso.");
                    ui.small("SHA-256 del certificado:");
                    ui.small(&l.fingerprint);
                    if !l.certificate_cached { ui.small("No se pudo guardar el certificado: se regenerará al reiniciar."); }
                });
            }
            ui.small(format!(
                "Red de confianza · Audio cifrado · Salida {} Hz",
                self.lan.as_ref().unwrap().output.rate
            ));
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
            let raw = f32::from_bits(m.metrics.raw_rms.load(Relaxed));
            let filtered = f32::from_bits(m.metrics.filtered_rms.load(Relaxed));
            self.raw = raw.max(self.raw * 0.88);
            self.filtered = filtered.max(self.filtered * 0.88);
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
                l.output.metrics.noise.store(self.noise.to_bits(), Relaxed);
                if self.monitor.is_none() {
                    self.history.drain(&mut l.history);
                    let raw = f32::from_bits(l.output.metrics.raw_rms.load(Relaxed));
                    let filtered = f32::from_bits(l.output.metrics.filtered_rms.load(Relaxed));
                    self.raw = raw.max(self.raw * 0.88);
                    self.filtered = filtered.max(self.filtered * 0.88);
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
                    ui.label(RichText::new("Monitor").size(22.).strong());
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
                                if self.settings { 590. } else { 420. },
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
                            if self.lan_open { 760. } else { 420. },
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
                        ui.add(egui::Slider::new(&mut self.gain, 0.0..=1.0).show_value(false));
                    });
                });
                ui.add_space(10.);
                noise_control(ui, &mut self.noise, self.raw, self.filtered);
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
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}
fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--lan-address-test") {
        if let Err(e) = lan::address_test() {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--web-test-server") {
        if let Err(e) = lan::browser_test_server() {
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
    if std::env::args().any(|a| a == "--audio-test") {
        match audio::Monitor::start(None, None, 0.0, 1.0) {
            Ok(mut m) => {
                std::thread::sleep(Duration::from_millis(1000));
                let frames = m.metrics.frames.load(Relaxed);
                let processed = m.metrics.processed.load(Relaxed);
                let errors = m.metrics.errors.load(Relaxed);
                let mut bars = 0;
                while m.history.pop().is_some() {
                    bars += 1;
                }
                println!("frames={frames} processed={processed} visual_bars={bars} errors={errors} underruns={} dropped={}",m.metrics.underruns.load(Relaxed),m.metrics.dropped.load(Relaxed));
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
                .with_inner_size([480., 420.])
                .with_min_inner_size([440., 410.])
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
