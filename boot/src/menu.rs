//! The boot menu: choose how to start, with a countdown for the default entry.
use crate::{config::Config, console::Console, screen::Screen};
use core::time::Duration;
use uefi::proto::console::text::{Key, ScanCode};
use uefi::{boot, system};

fn draw(screen: &mut Screen, cfg: &Config, selected: usize, count: usize, left: Option<u64>) {
    let (fg, accent) = (cfg.color("fg", 0xffffff), cfg.color("accent", 0x4f9cff));
    let (bg, bg2) = (cfg.color("bg", 0x101828), cfg.color("bg2", 0x28468c));
    if cfg.num("gradient", 0) == 1 {
        crate::splash::gradient(screen, bg, bg2);
    } else {
        screen.bg = bg;
        screen.clear();
    }
    let top = screen.h / 5;
    screen.centered(cfg.str("menu_title", "Choose how to start"), top, 2, fg);
    let width = (screen.w / 2).max(320).min(screen.w);
    let x = (screen.w - width) / 2;
    for i in 0..count {
        let y = top + 80 + i * 44;
        let (name_key, _) = entry_keys(i);
        let name = cfg.str(name_key, "?");
        if i == selected {
            screen.rect(x, y - 6, width, 38, accent);
            screen.text_at(name, x + 14, y, 2, 0x000000);
        } else {
            screen.text_at(name, x + 14, y, 2, fg);
        }
    }
    let hint = match left {
        Some(s) => alloc::format!("Starting in {s} s.  Up/Down or 1-9 to choose, Enter to start"),
        None => alloc::string::String::from("Up/Down or 1-9 to choose, Enter to start"),
    };
    screen.centered(&hint, screen.h.saturating_sub(80), 1, fg);
}

/// Two static key names per entry (the config format has no allocation-free formatting).
fn entry_keys(i: usize) -> (&'static str, &'static str) {
    const NAMES: [&str; 9] = ["menu0_name", "menu1_name", "menu2_name", "menu3_name", "menu4_name", "menu5_name", "menu6_name", "menu7_name", "menu8_name"];
    const ARGS: [&str; 9] = ["menu0_args", "menu1_args", "menu2_args", "menu3_args", "menu4_args", "menu5_args", "menu6_args", "menu7_args", "menu8_args"];
    (NAMES[i.min(8)], ARGS[i.min(8)])
}

/// Shows the menu when the recipe has one. Returns the chosen entry's parameters.
pub fn choose(out: &mut Console, cfg: &Config) -> &'static str {
    let count = (cfg.num("menu_count", 0) as usize).min(9);
    if cfg.num("menu", 0) != 1 || count == 0 {
        return "";
    }
    let mut selected = (cfg.num("menu_default", 0) as usize).min(count - 1);
    let seconds = cfg.num("menu_seconds", 5).min(120);
    let mut countdown = (seconds > 0).then_some(seconds * 10); // tenths of a second
    if let Some(screen) = out.screen.as_mut() {
        draw(screen, cfg, selected, count, countdown.map(|t| t.div_ceil(10)));
    }
    loop {
        let key = system::with_stdin(|i| i.read_key()).ok().flatten();
        let mut changed = false;
        let mut done = false;
        if let Some(k) = key {
            countdown = None; // any key stops the countdown
            changed = true;
            match k {
                Key::Special(ScanCode::UP) => selected = (selected + count - 1) % count,
                Key::Special(ScanCode::DOWN) => selected = (selected + 1) % count,
                Key::Printable(c) => match char::from(c) {
                    '\r' | '\n' => done = true,
                    d @ '1'..='9' if (d as usize - '1' as usize) < count => {
                        selected = d as usize - '1' as usize;
                        done = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        } else {
            boot::stall(Duration::from_millis(100));
            if let Some(t) = countdown {
                if t <= 1 {
                    done = true;
                } else {
                    countdown = Some(t - 1);
                    changed = t % 10 == 0;
                }
            }
        }
        if done {
            break;
        }
        if changed {
            if let Some(screen) = out.screen.as_mut() {
                draw(screen, cfg, selected, count, countdown.map(|t| t.div_ceil(10)));
            }
        }
    }
    // Anything but the default entry may skip the password rules of the default one.
    if cfg.num("sec_menu", 0) == 1 && selected != (cfg.num("menu_default", 0) as usize).min(count - 1) {
        out.clear();
        let _ = core::fmt::Write::write_str(out, "This boot menu entry needs the password.\n");
        crate::security::require(out, cfg);
    }
    let (name_key, args_key) = entry_keys(selected);
    out.log(alloc::format!("OSKIT_MENU entry={selected} {}", cfg.str(name_key, "")).as_str());
    cfg.str(args_key, "")
}
