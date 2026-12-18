//! Look and feel: one dark theme, one accent colour, cards and consistent buttons.
use egui::{Color32, CornerRadius, FontId, RichText, Stroke, TextStyle};

pub const ACCENT: Color32 = Color32::from_rgb(79, 156, 255);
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
    let r = CornerRadius::same(6);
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
    style.visuals = v;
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
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(17.0).strong());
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
