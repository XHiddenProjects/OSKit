//! A simple desktop: icons, a taskbar with a clock and windows. Keyboard controlled.
//! It needs the firmware, so it is not used in standalone mode.
use crate::{config::Config, console::Console, screen::{Screen, CW, LINE}, shell};
use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;
use core::time::Duration;
use uefi::proto::console::text::{Key, ScanCode};
use uefi::{boot, runtime, system};

#[derive(Clone, Copy)]
enum App {
    Terminal,
    Info,
    About,
    Custom(usize),
}

const MAX_APPS: usize = 12;

fn app_key(i: usize, what: &str) -> String {
    format!("app{i}_{what}")
}

/// Colour setting `dk_NAME`, falling back to the older boot screen colour.
fn theme(cfg: &Config, name: &str, old: &str, default: u32) -> u32 {
    let k = format!("dk_{name}");
    cfg.get(&k).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or_else(|| if old.is_empty() { default } else { cfg.color(old, default) })
}

fn flag(cfg: &Config, name: &str, default: bool) -> bool {
    cfg.get(&format!("dk_{name}")).map_or(default, |v| v == "1")
}

/// Icon width, height and spacing for the chosen icon size.
fn metrics(cfg: &Config) -> (usize, usize, usize) {
    match cfg.num("dk_icons", 2) {
        1 => (130, 90, 18),
        3 => (210, 150, 28),
        _ => (170, 120, 24),
    }
}

fn name_of(cfg: &Config, a: App) -> &'static str {
    match a {
        App::Terminal => "Terminal",
        App::Info => "System info",
        App::About => "About",
        App::Custom(i) => cfg.get(&app_key(i, "name")).unwrap_or("App"),
    }
}

fn mix(a: u32, b: u32, t: usize, n: usize) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as usize, ((b >> s) & 255) as usize);
        ((x * (n - t) + y * t) / n) as u32
    };
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

fn body(cfg: &Config, m: &shell::Machine, a: App, screen: (usize, usize)) -> String {
    match a {
        App::Info => format!(
            "System:  {}\nKernel:  OSKit {} ({})\nMemory:  {} MiB\nScreen:  {}x{}",
            cfg.str("title", "My OS"),
            env!("CARGO_PKG_VERSION"),
            if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
            m.usable_mib,
            screen.0,
            screen.1
        ),
        App::About => format!("{}\n\nBuilt with OSKit {}.\nUse the arrow keys to move, Enter to open, Esc to close.", cfg.str("title", "My OS"), env!("CARGO_PKG_VERSION")),
        App::Custom(i) => cfg.get(&app_key(i, "text")).unwrap_or("").replace("\\n", "\n"),
        App::Terminal => String::new(),
    }
}

fn clock() -> String {
    match runtime::get_time() {
        Ok(t) => format!("{:02}:{:02}", t.hour(), t.minute()),
        Err(_) => String::new(),
    }
}

fn draw(s: &mut Screen, cfg: &Config, apps: &[App], sel: usize, open: Option<(App, String)>) {
    let (bg, bg2) = (theme(cfg, "wallpaper", "bg", 0x101828), theme(cfg, "wallpaper2", "bg2", 0x28468c));
    let (fg, accent) = (theme(cfg, "text", "fg", 0xffffff), theme(cfg, "accent", "accent", 0x4f9cff));
    let (bar_col, win_col) = (theme(cfg, "taskbar", "", 0x0b1220), theme(cfg, "window", "", 0x0f1726));
    let gradient = cfg.get("dk_gradient").map_or(cfg.num("gradient", 0) == 1, |v| v == "1");
    let top = flag(cfg, "top", false);
    let bar_h = 40;
    let area = s.h - bar_h;
    let y0 = if top { bar_h } else { 0 };
    if gradient {
        for y in 0..area {
            let c = mix(bg, bg2, y, area);
            s.rect(0, y0 + y, s.w, 1, c);
        }
    } else {
        s.rect(0, y0, s.w, area, bg);
    }
    // Icons
    let (iw, ih, gap) = metrics(cfg);
    let cols = ((s.w.saturating_sub(2 * gap)) / (iw + gap)).max(1);
    let big = if iw > 170 { 4 } else { 3 };
    for (i, a) in apps.iter().enumerate() {
        let (x, y) = (gap + (i % cols) * (iw + gap), y0 + gap + (i / cols) * (ih + gap));
        if y + ih > y0 + area {
            break;
        }
        if i == sel {
            s.rect(x - 4, y - 4, iw + 8, ih + 8, accent);
        }
        s.rect(x, y, iw, ih, mix(bg, 0x000000, 1, 3));
        let name = name_of(cfg, *a);
        let letter = name.chars().next().unwrap_or('?');
        let box_size = ih / 2;
        s.rect(x + iw / 2 - box_size / 2, y + 12, box_size, box_size, accent);
        let mut tmp = [0u8; 4];
        s.text_at(letter.encode_utf8(&mut tmp), x + iw / 2 - CW * big / 2, y + 12 + box_size / 2 - 8 * big / 2, big, 0x000000);
        let shown: String = name.chars().take(iw / CW - 1).collect();
        let tx = x + (iw.saturating_sub(shown.chars().count() * CW)) / 2;
        s.text_at(&shown, tx, y + ih - 26, 1, fg);
    }
    // Taskbar
    let by = if top { 0 } else { area };
    s.rect(0, by, s.w, bar_h, bar_col);
    s.rect(0, if top { bar_h - 2 } else { by }, s.w, 2, accent);
    s.text_at(cfg.str("dk_label", cfg.str("title", "My OS")), 16, by + 12, 1, fg);
    if flag(cfg, "clock", true) {
        let c = clock();
        s.text_at(&c, s.w.saturating_sub(16 + c.chars().count() * CW), by + 12, 1, fg);
    }
    if flag(cfg, "hint", true) {
        let hint = "Arrows: move   Enter: open   Esc: close";
        s.text_at(hint, (s.w.saturating_sub(hint.len() * CW)) / 2, by + 12, 1, 0x8b96ab);
    }
    // Window
    if let Some((a, text)) = open {
        let (ww, wh) = (s.w * 7 / 10, area * 6 / 10);
        let (wx, wy) = ((s.w - ww) / 2, y0 + (area - wh) / 2);
        s.rect(wx + 8, wy + 8, ww, wh, 0x000000);
        s.rect(wx, wy, ww, wh, win_col);
        s.rect(wx, wy, ww, 34, accent);
        s.text_at(name_of(cfg, a), wx + 14, wy + 8, 1, 0x000000);
        let esc = "Esc to close";
        s.text_at(esc, wx + ww - 14 - esc.len() * CW, wy + 8, 1, 0x000000);
        let cols = ((ww - 40) / CW).max(1);
        let mut y = wy + 50;
        'lines: for line in text.lines() {
            let chars: Vec<char> = line.chars().collect();
            let mut rest: &[char] = &chars;
            loop {
                let take = rest.len().min(cols);
                let part: String = rest[..take].iter().collect();
                if y + LINE > wy + wh {
                    break 'lines;
                }
                s.text_at(&part, wx + 20, y, 1, fg);
                y += LINE;
                rest = &rest[take..];
                if rest.is_empty() {
                    break;
                }
            }
        }
    }
}

pub fn run(out: &mut Console, cfg: &Config, m: &shell::Machine, chosen: &'static str) {
    let mut apps = alloc::vec![];
    if flag(cfg, "terminal", true) {
        apps.push(App::Terminal);
    }
    if flag(cfg, "info", true) {
        apps.push(App::Info);
    }
    if flag(cfg, "about", true) {
        apps.push(App::About);
    }
    for i in 0..(cfg.num("app_count", 0) as usize).min(MAX_APPS) {
        apps.push(App::Custom(i));
    }
    if apps.is_empty() {
        apps.push(App::About);
    }
    out.log("OSKIT_DESKTOP");
    let (mut sel, mut open, mut dirty, mut last) = (0usize, None::<App>, true, String::new());
    loop {
        let Some(screen) = out.screen.as_mut() else { return };
        let now = clock();
        if dirty || now != last {
            let size = (screen.w, screen.h);
            let window = open.map(|a| (a, body(cfg, m, a, size)));
            draw(screen, cfg, &apps, sel, window);
            last = now;
            dirty = false;
        }
        let key = system::with_stdin(|i| i.read_key()).ok().flatten();
        let Some(key) = key else {
            boot::stall(Duration::from_millis(50));
            continue;
        };
        dirty = true;
        let cols = {
            let w = out.screen.as_ref().map_or(800, |s| s.w);
            let (iw, _, gap) = metrics(cfg);
            ((w.saturating_sub(2 * gap)) / (iw + gap)).max(1)
        };
        match key {
            Key::Special(ScanCode::ESCAPE) => open = None,
            Key::Special(ScanCode::RIGHT) if open.is_none() => sel = (sel + 1) % apps.len(),
            Key::Special(ScanCode::LEFT) if open.is_none() => sel = (sel + apps.len() - 1) % apps.len(),
            Key::Special(ScanCode::DOWN) if open.is_none() => sel = if sel + cols < apps.len() { sel + cols } else { sel },
            Key::Special(ScanCode::UP) if open.is_none() => sel = sel.saturating_sub(cols),
            Key::Printable(c) if matches!(char::from(c), '\r' | '\n') && open.is_none() => match apps[sel] {
                App::Terminal => {
                    out.clear();
                    shell::session(out, cfg, m, chosen, true);
                }
                App::Custom(i) if cfg.get(&app_key(i, "cmd")).is_some_and(|c| !c.is_empty()) => {
                    out.log(format!("OSKIT_APP {}", name_of(cfg, apps[sel])).as_str());
                    out.clear();
                    shell::run_line(out, cfg, m, cfg.get(&app_key(i, "cmd")).unwrap_or(""));
                    let _ = out.write_str("\nPress any key to go back to the desktop.");
                    out.read_key();
                }
                a => {
                    out.log(format!("OSKIT_APP {}", name_of(cfg, a)).as_str());
                    open = Some(a);
                }
            },
            Key::Printable(c) if char::from(c) == '\x1b' => open = None,
            _ => {}
        }
    }
}
