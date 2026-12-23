//! Look and feel: one dark theme, one accent colour, cards and consistent buttons.
use egui::{Color32, CornerRadius, FontId, RichText, Stroke, TextStyle};

pub const ACCENT: Color32 = Color32::from_rgb(92, 160, 255);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(46, 112, 204);
pub const BG: Color32 = Color32::from_rgb(13, 17, 26);
pub const SIDEBAR: Color32 = Color32::from_rgb(17, 22, 34);
pub const CARD: Color32 = Color32::from_rgb(22, 29, 44);
pub const BORDER: Color32 = Color32::from_rgb(38, 48, 68);
pub const TEXT: Color32 = Color32::from_rgb(230, 235, 245);
pub const MUTED: Color32 = Color32::from_rgb(139, 150, 171);
pub const DANGER: Color32 = Color32::from_rgb(240, 110, 90);
pub const WARNING: Color32 = Color32::from_rgb(240, 180, 70);
pub const OK: Color32 = Color32::from_rgb(90, 200, 140);

pub fn apply(ctx: &egui::Context) {
    let mut style = (*ctx.global_style()).clone();
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(10, 13, 21);
    v.faint_bg_color = Color32::from_rgb(19, 25, 38);
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = ACCENT_DARK;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    let r = CornerRadius::same(8);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.bg_fill = Color32::from_rgb(30, 39, 58);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(30, 39, 58);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.hovered.bg_fill = Color32::from_rgb(40, 52, 78);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(40, 52, 78);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    v.widgets.active.bg_fill = ACCENT_DARK;
    v.widgets.active.weak_bg_fill = ACCENT_DARK;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) };
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.expansion = 0.0;
    style.visuals = v;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;
    style.interaction.tooltip_delay = 0.4;
    style.spacing.item_spacing = egui::vec2(10.0, 9.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.slider_width = 220.0;
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(28.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(15.5));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(15.5));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(13.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(14.0));
    ctx.set_global_style(style);
}

pub fn page_title(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).size(28.0).strong());
    ui.label(RichText::new(sub).color(MUTED));
    ui.add_space(10.0);
}

/// A titled box that groups related settings.
pub fn card(ui: &mut egui::Ui, title: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(18))
        .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(70) })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(4.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 2.0, ACCENT);
                ui.label(RichText::new(title).size(17.5).strong());
            });
            if !hint.is_empty() {
                ui.label(RichText::new(hint).color(MUTED).size(13.5));
            }
            ui.add_space(4.0);
            add(ui);
        });
    ui.add_space(6.0);
}

pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(16.0).strong().color(Color32::WHITE)).fill(ACCENT_DARK).min_size(egui::vec2(150.0, 36.0))
}

pub fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(16.0).strong().color(Color32::WHITE)).fill(Color32::from_rgb(170, 60, 50)).min_size(egui::vec2(150.0, 36.0))
}

pub fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(MUTED).size(13.5));
}

pub fn notice(ui: &mut egui::Ui, color: Color32, text: &str) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.7)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(TEXT));
        });
}

/// A modern on/off switch with a label. Returns a response that reports `changed()`.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    ui.horizontal(|ui| {
        let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::click());
        let mut changed = resp.clicked();
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let off = Color32::from_rgb(52, 62, 86);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
        let fill = Color32::from_rgb(mix(off.r(), ACCENT_DARK.r()), mix(off.g(), ACCENT_DARK.g()), mix(off.b(), ACCENT_DARK.b()));
        let p = ui.painter();
        p.rect_filled(rect, 11.0, fill);
        if resp.hovered() {
            p.rect_stroke(rect, 11.0, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
        }
        let x = rect.left() + 11.0 + t * 18.0;
        p.circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
        let text = ui.add(egui::Label::new(label).sense(egui::Sense::click()).wrap());
        if text.clicked() {
            changed = true;
        }
        if changed {
            *on = !*on;
            resp.mark_changed();
        }
        resp
    })
    .inner
}

pub fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).size(11.5).color(MUTED).strong());
    ui.add_space(2.0);
}

/// Small coloured tag, e.g. "OK" or "Not found".
pub fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.2))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(color).size(13.0).strong());
        });
}
