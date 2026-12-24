//! The full operating system desktop: first-start installer (computer name, account,
//! network), sign-in, a desktop with Files, Settings (accounts, network, look, time),
//! an App Store and your own apps. Everything is saved on the USB stick / disk itself,
//! in `\oskit\data`. Keyboard controlled. Needs the firmware (not standalone mode).
use uefi::mem::memory_map::MemoryMap as _;
use crate::{config::Config, console::Console, desktop, screen::{Screen, CW}, security, shell};
use alloc::{format, string::{String, ToString}, vec, vec::Vec};
use core::fmt::Write;
use core::time::Duration;
use uefi::fs::FileSystem;
use uefi::proto::console::text::{Key, ScanCode};
use uefi::{boot, runtime, system, CString16};

const DATA: &str = "\\oskit\\data";
const EDIT_MAX: usize = 8000;
const FILES: &str = "\\oskit\\data\\files";
const FILES_SHARED: &str = "\\oskit\\data\\files\\Shared";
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
    Tasks,
    Devices,
    Browser,
    Servers,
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
    v.push(app("browser", "Browser", "Private, text-first web browser.", Kind::Browser, false));
    v.push(app("tasks", "Task Manager", "Background services: see them, stop them, start them.", Kind::Tasks, false));
    v.push(app("servers", "Network and Servers", "Adapters, Wi-Fi, connection test and a web server for the Shared folder.", Kind::Servers, true));
    v.push(app("devices", "Device Manager", "Hardware found, and drivers you can load.", Kind::Devices, false));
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
    /// Mouse or touch: move focus to this item of a form.
    Focus(usize),
    /// Mouse or touch: this row of a list or icon of the desktop.
    Row(usize),
    /// Mouse or touch: this button of a list.
    Btn(usize),
    /// Right-click or long-press: show the context menu for the item just selected.
    Context,
    None,
}

struct Task {
    name: &'static str,
    about: &'static str,
    every: u64,
    next: u64,
    runs: u32,
    on: bool,
    can_stop: bool,
    note: String,
}

fn default_tasks() -> Vec<Task> {
    let t = |name, about, every, can_stop| Task { name, about, every, next: 0, runs: 0, on: true, can_stop, note: String::new() };
    vec![
        t("Clock", "Keeps the time on the desktop up to date", 1000, false),
        t("Input devices", "Keyboard, mouse and touch", 1000, false),
        t("Network status", "Watches the cable and address", 10_000, true),
        t("Memory monitor", "Samples free memory", 5_000, true),
        Task { on: false, ..t("Web server", "Shares the Shared folder on the network (turn on in Network and Servers)", 40, true) },
    ]
}

struct Ui<'a> {
    ptr: crate::pointer::Pointers,
    hits: Vec<(usize, usize, usize, usize, [K; 2])>,
    queue: Vec<K>,
    out: &'a mut Console,
    cfg: &'a Config,
    m: &'a shell::Machine,
    sys: Sys,
    wall: Vec<u32>,
    stamp: String,
    tasks: Vec<Task>,
    now: u64,
    ctx_ok: bool,
    battery: bool,
    tunnel: bool,
    pins: Vec<String>,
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

    /// Remembers a spot that reacts to a click or tap with these keys.
    fn hit(&mut self, x: usize, y: usize, w: usize, h: usize, a: K, b: K) {
        self.hits.push((x, y, w, h, [a, b]));
    }

    fn click(&mut self, px: usize, py: usize) -> Option<K> {
        let found = self.hits.iter().rev().find(|(x, y, w, h, _)| px >= *x && px < x + w && py >= *y && py < y + h).map(|e| e.4);
        found.map(|[a, b]| {
            if b != K::None {
                self.queue.push(b);
            }
            a
        })
    }

    fn key(&mut self) -> K {
        if !self.queue.is_empty() {
            return self.queue.remove(0);
        }
        loop {
            while let Some(ev) = self.ptr.poll() {
                use crate::pointer::Ev;
                match ev {
                    Ev::Move(x, y) => {
                        self.s().pointer = Some((x, y));
                        self.s().present();
                    }
                    Ev::Down(x, y) => {
                        self.s().pointer = Some((x, y));
                        if let Some(k) = self.click(x, y) {
                            return k;
                        }
                    }
                    Ev::Right => {
                        if self.ctx_ok {
                            let (px, py) = (self.ptr.x, self.ptr.y);
                            let first = self.hits.iter().rev().find(|(x, y, w, h, _)| px >= *x && px < x + w && py >= *y && py < y + h).map(|e| e.4[0]);
                            if let Some(k @ K::Row(_)) = first {
                                self.queue.push(K::Context);
                                return k;
                            }
                            return K::Context;
                        }
                        return K::Esc;
                    }
                    Ev::Wheel(d) => return if d > 0 { K::Down } else { K::Up },
                }
            }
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
                    let step = if self.ptr.count() > 0 { 8 } else { 30 };
                    boot::stall(Duration::from_millis(step));
                    self.now += step;
                    self.tick();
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

    /// Runs the background services that are due (cooperative: each one is short and runs between key presses).
    fn tick(&mut self) {
        for i in 0..self.tasks.len() {
            if self.tasks[i].name == "Network status" {
                self.tunnel = browser::tunnel_on();
            }
            if self.tasks[i].name == "Web server" {
                if !self.tasks[i].on && servers::running() {
                    servers::stop();
                    self.tasks[i].note = "off".into();
                }
                if self.tasks[i].on && !servers::running() && self.now >= self.tasks[i].next {
                    self.tasks[i].next = self.now + 5000;
                    let port = read_text(&format!("{DATA}\\server.txt")).trim().parse::<u16>().unwrap_or(8080);
                    match servers::start(port) {
                        Ok(()) => self.out.log(&format!("OSKIT_SERVER start {port}")),
                        Err(e) => {
                            self.tasks[i].note = e;
                            self.tasks[i].on = false;
                        }
                    }
                }
            }
            if !self.tasks[i].on || self.now < self.tasks[i].next {
                continue;
            }
            let every = self.tasks[i].every;
            self.tasks[i].next = self.now + every;
            self.tasks[i].runs += 1;
            let note = match self.tasks[i].name {
                "Clock" => self.clock(),
                "Input devices" => format!("{} pointer device(s)", self.ptr.count()),
                "Network status" => {
                    let n = nics();
                    match n.iter().find(|x| x.media) {
                        Some(x) => nic_ip(x.handle),
                        None => "no cable".to_string(),
                    }
                }
                "Memory monitor" => match boot::memory_map(boot::MemoryType::LOADER_DATA) {
                    Ok(mm) => {
                        let pages: u64 = mm.entries().filter(|d| d.ty == boot::MemoryType::CONVENTIONAL).map(|d| d.page_count).sum();
                        format!("{} MiB free", pages * 4096 / 1048576)
                    }
                    Err(_) => String::new(),
                },
                "Web server" => {
                    let _ = servers::poll(FILES_SHARED, &|p| read(p), &|d| entries(d).into_iter().map(|e| (e.name, e.dir)).collect());
                    if servers::running() { format!("port {}, {} visitors", servers::port(), servers::served()) } else { "off".into() }
                }
                _ => String::new(),
            };
            self.tasks[i].note = note;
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
        self.hits.clear();
        self.ctx_ok = false;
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
        s.round_rect(x + cw - 52, y + 14, 34, 30, 8, 0x2a3140);
        s.text_at("x", x + cw - 41, y + 20, 1, tc);
        self.hit(x + cw - 52, y + 14, 34, 30, K::Esc, K::None);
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

/// Shortens one line to `cols` characters, ending in "..." when something was cut.
fn clip(t: &str, cols: usize) -> String {
    if t.chars().count() <= cols {
        return t.to_string();
    }
    let mut o: String = t.chars().take(cols.saturating_sub(3)).collect();
    o.push_str("...");
    o
}

/// Breaks text into lines of at most `cols` characters (at spaces where possible), keeping line breaks.
fn wrap(t: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(10);
    let mut out = Vec::new();
    for para in t.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let mut word = word;
            while word.chars().count() > cols {
                if !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
                let cut: String = word.chars().take(cols).collect();
                word = &word[cut.len()..];
                out.push(cut);
            }
            if cur.is_empty() {
                cur = word.to_string();
            } else if cur.chars().count() + 1 + word.chars().count() <= cols {
                cur.push(' ');
                cur.push_str(word);
            } else {
                out.push(core::mem::take(&mut cur));
                cur = word.to_string();
            }
        }
        out.push(cur);
    }
    out
}

/// Shows a form until a button is chosen. Returns the button's index, or `None` for Esc.
fn form(ui: &mut Ui, title: &str, items: &mut [It], err: &str) -> Option<usize> {
    let mut focus = items.iter().position(|i| !matches!(i, It::Info(_))).unwrap_or(0);
    loop {
        // A little spare room, so text never touches the card's edge.
        let cols = ((720usize.min(ui.size().0.saturating_sub(40)).saturating_sub(56)) / CW).saturating_sub(2);
        let rows: usize = items.iter().map(|i| match i { It::Info(t) => wrap(t, cols).len().max(1) + 1, _ => 2 }).sum::<usize>() + if err.is_empty() { 0 } else { 1 };
        ui.wallpaper();
        let (x, mut y, cw) = ui.centered_card(title, rows + 1, 720);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let dim = rgb(tc, win, 2, 5);
        let r = ui.radius().min(8);
        for (n, it) in items.iter().enumerate() {
            let on = n == focus;
            match it {
                It::Info(t) => {
                    for l in wrap(t, cols) {
                        ui.s().text_at(&clip(&l, cols + 2), x + 28, y, 1, dim);
                        y += 22;
                    }
                    if t.is_empty() {
                        y += 22;
                    }
                    y += 10;
                }
                It::Text { label, val, secret } => {
                    ui.hit(x + 28, y - 6, cw - 56, 30, K::Focus(n), K::None);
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
                    ui.hit(x + 28, y - 6, cw - 56, 30, K::Focus(n), K::Right);
                    let s = ui.s();
                    s.text_at(label, x + 28, y, 1, if on { tc } else { dim });
                    s.round_rect(x + 28 + 220, y - 6, cw - 56 - 220, 30, r, if on { acc } else { rgb(win, 0xffffff, 1, 6) });
                    s.text_at(&format!("<  {}  >", opts.get(*sel).map(String::as_str).unwrap_or("")), x + 40 + 220, y, 1, if on { 0x000000 } else { tc });
                    y += 44;
                }
                It::Btn(l) => {
                    let w = l.chars().count() * CW + 40;
                    ui.hit(x + 28, y - 6, w, 32, K::Focus(n), K::Enter);
                    let s = ui.s();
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
            K::Focus(i) if i < n => focus = i,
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
    list_w(ui, title, sub, rows, buttons, 760)
}

/// A small menu of choices (used for right-click / long-press).
fn popup(ui: &mut Ui, title: &str, items: &[String]) -> Option<usize> {
    match list_w(ui, title, "", items, &["Choose", "Cancel"], 420) {
        Some((i, 0)) => Some(i),
        _ => None,
    }
}

fn list_w(ui: &mut Ui, title: &str, sub: &str, rows: &[String], buttons: &[&str], width: usize) -> Option<(usize, usize)> {
    let (mut sel, mut b) = (0usize, 0usize);
    loop {
        ui.wallpaper();
        ui.ctx_ok = width != 420;
        let shown = rows.len().clamp(1, 12);
        let (x, mut y, cw) = ui.centered_card(title, shown + 4, width);
        let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
        let dim = rgb(tc, win, 2, 5);
        let r = ui.radius().min(8);
        ui.s().text_at(&clip(sub, (cw - 56) / CW), x + 28, y, 1, dim);
        y += 30;
        let first = sel.saturating_sub(shown - 1);
        if rows.is_empty() {
            ui.s().text_at("(nothing here yet)", x + 28, y, 1, dim);
            y += 22;
        }
        for (i, row) in rows.iter().enumerate().skip(first).take(shown) {
            ui.hit(x + 20, y - 4, cw - 40, 24, K::Row(i), K::None);
            let s = ui.s();
            if i == sel {
                s.round_rect(x + 20, y - 4, cw - 40, 24, r, acc);
            }
            s.text_at(&clip(row, (cw - 60) / CW), x + 30, y, 1, if i == sel { 0x000000 } else { tc });
            y += 22;
        }
        y += 14;
        let mut bx = x + 28;
        for (i, l) in buttons.iter().enumerate() {
            let w = l.chars().count() * CW + 32;
            ui.hit(bx, y, w, 30, K::Btn(i), K::None);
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
            K::Row(i) if i < rows.len() => {
                if i == sel {
                    return Some((sel, 0));
                }
                sel = i;
            }
            K::Btn(i) if i < buttons.len() => return Some((sel, i)),
            K::Context if !rows.is_empty() => {
                let acts: Vec<usize> = (0..buttons.len()).filter(|i| !matches!(buttons[*i], "Close" | "Cancel" | "Back" | "-" | "Refresh")).collect();
                let labels: Vec<String> = acts.iter().map(|i| buttons[*i].to_string()).collect();
                if let Some(c) = popup(ui, &rows[sel].chars().take(40).collect::<String>(), &labels) {
                    return Some((sel, acts[c]));
                }
            }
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
        s.round_rect(88, 50 + ch - 44, 190, 30, 8, acc);
        s.text_at("Save and close", 88 + 16, 50 + ch - 38, 1, 0x000000);
        ui.hit(88, 50 + ch - 44, 190, 30, K::Esc, K::None);
        ui.s().text_at("Esc: save and close", 300, 50 + ch - 38, 1, rgb(tc, win, 2, 5));
        ui.s().present();
        match ui.key() {
            K::Esc => return true,
            K::Enter if body.len() < EDIT_MAX => body.push('\n'),
            K::Back => {
                body.pop();
            }
            K::Char(c) if (' '..='~').contains(&c) && body.len() < EDIT_MAX => body.push(c),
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
    let mut done: Vec<String> = Vec::new();
    for n in &list {
        // The firmware lists one entry per network layer of the same card: report each card once.
        if done.contains(&n.mac) {
            continue;
        }
        let Ok(mut c) = Ip4Config2::new(n.handle) else {
            if !list.iter().any(|o| o.mac == n.mac && Ip4Config2::new(o.handle).is_ok()) {
                report.push_str(&format!("{}: no network stack in the firmware. ", n.mac));
                done.push(n.mac.clone());
            }
            continue;
        };
        done.push(n.mac.clone());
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
    let mut it = [info(&format!("Welcome to {os}.\n\nThis setup prepares the system on this drive.\nIt takes about three minutes. We will ask for your name, how you will use the\ncomputer, privacy choices, an account and the network. Nothing is changed\nuntil the last step.")), btn("Get started")];
    form(ui, &format!("Install {os}"), &mut it, "")?;

    let tzs: Vec<String> = (-12..=14).map(|h: i32| format!("UTC{h:+}")).collect();
    let tzr: Vec<&str> = tzs.iter().map(String::as_str).collect();
    let mut it = [info("Pick your time zone and how the clock is shown."), pick("Time zone", &tzr, 12), pick("Clock", &["24 hours", "12 hours (AM/PM)"], 0), btn("Continue")];
    form(ui, "Region", &mut it, "")?;
    ui.sys.tz = val(&it, 1).parse::<i32>().unwrap_or(12) - 12;
    ui.sys.h24 = val(&it, 2) == "0";

    let mut it = [info("How will this computer be used? We pick sensible apps and settings for you.\nYou can change everything later."), pick("Use", &["Home", "Work", "School", "Server (file sharing, web, network tools)"], 0), btn("Continue")];
    form(ui, "How you will use it", &mut it, "")?;
    let usage = sel_of(&it, 1);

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

    let who = users[0].display.clone();
    let mut it = [info(&format!("Hello, {who}! Choose your privacy settings for the web browser.\nThe browser never loads scripts, cookies or third-party content, whatever you pick.")), pick("Block ad and tracker sites", &["On (recommended)", "Off"], 0), pick("Clean tracking parts from links", &["On (recommended)", "Off"], 0), pick("Remember pages you visit", &["Yes", "No (private mode)"], 0), btn("Continue")];
    form(ui, "Privacy", &mut it, "")?;
    let (p_block, p_strip, p_private) = (sel_of(&it, 1) == 0, sel_of(&it, 2) == 0, sel_of(&it, 3) == 1);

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
    if usage == 3 && cat.iter().any(|a| a.id == "servers") && !installed.iter().any(|i| i == "servers") {
        installed.push("servers".into());
    }
    let usage_name = ["Home", "Work", "School", "Server"][usage.min(3)];
    let mut it = [info(&format!("Ready to install {os}.\n\nName:          {who}\nAccount:       {} (administrator)\nComputer:      {}\nUse:           {usage_name}\nTime zone:     UTC{:+}\nNetwork:       {}\nBrowser:       ads {}, tracking links {}, history {}\nApps:          {} extra\n\nChoose Install to write the system to this drive.", users[0].name, ui.sys.host, ui.sys.tz, if ui.sys.net_static { "fixed address" } else { "automatic (DHCP)" }, if p_block { "blocked" } else { "allowed" }, if p_strip { "cleaned" } else { "kept" }, if p_private { "off" } else { "remembered" }, installed.iter().filter(|i| cat.iter().any(|a| &a.id == *i && a.store)).count())), btn("Install")];
    form(ui, "Review", &mut it, "")?;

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
                let _ = write(&format!("{FILES}\\Welcome.txt"), format!("Welcome to {os}, {who}!\nThis file lives in your Files app. You can edit or delete it.\n").as_bytes());
                browser::set_defaults(p_block, p_strip, p_private);
                let _ = write(&format!("{DATA}\\profile.txt"), usage_name.as_bytes());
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
    let mut it = [info(&format!("{os} is installed, {who}.\nSign in with your new account.")), btn("Continue")];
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

// ---------------------------------------------------------------- file manager

mod browser;
mod ext;
mod servers;
mod http;
mod run;

const PERMS: &str = "\\oskit\\data\\perms.txt";
const TRASH: &str = "\\oskit\\data\\trash";

struct Ent {
    name: String,
    dir: bool,
    size: u64,
}

fn join(dir: &str, name: &str) -> String {
    if dir == "\\" || dir.is_empty() { format!("\\{name}") } else { format!("{dir}\\{name}") }
}

fn parent_of(path: &str) -> String {
    match path.rfind('\\') {
        Some(0) | None => "\\".to_string(),
        Some(i) => path[..i].to_string(),
    }
}

fn entries(dir: &str) -> Vec<Ent> {
    let Some(p) = p16(if dir.is_empty() { "\\" } else { dir }) else { return Vec::new() };
    let mut v: Vec<Ent> = with_fs(|fs| {
        let rd = fs.read_dir(p.as_ref()).ok()?;
        Some(rd.flatten().map(|e| Ent { name: e.file_name().to_string(), dir: e.is_directory(), size: e.file_size() }).collect::<Vec<_>>())
    })
    .unwrap_or_default();
    v.retain(|e| e.name != "." && e.name != ".." && !(dir == DATA && (e.name.eq_ignore_ascii_case("users.txt"))));
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

fn is_dir(path: &str) -> bool {
    p16(path).and_then(|p| with_fs(|fs| fs.metadata(p.as_ref()).ok().map(|m| m.is_directory()))).unwrap_or(false)
}

fn exists(path: &str) -> bool {
    p16(path).and_then(|p| with_fs(|fs| fs.try_exists(p.as_ref()).ok())).unwrap_or(false)
}

fn make_dir(path: &str) -> bool {
    p16(path).and_then(|p| with_fs(|fs| fs.create_dir_all(p.as_ref()).ok())).is_some()
}

fn copy_tree(src: &str, dst: &str, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    if is_dir(src) {
        if !make_dir(dst) {
            return false;
        }
        entries(src).iter().all(|e| copy_tree(&join(src, &e.name), &join(dst, &e.name), depth + 1))
    } else {
        match read(src) {
            Some(d) => p16(dst).and_then(|p| with_fs(|fs| fs.write(p.as_ref(), &d).ok())).is_some(),
            None => false,
        }
    }
}

fn delete_tree(path: &str) -> bool {
    let Some(p) = p16(path) else { return false };
    if is_dir(path) {
        with_fs(|fs| fs.remove_dir_all(p.as_ref()).ok()).is_some()
    } else {
        with_fs(|fs| fs.remove_file(p.as_ref()).ok()).is_some()
    }
}

fn tree_size(path: &str, depth: usize) -> (u64, usize) {
    if depth > 8 {
        return (0, 0);
    }
    entries(path).iter().fold((0, 0), |(b, n), e| {
        if e.dir {
            let (sb, sn) = tree_size(&join(path, &e.name), depth + 1);
            (b + sb, n + sn + 1)
        } else {
            (b + e.size, n + 1)
        }
    })
}

fn ok_name(n: &str) -> Option<String> {
    let n = n.trim();
    let ok = !n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' || b == b' ') && !n.starts_with('.');
    ok.then(|| n.to_string())
}

/// Who owns an item and what they and everybody else may do (4 = read, 2 = write).
struct Perm {
    owner: String,
    own: u8,
    others: u8,
}

fn perm_lines() -> Vec<(String, String, u8, u8)> {
    read_text(PERMS)
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split('|').collect();
            (p.len() == 4).then(|| (p[0].to_string(), p[1].to_string(), p[2].parse().unwrap_or(0), p[3].parse().unwrap_or(0)))
        })
        .collect()
}

fn save_perms(v: &[(String, String, u8, u8)]) {
    let t: String = v.iter().map(|(p, o, a, b)| format!("{p}|{o}|{a}|{b}\n")).collect();
    write(PERMS, t.as_bytes());
}

fn under(path: &str, base: &str) -> bool {
    let (p, b) = (path.to_lowercase(), base.to_lowercase());
    p == b || (p.starts_with(&b) && p.as_bytes().get(b.len()) == Some(&b'\\'))
}

fn perm_of(path: &str) -> Perm {
    let table = perm_lines();
    let mut best: Option<&(String, String, u8, u8)> = None;
    for e in &table {
        if under(path, &e.0) && best.map_or(true, |b| e.0.len() > b.0.len()) {
            best = Some(e);
        }
    }
    if let Some(e) = best {
        return Perm { owner: e.1.clone(), own: e.2, others: e.3 };
    }
    let users = format!("{FILES}\\Users\\");
    if path.to_lowercase().starts_with(&users.to_lowercase()) {
        let name = path[users.len()..].split('\\').next().unwrap_or("");
        return Perm { owner: name.to_string(), own: 6, others: 0 };
    }
    if under(path, &format!("{FILES}\\Shared")) {
        return Perm { owner: "system".into(), own: 6, others: 6 };
    }
    Perm { owner: "system".into(), own: 6, others: 4 }
}

fn may(u: &User, path: &str, write: bool) -> bool {
    if path.to_lowercase().ends_with("\\users.txt") {
        return false;
    }
    if u.admin {
        return true;
    }
    if !under(path, FILES) {
        return false;
    }
    let p = perm_of(path);
    let bits = if p.owner == u.name { p.own } else { p.others };
    bits & if write { 2 } else { 4 } != 0
}

fn set_perm(path: &str, owner: &str, own: u8, others: u8, clear_inside: bool) {
    let mut t = perm_lines();
    t.retain(|e| !(e.0.eq_ignore_ascii_case(path) || (clear_inside && under(&e.0, path))));
    t.push((path.to_string(), owner.to_string(), own, others));
    save_perms(&t);
}

fn forget_perms(path: &str) {
    let mut t = perm_lines();
    t.retain(|e| !under(&e.0, path));
    save_perms(&t);
}

fn move_perms(from: &str, to: &str) {
    let mut t = perm_lines();
    for e in t.iter_mut() {
        if under(&e.0, from) {
            e.0 = format!("{to}{}", &e.0[from.len()..]);
        }
    }
    save_perms(&t);
}

fn bits_text(b: u8) -> &'static str {
    match b & 6 {
        6 => "rw",
        4 => "r-",
        2 => "-w",
        _ => "--",
    }
}

fn size_text(n: u64) -> String {
    if n < 10_000 { format!("{n} B") } else if n < 10_000_000 { format!("{} KB", n / 1024) } else { format!("{} MB", n / 1048576) }
}

fn looks_text(d: &[u8]) -> bool {
    d.iter().all(|&b| b == b'\n' || b == b'\r' || b == b'\t' || (32..127).contains(&b))
}

fn hex_view(d: &[u8]) -> String {
    let mut o = String::new();
    for (i, c) in d.chunks(16).take(40).enumerate() {
        let _ = write!(o, "{:06x}  ", i * 16);
        for b in c {
            let _ = write!(o, "{b:02x} ");
        }
        for _ in c.len()..16 {
            o.push_str("   ");
        }
        o.push(' ');
        o.extend(c.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }));
        o.push('\n');
    }
    o
}

fn open_item(ui: &mut Ui, u: &User, path: &str, name: &str) {
    if !may(u, path, false) {
        notice(ui, "Permission denied", "You do not have permission to open this file.");
        return;
    }
    let Some(data) = read(path) else {
        notice(ui, "Open", "This file could not be read.");
        return;
    };
    let can_write = may(u, path, true);
    match run::kind_of(name, &data) {
        Some(run::Runnable::WrongSystem(why)) => {
            notice(ui, "Cannot run this file", why);
            return;
        }
        Some(kind) => {
            let rows = ["Run it".to_string(), "Open as text / bytes".to_string()];
            let what = if matches!(kind, run::Runnable::Efi) { "a program" } else { "a script" };
            if let Some((r, 0)) = list(ui, name, &format!("This file is {what}."), &rows, &["Choose", "Cancel"]) {
                if r == 0 {
                    match kind {
                        run::Runnable::Efi => run::run_efi(ui, name, &data),
                        _ => run::run_script(ui, name, &String::from_utf8_lossy(&data)),
                    }
                    return;
                }
            } else {
                return;
            }
        }
        None => {}
    }
    if looks_text(&data) && data.len() <= EDIT_MAX {
        let mut t = String::from_utf8_lossy(&data).replace("\r\n", "\n");
        let title = if can_write { name.to_string() } else { format!("{name} (read only)") };
        if edit(ui, &title, &mut t) && can_write && t.as_bytes() != &data[..] {
            if !write(path, t.as_bytes()) {
                notice(ui, "Save", "The file could not be saved.");
            }
        }
    } else {
        let head = &data[..data.len().min(640)];
        let mut t = format!("{} - {} - showing the start\n\n", name, size_text(data.len() as u64));
        t.push_str(&if looks_text(head) { String::from_utf8_lossy(head).into_owned() } else { hex_view(head) });
        edit(ui, &format!("{name} (read only)"), &mut t);
    }
}

fn level_pick(label: &str, bits: u8) -> It {
    pick(label, &["No access", "Read only", "Read and change"], match bits & 6 { 6 => 2, 4 => 1, _ => 0 })
}

fn level_bits(i: usize) -> u8 {
    [0u8, 4, 6][i.min(2)]
}

fn properties(ui: &mut Ui, users: &[User], me: usize, path: &str, name: &str, dir: bool) {
    let u = &users[me];
    loop {
        let p = perm_of(path);
        let (bytes, count) = if dir { tree_size(path, 0) } else { (entries_size(path), 1) };
        let mut it = [
            info(&format!("{}\nWhere: {}\nSize: {}   Items: {}\nOwner: {}\nOwner can: {}   Everyone else: {}", name, path, size_text(bytes), count, p.owner, bits_text(p.own), bits_text(p.others))),
            btn("Change permissions"),
            btn("Close"),
        ];
        match form(ui, if dir { "Folder properties" } else { "File properties" }, &mut it, "") {
            Some(1) => {
                if !(u.admin || p.owner == u.name) {
                    notice(ui, "Permissions", "Only the owner or an administrator can change permissions.");
                    continue;
                }
                let names: Vec<&str> = users.iter().map(|x| x.name.as_str()).collect();
                let cur = names.iter().position(|n| *n == p.owner).unwrap_or(0);
                let mut f = vec![level_pick("Owner can", p.own), level_pick("Everyone else can", p.others)];
                if u.admin {
                    f.push(pick("Owner", &names, cur));
                }
                if dir {
                    f.push(pick("Apply to items inside", &["Yes", "No"], 0));
                }
                f.push(btn("Save"));
                let n = f.len();
                if form(ui, "Permissions", &mut f, "Administrators can always open everything.") == Some(n - 1) {
                    let own = level_bits(sel_of(&f, 0));
                    let others = level_bits(sel_of(&f, 1));
                    let owner = if u.admin { names[sel_of(&f, 2)].to_string() } else { p.owner.clone() };
                    let inside = dir && sel_of(&f, if u.admin { 3 } else { 2 }) == 0;
                    set_perm(path, &owner, own, others, inside);
                }
            }
            _ => return,
        }
    }
}

fn entries_size(path: &str) -> u64 {
    parent_entries_size(path)
}

fn parent_entries_size(path: &str) -> u64 {
    let name = path.rsplit('\\').next().unwrap_or("");
    entries(&parent_of(path)).iter().find(|e| e.name == name).map(|e| e.size).unwrap_or(0)
}

fn search(dir: &str, needle: &str, depth: usize, out: &mut Vec<(String, bool)>) {
    if depth > 6 || out.len() >= 200 {
        return;
    }
    for e in entries(dir) {
        let p = join(dir, &e.name);
        if e.name.to_lowercase().contains(needle) {
            out.push((p.clone(), e.dir));
        }
        if e.dir {
            search(&p, needle, depth + 1, out);
        }
    }
}

fn unique(dir: &str, name: &str) -> String {
    let mut n = name.to_string();
    let mut i = 2;
    while exists(&join(dir, &n)) {
        n = match name.rfind('.') {
            Some(d) if d > 0 => format!("{} ({i}){}", &name[..d], &name[d..]),
            _ => format!("{name} ({i})"),
        };
        i += 1;
    }
    n
}

fn app_files(ui: &mut Ui, users: &[User], me: usize) {
    let u = users[me].clone();
    make_dir(&format!("{FILES}\\Users\\{}", u.name));
    make_dir(&format!("{FILES}\\Shared"));
    make_dir(TRASH);
    let home = format!("{FILES}\\Users\\{}", u.name);
    let mut dir = home.clone();
    let mut clip: Option<(String, bool)> = None; // (path, cut)
    let mut whole = false;
    loop {
        let list_dir = entries(&dir);
        let top = if whole { "\\" } else { FILES };
        let mut rows: Vec<String> = Vec::new();
        if !dir.eq_ignore_ascii_case(top) {
            rows.push("[..]  Up one folder".to_string());
        }
        let off = rows.len();
        for e in &list_dir {
            let p = perm_of(&join(&dir, &e.name));
            rows.push(format!("{} {:<28}{:>9}  {:<9} {}/{}", if e.dir { "[+]" } else { "   " }, e.name, if e.dir { String::new() } else { size_text(e.size) }, p.owner, bits_text(p.own), bits_text(p.others)));
        }
        let shown = if whole { dir.clone() } else { dir.strip_prefix(FILES).filter(|s| !s.is_empty()).unwrap_or("\\").to_string() };
        let sub = format!("{shown}    {} items    permissions: owner/everyone", list_dir.len());
        let paste = if clip.is_some() { "Paste" } else { "-" };
        let Some((row, b)) = list_w(ui, "Files", &sub, &rows, &["Open", "New", "Copy", "Cut", paste, "Rename", "Delete", "Info", "More", "Close"], 1180) else { return };
        let ent = row.checked_sub(off).and_then(|i| list_dir.get(i));
        if row < off && b == 0 {
            dir = parent_of(&dir);
            continue;
        }
        let item = ent.map(|e| (join(&dir, &e.name), e));
        match b {
            0 => {
                if let Some((p, e)) = item {
                    if e.dir {
                        if may(&u, &p, false) {
                            dir = p;
                        } else {
                            notice(ui, "Permission denied", "You do not have permission to open this folder.");
                        }
                    } else {
                        open_item(ui, &u, &p, &e.name);
                    }
                }
            }
            1 => {
                if !may(&u, &dir, true) {
                    notice(ui, "New", "You do not have permission to add things to this folder.");
                    continue;
                }
                let mut it = [pick("Create a", &["File", "Folder"], 0), text("Name", "Untitled.txt"), btn("Create")];
                if form(ui, "New", &mut it, "") == Some(2) {
                    match ok_name(&val(&it, 1)) {
                        Some(n) if !exists(&join(&dir, &n)) => {
                            let p = join(&dir, &n);
                            let ok = if sel_of(&it, 0) == 1 { make_dir(&p) } else { write(&p, b"") };
                            if ok {
                                let pp = perm_of(&dir);
                                set_perm(&p, &u.name, 6, pp.others, false);
                                if sel_of(&it, 0) == 0 {
                                    open_item(ui, &u, &p, &n);
                                }
                            } else {
                                notice(ui, "New", "It could not be created (is the drive full or locked?).");
                            }
                        }
                        Some(_) => notice(ui, "New", "Something with that name is already here."),
                        None => notice(ui, "New", "Use up to 40 letters, digits, spaces, . - or _ in the name."),
                    }
                }
            }
            2 | 3 => {
                if let Some((p, _)) = item {
                    if may(&u, &p, false) {
                        clip = Some((p, b == 3));
                    } else {
                        notice(ui, "Permission denied", "You do not have permission to read this item.");
                    }
                }
            }
            4 => {
                let Some((src, cut)) = clip.clone() else { continue };
                if !may(&u, &dir, true) || (cut && !may(&u, &src, true)) {
                    notice(ui, "Paste", "You do not have permission to do that here.");
                    continue;
                }
                if under(&dir, &src) {
                    notice(ui, "Paste", "A folder cannot be put inside itself.");
                    continue;
                }
                let name = src.rsplit('\\').next().unwrap_or("item").to_string();
                let n = unique(&dir, &name);
                let dst = join(&dir, &n);
                if copy_tree(&src, &dst, 0) {
                    let pp = perm_of(&dir);
                    if cut {
                        delete_tree(&src);
                        move_perms(&src, &dst);
                        clip = None;
                    } else {
                        set_perm(&dst, &u.name, 6, pp.others, false);
                    }
                } else {
                    notice(ui, "Paste", "It could not be copied (is the drive full?).");
                }
            }
            5 => {
                if let Some((p, e)) = item {
                    if !may(&u, &p, true) || !may(&u, &dir, true) {
                        notice(ui, "Rename", "You do not have permission to rename this.");
                        continue;
                    }
                    let mut it = [text("New name", &e.name), btn("Rename")];
                    if form(ui, "Rename", &mut it, "") == Some(1) {
                        match ok_name(&val(&it, 0)) {
                            Some(n) if !exists(&join(&dir, &n)) => {
                                let dst = join(&dir, &n);
                                if copy_tree(&p, &dst, 0) {
                                    delete_tree(&p);
                                    move_perms(&p, &dst);
                                } else {
                                    notice(ui, "Rename", "It could not be renamed.");
                                }
                            }
                            Some(_) => notice(ui, "Rename", "Something with that name is already here."),
                            None => notice(ui, "Rename", "Use up to 40 letters, digits, spaces, . - or _ in the name."),
                        }
                    }
                }
            }
            6 => {
                if let Some((p, e)) = item {
                    if !may(&u, &p, true) {
                        notice(ui, "Delete", "You do not have permission to delete this.");
                        continue;
                    }
                    let sys = !under(&p, FILES);
                    let msg = format!("Delete {}{}?{}", e.name, if e.dir { " and everything in it" } else { "" }, if sys { "\nThis is outside your files - part of the system. The computer may stop starting." } else { "\nIt moves to the Recycle Bin." });
                    if !ask(ui, "Delete", &msg, "Delete") {
                        continue;
                    }
                    if sys || p.starts_with(TRASH) {
                        delete_tree(&p);
                    } else {
                        let tn = unique(TRASH, &e.name);
                        let tp = join(TRASH, &tn);
                        if copy_tree(&p, &tp, 0) {
                            delete_tree(&p);
                            let mut t = read_text(&format!("{DATA}\\trash.txt"));
                            t.push_str(&format!("{tn}|{p}|{}\n", u.name));
                            write(&format!("{DATA}\\trash.txt"), t.as_bytes());
                        }
                    }
                    forget_perms(&p);
                }
            }
            7 => {
                let (p, name, d) = match item {
                    Some((p, e)) => (p, e.name.clone(), e.dir),
                    None => (dir.clone(), dir.rsplit('\\').next().unwrap_or("Files").to_string(), true),
                };
                properties(ui, users, me, &p, &name, d);
            }
            8 => {
                let mut rows = vec!["Search by name".to_string(), "Go to my home folder".to_string(), "Go to Shared".to_string(), "Recycle Bin".to_string()];
                if u.admin {
                    rows.push(if whole { "Back to the Files area".to_string() } else { "Browse the whole drive (administrator)".to_string() });
                }
                let Some((r, bb)) = list(ui, "More", "Other things you can do with files", &rows, &["Choose", "Cancel"]) else { continue };
                if bb != 0 {
                    continue;
                }
                match r {
                    0 => {
                        let mut it = [text("Part of the name", ""), btn("Search")];
                        if form(ui, "Search", &mut it, "") == Some(1) {
                            let needle = val(&it, 0).to_lowercase();
                            if needle.is_empty() {
                                continue;
                            }
                            let mut found = Vec::new();
                            search(top, &needle, 0, &mut found);
                            found.retain(|f| may(&u, &f.0, false));
                            let rows: Vec<String> = found.iter().map(|f| format!("{}{}", if f.1 { "[+] " } else { "    " }, f.0.strip_prefix(FILES).unwrap_or(&f.0))).collect();
                            if let Some((i, 0)) = list(ui, "Search results", &format!("{} found", rows.len()), &rows, &["Go there", "Back"]) {
                                if let Some((p, d)) = found.get(i) {
                                    dir = if *d { p.clone() } else { parent_of(p) };
                                }
                            }
                        }
                    }
                    1 => dir = home.clone(),
                    2 => dir = format!("{FILES}\\Shared"),
                    3 => recycle_bin(ui, &u),
                    _ => {
                        whole = !whole;
                        dir = if whole { "\\".to_string() } else { home.clone() };
                    }
                }
            }
            _ => return,
        }
    }
}

fn recycle_bin(ui: &mut Ui, u: &User) {
    loop {
        let log = read_text(&format!("{DATA}\\trash.txt"));
        let items: Vec<(String, String, String)> = log
            .lines()
            .filter_map(|l| {
                let p: Vec<&str> = l.split('|').collect();
                (p.len() == 3 && (u.admin || p[2] == u.name) && exists(&join(TRASH, p[0]))).then(|| (p[0].to_string(), p[1].to_string(), p[2].to_string()))
            })
            .collect();
        let rows: Vec<String> = items.iter().map(|i| format!("{:<28} from {}", i.0, i.1.strip_prefix(FILES).unwrap_or(&i.1))).collect();
        let Some((row, b)) = list(ui, "Recycle Bin", "Deleted items stay here until you empty the bin", &rows, &["Restore", "Delete forever", "Empty bin", "Close"]) else { return };
        let keep = |gone: &dyn Fn(&(String, String, String)) -> bool| {
            let t: String = log
                .lines()
                .filter(|l| {
                    let p: Vec<&str> = l.split('|').collect();
                    !(p.len() == 3 && items.iter().any(|i| i.0 == p[0] && gone(i)))
                })
                .map(|l| format!("{l}\n"))
                .collect();
            write(&format!("{DATA}\\trash.txt"), t.as_bytes());
        };
        match b {
            0 if !items.is_empty() => {
                let it = &items[row];
                let dir = parent_of(&it.1);
                let name = it.1.rsplit('\\').next().unwrap_or("item");
                if !may(u, &dir, true) || !is_dir(&dir) {
                    notice(ui, "Restore", "The folder it came from is gone or is not yours any more.");
                    continue;
                }
                let dst = join(&dir, &unique(&dir, name));
                if copy_tree(&join(TRASH, &it.0), &dst, 0) {
                    delete_tree(&join(TRASH, &it.0));
                    set_perm(&dst, &it.2, 6, perm_of(&dir).others, false);
                    let n = it.0.clone();
                    keep(&|i| i.0 == n);
                }
            }
            1 if !items.is_empty() => {
                if ask(ui, "Delete forever", "This cannot be undone.", "Delete") {
                    delete_tree(&join(TRASH, &items[row].0));
                    let n = items[row].0.clone();
                    keep(&|i| i.0 == n);
                }
            }
            2 if !items.is_empty() => {
                if ask(ui, "Empty bin", "Delete everything in the bin forever?", "Empty") {
                    for i in &items {
                        delete_tree(&join(TRASH, &i.0));
                    }
                    keep(&|_| true);
                }
            }
            3 => return,
            _ => {}
        }
    }
}

fn sel_of(items: &[It], i: usize) -> usize {
    match &items[i] {
        It::Pick { sel, .. } => *sel,
        _ => 0,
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

fn app_tasks(ui: &mut Ui) {
    let mut sel = 0usize;
    loop {
        let (w, _) = ui.size();
        ui.wallpaper();
        let (x, mut y, cw) = ui.centered_card("Task Manager", ui.tasks.len() + 7, 900.min(w.saturating_sub(40)));
        let (acc, tc) = (ui.accent(), ui.text_col());
        let rows: Vec<String> = ui.tasks.iter().map(|t| format!("{:<16}{:<9}every {:>5} ms  runs {:>5}   {}", t.name, if t.on { "running" } else { "stopped" }, t.every, t.runs, t.note)).collect();
        for (i, r) in rows.iter().enumerate() {
            ui.hit(x + 20, y - 4, cw - 40, 24, K::Row(i), K::None);
            let s = ui.s();
            if i == sel {
                s.round_rect(x + 20, y - 4, cw - 40, 24, 6, acc);
            }
            s.text_at(r, x + 30, y, 1, if i == sel { 0x000000 } else { tc });
            y += 26;
        }
        y += 10;
        let t = &ui.tasks[sel];
        let about = format!("{}\nThis system shares one processor between its services by taking turns (cooperative multitasking). Apps open one at a time.", t.about).replace("\\n", "\n");
        let s = ui.s();
        for (n, line) in about.lines().enumerate() {
            s.text_at(line, x + 30, y + n * 18, 1, tc);
        }
        y += 70;
        let label = if ui.tasks[sel].on { "Stop" } else { "Start" };
        let mut bx = x + 30;
        for (i, l) in [label, "Close"].iter().enumerate() {
            let bw = l.chars().count() * CW + 32;
            ui.hit(bx, y, bw, 30, K::Btn(i), K::None);
            ui.s().round_rect(bx, y, bw, 30, 8, if i == 0 { acc } else { 0x2a3140 });
            ui.s().text_at(l, bx + 16, y + 8, 1, if i == 0 { 0x000000 } else { tc });
            bx += bw + 12;
        }
        ui.s().present();
        let n = ui.tasks.len();
        match ui.key() {
            K::Up => sel = (sel + n - 1) % n,
            K::Down => sel = (sel + 1) % n,
            K::Row(i) if i < n => sel = i,
            K::Enter | K::Btn(0) => {
                if ui.tasks[sel].can_stop {
                    ui.tasks[sel].on = !ui.tasks[sel].on;
                } else {
                    notice(ui, "Task Manager", "This service keeps the system working and cannot be stopped.");
                }
            }
            K::Esc | K::Btn(1) => return,
            _ => {}
        }
    }
}

fn app_devices(ui: &mut Ui, me: &User) {
    loop {
        let found = crate::devices::list();
        let rows: Vec<String> = found.iter().map(|(c, d)| format!("{c:<8} {d}")).collect();
        let Some((row, b)) = list_w(ui, "Device Manager", &format!("{} devices and drivers found by the firmware", rows.len()), &rows, &["Details", "Load a driver", "Refresh", "Close"], 1100) else { return };
        match b {
            0 => {
                if let Some(r) = rows.get(row) {
                    notice(ui, "Device", r);
                }
            }
            1 => {
                if !me.admin {
                    notice(ui, "Drivers", "Only an administrator can load drivers.");
                    continue;
                }
                make_dir("\\oskit\\drivers");
                let files: Vec<String> = crate::devices::driver_files(|d| entries(d).into_iter().map(|e| (e.name, e.dir)).collect());
                if files.is_empty() {
                    notice(ui, "Drivers", "Put UEFI driver files (.efi) in the folder \\oskit\\drivers on this drive, for example with the Files app (Whole drive), then try again.");
                    continue;
                }
                let Some((i, 0)) = list(ui, "Load a driver", "Drivers are programs that run with full control of the computer. Load only files you trust.", &files, &["Load", "Cancel"]) else { continue };
                if !ask(ui, "Load driver", &format!("Load {} now? It will run with full control. A wrong driver can stop the computer.", files[i]), "Load") {
                    continue;
                }
                let Some(data) = read(&format!("\\oskit\\drivers\\{}", files[i])) else {
                    notice(ui, "Drivers", "That file could not be read.");
                    continue;
                };
                match crate::devices::load_driver(&data) {
                    Ok(()) => {
                        ui.out.log("OSKIT_DRIVER_LOADED");
                        notice(ui, "Drivers", "The driver was loaded. New devices appear in the list.");
                    }
                    Err(e) => notice(ui, "Drivers", &e),
                }
            }
            2 => {}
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

fn secure_boot_text() -> &'static str {
    let mut buf = [0u8; 1];
    let on = runtime::get_variable(uefi::cstr16!("SecureBoot"), &runtime::VariableVendor::GLOBAL_VARIABLE, &mut buf).ok().map(|(d, _)| d[0] == 1);
    match on {
        Some(true) => "on (this program was accepted by the firmware)",
        Some(false) => "off",
        None => "not supported by this firmware",
    }
}

fn app_about(ui: &mut Ui) {
    let t = format!(
        "{}\n\nComputer name: {}\nBuilt with OSKit {} ({})\nMemory: {} MiB\nSecure Boot: {}\nData folder: \\oskit\\data on the boot drive",
        ui.cfg.str("os_name", ui.cfg.str("title", "My OS")),
        ui.sys.host,
        env!("CARGO_PKG_VERSION"),
        if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
        ui.m.usable_mib,
        secure_boot_text()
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

// ---------------------------------------------------------------- install on this computer

use uefi::proto::device_path::DevicePath;
use uefi::proto::media::block::BlockIO;

struct Target {
    handle: uefi::Handle,
    sectors: u64,
    removable: bool,
    media_id: u32,
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(c & 1)));
        }
    }
    !c
}

fn guid16() -> [u8; 16] {
    let s = new_salt();
    let mut g = [0u8; 16];
    for (i, b) in g.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap_or(0);
    }
    g[7] = (g[7] & 0x0f) | 0x40;
    g[8] = (g[8] & 0x3f) | 0x80;
    g
}

/// The partition OSKit is running from, and the whole disk it sits on.
/// The part of a disk OSKit is running from: the whole-disk handle, first sector, sector count, and the device path.
struct BootPart {
    disk: uefi::Handle,
    start: u64,
    sectors: u64,
    path: Vec<u8>,
}

fn boot_partition() -> Option<BootPart> {
    let dev = {
        let li = boot::open_protocol_exclusive::<uefi::proto::loaded_image::LoadedImage>(boot::image_handle()).ok()?;
        li.device()?
    };
    let path = {
        let dp = boot::open_protocol_exclusive::<DevicePath>(dev).ok()?;
        dp.as_bytes().to_vec()
    };
    // Walk the device path nodes to find the hard-drive (partition) node: type 4, sub-type 1.
    let mut i = 0;
    while i + 4 <= path.len() {
        let (ty, sub, len) = (path[i], path[i + 1], u16::from_le_bytes([path[i + 2], path[i + 3]]) as usize);
        if len < 4 || i + len > path.len() || ty == 0x7f {
            return None;
        }
        if ty == 4 && sub == 1 && len >= 42 {
            let start = u64::from_le_bytes(path[i + 8..i + 16].try_into().ok()?);
            let sectors = u64::from_le_bytes(path[i + 16..i + 24].try_into().ok()?);
            // The whole disk is the handle whose path is everything before this node (plus an end node).
            let prefix = &path[..i];
            for h in boot::find_handles::<BlockIO>().ok()? {
                if let Ok(dp) = boot::open_protocol_exclusive::<DevicePath>(h) {
                    let d = dp.as_bytes();
                    if d.len() == prefix.len() + 4 && &d[..prefix.len()] == prefix {
                        return Some(BootPart { disk: h, start, sectors, path });
                    }
                }
            }
            return None;
        }
        i += len;
    }
    None
}

/// Opens a block device even when the firmware's file system driver already holds it.
fn open_shared(h: uefi::Handle) -> Result<boot::ScopedProtocol<BlockIO>, String> {
    // SAFETY: we only read/write whole blocks through it and never use it while a file system call is in progress.
    unsafe {
        boot::open_protocol::<BlockIO>(
            boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None },
            boot::OpenProtocolAttributes::GetProtocol,
        )
    }
    .map_err(|e| alloc::format!("{:?}", e.status()))
}

fn disks(boot_path: &[u8], need: u64) -> Vec<Target> {
    let mut v = Vec::new();
    let Ok(hs) = boot::find_handles::<BlockIO>() else { return v };
    for h in hs {
        let Ok(b) = open_shared(h) else { continue };
        let m = b.media();
        if m.is_logical_partition() || !m.is_media_present() || m.is_read_only() || m.block_size() != 512 || m.last_block() + 1 < need + 4096 {
            continue;
        }
        // Not the disk we are running from: its path (without the end node) is the start of our partition's path.
        if let Ok(dp) = boot::open_protocol_exclusive::<DevicePath>(h) {
            let d = dp.as_bytes();
            if d.len() >= 4 && boot_path.starts_with(&d[..d.len() - 4]) {
                continue;
            }
        }
        v.push(Target { handle: h, sectors: m.last_block() + 1, removable: m.is_removable_media(), media_id: m.media_id() });
    }
    v
}

fn put_header(h: &mut [u8], my: u64, alt: u64, table: u64, last_usable: u64, disk_guid: &[u8; 16], ecrc: u32) {
    h[..8].copy_from_slice(b"EFI PART");
    h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&my.to_le_bytes());
    h[32..40].copy_from_slice(&alt.to_le_bytes());
    h[40..48].copy_from_slice(&34u64.to_le_bytes());
    h[48..56].copy_from_slice(&last_usable.to_le_bytes());
    h[56..72].copy_from_slice(disk_guid);
    h[72..80].copy_from_slice(&table.to_le_bytes());
    h[80..84].copy_from_slice(&128u32.to_le_bytes());
    h[84..88].copy_from_slice(&128u32.to_le_bytes());
    h[88..92].copy_from_slice(&ecrc.to_le_bytes());
    let c = crc32(&h[..92]);
    h[16..20].copy_from_slice(&c.to_le_bytes());
}

/// Copies the running system onto a whole disk (erasing it), then makes it the first boot choice.
fn install_to(ui: &mut Ui, bp: &BootPart, t: &Target, os: &str) -> Result<(), String> {
    let (src_sectors, src_start) = (bp.sectors, bp.start);
    const START: u64 = 2048;
    let last = t.sectors - 1;
    let part_guid = guid16();
    let disk_guid = guid16();
    // Partition table.
    let mut entries = vec![0u8; 128 * 128];
    entries[..16].copy_from_slice(&[0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b]);
    entries[16..32].copy_from_slice(&part_guid);
    entries[32..40].copy_from_slice(&START.to_le_bytes());
    entries[40..48].copy_from_slice(&(START + src_sectors - 1).to_le_bytes());
    for (i, u) in "EFI System".encode_utf16().enumerate() {
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&u.to_le_bytes());
    }
    let ecrc = crc32(&entries);
    let mut mbr = vec![0u8; 512];
    mbr[446 + 4] = 0xEE;
    mbr[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    mbr[446 + 12..446 + 16].copy_from_slice(&(last.min(0xFFFF_FFFF) as u32).to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xAA;
    let mut hp = vec![0u8; 512];
    put_header(&mut hp, 1, last, 2, last - 33, &disk_guid, ecrc);
    let mut hb = vec![0u8; 512];
    put_header(&mut hb, last, 1, last - 32, last - 33, &disk_guid, ecrc);

    let mut dst = open_shared(t.handle).map_err(|e| alloc::format!("Cannot open the disk for writing ({e})."))?;
    let mut src = open_shared(bp.disk).map_err(|e| alloc::format!("Cannot read the system drive ({e})."))?;
    let src_media = src.media().media_id();
    let w = |d: &mut boot::ScopedProtocol<BlockIO>, lba: u64, data: &[u8]| d.write_blocks(t.media_id, lba, data).map_err(|e| alloc::format!("Writing failed at sector {lba}: {:?}", e.status()));
    // Wipe the start so old boot sectors are gone, then copy the system in 512 KiB steps.
    w(&mut dst, 0, &vec![0u8; 512 * 2048])?;
    let mut buf = vec![0u8; 512 * 1024];
    let mut done = 0u64;
    while done < src_sectors {
        let n = ((buf.len() / 512) as u64).min(src_sectors - done) as usize;
        src.read_blocks(src_media, src_start + done, &mut buf[..n * 512]).map_err(|e| alloc::format!("Reading failed at sector {done}: {:?}", e.status()))?;
        w(&mut dst, START + done, &buf[..n * 512])?;
        done += n as u64;
        if (done / 1024) % 8 == 0 || done == src_sectors {
            ui.wallpaper();
            let (x, y, cw) = ui.centered_card("Installing on this computer", 4, 720);
            let (tc, acc, win) = (ui.text_col(), ui.accent(), ui.win_col());
            let r = ui.radius().min(8);
            let s = ui.s();
            s.text_at("Copying the system. Do not switch off or remove anything.", x + 28, y, 1, tc);
            s.round_rect(x + 28, y + 36, cw - 56, 18, r, rgb(win, 0xffffff, 1, 6));
            s.round_rect(x + 28, y + 36, ((cw - 56) as u64 * done / src_sectors).max(10) as usize, 18, r, acc);
            s.present();
        }
    }
    w(&mut dst, 0, &mbr)?;
    w(&mut dst, 1, &hp)?;
    w(&mut dst, 2, &entries)?;
    w(&mut dst, last - 32, &entries)?;
    w(&mut dst, last, &hb)?;
    dst.flush_blocks().map_err(|_| "The disk did not accept the final flush.")?;
    // Boot entry: this disk's device path + the partition + the loader file.
    let disk_path = boot::open_protocol_exclusive::<DevicePath>(t.handle).map_err(|_| "The disk has no device path, so no boot entry can be made. It still boots if it is first in the firmware menu.")?;
    let dp = disk_path.as_bytes();
    let mut path = dp[..dp.len() - 4].to_vec();
    let mut hd = vec![4u8, 1, 42, 0];
    hd.extend(1u32.to_le_bytes());
    hd.extend(START.to_le_bytes());
    hd.extend(src_sectors.to_le_bytes());
    hd.extend(part_guid);
    hd.extend([2u8, 2]);
    path.extend(hd);
    let file = if cfg!(target_arch = "x86_64") { "\\EFI\\BOOT\\BOOTX64.EFI" } else { "\\EFI\\BOOT\\BOOTAA64.EFI" };
    let u: Vec<u8> = file.encode_utf16().chain(core::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect();
    path.extend([4u8, 4]);
    path.extend(((4 + u.len()) as u16).to_le_bytes());
    path.extend(u);
    path.extend([0x7f, 0xff, 4, 0]);
    let mut opt = Vec::new();
    opt.extend(1u32.to_le_bytes()); // active
    opt.extend((path.len() as u16).to_le_bytes());
    let desc: Vec<u8> = os.encode_utf16().chain(core::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect();
    opt.extend(desc);
    opt.extend(&path);
    set_first_boot_entry(&opt).map_err(|e| alloc::format!("The system is copied, but the firmware would not accept a boot entry ({e}). Choose it in the firmware's boot menu."))?;
    Ok(())
}

fn set_first_boot_entry(option: &[u8]) -> Result<(), String> {
    use uefi::runtime::{VariableAttributes, VariableVendor};
    let vendor = VariableVendor::GLOBAL_VARIABLE;
    let attrs = VariableAttributes::NON_VOLATILE | VariableAttributes::BOOTSERVICE_ACCESS | VariableAttributes::RUNTIME_ACCESS;
    let order_name = CString16::try_from("BootOrder").map_err(|_| "name")?;
    let old: Vec<u16> = runtime::get_variable_boxed(&order_name, &vendor).map(|(d, _)| d.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()).unwrap_or_default();
    let mut num = 0x0100u16;
    while old.contains(&num) {
        num += 1;
    }
    let name = CString16::try_from(alloc::format!("Boot{num:04X}").as_str()).map_err(|_| "name")?;
    runtime::set_variable(&name, &vendor, attrs, option).map_err(|e| alloc::format!("{:?}", e.status()))?;
    let mut order = vec![num];
    order.extend(old.iter().copied());
    let bytes: Vec<u8> = order.iter().flat_map(|n| n.to_le_bytes()).collect();
    runtime::set_variable(&order_name, &vendor, attrs, &bytes).map_err(|e| alloc::format!("{:?}", e.status()))?;
    Ok(())
}

fn install_on_computer(ui: &mut Ui, users: &[User], me: usize) {
    let os = ui.cfg.str("os_name", ui.cfg.str("title", "My OS")).to_string();
    if !users[me].admin {
        notice(ui, "Install on this computer", "Only an administrator can do this.");
        return;
    }
    let Some(bp) = boot_partition() else {
        notice(ui, "Install on this computer", "OSKit could not find the drive it is running from.");
        return;
    };
    let list = disks(&bp.path, bp.sectors);
    if list.is_empty() {
        notice(ui, "Install on this computer", "No other disk was found that can hold the system (it must be writable, with 512-byte sectors and enough room). USB sticks other than this one are listed too.");
        return;
    }
    let rows: Vec<String> = list.iter().enumerate().map(|(i, t)| format!("Disk {}   {} GB   {}", i + 1, t.sectors * 512 / 1_000_000_000, if t.removable { "removable" } else { "internal" })).collect();
    let Some((row, b)) = list_pick(ui, "Install on this computer", "Choose the disk that will become your computer's operating system. EVERYTHING on it is erased.", &rows) else { return };
    let _ = b;
    let mut it = [info(&format!("This erases ALL data on Disk {} ({} GB) and installs {os}.\nAfterwards the computer starts {os} by itself, without this USB stick.\nType ERASE and your password to continue.", row + 1, list[row].sectors * 512 / 1_000_000_000)), text("Type ERASE", ""), secret("Your password"), btn("Erase the disk and install")];
    let mut err = String::new();
    loop {
        if form(ui, "Are you sure?", &mut it, &err).is_none() {
            return;
        }
        let u = &users[me];
        let given = make_hash(&u.salt, &val(&it, 2));
        let same = given.len() == u.hash.len() && given.bytes().zip(u.hash.bytes()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0;
        if val(&it, 1) != "ERASE" {
            err = "Type the word ERASE in capital letters.".into();
        } else if !same {
            err = "That password is not right.".into();
        } else {
            break;
        }
    }
    ui.out.log("OSKIT_INSTALL_START");
    match install_to(ui, &bp, &list[row], &os) {
        Ok(()) => {
            ui.out.log("OSKIT_INSTALL_DONE");
            let mut it = [info(&format!("{os} is installed on Disk {}.\nSwitch off, remove the USB stick, and start the computer.\nIt will start {os} by itself.", row + 1)), btn("Restart now"), btn("Later")];
            if form(ui, "Installed", &mut it, "") == Some(1) {
                reset(runtime::ResetType::COLD);
            }
        }
        Err(e) => {
            ui.out.log("OSKIT_INSTALL_FAILED");
            ui.out.log(&e);
            notice(ui, "Install failed", &e);
        }
    }
}

fn list_pick(ui: &mut Ui, title: &str, sub: &str, rows: &[String]) -> Option<(usize, usize)> {
    list(ui, title, sub, rows, &["Choose", "Cancel"]).filter(|r| r.1 == 0)
}

fn app_settings(ui: &mut Ui, users: &mut Vec<User>, me: usize, min_pw: usize) {
    loop {
        let rows: Vec<String> = ["Accounts", "Network", "Personalization", "Date and time", "System name", "Install on this computer", "About", "Reset this system"].iter().map(|s| s.to_string()).collect();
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
            5 => install_on_computer(ui, users, me),
            6 => app_about(ui),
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
        Kind::Files => app_files(ui, users, me),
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
        Kind::Browser => browser::run(ui, &users[me].name),
        Kind::Tasks => app_tasks(ui),
        Kind::Servers => servers::app(ui, &users[me]),
        Kind::Devices => app_devices(ui, &users[me]),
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
    for i in 0..apps.len() {
        ui.hit(30 + (i % per) * (iw + 20), top + 24 + (i / per) * (ih + 20), iw, ih, K::Row(i), K::Enter);
    }
    ui.hit(0, 0, 220, if mobile { 36 } else { 32 }, K::Esc, K::None);
    ui.ctx_ok = true;
    let pinned: Vec<usize> = ui.pins.iter().filter_map(|p| apps.iter().position(|a| &a.id == p)).collect();
    if !mobile {
        for (n, i) in pinned.iter().enumerate() {
            ui.hit(16 + n * 40, h - 34, 32, 32, K::Row(*i), K::Enter);
        }
    }
    let ip = ui.tasks.iter().find(|t| t.name == "Network status").map(|t| t.note.clone()).unwrap_or_default();
    let wired = ui.tasks.iter().find(|t| t.name == "Network status").map_or(false, |t| !t.note.is_empty() && t.note != "no cable");
    let battery = ui.battery;
    let tunnel = ui.tunnel;
    let s = ui.s();
    for (i, a) in apps.iter().enumerate() {
        let (x, y) = (30 + (i % per) * (iw + 20), top + 24 + (i / per) * (ih + 20));
        if i == sel {
            s.round_rect(x, y, iw, ih, r, rgb(win, acc, 2, 3));
        } else {
            s.round_rect(x, y, iw, ih, r, rgb(win, 0x000000, 1, 3));
        }
        app_icon(s, x + iw / 2 - 32, y + 10, 64, r, acc, a.kind, &a.name);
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
        s.text_at(&format!("[ {os} ]"), 16, 8, 1, tc);
        s.text_at(&clock, w.saturating_sub(clock.chars().count() * CW) / 2, 8, 1, tc);
        let tx = w.saturating_sub(tray.chars().count() * CW + 16);
        s.text_at(&tray, tx, 8, 1, tc);
        // Network icon: a small network plug (cable) that is filled when connected.
        // Battery: outline only. Firmware cannot read the charge, so no percentage is shown.
        let tx = if battery {
            let bx = tx.saturating_sub(40);
            s.round_rect(bx, 9, 26, 14, 3, 0x9ca3af);
            s.round_rect(bx + 2, 11, 22, 10, 2, bar);
            s.rect(bx + 26, 13, 3, 6, 0x9ca3af);
            s.text_at("?", bx + 10, 8, 1, rgb(tc, bar, 1, 2));
            bx
        } else {
            tx
        };
        let tx = if tunnel {
            // Shield: the browser's privacy tunnel (relay) is on.
            let vx = tx.saturating_sub(34);
            s.round_rect(vx, 8, 18, 14, 4, 0x38bdf8);
            s.rect(vx + 7, 12, 4, 7, bar);
            s.text_at("VPN", vx.saturating_sub(30), 8, 1, rgb(tc, bar, 1, 2));
            vx.saturating_sub(34)
        } else {
            tx
        };
        let nx = tx.saturating_sub(34 + ip.chars().count() * CW);
        s.round_rect(nx, 9, 22, 14, 3, if wired { 0x4ade80 } else { 0x6b7280 });
        s.rect(nx + 4, 13, 3, 6, bar);
        s.rect(nx + 9, 13, 3, 6, bar);
        s.rect(nx + 14, 13, 3, 6, bar);
        s.rect(nx + 9, 23, 3, 4, if wired { 0x4ade80 } else { 0x6b7280 });
        s.text_at(&ip, nx + 28, 8, 1, rgb(tc, bar, 1, 2));
        s.rect(0, h - 36, w, 36, bar);
        s.rect(0, h - 36, w, 1, acc);
        let px = 16 + pinned.len() * 40;
        for (n, i) in pinned.iter().enumerate() {
            app_icon(s, 16 + n * 40, h - 34, 32, 8, acc, apps[*i].kind, &apps[*i].name);
        }
        s.text_at(&format!("{host}    Right-click or long-press an icon for more"), px + 12, h - 26, 1, rgb(tc, bar, 1, 2));
    }
    s.present();
}

/// A drawn picture for each kind of app, on a coloured tile.
fn app_icon(s: &mut Screen, x: usize, y: usize, n: usize, r: usize, accent: u32, kind: Kind, name: &str) {
    let (tile, tile2) = match kind {
        Kind::Files => (0xf5a524, 0xe08a00),
        Kind::Settings => (0x6b7280, 0x4b5563),
        Kind::Store => (0x3b82f6, 0x1d4ed8),
        Kind::Terminal => (0x1f2937, 0x0b0f17),
        Kind::About => (0x14b8a6, 0x0d9488),
        Kind::Notes => (0xfacc15, 0xeab308),
        Kind::Calc => (0xf97316, 0xea580c),
        Kind::Monitor => (0x8b5cf6, 0x6d28d9),
        Kind::Browser => (0x2563eb, 0x1e3a8a),
        Kind::Tasks => (0x22c55e, 0x15803d),
        Kind::Servers => (0x64748b, 0x334155),
        Kind::Devices => (0x0ea5e9, 0x0369a1),
        _ => (accent, accent),
    };
    let rr = (n / 4).max(r.min(n / 3));
    s.round_rect(x, y, n, n, rr, tile2);
    s.round_rect(x, y, n, n - 4, rr, tile);
    let u = n / 8;
    let w = 0xffffff;
    match kind {
        Kind::Files => {
            s.round_rect(x + 2 * u, y + 2 * u + 2, 3 * u, 2 * u, 3, 0xfff1c9);
            s.round_rect(x + u + 2, y + 3 * u, 6 * u - 4, 4 * u, 4, w);
        }
        Kind::Settings => {
            for (dx, dy) in [(3, 1), (3, 6), (1, 3), (6, 3)] {
                s.rect(x + dx * u + 1, y + dy * u, u + 2, u + 2, w);
            }
            s.round_rect(x + 2 * u, y + 2 * u, 4 * u, 4 * u, 2 * u, w);
            s.round_rect(x + 3 * u + 2, y + 3 * u + 2, 2 * u - 4, 2 * u - 4, u, tile);
        }
        Kind::Store => {
            s.round_rect(x + 2 * u, y + 3 * u, 4 * u, 4 * u, 4, w);
            s.round_rect(x + 3 * u, y + u + 2, 2 * u, 3 * u, u, w);
            s.round_rect(x + 3 * u + 4, y + u + 6, 2 * u - 8, 2 * u, u / 2, tile);
        }
        Kind::Terminal => {
            s.text_at(">_", x + n / 2 - CW * 2 + 2, y + n / 2 - 16, 2, 0x4ade80);
        }
        Kind::About => {
            s.round_rect(x + 3 * u + 2, y + 2 * u - 2, 2 * u - 4, 2 * u - 4, u / 2, w);
            s.round_rect(x + 3 * u + 2, y + 4 * u, 2 * u - 4, 3 * u, 3, w);
        }
        Kind::Notes => {
            s.round_rect(x + 2 * u, y + u + 2, 4 * u, 6 * u - 4, 4, w);
            for i in 0..3 {
                s.rect(x + 3 * u - 2, y + 3 * u + i * (u + 2), 2 * u + 4, 3, tile2);
            }
        }
        Kind::Calc => {
            s.round_rect(x + 2 * u, y + u + 2, 4 * u, 6 * u - 4, 4, w);
            s.rect(x + 2 * u + 4, y + u + 6, 4 * u - 8, u, tile2);
            for r_ in 0..3 {
                for c in 0..3 {
                    s.rect(x + 2 * u + 5 + c * (u + 2), y + 3 * u + r_ * (u + 1), u - 1, u - 2, tile);
                }
            }
        }
        Kind::Browser => {
            s.round_rect(x + u, y + u, 6 * u, 6 * u, 3 * u, w);
            s.rect(x + u + 2, y + 4 * u - 1, 6 * u - 4, 3, tile2);
            s.rect(x + 4 * u - 1, y + u + 2, 3, 6 * u - 4, tile2);
        }
        Kind::Tasks => {
            for i in 0..3 {
                s.round_rect(x + 2 * u, y + (2 + 2 * i) * u, 4 * u, u + 2, 3, w);
                s.rect(x + 2 * u + 3, y + (2 + 2 * i) * u + 3, u + i * u, u - 4, tile2);
            }
        }
        Kind::Servers => {
            for i in 0..3 {
                s.round_rect(x + 2 * u, y + (1 + 2 * i) * u + 2, 4 * u, 2 * u - 4, 3, w);
                s.rect(x + 5 * u, y + (1 + 2 * i) * u + u - 1, u / 2 + 2, u / 2 + 2, 0x4ade80);
            }
        }
        Kind::Devices => {
            s.round_rect(x + 2 * u, y + 2 * u, 4 * u, 4 * u, 4, w);
            s.round_rect(x + 3 * u, y + 3 * u, 2 * u, 2 * u, 2, tile);
            for i in 0..3 {
                s.rect(x + (2 + 2 * i) * u - 2 + u / 2, y + u + 2, 3, u, w);
                s.rect(x + (2 + 2 * i) * u - 2 + u / 2, y + 6 * u, 3, u, w);
            }
        }
        Kind::Monitor => {
            for (i, hh) in [3, 5, 2, 6].iter().enumerate() {
                s.rect(x + u + 2 + i * (u + 5), y + (7 - hh) * u, u, hh * u, w);
            }
        }
        _ => {
            let letter = name.chars().next().unwrap_or('?');
            let mut tmp = [0u8; 4];
            s.text_at(letter.encode_utf8(&mut tmp), x + n / 2 - CW, y + n / 2 - 16, 2, 0x000000);
        }
    }
}

#[allow(dead_code)]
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
    let (sw, sh) = (out.screen.as_ref().map(|s| s.w).unwrap_or(1), out.screen.as_ref().map(|s| s.h).unwrap_or(1));
    let mut ui = Ui { ptr: crate::pointer::Pointers::new(sw, sh), hits: Vec::new(), queue: Vec::new(), out, cfg, m, sys: default, wall: Vec::new(), stamp: String::new(), tasks: default_tasks(), now: 0, ctx_ok: false, battery: crate::devices::battery_present(), tunnel: browser::tunnel_on(), pins: read_text(&format!("{DATA}\\pins.txt")).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect() };
    load_wallpaper(&mut ui);
    ui.out.log("OSKIT_OS");
    let pc = ui.ptr.count();
    if pc > 0 {
        // Show the pointer straight away, so it is visible before the mouse is first moved.
        let (px, py) = (ui.ptr.x, ui.ptr.y);
        ui.s().pointer = Some((px, py));
    }
    ui.out.log(&format!("OSKIT_POINTERS {pc} {}", ui.ptr.describe()));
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
                K::Row(i) if i < apps.len() => sel = i,
                K::Right => sel = (sel + 1) % apps.len(),
                K::Left => sel = (sel + apps.len() - 1) % apps.len(),
                K::Down if sel + per < apps.len() => sel += per,
                K::Up => sel = sel.saturating_sub(per),
                K::Enter => {
                    let a = apps[sel].clone();
                    run_app(&mut ui, &a, chosen, &mut users, me, &mut installed, &cat, min_pw);
                }
                K::Context => {
                    let a = apps[sel].clone();
                    let pinned = ui.pins.contains(&a.id);
                    let removable = a.store && users[me].admin;
                    let mut items = vec!["Open".to_string(), if pinned { "Unpin from taskbar".to_string() } else { "Pin to taskbar".to_string() }, "Properties".to_string()];
                    if removable {
                        items.push("Uninstall".to_string());
                    }
                    match popup(&mut ui, &a.name, &items) {
                        Some(0) => run_app(&mut ui, &a, chosen, &mut users, me, &mut installed, &cat, min_pw),
                        Some(1) => {
                            if pinned {
                                ui.pins.retain(|p| p != &a.id);
                            } else if ui.pins.len() < 8 {
                                ui.pins.push(a.id.clone());
                            } else {
                                notice(&mut ui, "Taskbar", "The taskbar holds up to 8 apps. Unpin one first.");
                            }
                            let t: String = ui.pins.iter().map(|p| format!("{p}\n")).collect();
                            write(&format!("{DATA}\\pins.txt"), t.as_bytes());
                        }
                        Some(2) => {
                            let msg = format!("{}\n\n{}\nPinned: {}", a.name, a.desc, if pinned { "yes" } else { "no" });
                            notice(&mut ui, "Properties", &msg);
                        }
                        Some(3) => {
                            if ask(&mut ui, "Uninstall", &format!("Remove {}? You can get it back from the App Store.", a.name), "Uninstall") {
                                installed.retain(|i| i != &a.id);
                                save_installed(&installed);
                            }
                        }
                        _ => {}
                    }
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
