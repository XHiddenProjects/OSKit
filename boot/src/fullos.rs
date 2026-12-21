//! The full operating system desktop: first-start installer (computer name, account,
//! network), sign-in, a desktop with Files, Settings (accounts, network, look, time),
//! an App Store and your own apps. Everything is saved on the USB stick / disk itself,
//! in `\oskit\data`. Keyboard controlled. Needs the firmware (not standalone mode).
use crate::{config::Config, console::Console, desktop, screen::{Screen, CW}, security, shell};
use alloc::{format, string::{String, ToString}, vec, vec::Vec};
use core::fmt::Write;
use core::time::Duration;
use uefi::fs::FileSystem;
use uefi::proto::console::text::{Key, ScanCode};
use uefi::{boot, runtime, system, CString16};

const DATA: &str = "\\oskit\\data";
const FILES: &str = "\\oskit\\data\\files";
const ROUNDS: u64 = 1000;

// ---------------------------------------------------------------- storage

fn with_fs<T>(f: impl FnOnce(&mut FileSystem) -> Option<T>) -> Option<T> {
    let fs = boot::get_image_file_system(boot::image_handle()).ok()?;
    f(&mut FileSystem::new(fs))
}

fn p16(path: &str) -> Option<CString16> {
    CString16::try_from(path).ok()
}

pub fn read(path: &str) -> Option<Vec<u8>> {
    let p = p16(path)?;
    with_fs(|fs| fs.read(p.as_ref()).ok())
}

fn read_text(path: &str) -> String {
    read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

fn write(path: &str, data: &[u8]) -> bool {
    let Some(p) = p16(path) else { return false };
    with_fs(|fs| {
        for d in [DATA, FILES] {
            if let Some(dp) = p16(d) {
                let _ = fs.create_dir(dp.as_ref());
            }
        }
        fs.write(p.as_ref(), data).ok()
    })
    .is_some()
}

fn remove(path: &str) -> bool {
    p16(path).and_then(|p| with_fs(|fs| fs.remove_file(p.as_ref()).ok())).is_some()
}

fn list_files() -> Vec<(String, u64)> {
    let Some(p) = p16(FILES) else { return Vec::new() };
    with_fs(|fs| {
        let rd = fs.read_dir(p.as_ref()).ok()?;
        Some(rd.flatten().filter(|e| !e.is_directory()).map(|e| (e.file_name().to_string(), e.file_size())).collect::<Vec<_>>())
    })
    .unwrap_or_default()
}

fn clean_name(n: &str) -> Option<String> {
    let n = n.trim();
    let ok = !n.is_empty() && n.len() <= 24 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' || b == b' ') && !n.starts_with('.');
    ok.then(|| n.to_string())
}

// ---------------------------------------------------------------- settings

#[derive(Clone)]
struct Sys {
    host: String,
    tz: i32,
    h24: bool,
    accent: usize,
    wall: usize,
    net_static: bool,
    ip: String,
    mask: String,
    gw: String,
    dns: String,
}

const ACCENTS: [(&str, u32); 6] = [("Blue", 0x4a9eff), ("Green", 0x3ecf8e), ("Purple", 0xa78bfa), ("Orange", 0xff9f43), ("Red", 0xff6b6b), ("Teal", 0x2ec4b6)];
const WALLS: [(&str, u32, u32); 5] = [("From the recipe", 0, 0), ("Deep blue", 0x0b1220, 0x23428a), ("Forest", 0x0b1a14, 0x1f5a3d), ("Dusk", 0x1a1030, 0x7a3b6e), ("Graphite", 0x14161a, 0x3a3f4a)];

impl Sys {
    fn load(cfg: &Config) -> Option<Sys> {
        let t = read_text(&format!("{DATA}\\system.txt"));
        if t.is_empty() {
            return None;
        }
        let g = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
        if g("setup") != "1" {
            return None;
        }
        Some(Sys {
            host: if g("host").is_empty() { cfg.str("title", "oskit").to_string() } else { g("host") },
            tz: g("tz").parse().unwrap_or(0),
            h24: g("h24") != "0",
            accent: g("accent").parse::<usize>().unwrap_or(0).min(ACCENTS.len() - 1),
            wall: g("wall").parse::<usize>().unwrap_or(0).min(WALLS.len() - 1),
            net_static: g("net") == "static",
            ip: g("ip"),
            mask: g("mask"),
            gw: g("gw"),
            dns: g("dns"),
        })
    }

    fn save(&self) -> bool {
        let t = format!(
            "setup=1\nhost={}\ntz={}\nh24={}\naccent={}\nwall={}\nnet={}\nip={}\nmask={}\ngw={}\ndns={}\n",
            self.host, self.tz, self.h24 as u8, self.accent, self.wall, if self.net_static { "static" } else { "dhcp" }, self.ip, self.mask, self.gw, self.dns
        );
        write(&format!("{DATA}\\system.txt"), t.as_bytes())
    }
}

#[derive(Clone)]
struct User {
    name: String,
    display: String,
    salt: String,
    hash: String,
    admin: bool,
}

fn load_users() -> Vec<User> {
    read_text(&format!("{DATA}\\users.txt"))
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('|').collect();
            (p.len() == 5).then(|| User { name: p[0].into(), display: p[1].into(), salt: p[2].into(), hash: p[3].into(), admin: p[4] == "1" })
        })
        .collect()
}

fn save_users(u: &[User]) -> bool {
    let mut t = String::new();
    for x in u {
        t.push_str(&format!("{}|{}|{}|{}|{}\n", x.name, x.display, x.salt, x.hash, x.admin as u8));
    }
    write(&format!("{DATA}\\users.txt"), t.as_bytes())
}

fn make_hash(salt: &str, pw: &str) -> String {
    String::from_utf8_lossy(&security::hash(salt, pw, ROUNDS)).into_owned()
}

/// 32 hex characters from the firmware's random number generator (with the clock as a fallback).
fn new_salt() -> String {
    let mut b = [0u8; 16];
    let mut ok = false;
    if let Ok(h) = boot::get_handle_for_protocol::<uefi::proto::rng::Rng>() {
        if let Ok(mut r) = boot::open_protocol_exclusive::<uefi::proto::rng::Rng>(h) {
            ok = r.get_rng(None, &mut b).is_ok();
        }
    }
    if !ok {
        let t = runtime::get_time().map(|t| (t.nanosecond() as u64) ^ ((t.second() as u64) << 32) ^ ((t.minute() as u64) << 40)).unwrap_or(0x9e37_79b9);
        for (i, x) in b.iter_mut().enumerate() {
            *x = (t.rotate_left(i as u32 * 5) as u8) ^ (i as u8).wrapping_mul(131);
        }
    }
    let mut s = String::new();
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

fn make_user(name: &str, display: &str, pw: &str, admin: bool) -> User {
    let salt = new_salt();
    User { name: name.into(), display: display.into(), hash: make_hash(&salt, pw), salt, admin }
}

fn check_user_name(n: &str, users: &[User]) -> Result<(), &'static str> {
    if n.len() < 3 || n.len() > 16 || !n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err("User name: 3 to 16 characters, lowercase letters, digits or _.");
    }
    if users.iter().any(|u| u.name == n) {
        return Err("That user name is already taken.");
    }
    Ok(())
}

fn check_password(p: &str, q: &str, min: usize) -> Result<(), String> {
    if p.len() < min {
        return Err(format!("The password needs at least {min} characters."));
    }
    if p != q {
        return Err("The two passwords are not the same.".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- apps

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Files,
    Settings,
    Store,
    Terminal,
    About,
    Notes,
    Calc,
    Monitor,
    Text,
    Command,
    Menu,
}

#[derive(Clone)]
struct AppDef {
    id: String,
    name: String,
    desc: String,
    kind: Kind,
    text: String,
    cmd: String,
    items: String,
    store: bool,
}

fn app(id: &str, name: &str, desc: &str, kind: Kind, store: bool) -> AppDef {
    AppDef { id: id.into(), name: name.into(), desc: desc.into(), kind, text: String::new(), cmd: String::new(), items: String::new(), store }
}

fn catalog(cfg: &Config) -> Vec<AppDef> {
    let mut v = vec![
        app("files", "Files", "Browse, open and delete your files.", Kind::Files, false),
        app("settings", "Settings", "Accounts, network, look, date and time.", Kind::Settings, false),
        app("store", "App Store", "Install and remove apps.", Kind::Store, false),
    ];
    if desktop::flag(cfg, "terminal", true) {
        v.push(app("terminal", "Terminal", "The command line.", Kind::Terminal, false));
    }
    v.push(app("about", "About", "About this system.", Kind::About, false));
    v.push(app("notes", "Notes", "Write and keep notes.", Kind::Notes, true));
    v.push(app("calc", "Calculator", "Add, subtract, multiply and divide.", Kind::Calc, true));
    v.push(app("monitor", "System Monitor", "Memory, network and accounts.", Kind::Monitor, true));
    for i in 0..(cfg.num("app_count", 0) as usize).min(32) {
        let g = |w: &str| cfg.get(&format!("app{i}_{w}")).unwrap_or("").to_string();
        let kind = match g("kind").as_str() {
            "command" => Kind::Command,
            "menu" => Kind::Menu,
            "notes" => Kind::Notes,
            "calc" => Kind::Calc,
            "monitor" => Kind::Monitor,
            "text" => Kind::Text,
            _ if !g("cmd").is_empty() => Kind::Command,
            _ => Kind::Text,
        };
        v.push(AppDef { id: format!("c{i}"), name: g("name"), desc: g("desc"), kind, text: g("text").replace("\\n", "\n"), cmd: g("cmd"), items: g("items"), store: g("store") == "1" });
    }
    v
}

fn load_installed(cat: &[AppDef]) -> Vec<String> {
    let t = read_text(&format!("{DATA}\\apps.txt"));
    let mut v: Vec<String> = t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    if t.is_empty() {
        v = cat.iter().filter(|a| !a.store).map(|a| a.id.clone()).collect();
    }
    v
}

fn save_installed(v: &[String]) -> bool {
    write(&format!("{DATA}\\apps.txt"), v.join("\n").as_bytes())
}

// ---------------------------------------------------------------- keys and drawing

#[derive(Clone, Copy, PartialEq)]
enum K {
    Char(char),
    Enter,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Esc,
    Back,
    Del,
    None,
}

struct Ui<'a> {
    out: &'a mut Console,
    cfg: &'a Config,
    m: &'a shell::Machine,
    sys: Sys,
    wall: Vec<u32>,
    stamp: String,
}

fn rgb(a: u32, b: u32, t: usize, n: usize) -> u32 {
    desktop::mix(a, b, t, n)
}

impl<'a> Ui<'a> {
    fn s(&mut self) -> &mut Screen {
        self.out.screen.as_mut().expect("screen")
    }
    fn size(&mut self) -> (usize, usize) {
        let s = self.s();
        (s.w, s.h)
    }
    fn accent(&self) -> u32 {
        if self.sys.accent == 0 && self.cfg.get("dk_accent").is_some() { desktop::theme(self.cfg, "accent", "", ACCENTS[0].1) } else { ACCENTS[self.sys.accent].1 }
    }
    fn text_col(&self) -> u32 {
        desktop::theme(self.cfg, "text", "", 0xffffff)
    }
    fn win_col(&self) -> u32 {
        desktop::theme(self.cfg, "window", "", 0x0e1420)
    }
    fn bar_col(&self) -> u32 {
        desktop::theme(self.cfg, "taskbar", "", 0x080c14)
    }
    fn radius(&self) -> usize {
        match self.cfg.num("dk_round", 1) {
            0 => 0,
            2 => 16,
            _ => 8,
        }
    }

    fn key(&mut self) -> K {
        loop {
            let k = system::with_stdin(|i| i.read_key()).ok().flatten();
            match k {
                Some(Key::Printable(c)) => {
                    return match char::from(c) {
                        '\r' | '\n' => K::Enter,
                        '\t' => K::Tab,
                        '\x08' => K::Back,
                        '\x1b' => K::Esc,
                        c => K::Char(c),
                    }
                }
                Some(Key::Special(sc)) => {
                    return match sc {
                        ScanCode::UP => K::Up,
                        ScanCode::DOWN => K::Down,
                        ScanCode::LEFT => K::Left,
                        ScanCode::RIGHT => K::Right,
                        ScanCode::ESCAPE => K::Esc,
                        ScanCode::DELETE => K::Del,
                        _ => K::None,
                    }
                }
                None => {
                    boot::stall(Duration::from_millis(30));
                    // The clock on the desktop moves on its own.
                    let now = self.clock();
                    if now != self.stamp {
                        self.stamp = now;
                        return K::None;
                    }
                }
            }
        }
    }

    fn clock(&self) -> String {
        match runtime::get_time() {
            Ok(t) => {
                let h = (t.hour() as i32 + self.sys.tz).rem_euclid(24);
                if self.sys.h24 {
                    format!("{:02}:{:02}", h, t.minute())
                } else {
                    format!("{}:{:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, t.minute(), if h < 12 { "AM" } else { "PM" })
                }
            }
            Err(_) => String::new(),
        }
    }

    fn wallpaper(&mut self) {
        let (w, h) = self.size();
        if !self.wall.is_empty() && self.wall.len() >= w * h {
            let wall = core::mem::take(&mut self.wall);
            self.s().blit(&wall);
            self.wall = wall;
            return;
        }
        let (a, b) = match self.sys.wall {
            0 => (desktop::theme(self.cfg, "wallpaper", "bg", 0x101828), if desktop::flag(self.cfg, "gradient", true) { desktop::theme(self.cfg, "wallpaper2", "bg2", 0x28468c) } else { desktop::theme(self.cfg, "wallpaper", "bg", 0x101828) }),
            n => (WALLS[n].1, WALLS[n].2),
        };
        let s = self.s();
        for y in 0..h {
            s.rect(0, y, w, 1, rgb(a, b, y, h));
        }
    }

    fn card(&mut self, x: usize, y: usize, w: usize, h: usize) {
        let (r, win, acc) = (self.radius(), self.win_col(), self.accent());
        let s = self.s();
        s.round_rect(x + 4, y + 6, w, h, r, 0x05070b);
        s.round_rect(x, y, w, h, r, win);
        s.rect(x + r, y, w.saturating_sub(2 * r), 2, acc);
    }

    /// A small status line under the card.
    fn hint(&mut self, text: &str) {
        let (w, h) = self.size();
        let (tc, ) = (self.text_col(), );
        let s = self.s();
        let x = w.saturating_sub(text.chars().count() * CW) / 2;
        s.rect(x.saturating_sub(12), h.saturating_sub(40), text.chars().count() * CW + 24, 28, 0x0a0e16);
        s.text_at(text, x, h.saturating_sub(34), 1, rgb(tc, 0x000000, 1, 3));
    }

    fn centered_card(&mut self, title: &str, rows: usize, width: usize) -> (usize, usize, usize) {
        let (w, h) = self.size();
        let cw = width.min(w.saturating_sub(40));
        let ch = (rows * 22 + 90).min(h.saturating_sub(40));
        let (x, y) = ((w - cw) / 2, (h - ch) / 2);
        self.card(x, y, cw, ch);
        let (tc, acc) = (self.text_col(), self.accent());
        let s = self.s();
        s.text_at(title, x + 28, y + 22, 2, tc);
        s.rect(x + 28, y + 60, 40, 3, acc);
        (x, y + 78, cw)
    }
}

// ---------------------------------------------------------------- form widgets

#[derive(Clone)]
enum It {
    Info(String),
    Text { label: String, val: String, secret: bool },
    Pick { label: String, opts: Vec<String>, sel: usize },
    Btn(String),
}

fn text(label: &str, val: &str) -> It {
    It::Text { label: label.into(), val: val.into(), secret: false }
}
fn secret(label: &str) -> It {
    It::Text { label: label.into(), val: String::new(), secret: true }
}
fn pick(label: &str, opts: &[&str], sel: usize) -> It {
    It::Pick { label: label.into(), opts: opts.iter().map(|s| s.to_string()).collect(), sel }
}
fn btn(l: &str) -> It {
    It::Btn(l.into())
}
fn info(l: &str) -> It {
    It::Info(l.into())
}

fn val(items: &[It], i: usize) -> String {
    match &items[i] {
        It::Text { val, .. } => val.clone(),
        It::Pick { sel, .. } => sel.to_string(),
        _ => String::new(),
    }
}

/// Shows a form until a button is chosen. Returns the button's index, or `None` for Esc.
fn form(ui: &mut Ui, title: &str, items: &mut [It], err: &str) -> Option<usize> {
    let mut focus = items.iter().position(|i| !matches!(i, It::Info(_))).unwrap_or(0);
    loop {
        let rows: usize = items.iter().map(|i| match i { It::Info(t) => t.lines().count().max(1) + 1, _ => 2 }).sum::<usize>() + if err.is_empty() { 0 } else { 1 };
        ui.wallpaper();
        let (x, mut y, cw) = ui.centered_card(title, rows + 1, 720);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let dim = rgb(tc, win, 2, 5);
        let r = ui.radius().min(8);
        for (n, it) in items.iter().enumerate() {
            let on = n == focus;
            match it {
                It::Info(t) => {
                    for l in t.lines() {
                        ui.s().text_at(l, x + 28, y, 1, dim);
                        y += 22;
                    }
                    if t.is_empty() {
                        y += 22;
                    }
                    y += 10;
                }
                It::Text { label, val, secret } => {
                    let shown: String = if *secret { "*".repeat(val.len()) } else { val.clone() };
                    let s = ui.s();
                    s.text_at(label, x + 28, y, 1, if on { tc } else { dim });
                    s.round_rect(x + 28 + 220, y - 6, cw - 56 - 220, 30, r, if on { acc } else { rgb(win, 0xffffff, 1, 6) });
                    s.round_rect(x + 30 + 220, y - 4, cw - 60 - 220, 26, r, rgb(win, 0x000000, 1, 3));
                    let cut = (cw - 80 - 220) / CW;
                    let tail: String = shown.chars().rev().take(cut.saturating_sub(1)).collect::<Vec<_>>().into_iter().rev().collect();
                    s.text_at(&format!("{tail}{}", if on { "_" } else { "" }), x + 40 + 220, y, 1, tc);
                    y += 44;
                }
                It::Pick { label, opts, sel } => {
                    let s = ui.s();
                    s.text_at(label, x + 28, y, 1, if on { tc } else { dim });
                    s.round_rect(x + 28 + 220, y - 6, cw - 56 - 220, 30, r, if on { acc } else { rgb(win, 0xffffff, 1, 6) });
                    s.text_at(&format!("<  {}  >", opts.get(*sel).map(String::as_str).unwrap_or("")), x + 40 + 220, y, 1, if on { 0x000000 } else { tc });
                    y += 44;
                }
                It::Btn(l) => {
                    let s = ui.s();
                    let w = l.chars().count() * CW + 40;
                    s.round_rect(x + 28, y - 6, w, 32, r, if on { acc } else { rgb(win, 0xffffff, 1, 6) });
                    s.text_at(l, x + 48, y, 1, if on { 0x000000 } else { tc });
                    y += 44;
                }
            }
        }
        if !err.is_empty() {
            ui.s().text_at(err, x + 28, y, 1, 0xff7b72);
        }
        ui.hint("Tab / Up / Down: move    Left / Right: change    Enter: choose    Esc: back");
        ui.s().present();
        let k = ui.key();
        let n = items.len();
        let step = |focus: &mut usize, d: isize| {
            for _ in 0..n {
                *focus = (*focus as isize + d).rem_euclid(n as isize) as usize;
                if !matches!(items[*focus], It::Info(_)) {
                    break;
                }
            }
        };
        match k {
            K::Tab | K::Down => step(&mut focus, 1),
            K::Up => step(&mut focus, -1),
            K::Esc => return None,
            K::Enter => match &items[focus] {
                It::Btn(_) => return Some(focus),
                _ => step(&mut focus, 1),
            },
            K::Back => {
                if let It::Text { val, .. } = &mut items[focus] {
                    val.pop();
                }
            }
            K::Left | K::Right => {
                if let It::Pick { opts, sel, .. } = &mut items[focus] {
                    *sel = (*sel as isize + if k == K::Right { 1 } else { -1 }).rem_euclid(opts.len().max(1) as isize) as usize;
                }
            }
            K::Char(c) => {
                if let It::Text { val, .. } = &mut items[focus] {
                    if (' '..='~').contains(&c) && val.len() < 48 {
                        val.push(c);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A message with one button.
fn notice(ui: &mut Ui, title: &str, msg: &str) {
    let mut it = [info(msg), btn("OK")];
    form(ui, title, &mut it, "");
}

fn ask(ui: &mut Ui, title: &str, msg: &str, yes: &str) -> bool {
    let mut it = [info(msg), btn(yes), btn("Cancel")];
    form(ui, title, &mut it, "") == Some(1)
}

/// A list with buttons. Returns (row, button) or `None` for Esc.
fn list(ui: &mut Ui, title: &str, sub: &str, rows: &[String], buttons: &[&str]) -> Option<(usize, usize)> {
    let (mut sel, mut b) = (0usize, 0usize);
    loop {
        ui.wallpaper();
        let shown = rows.len().clamp(1, 12);
        let (x, mut y, cw) = ui.centered_card(title, shown + 4, 760);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let dim = rgb(tc, win, 2, 5);
        let r = ui.radius().min(8);
        ui.s().text_at(sub, x + 28, y, 1, dim);
        y += 30;
        let first = sel.saturating_sub(shown - 1);
        if rows.is_empty() {
            ui.s().text_at("(nothing here yet)", x + 28, y, 1, dim);
            y += 22;
        }
        for (i, row) in rows.iter().enumerate().skip(first).take(shown) {
            let s = ui.s();
            if i == sel {
                s.round_rect(x + 20, y - 4, cw - 40, 24, r, acc);
            }
            s.text_at(row, x + 30, y, 1, if i == sel { 0x000000 } else { tc });
            y += 22;
        }
        y += 14;
        let mut bx = x + 28;
        for (i, l) in buttons.iter().enumerate() {
            let w = l.chars().count() * CW + 32;
            let s = ui.s();
            s.round_rect(bx, y, w, 30, r, if i == b { acc } else { rgb(win, 0xffffff, 1, 6) });
            s.text_at(l, bx + 16, y + 6, 1, if i == b { 0x000000 } else { tc });
            bx += w + 12;
        }
        ui.hint("Up / Down: choose    Left / Right: pick a button    Enter: do it    Esc: back");
        ui.s().present();
        match ui.key() {
            K::Up => sel = sel.saturating_sub(1),
            K::Down if sel + 1 < rows.len() => sel += 1,
            K::Left | K::Back => b = (b + buttons.len() - 1) % buttons.len().max(1),
            K::Right | K::Tab => b = (b + 1) % buttons.len().max(1),
            K::Enter => return Some((sel, b)),
            K::Esc => return None,
            _ => {}
        }
    }
}

/// A plain text editor (typing at the end, Backspace, Enter for a new line).
fn edit(ui: &mut Ui, title: &str, body: &mut String) -> bool {
    loop {
        ui.wallpaper();
        let (w, h) = ui.size();
        let (cw, ch) = (w.saturating_sub(120), h.saturating_sub(120));
        ui.card(60, 50, cw, ch);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let cols = (cw - 56) / CW;
        let rows = (ch - 90) / 20;
        let mut lines: Vec<String> = Vec::new();
        for l in body.split('\n') {
            let cs: Vec<char> = l.chars().collect();
            if cs.is_empty() {
                lines.push(String::new());
            }
            for c in cs.chunks(cols.max(1)) {
                lines.push(c.iter().collect());
            }
        }
        let s = ui.s();
        s.text_at(title, 88, 72, 2, tc);
        s.rect(88, 110, 40, 3, acc);
        let skip = lines.len().saturating_sub(rows);
        for (i, l) in lines.iter().skip(skip).enumerate() {
            let cur = if i + skip == lines.len() - 1 { "_" } else { "" };
            s.text_at(&format!("{l}{cur}"), 88, 126 + i * 20, 1, tc);
        }
        s.text_at("Esc: save and close", 88, 50 + ch - 28, 1, rgb(tc, win, 2, 5));
        s.present();
        match ui.key() {
            K::Esc => return true,
            K::Enter if body.len() < 2000 => body.push('\n'),
            K::Back => {
                body.pop();
            }
            K::Char(c) if (' '..='~').contains(&c) && body.len() < 2000 => body.push(c),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- network

struct Nic {
    handle: uefi::Handle,
    mac: String,
    media: bool,
}

fn nics() -> Vec<Nic> {
    use uefi::proto::network::snp::SimpleNetwork;
    let mut v = Vec::new();
    let Ok(hs) = boot::find_handles::<SimpleNetwork>() else { return v };
    for h in hs {
        // SAFETY: only reads the adapter's description; the handle stays installed.
        let p = unsafe { boot::open_protocol::<SimpleNetwork>(boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) };
        if let Ok(p) = p {
            let m = p.mode();
            let a = m.current_address.0;
            let mac = format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", a[0], a[1], a[2], a[3], a[4], a[5]);
            v.push(Nic { handle: h, mac, media: bool::from(m.media_present) });
        }
    }
    v
}

fn ipv4(s: &str) -> Option<[u8; 4]> {
    let mut o = [0u8; 4];
    let mut n = 0;
    for p in s.trim().split('.') {
        if n >= 4 {
            return None;
        }
        o[n] = p.parse().ok()?;
        n += 1;
    }
    (n == 4).then_some(o)
}

fn nic_ip(h: uefi::Handle) -> String {
    use uefi::proto::network::ip4config2::Ip4Config2;
    let Ok(mut c) = Ip4Config2::new(h) else { return "no network stack".into() };
    match c.get_interface_info() {
        Ok(i) => {
            let a = i.station_addr.0;
            if a == [0; 4] { "no address yet".into() } else { format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3]) }
        }
        Err(_) => "unknown".into(),
    }
}

/// Applies the saved network settings to every adapter. Returns a short report.
fn apply_network(sys: &Sys) -> String {
    use uefi::proto::network::ip4config2::Ip4Config2;
    use uefi_raw::protocol::network::ip4_config2::{Ip4Config2DataType, Ip4Config2ManualAddress, Ip4Config2Policy};
    let list = nics();
    if list.is_empty() {
        return "No network adapter was found.".into();
    }
    let mut report = String::new();
    for n in &list {
        let Ok(mut c) = Ip4Config2::new(n.handle) else {
            report.push_str(&format!("{}: no network stack in the firmware. ", n.mac));
            continue;
        };
        if sys.net_static {
            let (Some(ip), Some(mask)) = (ipv4(&sys.ip), ipv4(&sys.mask)) else {
                report.push_str("The address or mask is not valid. ");
                continue;
            };
            let ok = c.set_policy(Ip4Config2Policy::STATIC).is_ok() && {
                let mut m = Ip4Config2ManualAddress { address: uefi_raw::Ipv4Address(ip), subnet_mask: uefi_raw::Ipv4Address(mask) };
                // SAFETY: plain bytes of a #[repr(C)] struct of two 4-byte arrays.
                let bytes = unsafe { core::slice::from_raw_parts_mut((&mut m as *mut Ip4Config2ManualAddress).cast::<u8>(), 8) };
                c.set_data(Ip4Config2DataType::MANUAL_ADDRESS, bytes).is_ok()
            };
            if let Some(g) = ipv4(&sys.gw) {
                let mut b = g;
                let _ = c.set_data(Ip4Config2DataType::GATEWAY, &mut b);
            }
            if let Some(d) = ipv4(&sys.dns) {
                let mut b = d;
                let _ = c.set_data(Ip4Config2DataType::DNS_SERVER, &mut b);
            }
            report.push_str(&format!("{}: {}. ", n.mac, if ok { "fixed address set" } else { "could not set the address" }));
        } else {
            let ok = c.set_policy(Ip4Config2Policy::DHCP).is_ok() && c.ifup().is_ok();
            report.push_str(&format!("{}: {}. ", n.mac, if ok { "connected (automatic)" } else { "no answer from a DHCP server" }));
        }
    }
    report
}

fn network_form(ui: &mut Ui, first_run: bool) {
    let adapters = nics();
    let mut head = if adapters.is_empty() { "No network adapter found. You can set this up later in Settings.".to_string() } else { String::new() };
    for n in &adapters {
        head.push_str(&format!("Adapter {}  cable: {}  address: {}\n", n.mac, if n.media { "connected" } else { "not connected" }, nic_ip(n.handle)));
    }
    let s = ui.sys.clone();
    let mut it = [
        info(head.trim_end()),
        pick("Address", &["Automatic (DHCP)", "Fixed address"], s.net_static as usize),
        text("IP address", &s.ip),
        text("Subnet mask", if s.mask.is_empty() { "255.255.255.0" } else { &s.mask }),
        text("Gateway", &s.gw),
        text("DNS server", &s.dns),
        btn(if first_run { "Continue" } else { "Apply and save" }),
    ];
    let mut err = String::new();
    loop {
        if form(ui, "Network", &mut it, &err).is_none() {
            return;
        }
        let fixed = val(&it, 1) == "1";
        if fixed && (ipv4(&val(&it, 2)).is_none() || ipv4(&val(&it, 3)).is_none()) {
            err = "Enter a valid IP address and subnet mask, like 192.168.1.20 and 255.255.255.0.".into();
            continue;
        }
        ui.sys.net_static = fixed;
        ui.sys.ip = val(&it, 2);
        ui.sys.mask = val(&it, 3);
        ui.sys.gw = val(&it, 4);
        ui.sys.dns = val(&it, 5);
        if first_run {
            return;
        }
        ui.sys.save();
        let sys = ui.sys.clone();
        let wait = [info("Connecting...")];
        let mut w = wait.to_vec();
        ui.wallpaper();
        let _ = &mut w;
        let report = apply_network(&sys);
        notice(ui, "Network", &report);
        return;
    }
}

// ---------------------------------------------------------------- the installer

/// The first start: asks the questions and writes the system to the disk.
fn setup(ui: &mut Ui, min_pw: usize) -> Option<(Vec<User>, Vec<String>)> {
    let os = ui.cfg.str("os_name", ui.cfg.str("title", "My OS")).to_string();
    let mut it = [info(&format!("Welcome to {os}.\n\nThis setup prepares the system on this drive.\nIt takes about two minutes: name, account, network.")), btn("Get started")];
    form(ui, &format!("Install {os}"), &mut it, "")?;

    let tzs: Vec<String> = (-12..=14).map(|h: i32| format!("UTC{h:+}")).collect();
    let tzr: Vec<&str> = tzs.iter().map(String::as_str).collect();
    let mut it = [info("Pick your time zone and how the clock is shown."), pick("Time zone", &tzr, 12), pick("Clock", &["24 hours", "12 hours (AM/PM)"], 0), btn("Continue")];
    form(ui, "Region", &mut it, "")?;
    ui.sys.tz = val(&it, 1).parse::<i32>().unwrap_or(12) - 12;
    ui.sys.h24 = val(&it, 2) == "0";

    let mut it = [info("Give this computer a name (letters, digits and - only)."), text("Computer name", &ui.sys.host.clone()), btn("Continue")];
    let mut err = String::new();
    loop {
        form(ui, "Computer name", &mut it, &err)?;
        let n = val(&it, 1);
        if !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            ui.sys.host = n;
            break;
        }
        err = "Use 1 to 20 letters, digits or -.".into();
    }

    let mut users: Vec<User> = Vec::new();
    let mut it = [info(&format!("Create the first account. It is the administrator.\nPasswords need at least {min_pw} characters and are never stored as text.")), text("Your name", ""), text("User name", ""), secret("Password"), secret("Repeat password"), btn("Create account")];
    let mut err = String::new();
    loop {
        form(ui, "Your account", &mut it, &err)?;
        let (disp, name, p1, p2) = (val(&it, 1), val(&it, 2), val(&it, 3), val(&it, 4));
        if let Err(e) = check_user_name(&name, &users) {
            err = e.into();
        } else if let Err(e) = check_password(&p1, &p2, min_pw) {
            err = e;
        } else {
            users.push(make_user(&name, if disp.is_empty() { &name } else { &disp }, &p1, true));
            break;
        }
    }

    network_form(ui, true);

    let cat = catalog(ui.cfg);
    let mut installed = load_installed(&cat);
    let extras: Vec<&AppDef> = cat.iter().filter(|a| a.store).collect();
    if !extras.is_empty() {
        let mut it: Vec<It> = vec![info("Choose which extra apps to install now. You can change this later in the App Store.")];
        for a in &extras {
            it.push(pick(&a.name, &["Install", "Skip"], 0));
        }
        it.push(btn("Continue"));
        form(ui, "Apps", &mut it, "")?;
        for (i, a) in extras.iter().enumerate() {
            if val(&it, i + 1) == "0" {
                installed.push(a.id.clone());
            }
        }
    }

    // Installing: write everything, with a progress bar.
    let steps = ["Preparing the drive", "Saving settings", "Creating your account", "Setting up apps", "Applying network settings", "Finishing"];
    for (i, label) in steps.iter().enumerate() {
        ui.wallpaper();
        let (x, y, cw) = ui.centered_card(&format!("Installing {os}"), 4, 720);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let r = ui.radius().min(8);
        let s = ui.s();
        s.text_at(label, x + 28, y, 1, tc);
        s.round_rect(x + 28, y + 36, cw - 56, 18, r, rgb(win, 0xffffff, 1, 6));
        s.round_rect(x + 28, y + 36, ((cw - 56) * (i + 1) / steps.len()).max(10), 18, r, acc);
        s.present();
        match i {
            0 => {
                let _ = write(&format!("{FILES}\\Welcome.txt"), format!("Welcome to {os}!\nThis file lives in your Files app. You can edit or delete it.\n").as_bytes());
            }
            1 => {
                ui.sys.save();
            }
            2 => {
                save_users(&users);
            }
            3 => {
                save_installed(&installed);
            }
            4 => {
                if ui.sys.net_static || !nics().is_empty() {
                    let sys = ui.sys.clone();
                    let _ = apply_network(&sys);
                }
            }
            _ => boot::stall(Duration::from_millis(600)),
        }
        boot::stall(Duration::from_millis(500));
    }
    ui.out.log("OSKIT_INSTALLED");
    let mut it = [info(&format!("{os} is installed.\nSign in with your new account.")), btn("Continue")];
    form(ui, "All done", &mut it, "");
    Some((users, installed))
}

// ---------------------------------------------------------------- sign in

fn sign_in(ui: &mut Ui, users: &[User], os: &str) -> Option<usize> {
    ui.out.log("OSKIT_SIGNIN");
    let names: Vec<String> = users.iter().map(|u| format!("{}  ({}){}", u.display, u.name, if u.admin { "  administrator" } else { "" })).collect();
    let mut who = if users.len() == 1 { 0 } else {
        let r = list(ui, &format!("Welcome to {os}"), "Who is signing in?", &names, &["Sign in", "Shut down"])?;
        if r.1 == 1 {
            return None;
        }
        r.0
    };
    let mut fails = 0u64;
    loop {
        let u = &users[who];
        let mut it = [info(&format!("{} ({})", u.display, u.name)), secret("Password"), btn("Sign in"), btn("Other user")];
        let err = if fails > 0 { format!("Wrong password ({fails}).") } else { String::new() };
        let r = form(ui, &format!("Welcome to {os}"), &mut it, &err);
        match r {
            None | Some(3) if users.len() > 1 => {
                let r = list(ui, &format!("Welcome to {os}"), "Who is signing in?", &names, &["Sign in", "Shut down"])?;
                if r.1 == 1 {
                    return None;
                }
                who = r.0;
            }
            None | Some(3) => {}
            _ => {
                let given = make_hash(&u.salt, &val(&it, 1));
                if given.len() == u.hash.len() && given.bytes().zip(u.hash.bytes()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0 {
                    return Some(who);
                }
                fails += 1;
                if fails >= 3 {
                    let s = (fails.min(6) - 2) * 3;
                    for left in (1..=s).rev() {
                        let mut w = [info(&format!("Too many wrong passwords. Wait {left} seconds."))];
                        ui.wallpaper();
                        let (x, y, _) = ui.centered_card("Please wait", 2, 600);
                        let tc = ui.text_col();
                        ui.s().text_at(&format!("Too many wrong passwords. Wait {left} seconds."), x + 28, y, 1, tc);
                        ui.s().present();
                        let _ = &mut w;
                        boot::stall(Duration::from_secs(1));
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- apps

fn calc_eval(s: &str) -> Result<i64, &'static str> {
    struct P<'a>(&'a [u8], usize);
    impl P<'_> {
        fn ws(&mut self) {
            while self.0.get(self.1) == Some(&b' ') {
                self.1 += 1;
            }
        }
        fn num(&mut self) -> Result<i64, &'static str> {
            self.ws();
            match self.0.get(self.1) {
                Some(b'(') => {
                    self.1 += 1;
                    let v = self.expr()?;
                    self.ws();
                    if self.0.get(self.1) != Some(&b')') {
                        return Err("Missing )");
                    }
                    self.1 += 1;
                    Ok(v)
                }
                Some(b'-') => {
                    self.1 += 1;
                    Ok(self.num()?.wrapping_neg())
                }
                Some(c) if c.is_ascii_digit() => {
                    let mut v = 0i64;
                    while let Some(d) = self.0.get(self.1).filter(|d| d.is_ascii_digit()) {
                        v = v.wrapping_mul(10).wrapping_add((d - b'0') as i64);
                        self.1 += 1;
                    }
                    Ok(v)
                }
                _ => Err("Expected a number"),
            }
        }
        fn term(&mut self) -> Result<i64, &'static str> {
            let mut v = self.num()?;
            loop {
                self.ws();
                match self.0.get(self.1) {
                    Some(b'*') => {
                        self.1 += 1;
                        v = v.wrapping_mul(self.num()?);
                    }
                    Some(b'/') => {
                        self.1 += 1;
                        let d = self.num()?;
                        if d == 0 {
                            return Err("Cannot divide by zero");
                        }
                        v = v.wrapping_div(d);
                    }
                    Some(b'%') => {
                        self.1 += 1;
                        let d = self.num()?;
                        if d == 0 {
                            return Err("Cannot divide by zero");
                        }
                        v = v.wrapping_rem(d);
                    }
                    _ => return Ok(v),
                }
            }
        }
        fn expr(&mut self) -> Result<i64, &'static str> {
            let mut v = self.term()?;
            loop {
                self.ws();
                match self.0.get(self.1) {
                    Some(b'+') => {
                        self.1 += 1;
                        v = v.wrapping_add(self.term()?);
                    }
                    Some(b'-') => {
                        self.1 += 1;
                        v = v.wrapping_sub(self.term()?);
                    }
                    _ => return Ok(v),
                }
            }
        }
    }
    let mut p = P(s.as_bytes(), 0);
    let v = p.expr()?;
    p.ws();
    if p.1 != s.len() {
        return Err("Unexpected character");
    }
    Ok(v)
}

fn run_command(ui: &mut Ui, chosen: &'static str, line: &str) {
    ui.out.screen.as_mut().map(|s| s.direct());
    ui.out.clear();
    shell::run_line(ui.out, ui.cfg, ui.m, line);
    let _ = ui.out.write_str("\nPress any key to go back.");
    ui.out.read_key();
    let _ = chosen;
    ui.out.screen.as_mut().map(|s| s.use_back_buffer());
}

fn app_files(ui: &mut Ui) {
    loop {
        let files = list_files();
        let rows: Vec<String> = files.iter().map(|(n, s)| format!("{n:<28} {s:>7} bytes")).collect();
        let Some((row, b)) = list(ui, "Files", "Your files on this drive", &rows, &["Open", "New file", "Delete", "Close"]) else { return };
        match b {
            0 if !files.is_empty() => {
                let path = format!("{FILES}\\{}", files[row].0);
                let mut t = read_text(&path);
                if edit(ui, &files[row].0, &mut t) {
                    write(&path, t.as_bytes());
                }
            }
            1 => {
                let mut it = [text("File name", "Untitled.txt"), btn("Create")];
                if form(ui, "New file", &mut it, "").is_some() {
                    match clean_name(&val(&it, 0)) {
                        Some(n) => {
                            let path = format!("{FILES}\\{n}");
                            let mut t = read_text(&path);
                            if edit(ui, &n, &mut t) {
                                write(&path, t.as_bytes());
                            }
                        }
                        None => notice(ui, "New file", "Use up to 24 letters, digits, spaces, . - or _ in the name."),
                    }
                }
            }
            2 if !files.is_empty() => {
                if ask(ui, "Delete", &format!("Delete {}?\nThis cannot be undone.", files[row].0), "Delete") {
                    remove(&format!("{FILES}\\{}", files[row].0));
                }
            }
            3 => return,
            _ => {}
        }
    }
}

fn app_notes(ui: &mut Ui, id: &str, name: &str) {
    let path = format!("{FILES}\\{}.txt", clean_name(name).unwrap_or_else(|| id.to_string()));
    let mut t = read_text(&path);
    if edit(ui, name, &mut t) {
        write(&path, t.as_bytes());
    }
}

fn app_calc(ui: &mut Ui) {
    let mut history = String::from("Type a sum like (2+3)*4 and press Enter.");
    loop {
        let mut it = [info(&history), text("Sum", ""), btn("Calculate"), btn("Close")];
        match form(ui, "Calculator", &mut it, "") {
            Some(0..=2) => {
                let e = val(&it, 1);
                history = match calc_eval(&e) {
                    Ok(v) => format!("{e} = {v}"),
                    Err(m) => format!("{e}\n{m}"),
                };
            }
            _ => return,
        }
    }
}

fn app_monitor(ui: &mut Ui, users: &[User]) {
    let mut body = format!("Memory available: {} MiB\nScreen: {}x{}\nAccounts: {}\nFiles: {}\n", ui.m.usable_mib, ui.size().0, ui.size().1, users.len(), list_files().len());
    for n in nics() {
        body.push_str(&format!("Network {}  {}  {}\n", n.mac, if n.media { "cable in" } else { "cable out" }, nic_ip(n.handle)));
    }
    let mut it = [info(body.trim_end()), btn("Close")];
    form(ui, "System Monitor", &mut it, "");
}

fn app_about(ui: &mut Ui) {
    let t = format!(
        "{}\n\nComputer name: {}\nBuilt with OSKit {} ({})\nMemory: {} MiB\nData folder: \\oskit\\data on the boot drive",
        ui.cfg.str("os_name", ui.cfg.str("title", "My OS")),
        ui.sys.host,
        env!("CARGO_PKG_VERSION"),
        if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
        ui.m.usable_mib
    );
    let mut it = [info(&t), btn("Close")];
    form(ui, "About", &mut it, "");
}

fn app_store(ui: &mut Ui, cat: &[AppDef], installed: &mut Vec<String>) {
    loop {
        let rows: Vec<String> = cat
            .iter()
            .filter(|a| a.store)
            .map(|a| format!("{:<2} {:<18} {}", if installed.contains(&a.id) { "✓" } else { " " }, a.name, a.desc).replace('✓', "*"))
            .collect();
        let apps: Vec<&AppDef> = cat.iter().filter(|a| a.store).collect();
        let Some((row, b)) = list(ui, "App Store", "* = installed", &rows, &["Install / Remove", "Close"]) else { return };
        if b == 1 {
            return;
        }
        if let Some(a) = apps.get(row) {
            if let Some(p) = installed.iter().position(|i| *i == a.id) {
                installed.remove(p);
            } else {
                installed.push(a.id.clone());
            }
            save_installed(installed);
        }
    }
}

fn app_settings(ui: &mut Ui, users: &mut Vec<User>, me: usize, min_pw: usize) {
    loop {
        let rows: Vec<String> = ["Accounts", "Network", "Personalization", "Date and time", "System name", "About", "Reset this system"].iter().map(|s| s.to_string()).collect();
        let Some((row, b)) = list(ui, "Settings", &format!("Signed in as {}", users[me].display), &rows, &["Open", "Close"]) else { return };
        if b == 1 {
            return;
        }
        match row {
            0 => accounts(ui, users, me, min_pw),
            1 => network_form(ui, false),
            2 => {
                let names: Vec<&str> = ACCENTS.iter().map(|a| a.0).collect();
                let walls: Vec<&str> = WALLS.iter().map(|a| a.0).collect();
                let mut it = [pick("Accent colour", &names, ui.sys.accent), pick("Wallpaper", &walls, ui.sys.wall), btn("Save")];
                if form(ui, "Personalization", &mut it, "").is_some() {
                    ui.sys.accent = val(&it, 0).parse().unwrap_or(0);
                    ui.sys.wall = val(&it, 1).parse().unwrap_or(0);
                    ui.sys.save();
                }
            }
            3 => {
                let tzs: Vec<String> = (-12..=14).map(|h: i32| format!("UTC{h:+}")).collect();
                let tzr: Vec<&str> = tzs.iter().map(String::as_str).collect();
                let mut it = [pick("Time zone", &tzr, (ui.sys.tz + 12) as usize), pick("Clock", &["24 hours", "12 hours (AM/PM)"], !ui.sys.h24 as usize), btn("Save")];
                if form(ui, "Date and time", &mut it, "").is_some() {
                    ui.sys.tz = val(&it, 0).parse::<i32>().unwrap_or(12) - 12;
                    ui.sys.h24 = val(&it, 1) == "0";
                    ui.sys.save();
                }
            }
            4 => {
                if !users[me].admin {
                    notice(ui, "System name", "Only an administrator can change this.");
                    continue;
                }
                let mut it = [text("Computer name", &ui.sys.host.clone()), btn("Save")];
                if form(ui, "System name", &mut it, "").is_some() {
                    let n = val(&it, 0);
                    if !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                        ui.sys.host = n;
                        ui.sys.save();
                    } else {
                        notice(ui, "System name", "Use 1 to 20 letters, digits or -.");
                    }
                }
            }
            5 => app_about(ui),
            _ => {
                if !users[me].admin {
                    notice(ui, "Reset", "Only an administrator can reset the system.");
                } else if ask(ui, "Reset this system", "This deletes all accounts, settings, apps and files\nand starts the installer again.", "Erase and restart") {
                    remove(&format!("{DATA}\\system.txt"));
                    remove(&format!("{DATA}\\users.txt"));
                    remove(&format!("{DATA}\\apps.txt"));
                    for (n, _) in list_files() {
                        remove(&format!("{FILES}\\{n}"));
                    }
                    reset(runtime::ResetType::COLD);
                }
            }
        }
    }
}

fn accounts(ui: &mut Ui, users: &mut Vec<User>, me: usize, min_pw: usize) {
    loop {
        let rows: Vec<String> = users.iter().map(|u| format!("{:<16} {:<18}{}", u.name, u.display, if u.admin { " administrator" } else { "" })).collect();
        let Some((row, b)) = list(ui, "Accounts", "Add people who can sign in", &rows, &["Change password", "Add user", "Remove", "Make admin", "Close"]) else { return };
        let admin = users[me].admin;
        match b {
            0 => {
                if row != me && !admin {
                    notice(ui, "Accounts", "Only an administrator can change another person's password.");
                    continue;
                }
                let mut it = [secret("New password"), secret("Repeat password"), btn("Change")];
                let mut err = String::new();
                while let Some(_) = form(ui, "Change password", &mut it, &err) {
                    match check_password(&val(&it, 0), &val(&it, 1), min_pw) {
                        Ok(()) => {
                            let salt = new_salt();
                            users[row].hash = make_hash(&salt, &val(&it, 0));
                            users[row].salt = salt;
                            save_users(users);
                            break;
                        }
                        Err(e) => err = e,
                    }
                }
            }
            1 => {
                if !admin {
                    notice(ui, "Accounts", "Only an administrator can add people.");
                    continue;
                }
                let mut it = [text("Name", ""), text("User name", ""), secret("Password"), secret("Repeat password"), pick("Type", &["Standard", "Administrator"], 0), btn("Create")];
                let mut err = String::new();
                while let Some(_) = form(ui, "Add user", &mut it, &err) {
                    let name = val(&it, 1);
                    if let Err(e) = check_user_name(&name, users) {
                        err = e.into();
                    } else if let Err(e) = check_password(&val(&it, 2), &val(&it, 3), min_pw) {
                        err = e;
                    } else {
                        let d = val(&it, 0);
                        users.push(make_user(&name, if d.is_empty() { &name } else { &d }, &val(&it, 2), val(&it, 4) == "1"));
                        save_users(users);
                        break;
                    }
                }
            }
            2 => {
                let last_admin = users[row].admin && users.iter().filter(|u| u.admin).count() == 1;
                if !admin || row == me || last_admin {
                    notice(ui, "Accounts", "Only an administrator can remove other people, and you cannot remove yourself or the last administrator.");
                } else if ask(ui, "Remove", &format!("Remove {}?", users[row].name), "Remove") {
                    users.remove(row);
                    save_users(users);
                }
            }
            3 => {
                if admin && row != me {
                    users[row].admin = !users[row].admin;
                    save_users(users);
                } else {
                    notice(ui, "Accounts", "Only an administrator can change this for other people.");
                }
            }
            _ => return,
        }
    }
}

fn run_app(ui: &mut Ui, a: &AppDef, chosen: &'static str, users: &mut Vec<User>, me: usize, installed: &mut Vec<String>, cat: &[AppDef], min_pw: usize) {
    ui.out.log(format!("OSKIT_APP {}", a.name).as_str());
    match a.kind {
        Kind::Files => app_files(ui),
        Kind::Settings => app_settings(ui, users, me, min_pw),
        Kind::Store => app_store(ui, cat, installed),
        Kind::Terminal => {
            if let Some(s) = ui.out.screen.as_mut() {
                s.direct();
            }
            ui.out.clear();
            shell::session(ui.out, ui.cfg, ui.m, chosen, true);
            if let Some(s) = ui.out.screen.as_mut() {
                s.use_back_buffer();
            }
        }
        Kind::About => app_about(ui),
        Kind::Notes => app_notes(ui, &a.id, &a.name),
        Kind::Calc => app_calc(ui),
        Kind::Monitor => app_monitor(ui, users),
        Kind::Text => {
            let mut it = [info(&a.text), btn("Close")];
            form(ui, &a.name, &mut it, "");
        }
        Kind::Command => run_command(ui, chosen, &a.cmd),
        Kind::Menu => {
            let entries: Vec<(&str, &str)> = a.items.split(';').filter_map(|e| e.split_once('=')).collect();
            let rows: Vec<String> = entries.iter().map(|e| e.0.to_string()).collect();
            while let Some((row, b)) = list(ui, &a.name, &a.desc, &rows, &["Run", "Close"]) {
                if b == 1 {
                    break;
                }
                if let Some(e) = entries.get(row) {
                    run_command(ui, chosen, e.1);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- desktop

fn home(ui: &mut Ui, apps: &[AppDef], sel: usize, user: &User) {
    ui.wallpaper();
    let (w, h) = ui.size();
    let mobile = ui.cfg.str("dk_layout", "taskbar") == "mobile";
    let (r, tc, acc, bar, win) = (ui.radius(), ui.text_col(), ui.accent(), ui.bar_col(), ui.win_col());
    let os = ui.cfg.str("os_name", ui.cfg.str("title", "My OS"));
    let clock = ui.clock();
    let host = ui.sys.host.clone();
    let tray = format!("{}   {} MiB", user.display, ui.m.usable_mib);
    let (iw, ih) = if mobile { (150usize, 130usize) } else { (150, 120) };
    let top = if mobile { 56 } else { 40 };
    let per = ((w.saturating_sub(60)) / (iw + 20)).max(1);
    let s = ui.s();
    for (i, a) in apps.iter().enumerate() {
        let (x, y) = (30 + (i % per) * (iw + 20), top + 24 + (i / per) * (ih + 20));
        if i == sel {
            s.round_rect(x, y, iw, ih, r, rgb(win, acc, 2, 3));
        } else {
            s.round_rect(x, y, iw, ih, r, rgb(win, 0x000000, 1, 3));
        }
        desktop_icon(s, x + iw / 2 - 28, y + 14, 56, r, acc, &a.name);
        let label: String = a.name.chars().take(iw / CW).collect();
        s.text_at(&label, x + iw.saturating_sub(label.chars().count() * CW) / 2, y + ih - 30, 1, tc);
    }
    // Bars.
    if mobile {
        s.rect(0, 0, w, 36, bar);
        s.text_at(&clock, 16, 10, 1, tc);
        s.text_at(&tray, w.saturating_sub(tray.chars().count() * CW + 16), 10, 1, tc);
        s.rect(0, h - 48, w, 48, bar);
        s.text_at("Arrows: move    Enter: open    Esc: power", w.saturating_sub(41 * CW) / 2, h - 32, 1, rgb(tc, bar, 1, 2));
    } else {
        s.rect(0, 0, w, 32, bar);
        s.rect(0, 32, w, 1, acc);
        s.text_at(os, 16, 8, 1, tc);
        s.text_at(&clock, w.saturating_sub(clock.chars().count() * CW) / 2, 8, 1, tc);
        s.text_at(&tray, w.saturating_sub(tray.chars().count() * CW + 16), 8, 1, tc);
        s.rect(0, h - 36, w, 36, bar);
        s.rect(0, h - 36, w, 1, acc);
        s.text_at(&format!("{host}    Arrows: move   Enter: open   Esc: power menu"), 16, h - 26, 1, rgb(tc, bar, 1, 2));
    }
    s.present();
}

fn desktop_icon(s: &mut Screen, x: usize, y: usize, size: usize, r: usize, color: u32, name: &str) {
    s.round_rect(x, y, size, size, r.min(size / 3), color);
    let letter = name.chars().next().unwrap_or('?');
    let mut tmp = [0u8; 4];
    s.text_at(letter.encode_utf8(&mut tmp), x + size / 2 - CW, y + size / 2 - 16, 2, 0x000000);
}

fn load_wallpaper(ui: &mut Ui) {
    // \oskit\wallpaper.raw: width and height (2 bytes each, little endian), then RGB bytes.
    let Some(b) = read("\\oskit\\wallpaper.raw") else { return };
    if b.len() < 4 {
        return;
    }
    let (iw, ih) = (u16::from_le_bytes([b[0], b[1]]) as usize, u16::from_le_bytes([b[2], b[3]]) as usize);
    if iw == 0 || ih == 0 || b.len() < 4 + iw * ih * 3 {
        return;
    }
    let (w, h) = ui.size();
    // Fill the screen without stretching: scale up to cover, crop the rest.
    let scale = (w * 1024 / iw).max(h * 1024 / ih);
    let (ox, oy) = ((iw * scale / 1024).saturating_sub(w) / 2, (ih * scale / 1024).saturating_sub(h) / 2);
    let mut v = vec![0u32; w * h];
    let xs: Vec<usize> = (0..w).map(|x| ((x + ox) * 1024 / scale).min(iw - 1)).collect();
    for y in 0..h {
        let sy = ((y + oy) * 1024 / scale).min(ih - 1);
        for x in 0..w {
            let sx = xs[x];
            let i = 4 + (sy * iw + sx) * 3;
            v[y * w + x] = (b[i] as u32) << 16 | (b[i + 1] as u32) << 8 | b[i + 2] as u32;
        }
    }
    ui.wall = v;
}

fn reset(kind: runtime::ResetType) -> ! {
    runtime::reset(kind, uefi::Status::SUCCESS, None);
    #[allow(unreachable_code)]
    loop {}
}

fn power(ui: &mut Ui) -> u8 {
    // 0 = stay, 1 = sign out, 2 = restart, 3 = shut down
    let mut it = [btn("Sign out / lock"), btn("Restart"), btn("Shut down"), btn("Cancel")];
    match form(ui, "Power", &mut it, "") {
        Some(0) => 1,
        Some(1) => 2,
        Some(2) => 3,
        _ => 0,
    }
}

pub fn run(out: &mut Console, cfg: &Config, m: &shell::Machine, chosen: &'static str) {
    let Some(sc) = out.screen.as_mut() else { return };
    sc.use_back_buffer();
    out.log("OSKIT_OS_START");
    let min_pw = cfg.num("os_min_pw", 8).clamp(4, 32) as usize;
    let os = cfg.str("os_name", cfg.str("title", "My OS")).to_string();
    let default = Sys { host: cfg.str("os_host", "oskit").to_string(), tz: 0, h24: true, accent: 0, wall: 0, net_static: false, ip: String::new(), mask: String::new(), gw: String::new(), dns: String::new() };
    let mut ui = Ui { out, cfg, m, sys: default, wall: Vec::new(), stamp: String::new() };
    load_wallpaper(&mut ui);
    ui.out.log("OSKIT_OS");
    let cat = catalog(cfg);
    let (mut users, mut installed);
    match Sys::load(cfg).filter(|_| !load_users().is_empty()) {
        Some(s) => {
            ui.sys = s;
            users = load_users();
            installed = load_installed(&cat);
        }
        None => match setup(&mut ui, min_pw) {
            Some((u, i)) => {
                users = u;
                installed = i;
            }
            None => {
                if let Some(s) = ui.out.screen.as_mut() {
                    s.direct();
                }
                return;
            }
        },
    }
    // Test hook: set up and sign in by itself when the recipe asks for it.
    'session: loop {
        let Some(me) = sign_in(&mut ui, &users, &os) else {
            reset(runtime::ResetType::SHUTDOWN);
        };
        ui.out.log("OSKIT_SIGNED_IN");
        let mut sel = 0usize;
        loop {
            let apps: Vec<AppDef> = cat.iter().filter(|a| installed.contains(&a.id)).cloned().collect();
            if apps.is_empty() {
                break 'session;
            }
            sel = sel.min(apps.len() - 1);
            home(&mut ui, &apps, sel, &users[me]);
            let w = ui.size().0;
            let per = ((w.saturating_sub(60)) / (150 + 20)).max(1);
            match ui.key() {
                K::Right => sel = (sel + 1) % apps.len(),
                K::Left => sel = (sel + apps.len() - 1) % apps.len(),
                K::Down if sel + per < apps.len() => sel += per,
                K::Up => sel = sel.saturating_sub(per),
                K::Enter => {
                    let a = apps[sel].clone();
                    run_app(&mut ui, &a, chosen, &mut users, me, &mut installed, &cat, min_pw);
                }
                K::Esc => match power(&mut ui) {
                    1 => continue 'session,
                    2 => reset(runtime::ResetType::COLD),
                    3 => reset(runtime::ResetType::SHUTDOWN),
                    _ => {}
                },
                _ => {}
            }
        }
    }
    if let Some(s) = ui.out.screen.as_mut() {
        s.direct();
    }
}
