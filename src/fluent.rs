//! Reimplementation of WinUI control geometry and state resources in egui.
//! Reference: microsoft/microsoft-ui-xaml commit 9b135f0e2fc8a41b73e5603ed082be25c0795a37,
//! controls/dev/CommonStyles/{Button,Slider,CornerRadius}_themeresources.xaml.
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
pub const ACCENT: Color32 = Color32::from_rgb(96, 205, 255);
pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = Color32::from_rgb(32, 32, 32);
    v.override_text_color = Some(Color32::from_rgb(245, 245, 245));
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0f32, Color32::from_rgb(0, 40, 60));
    for (w, fill) in [
        (&mut v.widgets.inactive, 15),
        (&mut v.widgets.hovered, 22),
        (&mut v.widgets.active, 10),
    ] {
        w.bg_fill = Color32::from_white_alpha(fill);
        w.weak_bg_fill = w.bg_fill;
        w.bg_stroke = Stroke::new(1.0f32, Color32::from_white_alpha(20));
        w.corner_radius = egui::CornerRadius::same(4);
        w.expansion = 0.;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0f32, Color32::from_white_alpha(15));
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(8);
    v.popup_shadow = egui::Shadow {
        offset: [0, 6],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(100),
    };
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8., 9.);
        s.spacing.button_padding = Vec2::new(12., 7.);
        s.spacing.interact_size.y = 32.;
        s.spacing.slider_width = 142.;
    });
}
pub fn track(area: Rect, meter: bool) -> Rect {
    let h = if meter { 4. } else { 2. };
    Rect::from_min_max(
        Pos2::new(area.left() + 10., area.center().y - h),
        Pos2::new(area.right() - 10., area.center().y + h),
    )
}
pub fn thumb(p: &egui::Painter, center: Pos2, r: &egui::Response) {
    p.circle_filled(center, 10., Color32::from_rgb(44, 44, 44));
    p.circle_stroke(
        center,
        10.,
        Stroke::new(1.0f32, Color32::from_white_alpha(30)),
    );
    let radius = if r.is_pointer_button_down_on() {
        4.
    } else if r.hovered() {
        7.
    } else {
        6.
    };
    p.circle_filled(center, radius, ACCENT);
    if r.has_focus() {
        p.circle_stroke(center, 12., Stroke::new(1.0f32, ACCENT));
    }
}
pub fn slider(ui: &mut egui::Ui, value: &mut f32, width: f32) -> egui::Response {
    let (area, r) = ui.allocate_exact_size(Vec2::new(width, 32.), egui::Sense::click_and_drag());
    let track = track(area, false);
    if r.clicked() || r.dragged() {
        if let Some(pos) = r.interact_pointer_pos() {
            *value = ((pos.x - track.left()) / track.width()).clamp(0., 1.);
            r.request_focus();
        }
    }
    if r.has_focus() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) {
                *value = (*value - 0.05).max(0.);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                *value = (*value + 0.05).min(1.);
            }
        });
    }
    let p = ui.painter();
    p.rect_filled(track, 2., Color32::from_white_alpha(60));
    let x = track.left() + track.width() * *value;
    if *value > 0. {
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(x, track.bottom())),
            2.,
            ACCENT,
        );
    }
    thumb(p, Pos2::new(x, track.center().y), &r);
    r.on_hover_text("Volumen de escucha")
}
