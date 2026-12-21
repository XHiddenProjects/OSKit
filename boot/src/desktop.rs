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

const MAX_APPS: usize = 24;

fn app_key(i: usize, what: &str) -> String {
    format!("app{i}_{what}")
}

/// Colour setting `dk_NAME`, falling back to the older boot screen colour.
pub fn theme(cfg: &Config, name: &str, old: &str, default: u32) -> u32 {
    let k = format!("dk_{name}");
    cfg.get(&k).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or_else(|| if old.is_empty() { default } else { cfg.color(old, default) })
}

pub fn flag(cfg: &Config, name: &str, default: bool) -> bool {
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

pub fn mix(a: u32, b: u32, t: usize, n: usize) -> u32 {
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
        App::Custom(i) => match cfg.get(&app_key(i, "kind")).unwrap_or("text") {
            "menu" | "notes" | "calc" | "monitor" => alloc::string::String::from("This kind of app needs the full operating system\n(turn it on in the Desktop step)."),
            _ => cfg.get(&app_key(i, "text")).unwrap_or("").replace("\\n", "\n"),
        },
        App::Terminal => String::new(),
    }
}

pub fn clock() -> String {
    match runtime::get_time() {
        Ok(t) => format!("{:02}:{:02}", t.hour(), t.minute()),
        Err(_) => String::new(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Taskbar,
    Dock,
    Sidebar,
    Mobile,
}

fn layout(cfg: &Config) -> Layout {
    match cfg.str("dk_layout", "taskbar") {
        "dock" => Layout::Dock,
        "sidebar" => Layout::Sidebar,
        "mobile" => Layout::Mobile,
        _ => Layout::Taskbar,
    }
}

fn radius(cfg: &Config) -> usize {
    match cfg.num("dk_round", 1) {
        0 => 0,
        2 => 16,
        _ => 8,
    }
}

fn tray(cfg: &Config, m: &shell::Machine) -> String {
    if !flag(cfg, "tray", true) {
        return String::new();
    }
    format!("{} MiB   {}", m.usable_mib, if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" })
}

/// A rounded square with the first letter of the app's name.
fn icon(s: &mut Screen, x: usize, y: usize, size: usize, r: usize, color: u32, name: &str) {
    s.round_rect(x, y, size, size, r.min(size / 3), color);
    let scale = (size / 32).max(1);
    let letter = name.chars().next().unwrap_or('?');
    let mut tmp = [0u8; 4];
    s.text_at(letter.encode_utf8(&mut tmp), x + size / 2 - CW * scale / 2, y + size / 2 - 8 * scale, scale, 0x000000);
}

/// Where the icon grid starts and how many icons fit in a row.
fn grid(cfg: &Config, s: &Screen, lay: Layout) -> (usize, usize, usize) {
    let (iw, _, gap) = metrics(cfg);
    let x0 = if lay == Layout::Sidebar { 240 } else { 0 };
    (x0, ((s.w.saturating_sub(x0 + 2 * gap)) / (iw + gap)).max(1), gap)
}

fn draw(s: &mut Screen, cfg: &Config, m: &shell::Machine, apps: &[App], sel: usize, open: Option<(App, String)>, wall: Option<&[u8]>) {
    let lay = layout(cfg);
    let r = radius(cfg);
    let (bg, bg2) = (theme(cfg, "wallpaper", "bg", 0x101828), theme(cfg, "wallpaper2", "bg2", 0x28468c));
    let (fg, accent) = (theme(cfg, "text", "fg", 0xffffff), theme(cfg, "accent", "accent", 0x4f9cff));
    let (bar_col, win_col) = (theme(cfg, "taskbar", "", 0x0b1220), theme(cfg, "window", "", 0x0f1726));
    let gradient = cfg.get("dk_gradient").map_or(cfg.num("gradient", 0) == 1, |v| v == "1");
    let top = flag(cfg, "top", false);
    let (w, h) = (s.w, s.h);
    if let Some(raw) = wall {
        s.cover(raw);
    } else if gradient {
        for y in 0..h {
            let c = mix(bg, bg2, y, h);
            s.rect(0, y, w, 1, c);
        }
    } else {
        s.rect(0, 0, w, h, bg);
    }
    let title = cfg.str("dk_label", cfg.str("title", "My OS"));
    let tray_text = tray(cfg, m);
    let clock_text = if flag(cfg, "clock", true) { clock() } else { String::new() };
    let muted = 0x8b96ab;
    let (iw, ih, _) = metrics(cfg);
    let (gx, cols, gap) = grid(cfg, s, lay);
    // The rectangle windows and pages may use.
    let (mut ax, mut ay, mut aw, mut ah) = (0, 0, w, h);
    match lay {
        Layout::Taskbar => {
            let bar_h = 40;
            let by = if top { 0 } else { h - bar_h };
            s.rect(0, by, w, bar_h, bar_col);
            s.rect(0, if top { bar_h - 2 } else { by }, w, 2, accent);
            s.text_at(title, 16, by + 12, 1, fg);
            let right = format!("{}   {}", tray_text, clock_text);
            let right = right.trim();
            s.text_at(right, w.saturating_sub(16 + right.chars().count() * CW), by + 12, 1, fg);
            if flag(cfg, "hint", true) {
                let hint = "Arrows: move   Enter: open   Esc: close";
                s.text_at(hint, w.saturating_sub(hint.len() * CW) / 2, by + 12, 1, muted);
            }
            ay = if top { bar_h } else { 0 };
            ah = h - bar_h;
        }
        Layout::Dock => {
            let bar_h = 30;
            s.rect(0, 0, w, bar_h, mix(bar_col, 0x000000, 1, 3));
            s.text_at(title, 14, 7, 1, fg);
            let right = format!("{}   {}", tray_text, clock_text);
            let right = right.trim();
            s.text_at(right, w.saturating_sub(14 + right.chars().count() * CW), 7, 1, fg);
            ay = bar_h;
            // The dock.
            let size = match cfg.num("dk_icons", 2) {
                1 => 48,
                3 => 80,
                _ => 64,
            };
            let pad = 14;
            let total = apps.len() * (size + pad) + pad;
            let dx = w.saturating_sub(total) / 2;
            let dy = h - size - 2 * pad - 8;
            s.round_rect(dx, dy, total, size + 2 * pad, r + 6, bar_col);
            for (i, a) in apps.iter().enumerate() {
                let x = dx + pad + i * (size + pad);
                let lift = if i == sel { 10 } else { 0 };
                icon(s, x, dy + pad - lift, size, r + 4, accent, name_of(cfg, *a));
                if i == sel {
                    s.round_rect(x + size / 2 - 3, dy + pad + size + 4, 6, 6, 3, fg);
                    let name = name_of(cfg, *a);
                    let tw = name.chars().count() * CW + 24;
                    let tx = (x + size / 2).saturating_sub(tw / 2);
                    s.round_rect(tx, dy - 40, tw, 28, r.min(10), bar_col);
                    s.text_at(name, tx + 12, dy - 34, 1, fg);
                }
            }
            ah = dy.saturating_sub(bar_h);
        }
        Layout::Sidebar => {
            let sw = 220;
            s.rect(0, 0, sw, h, bar_col);
            s.rect(sw - 2, 0, 2, h, accent);
            s.text_at(title, 20, 20, 1, accent);
            for (i, a) in apps.iter().enumerate() {
                let y = 64 + i * 44;
                if y + 40 > h - 70 {
                    break;
                }
                if i == sel {
                    s.round_rect(10, y, sw - 24, 36, r.min(10), accent);
                }
                let name = name_of(cfg, *a);
                s.text_at(name, 24, y + 10, 1, if i == sel { 0x000000 } else { fg });
            }
            s.text_at(&clock_text, 20, h - 56, 2, fg);
            s.text_at(&tray_text, 20, h - 26, 1, muted);
            ax = sw;
            aw = w - sw;
            // A big clock on the empty desktop.
            if !clock_text.is_empty() {
                s.text_at(&clock_text, ax + aw / 2 - clock_text.chars().count() * CW * 6 / 2, h / 3, 6, fg);
            }
            let name = name_of(cfg, apps[sel.min(apps.len() - 1)]);
            s.text_at(name, ax + aw / 2 - name.chars().count() * CW / 2, h / 3 + 120, 1, muted);
        }
        Layout::Mobile => {
            let bar_h = 36;
            s.rect(0, 0, w, bar_h, mix(bg, 0x000000, 1, 3));
            s.text_at(&clock_text, 16, 10, 1, fg);
            let rt = tray_text.trim();
            s.text_at(rt, w.saturating_sub(16 + rt.chars().count() * CW), 10, 1, fg);
            // Navigation bar: back, home, recents.
            let nav = 52;
            s.rect(0, h - nav, w, nav, mix(bg2, 0x000000, 1, 2));
            let cy = h - nav / 2;
            s.text_at("<", w / 2 - 120, cy - 8, 1, fg);
            s.round_rect(w / 2 - 9, cy - 9, 18, 18, 9, fg);
            s.round_rect(w / 2 + 112, cy - 8, 16, 16, 3, fg);
            s.round_rect(w / 2 + 114, cy - 6, 12, 12, 2, mix(bg2, 0x000000, 1, 2));
            ay = bar_h;
            ah = h - bar_h - nav;
        }
    }
    // Icons on the desktop (not for the dock or sidebar looks, which list their apps elsewhere).
    if matches!(lay, Layout::Taskbar | Layout::Mobile) && !(lay == Layout::Mobile && open.is_some()) {
        let tops = if lay == Layout::Mobile { 36 + gap } else if top { 40 + gap } else { gap };
        let limit = ay + ah;
        for (i, a) in apps.iter().enumerate() {
            let (x, y) = (gx + gap + (i % cols) * (iw + gap), tops + (i / cols) * (ih + gap));
            if y + ih > limit {
                break;
            }
            let name = name_of(cfg, *a);
            if lay == Layout::Mobile {
                if i == sel {
                    s.round_rect(x - 6, y - 6, iw + 12, ih + 12, r + 4, mix(bg, 0xffffff, 1, 5));
                }
                let size = ih * 6 / 10;
                icon(s, x + (iw - size) / 2, y + 4, size, r + 6, accent, name);
            } else {
                if i == sel {
                    s.round_rect(x - 4, y - 4, iw + 8, ih + 8, r, accent);
                }
                s.round_rect(x, y, iw, ih, r, mix(bg, 0x000000, 1, 3));
                let size = ih / 2;
                icon(s, x + iw / 2 - size / 2, y + 12, size, r, accent, name);
            }
            let shown: String = name.chars().take(iw / CW - 1).collect();
            let tx = x + iw.saturating_sub(shown.chars().count() * CW) / 2;
            s.text_at(&shown, tx, y + ih - 26, 1, fg);
        }
    }
    // Window or full-screen page.
    if let Some((a, text)) = open {
        let name = name_of(cfg, a);
        let (wx, wy, ww, wh) = if lay == Layout::Mobile {
            (0, 36, w, h - 36 - 52)
        } else {
            let (ww, wh) = (aw * 7 / 10, ah * 6 / 10);
            (ax + (aw - ww) / 2, ay + (ah - wh) / 2, ww, wh)
        };
        let round = if lay == Layout::Mobile { 0 } else { r };
        if lay != Layout::Mobile {
            s.round_rect(wx + 10, wy + 12, ww, wh, round, mix(bg, 0x000000, 3, 4));
            s.round_rect(wx + 5, wy + 6, ww, wh, round, mix(bg, 0x000000, 1, 2));
        }
        s.round_rect(wx, wy, ww, wh, round, win_col);
        let head = if lay == Layout::Mobile { 56 } else { 36 };
        // Title bar: rounded at the top only (the lower part is painted square).
        s.round_rect(wx, wy, ww, head, round, mix(win_col, 0xffffff, 1, 8));
        s.rect(wx, wy + head - round.max(1), ww, round.max(1), mix(win_col, 0xffffff, 1, 8));
        s.rect(wx, wy + head, ww, 1, accent);
        if lay == Layout::Mobile {
            s.text_at("<", wx + 20, wy + 20, 1, accent);
            s.text_at(name, wx + 56, wy + 20, 1, fg);
        } else if flag(cfg, "ctrl_left", false) {
            for (i, c) in [0xff5f57u32, 0xfebc2e, 0x28c840].iter().enumerate() {
                s.round_rect(wx + 14 + i * 22, wy + 11, 14, 14, 7, *c);
            }
            let tx = wx + ww / 2 - name.chars().count() * CW / 2;
            s.text_at(name, tx, wy + 10, 1, fg);
        } else {
            s.text_at(name, wx + 14, wy + 10, 1, fg);
            s.text_at("_    []    x", wx + ww - 14 - 13 * CW, wy + 10, 1, fg);
        }
        let cols = ((ww - 40) / CW).max(1);
        let mut y = wy + head + 16;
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
    let wall = crate::fullos::read("\\oskit\\wallpaper.raw");
    let (mut sel, mut open, mut dirty, mut last) = (0usize, None::<App>, true, String::new());
    loop {
        let Some(screen) = out.screen.as_mut() else { return };
        let now = clock();
        if dirty || now != last {
            let size = (screen.w, screen.h);
            let window = open.map(|a| (a, body(cfg, m, a, size)));
            draw(screen, cfg, m, &apps, sel, window, wall.as_deref());
            last = now;
            dirty = false;
        }
        let key = system::with_stdin(|i| i.read_key()).ok().flatten();
        let Some(key) = key else {
            if let Some(s) = out.screen.as_mut() {
                s.flush();
            }
            boot::stall(Duration::from_millis(50));
            continue;
        };
        dirty = true;
        let cols = match (layout(cfg), out.screen.as_ref()) {
            (Layout::Dock, _) => apps.len(),
            (Layout::Sidebar, _) => 1,
            (lay, Some(s)) => grid(cfg, s, lay).1,
            _ => 1,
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
