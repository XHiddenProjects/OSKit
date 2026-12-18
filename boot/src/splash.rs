//! The boot screen designed in the app.
use crate::{config::Config, screen::Screen};
use alloc::vec::Vec;
use core::time::Duration;
use uefi::boot;

/// `logo` is the builder's raw format: u32 width, u32 height, then RGBA pixels.
pub fn show(screen: &mut Screen, cfg: &Config, logo: Option<Vec<u8>>) {
    screen.bg = cfg.color("bg", 0x101828);
    screen.clear();
    if cfg.num("gradient", 0) == 1 {
        gradient(screen, screen.bg, cfg.color("bg2", 0x28468c));
    }
    let fg = cfg.color("fg", 0xffffff);
    let accent = cfg.color("accent", 0x4f9cff);
    let mid = screen.h / 2;

    if let Some(data) = logo.filter(|d| d.len() >= 8) {
        let w = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
        let h = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
        if w <= 512 && h <= 512 && data.len() >= 8 + w * h * 4 {
            let (x0, y0) = (screen.w.saturating_sub(w) / 2, mid.saturating_sub(h + 40));
            for (i, px) in data[8..8 + w * h * 4].chunks_exact(4).enumerate() {
                if px[3] > 127 {
                    let rgb = u32::from(px[0]) << 16 | u32::from(px[1]) << 8 | u32::from(px[2]);
                    screen.pixel(x0 + i % w, y0 + i / w, rgb);
                }
            }
        }
    }

    let scale = cfg.num("title_scale", 3).clamp(1, 5) as usize;
    screen.centered(cfg.str("title", "My OS"), mid.saturating_sub(scale * 8), scale, fg);
    screen.centered(cfg.str("subtitle", ""), mid + 64, 1, fg);
    screen.centered(cfg.str("footer", ""), screen.h.saturating_sub(40), 1, fg);

    let millis = cfg.num("seconds", 2).min(30) * 1000;
    let style = cfg.str("progress", "bar");
    const STEPS: usize = 40;
    let (bw, y) = (320.min(screen.w), mid + 110);
    let x = (screen.w - bw) / 2;
    for i in 0..STEPS {
        match style {
            "bar" => screen.rect(x + i * bw / STEPS, y, bw / STEPS, 6, accent),
            "dots" => {
                for d in 0..5 {
                    let color = if d == (i / 4) % 5 { accent } else { fg };
                    screen.rect(screen.w / 2 - 68 + d * 32, y, 8, 8, color);
                }
            }
            _ => {}
        }
        boot::stall(Duration::from_millis(millis / STEPS as u64));
    }
}

/// Fades the screen from `top` to `bottom`, one line at a time.
pub fn gradient(screen: &mut Screen, top: u32, bottom: u32) {
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xff) as i64;
    for y in 0..screen.h {
        let mix = |shift: u32| (ch(top, shift) + (ch(bottom, shift) - ch(top, shift)) * y as i64 / screen.h.max(1) as i64) as u32;
        screen.rect(0, y, screen.w, 1, mix(16) << 16 | mix(8) << 8 | mix(0));
    }
}
