use crate::theme::{self, card, muted, notice, ACCENT, BORDER, DANGER, MUTED, OK, WARNING};
use egui::{Color32, RichText};
use oskit_core::recipe::{ALWAYS_COMMANDS, AppKind, MenuItem, Lang, Program, BootMenu, CustomCommand, DesktopApp, DesktopLayout, KernelFile, DesktopTheme, ExtraFile, MenuEntry, OsFamily, KERNEL_COMMANDS, MEMORY_STEPS};
use oskit_core::security::{self, Level};
use oskit_core::toolchain::{self, Target};
use oskit_core::script;
use oskit_core::usb::{self, Drive};
use oskit_core::vm::{self, Session, Vm};
use oskit_core::{image_builder, Arch, Kind, Recipe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
mod extra;

#[derive(PartialEq, Clone, Copy)]
enum Step {
    Start,
    Library,
    Basics,
    Boot,
    Menu,
    Desktop,
    System,
    Code,
    Security,
    Advanced,
    Privacy,
    SecureBoot,
    Test,
    Usb,
    Share,
}

const STEPS: &[(Step, &str, &str)] = &[
    (Step::Start, "Start", "Pick a starting point"),
    (Step::Library, "My OS library", "Your saved builds: edit or delete"),
    (Step::Basics, "Basics", "Name and computer type"),
    (Step::Boot, "Boot screen", "Design what people see first"),
    (Step::Menu, "Boot menu", "Choices at start-up"),
    (Step::Desktop, "Desktop", "Design the OS desktop (GUI)"),
    (Step::System, "System", "Kernel and system settings"),
    (Step::Code, "Code", "Your own programs, any language"),
    (Step::Security, "Security", "Passwords and hardening"),
    (Step::Advanced, "Advanced", "Build options and the recipe text"),
    (Step::Privacy, "Privacy relay", "Hide your IP, pick a country"),
    (Step::SecureBoot, "Secure Boot", "Sign your OS"),
    (Step::Test, "Test", "Try it in a virtual machine"),
    (Step::Usb, "USB stick", "Make it bootable"),
    (Step::Share, "Share", "Save or share your recipe"),
];

enum Msg {
    Built(Result<PathBuf, String>),
    Step(String),
    UsbDone(Result<(), String>),
    Compiled(Result<usize, String>),
    Drives(Result<Vec<Drive>, String>),
    Tools(Result<(), String>),
    Exported(Result<String, String>),
}

pub struct App {
    tool_status: Vec<(oskit_core::tools::Tool, bool)>,
    tool_plan: Option<(Vec<oskit_core::tools::Tool>, Vec<Vec<String>>, oskit_core::tools::Manager, bool)>,
    tool_busy: bool,
    lib_delete: Option<String>,
    wallpaper_tex: Option<egui::TextureHandle>,
    export_format: oskit_core::export::Format,
    step: Step,
    recipe: Recipe,
    saved_path: Option<PathBuf>,
    work: PathBuf,
    rx: Receiver<Msg>,
    tx: std::sync::mpsc::Sender<Msg>,
    status: String,
    error: Option<String>,
    busy: Option<String>,
    image: Option<PathBuf>,
    image_recipe: Option<Recipe>,
    vm: Option<Vm>,
    session: Option<Session>,
    vm_started: Option<Instant>,
    log_text: String,
    snapshot_name: String,
    drives: Vec<Drive>,
    selected_drive: Option<usize>,
    usb_confirm: String,
    usb_progress: Option<(f32, String)>,
    logo_texture: Option<(Option<String>, egui::TextureHandle)>,
    raw_text: String,
    raw_error: Option<String>,
    pw1: String,
    pw2: String,
    pw_msg: Option<(bool, String)>,
    code_trusted: bool,
    compile_out: Option<(bool, String)>,
    x: extra::Extra,
}

fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = home.join(".oskit");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        theme::apply(&cc.egui_ctx);
        oskit_core::toolchain::refresh_path();
        let (tx, rx) = channel();
        let work = data_dir();
        let step = match std::env::var("OSKIT_STEP").as_deref() { Ok("library") => Step::Library, Ok("basics") => Step::Basics, Ok("boot") => Step::Boot, Ok("menu") => Step::Menu, Ok("desktop") => Step::Desktop, Ok("advanced") => Step::Advanced, Ok("security") => Step::Security, Ok("code") => Step::Code, Ok("system") => Step::System, Ok("test") => Step::Test, Ok("usb") => Step::Usb, Ok("share") => Step::Share, Ok("privacy") => Step::Privacy, Ok("secureboot") => Step::SecureBoot, _ => Step::Start };
        let mut recipe = Recipe::default();
        if let Ok(k) = std::env::var("OSKIT_DEMO") {
            // For screenshots and documentation: start with an own-kernel recipe.
            recipe.kind = Kind::Kernel;
            recipe.kernel.desktop = true;
            if k == "code" { recipe.kernel.custom.enabled = true; recipe.kernel.custom.lang = Lang::Osl; recipe.kernel.custom.source = oskit_core::osl::SAMPLE_BOOT.to_string(); }
        }
        App {
            step, recipe, saved_path: None, work, rx, tx,
            tool_status: oskit_core::tools::Tool::ALL.iter().map(|t| (*t, t.installed())).collect(), tool_plan: None, tool_busy: false, lib_delete: None, wallpaper_tex: None, export_format: oskit_core::export::Format::Img,
            status: String::new(), error: None, busy: None, image: None, image_recipe: None, vm: None, session: None,
            vm_started: None, log_text: String::new(), snapshot_name: "Snapshot 1".into(), drives: vec![], selected_drive: None,
            usb_confirm: String::new(), usb_progress: None, logo_texture: None, raw_text: String::new(), raw_error: None, pw1: String::new(), pw2: String::new(), pw_msg: None, code_trusted: true, compile_out: None, x: Default::default(),
        }
    }

    fn fail(&mut self, e: impl std::fmt::Display) {
        self.error = Some(format!("{e:#}"));
    }

    fn image_is_current(&self) -> bool {
        self.image.is_some() && self.image_recipe.as_ref() == Some(&self.recipe)
    }

    fn start_build(&mut self) {
        self.error = None;
        if let Err(e) = self.recipe.validate() {
            return self.fail(e);
        }
        let r = self.recipe.clone();
        let trusted = self.code_trusted || !image_builder::has_code(&r);
        let dir = self.work.join("builds").join(r.slug());
        let tx = self.tx.clone();
        self.busy = Some("Building...".into());
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<PathBuf> {
                std::fs::create_dir_all(&dir)?;
                if r.kind == Kind::Iso {
                    // Test disk for installing the ISO onto.
                    let disk = dir.join("blank.img");
                    if std::fs::metadata(&disk).ok().map(|m| m.len()) != Some(u64::from(r.vm.disk_gb) << 30) {
                        std::fs::File::create(&disk)?.set_len(u64::from(r.vm.disk_gb) << 30)?;
                    }
                    return Ok(disk);
                }
                let out = dir.join(format!("{}-{}.img", r.slug(), r.arch.name()));
                let t = tx.clone();
                image_builder::build_with(&r, &out, &move |s| {
                    let _ = t.send(Msg::Step(s.to_string()));
                }, trusted)?;
                Ok(out)
            })();
            let _ = tx.send(Msg::Built(result.map_err(|e| format!("{e:#}"))));
        });
    }

    fn start_vm(&mut self) {
        self.error = None;
        let (Some(image), r) = (self.image.clone(), self.recipe.clone()) else { return };
        let result = (|| -> anyhow::Result<()> {
            let dir = self.work.join("sessions").join(r.slug());
            let session = Session::new(&dir, &image)?;
            session.reset()?;
            let o = vm_options(&r, &dir, session_extra(&session, r.vm.extra_disk_gb));
            let vm = Vm::start(Some(&session.layer()), &dir, &o)?;
            if r.kind == Kind::Iso && r.os_family == OsFamily::Windows { vm.tap_keys("spc", 700, 20); }
            self.vm = Some(vm);
            self.session = Some(session);
            Ok(())
        })();
        match result {
            Ok(()) => { self.vm_started = Some(Instant::now()); self.log_text.clear(); }
            Err(e) => self.fail(e),
        }
    }

    fn restart_from_snapshot(&mut self, name: Option<&str>) {
        self.stop_vm();
        let Some(s) = &self.session else { return };
        let res = match name { Some(n) => s.restore_snapshot(n), None => s.reset() };
        if let Err(e) = res { return self.fail(e); }
        let r = self.recipe.clone();
        let dir = s.dir.clone();
        let o = vm_options(&r, &dir, session_extra(s, r.vm.extra_disk_gb));
        match Vm::start(Some(&s.layer()), &dir, &o) {
            Ok(v) => { self.vm = Some(v); self.vm_started = Some(Instant::now()); }
            Err(e) => self.fail(e),
        }
    }

    fn stop_vm(&mut self) {
        if let Some(mut v) = self.vm.take() {
            v.stop();
        }
    }

    fn pick_file(&mut self, name: &str, ext: &[&str]) -> Option<PathBuf> {
        rfd::FileDialog::new().add_filter(name, ext).pick_file()
    }

    fn load_recipe(&mut self, path: &Path, import: bool) {
        match if import { Recipe::import(path) } else { Recipe::load(path) } {
            Ok(r) => {
                self.code_trusted = !image_builder::has_code(&r);
                self.recipe = r;
                self.saved_path = if import { None } else { Some(path.to_path_buf()) };
                self.image = None;
                self.error = None;
                self.step = Step::Basics;
            }
            Err(e) => self.fail(e),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Step(s) => self.busy = Some(format!("{s}...")),
                Msg::Built(Ok(p)) => { self.busy = None; let _ = self.library_save(); self.image = Some(p); self.image_recipe = Some(self.recipe.clone()); self.status = "Ready.".into(); }
                Msg::Built(Err(e)) => { self.busy = None; self.error = Some(e); }
                Msg::Compiled(r) => {
                    self.busy = None;
                    self.compile_out = Some(match r { Ok(n) => (true, format!("The program was built ({n} bytes).")), Err(e) => (false, e) });
                }
                Msg::UsbDone(r) => {
                    self.usb_progress = None; self.busy = None;
                    match r { Ok(()) => self.status = "Done! Your USB stick is ready. Remove it safely, then boot a computer from it.".into(), Err(e) => self.error = Some(e) }
                }
                Msg::Exported(r) => { self.busy = None; match r { Ok(p) => self.status = format!("Saved {p}"), Err(e) => self.error = Some(e) } }
                Msg::Tools(r) => {
                    self.tool_busy = false;
                    self.tool_status = oskit_core::tools::Tool::ALL.iter().map(|t| (*t, t.installed())).collect();
                    match r {
                        Ok(()) => self.status = "Done.".into(),
                        Err(e) => self.error = Some(e),
                    }
                }
                Msg::Drives(r) => { self.busy = None; match r { Ok(d) => { self.drives = d; self.selected_drive = None; } Err(e) => self.error = Some(e) } }
            }
        }
        if let Some(v) = self.vm.as_mut() {
            if let Ok(t) = std::fs::read(&v.log) { self.log_text = String::from_utf8_lossy(&t).replace('\r', "").replace("\x1b", ""); }
            if !v.is_running() {
                let err = v.error_text();
                let failed = v.failed();
                self.vm = None;
                if !err.trim().is_empty() && failed { self.error = Some(format!("The virtual machine stopped: {}", err.trim())); }
                else { self.status = "The virtual machine was closed.".into(); }
            }
        }
        if self.busy.is_some() || self.vm.is_some() || self.usb_progress.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
}

const SCRIPT_EXAMPLE: &str = "// Type: sum 5\nlet total = 0\nfor i in 1..arg(1) + 1 {\n    total += i\n}\nprint \"The sum of 1 to\", arg(1), \"is\", total\n";

const SCRIPT_HELP: &str = "let x = 5             make or change a number
x += 1                add to it (also -=)
print \"Hi\", x        show text and numbers (write = without a new line)
if x > 3 { ... } else { ... }
while x < 10 { ... }     for i in 1..10 { ... }
break  continue  stop
arg(1) arg(2)         words typed after the command, as numbers; arg(0) = how many
args                  inside print: the words as typed
ask(\"Number? \")      ask for a number
mem()  now()  rand(10)   memory in MiB, seconds since midnight, a random number
run \"sysinfo\"        run another command
color \"00ff00\"       change the text colour
clear   wait 2        clear the screen, wait seconds
+ - * / %  == != < <= > >=  && ||  !
Ctrl+C stops a running script.";

fn base64_len(b64: &str) -> Result<usize, String> {
    oskit_core::recipe::b64_decode(b64).map(|b| b.len()).map_err(|e| format!("The file is damaged: {e}"))
}

/// Language picker, code editor and compiler status. Returns true when "Check build" is pressed.
fn code_box(ui: &mut egui::Ui, id: String, lang: &mut Lang, source: &mut String, binary: &mut String, target: Target, arch: Arch) -> bool {
    let mut check = false;
    let before = *lang;
    ui.horizontal(|ui| {
        ui.label("Language:");
        egui::ComboBox::from_id_salt(("lang", id.clone())).selected_text(lang.label()).show_ui(ui, |ui| {
            for l in Lang::ALL { if l.supports(target) { ui.selectable_value(lang, l, l.label()); } }
        });
        if *lang != Lang::Prebuilt {
            if toolchain::available(*lang, target, arch) { theme::chip(ui, "Compiler found", OK); } else { theme::chip(ui, "Compiler not found", WARNING); }
        }
    });
    if *lang != before && *lang != Lang::Prebuilt && (source.trim().is_empty() || source == toolchain::starter(before, target)) {
        *source = toolchain::starter(*lang, target).to_string();
    }
    if *lang == Lang::Prebuilt {
        ui.horizontal(|ui| {
            let size = oskit_core::recipe::b64_decode(binary).map(|b| b.len()).unwrap_or(0);
            ui.label(if size == 0 { "No file chosen".to_string() } else { format!("File chosen ({size} bytes)") });
            if ui.button("Choose file...").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_file() {
                    match std::fs::metadata(&p) {
                        Ok(m) if m.len() as usize <= toolchain::MAX_BINARY => if let Ok(bytes) = std::fs::read(&p) { *binary = oskit_core::recipe::b64_encode(&bytes); },
                        _ => {}
                    }
                }
            }
        });
        muted(ui, match target { Target::Linux => "A static Linux program for the chosen computer type.", Target::Uefi => "A UEFI program (.efi) for the chosen computer type." });
    } else {
        if !toolchain::available(*lang, target, arch) { muted(ui, toolchain::install_hint(*lang, target)); }
        ui.add(egui::TextEdit::multiline(source).code_editor().desired_rows(12).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("Check build").clicked() { check = true; }
            if ui.button("Use starter code").clicked() { *source = toolchain::starter(*lang, target).to_string(); }
            if ui.button("Upload code from a file...").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_file() {
                    if let Ok(t) = std::fs::read_to_string(&p) {
                        if t.len() <= 200_000 { *source = t.replace("\r\n", "\n"); }
                    }
                }
            }
        });
        if *lang == Lang::Osl { osl_tools(ui, &id, source, target); }
    }
    check
}

/// A small picture of the desktop, drawn like the kernel draws it.
fn desktop_preview(ui: &mut egui::Ui, t: &DesktopTheme, apps: &[DesktopApp], title: &str) {
    use egui::{pos2, vec2, Align2, FontId, Rect};
    let w = ui.available_width().min(640.0);
    let tall = t.layout == DesktopLayout::Mobile;
    let (rect, _) = ui.allocate_exact_size(vec2(if tall { w.min(420.0) } else { w }, if tall { w.min(420.0) * 0.6 } else { w * 0.56 }), egui::Sense::hover());
    let w = rect.width();
    let p = ui.painter_at(rect);
    let sc = w / 1280.0;
    let r = [0.0, 8.0, 16.0][t.corners.min(2) as usize] * sc;
    let (text, accent, bar, win) = (rgb(t.text), rgb(t.accent), rgb(t.taskbar), rgb(t.window));
    let (a, b) = (rgb(t.wallpaper), rgb(t.wallpaper2));
    // Wallpaper
    if t.gradient {
        let n = 40;
        for i in 0..n {
            let f = i as f32 / n as f32;
            let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f) as u8;
            let c = Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()));
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), rect.top() + rect.height() * f), vec2(w, rect.height() / n as f32 + 1.0)), 0.0, c);
        }
    } else {
        p.rect_filled(rect, 0.0, a);
    }
    let font = FontId::monospace((16.0 * sc).max(7.0));
    let label = if t.label.trim().is_empty() { title } else { t.label.as_str() };
    let mut names: Vec<String> = Vec::new();
    if t.terminal { names.push("Terminal".into()); }
    if t.system_info { names.push("System info".into()); }
    if t.about { names.push("About".into()); }
    names.extend(apps.iter().map(|a| a.name.clone()));
    let tray = if t.tray { "1024 MiB   x86_64   12:34" } else { "12:34" };
    let clock = if t.clock { tray } else if t.tray { "1024 MiB   x86_64" } else { "" };
    let (iw, ih, gap) = match t.icon_size { 1 => (130.0, 90.0, 18.0), 3 => (210.0, 150.0, 28.0), _ => (170.0, 120.0, 24.0) };
    let letter_icon = |p: &egui::Painter, c: egui::Pos2, size: f32, name: &str| {
        let sq = Rect::from_center_size(c, vec2(size, size));
        p.rect_filled(sq, (r * 0.6).min(size / 3.0), accent);
        p.text(sq.center(), Align2::CENTER_CENTER, name.chars().next().unwrap_or('?'), FontId::monospace(size * 0.55), Color32::BLACK);
    };
    // Where windows may appear.
    let mut area = rect;
    match t.layout {
        DesktopLayout::Taskbar => {
            let bh = rect.height() * 0.09;
            let by = if t.taskbar_top { rect.top() } else { rect.bottom() - bh };
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), by), vec2(w, bh)), 0.0, bar);
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), if t.taskbar_top { by + bh - 1.5 } else { by }), vec2(w, 1.5)), 0.0, accent);
            p.text(pos2(rect.left() + 12.0 * sc, by + bh / 2.0), Align2::LEFT_CENTER, label, font.clone(), text);
            p.text(pos2(rect.right() - 12.0 * sc, by + bh / 2.0), Align2::RIGHT_CENTER, clock, font.clone(), text);
            if t.hint { p.text(pos2(rect.center().x, by + bh / 2.0), Align2::CENTER_CENTER, "Arrows: move   Enter: open", font.clone(), Color32::from_rgb(139, 150, 171)); }
            let top = rect.top() + if t.taskbar_top { bh } else { 0.0 };
            let cols = (((1280.0 - 2.0 * gap) / (iw + gap)) as usize).max(1);
            for (i, n) in names.iter().enumerate() {
                let (x, y) = (gap + (i % cols) as f32 * (iw + gap), gap + (i / cols) as f32 * (ih + gap));
                if y + ih > (rect.height() - bh) / sc { break; }
                let cell = Rect::from_min_size(pos2(rect.left() + x * sc, top + y * sc), vec2(iw * sc, ih * sc));
                if i == 0 { p.rect_filled(cell.expand(4.0 * sc), r, accent); }
                p.rect_filled(cell, r, Color32::from_black_alpha(90));
                letter_icon(&p, pos2(cell.center().x, cell.top() + 12.0 * sc + ih * sc / 4.0), ih * sc / 2.0, n);
                p.text(pos2(cell.center().x, cell.bottom() - 14.0 * sc), Align2::CENTER_CENTER, n, font.clone(), text);
            }
            area = Rect::from_min_size(pos2(rect.left(), top), vec2(w, rect.height() - bh));
        }
        DesktopLayout::Dock => {
            let bh = rect.height() * 0.06;
            p.rect_filled(Rect::from_min_size(rect.min, vec2(w, bh)), 0.0, Color32::from_black_alpha(120));
            p.text(pos2(rect.left() + 12.0 * sc, rect.top() + bh / 2.0), Align2::LEFT_CENTER, label, font.clone(), text);
            p.text(pos2(rect.right() - 12.0 * sc, rect.top() + bh / 2.0), Align2::RIGHT_CENTER, clock, font.clone(), text);
            let size = [48.0, 64.0, 80.0][(t.icon_size.clamp(1, 3) - 1) as usize] * sc;
            let pad = 14.0 * sc;
            let total = names.len() as f32 * (size + pad) + pad;
            let dock = Rect::from_min_size(pos2(rect.center().x - total / 2.0, rect.bottom() - size - 2.0 * pad - 8.0 * sc), vec2(total, size + 2.0 * pad));
            p.rect_filled(dock, r + 6.0 * sc, bar);
            for (i, n) in names.iter().enumerate() {
                let lift = if i == 0 { 10.0 * sc } else { 0.0 };
                letter_icon(&p, pos2(dock.left() + pad + size / 2.0 + i as f32 * (size + pad), dock.top() + pad + size / 2.0 - lift), size, n);
            }
            area = Rect::from_min_max(pos2(rect.left(), rect.top() + bh), pos2(rect.right(), dock.top()));
        }
        DesktopLayout::Sidebar => {
            let sw = 220.0 * sc;
            p.rect_filled(Rect::from_min_size(rect.min, vec2(sw, rect.height())), 0.0, bar);
            p.rect_filled(Rect::from_min_size(rect.min + vec2(sw - 2.0, 0.0), vec2(2.0, rect.height())), 0.0, accent);
            p.text(rect.min + vec2(20.0 * sc, 20.0 * sc), Align2::LEFT_TOP, label, font.clone(), accent);
            for (i, n) in names.iter().enumerate() {
                let y = rect.top() + (64.0 + i as f32 * 44.0) * sc;
                if y + 40.0 * sc > rect.bottom() - 60.0 * sc { break; }
                if i == 0 { p.rect_filled(Rect::from_min_size(pos2(rect.left() + 10.0 * sc, y), vec2(sw - 24.0 * sc, 36.0 * sc)), r.min(10.0 * sc), accent); }
                p.text(pos2(rect.left() + 24.0 * sc, y + 18.0 * sc), Align2::LEFT_CENTER, n, font.clone(), if i == 0 { Color32::BLACK } else { text });
            }
            if t.clock { p.text(pos2(rect.left() + 20.0 * sc, rect.bottom() - 40.0 * sc), Align2::LEFT_CENTER, "12:34", FontId::monospace(32.0 * sc), text); }
            if t.clock { p.text(pos2(rect.left() + sw + (w - sw) / 2.0, rect.center().y - 40.0 * sc), Align2::CENTER_CENTER, "12:34", FontId::monospace(96.0 * sc), text); }
            area = Rect::from_min_max(pos2(rect.left() + sw, rect.top()), rect.max);
        }
        DesktopLayout::Mobile => {
            let sb = rect.height() * 0.07;
            p.rect_filled(Rect::from_min_size(rect.min, vec2(w, sb)), 0.0, Color32::from_black_alpha(100));
            p.text(rect.min + vec2(12.0 * sc, sb / 2.0), Align2::LEFT_CENTER, if t.clock { "12:34" } else { "" }, font.clone(), text);
            if t.tray { p.text(pos2(rect.right() - 12.0 * sc, rect.top() + sb / 2.0), Align2::RIGHT_CENTER, "1024 MiB   x86_64", font.clone(), text); }
            let nb = rect.height() * 0.09;
            p.rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - nb), rect.max), 0.0, Color32::from_black_alpha(130));
            let cy = rect.bottom() - nb / 2.0;
            p.circle_filled(pos2(rect.center().x, cy), 9.0 * sc, text);
            p.text(pos2(rect.center().x - 120.0 * sc, cy), Align2::CENTER_CENTER, "<", font.clone(), text);
            p.rect_filled(Rect::from_center_size(pos2(rect.center().x + 120.0 * sc, cy), vec2(16.0 * sc, 16.0 * sc)), 3.0 * sc, text);
            let cols = (((1280.0 - 2.0 * gap) / (iw + gap)) as usize).max(1);
            for (i, n) in names.iter().enumerate() {
                let (x, y) = (gap + (i % cols) as f32 * (iw + gap), 36.0 + gap + (i / cols) as f32 * (ih + gap));
                if y + ih > (rect.height() - nb) / sc { break; }
                let cell = Rect::from_min_size(pos2(rect.left() + x * sc, rect.top() + y * sc), vec2(iw * sc, ih * sc));
                if i == 0 { p.rect_filled(cell.expand(6.0 * sc), r, Color32::from_white_alpha(35)); }
                letter_icon(&p, pos2(cell.center().x, cell.top() + 4.0 * sc + ih * sc * 0.3), ih * sc * 0.6, n);
                p.text(pos2(cell.center().x, cell.bottom() - 14.0 * sc), Align2::CENTER_CENTER, n, font.clone(), text);
            }
            area = Rect::from_min_max(pos2(rect.left(), rect.top() + sb), pos2(rect.right(), rect.bottom() - nb));
        }
    }
    // A sample window
    if t.layout != DesktopLayout::Mobile {
        let win_rect = Rect::from_center_size(area.center(), vec2(area.width() * 0.5, area.height() * 0.45));
        p.rect_filled(win_rect.translate(vec2(5.0 * sc, 6.0 * sc)), r, Color32::from_black_alpha(110));
        p.rect_filled(win_rect, r, win);
        let head = Rect::from_min_size(win_rect.min, vec2(win_rect.width(), 30.0 * sc));
        p.rect_filled(head, r, Color32::from_white_alpha(18));
        if t.controls_left {
            for (i, c) in [Color32::from_rgb(255, 95, 87), Color32::from_rgb(254, 188, 46), Color32::from_rgb(40, 200, 64)].iter().enumerate() {
                p.circle_filled(head.left_center() + vec2((16.0 + i as f32 * 20.0) * sc, 0.0), 6.0 * sc, *c);
            }
            p.text(head.center(), Align2::CENTER_CENTER, "Window", font.clone(), text);
        } else {
            p.text(head.left_center() + vec2(12.0 * sc, 0.0), Align2::LEFT_CENTER, "Window", font.clone(), text);
            p.text(head.right_center() - vec2(12.0 * sc, 0.0), Align2::RIGHT_CENTER, "_  []  x", font.clone(), text);
        }
        p.rect_filled(Rect::from_min_size(head.left_bottom(), vec2(win_rect.width(), 1.0)), 0.0, accent);
    }
}

/// Live check, "show the generated code" and the reference for the OSKit language.
fn osl_tools(ui: &mut egui::Ui, id: &str, source: &str, target: Target) {
    use oskit_core::osl;
    let program = osl::parse(source);
    match &program {
        Ok(_) => { theme::chip(ui, "Code OK", OK); }
        Err(e) => { ui.label(RichText::new(e).color(DANGER)); }
    }
    ui.collapsing("Show it as C, C++, Rust, Go or Zig", |ui| {
        let key = egui::Id::new(("osl-lang", id));
        let options: &[Lang] = toolchain::osl_backends(target);
        let mut pick: Lang = ui.data_mut(|d| d.get_temp(key)).unwrap_or(options[0]);
        if !options.contains(&pick) { pick = options[0]; }
        ui.horizontal(|ui| {
            for l in options { ui.selectable_value(&mut pick, *l, l.label()); }
        });
        ui.data_mut(|d| d.insert_temp(key, pick));
        let flavor = if target == Target::Uefi { osl::Flavor::Uefi } else { osl::Flavor::Hosted };
        match &program {
            Ok(p) => match osl::generate(p, pick, flavor) {
                Ok(code) => {
                    if ui.button("Copy this code").clicked() { ui.ctx().copy_text(code.clone()); }
                    ui.add(egui::TextEdit::multiline(&mut code.as_str()).code_editor().desired_rows(10).desired_width(f32::INFINITY));
                }
                Err(e) => { ui.label(RichText::new(e).color(WARNING)); }
            },
            Err(_) => { muted(ui, "Fix the problem above to see the generated code."); }
        }
    });
    ui.collapsing("OSKit language reference", |ui| {
        ui.label(RichText::new(osl::REFERENCE).monospace().size(13.0));
        muted(ui, "The full guide is in docs/LANGUAGE.md.");
    });
}

fn rgb(c: [u8; 3]) -> Color32 { Color32::from_rgb(c[0], c[1], c[2]) }

fn colour(ui: &mut egui::Ui, label: &str, c: &mut [u8; 3]) {
    ui.horizontal(|ui| { ui.label(label); ui.color_edit_button_srgb(c); });
}

fn session_extra(s: &Session, gb: u32) -> Option<PathBuf> {
    s.extra_disk(gb).ok().flatten()
}

fn vm_options(r: &Recipe, dir: &Path, extra: Option<PathBuf>) -> vm::Options {
    let mut o = vm::Options::new(r.arch, r.vm.memory_mb, r.vm.cpus, dir.join("serial.log"));
    o.cdrom = if r.kind == Kind::Iso { r.iso.clone() } else { None };
    o.network = r.vm.network;
    o.acceleration = r.vm.acceleration;
    o.extra_disk = extra;
    // Graphical systems need a pointer; Windows and similar need devices they already know.
    o.pointer = r.kind == Kind::Iso;
    o.compat = r.kind == Kind::Iso && r.os_family.compatible_devices();
    o
}

fn mem_label(mb: u32) -> String {
    if mb >= 1024 && mb % 1024 == 0 { format!("{} GB", mb / 1024) } else if mb >= 1024 { format!("{:.1} GB", mb as f32 / 1024.0) } else { format!("{mb} MB") }
}

const ZONES: &[(&str, &str)] = &[
    ("UTC", "UTC"), ("EST5EDT", "US Eastern"), ("CST6CDT", "US Central"), ("MST7MDT", "US Mountain"), ("PST8PDT", "US Pacific"),
    ("GMT0BST", "United Kingdom"), ("CET-1CEST", "Central Europe"), ("EET-2EEST", "Eastern Europe"),
    ("IST-5:30", "India"), ("JST-9", "Japan"), ("AEST-10AEDT", "Australia East"),
];

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        egui::Panel::left("steps").exact_size(236.0).frame(egui::Frame::new().fill(theme::SIDEBAR).inner_margin(egui::Margin::same(14))).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 10.0, theme::ACCENT_DARK);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "O", egui::FontId::proportional(22.0), Color32::WHITE);
                ui.vertical(|ui| {
                    ui.add_space(-2.0);
                    ui.label(RichText::new("OSKit").size(22.0).strong());
                    ui.label(RichText::new("OS builder").size(12.5).color(MUTED));
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                for (n, (s, name, hint)) in STEPS.iter().enumerate() {
                    match n { 0 => theme::section_label(ui, "START"), 3 => theme::section_label(ui, "DESIGN"), 6 => theme::section_label(ui, "SYSTEM"), 12 => theme::section_label(ui, "TEST AND SHIP"), _ => {} }
                    let sel = self.step == *s;
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
                    let p = ui.painter();
                    if sel { p.rect_filled(rect, 10.0, Color32::from_rgb(28, 42, 72)); p.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 8.0), egui::vec2(3.0, 20.0)), 2.0, ACCENT); }
                    else if resp.hovered() { p.rect_filled(rect, 10.0, Color32::from_rgb(23, 31, 49)); }
                    let c = egui::pos2(rect.left() + 24.0, rect.center().y);
                    p.circle_filled(c, 11.0, if sel { ACCENT } else { Color32::from_rgb(34, 44, 66) });
                    p.text(c, egui::Align2::CENTER_CENTER, (n + 1).to_string(), egui::FontId::proportional(12.5), if sel { Color32::BLACK } else { MUTED });
                    p.text(egui::pos2(rect.left() + 44.0, rect.center().y), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(15.5), if sel { Color32::WHITE } else { theme::TEXT });
                    if resp.on_hover_text(*hint).clicked() { self.step = *s; }
                }
            });
        });
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(theme::SIDEBAR).inner_margin(egui::Margin::symmetric(16, 8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(b) = &self.busy { ui.spinner(); ui.label(b); }
                else if let Some((f, s)) = &self.usb_progress { ui.add(egui::ProgressBar::new(*f).text(s.as_str()).desired_width(300.0)); }
                else if self.status.is_empty() { ui.label(RichText::new("Ready").color(MUTED)); }
                else { ui.label(RichText::new(&self.status).color(MUTED)); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{}  ·  {}  ·  v{}", self.recipe.name, self.recipe.arch.label(), env!("CARGO_PKG_VERSION"))).color(MUTED).small());
                });
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(30, 14))).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let w = (ui.available_width() - 18.0).clamp(300.0, 900.0);
                ui.set_max_width(w);
                ui.set_min_width(w);
                if let Some(e) = self.error.clone() {
                    let mut dismiss = false;
                    egui::Frame::new().fill(DANGER.gamma_multiply(0.18)).stroke(egui::Stroke::new(1.0, DANGER)).corner_radius(8.0).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(&e).color(Color32::WHITE));
                        if ui.button("Dismiss").clicked() { dismiss = true; }
                    });
                    if dismiss { self.error = None; }
                }
                match self.step {
                    Step::Start => self.page_start(ui),
                    Step::Library => self.page_library(ui),
                    Step::Basics => self.page_basics(ui),
                    Step::Boot => self.page_boot(ui),
                    Step::Menu => self.page_menu(ui),
                    Step::Desktop => self.page_desktop(ui),
                    Step::System => self.page_system(ui),
                    Step::Code => self.page_code(ui),
                    Step::Security => self.page_security(ui),
                    Step::Advanced => self.page_advanced(ui),
                    Step::Privacy => self.page_privacy(ui),
                    Step::SecureBoot => self.page_secureboot(ui),
                    Step::Test => self.page_test(ui),
                    Step::Usb => self.page_usb(ui),
                    Step::Share => self.page_share(ui),
                }
                ui.add_space(30.0);
            });
        });
    }
}

fn heading(ui: &mut egui::Ui, title: &str, sub: &str) { theme::page_title(ui, title, sub); }

impl App {
    fn next(&mut self, ui: &mut egui::Ui, to: Step, label: &str) {
        ui.add_space(10.0);
        if ui.add(theme::primary(label)).clicked() { self.step = to; }
    }

    fn library_dir(&self) -> PathBuf {
        let d = self.work.join("library");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    /// Keeps the current recipe in the library (one entry per name).
    fn library_save(&mut self) -> anyhow::Result<PathBuf> {
        let p = self.library_dir().join(format!("{}.oskit", self.recipe.slug()));
        self.recipe.save(&p)?;
        self.saved_path = Some(p.clone());
        Ok(p)
    }

    fn page_library(&mut self, ui: &mut egui::Ui) {
        heading(ui, "My OS library", "Every system you build is kept here. Open one to keep editing it, copy it, or delete it.");
        let dir = self.library_dir();
        let mut entries: Vec<(PathBuf, Recipe, std::time::SystemTime)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "oskit"))
            .filter_map(|e| { let r = Recipe::load(&e.path()).ok()?; let t = e.metadata().ok()?.modified().ok()?; Some((e.path(), r, t)) })
            .collect();
        entries.sort_by(|a, b| b.2.cmp(&a.2));
        if ui.add(theme::primary("Save what I am editing to the library")).clicked() {
            match self.library_save() { Ok(_) => self.status = format!("Saved \"{}\" to the library.", self.recipe.name), Err(e) => self.fail(e) }
        }
        ui.add_space(8.0);
        if entries.is_empty() { muted(ui, "Nothing here yet. Systems appear here when you build them, or when you save them with the button above."); }
        let mut open = None; let mut copy = None; let mut delete = None;
        for (path, r, t) in &entries {
            card(ui, &r.name, "", |ui| {
                let age = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
                let when = if age < 90 { "just now".to_string() } else if age < 5400 { format!("{} minutes ago", age / 60) } else if age < 172_800 { format!("{} hours ago", age / 3600) } else { format!("{} days ago", age / 86400) };
                let built = self.work.join("builds").join(r.slug()).is_dir();
                ui.label(RichText::new(format!("{}  ·  {}  ·  saved {}  ·  {}", match r.kind { Kind::Kernel => if r.kernel.desktop_theme.full_os && r.kernel.desktop { "Full operating system" } else { "Own kernel" }, Kind::Linux => "Linux", Kind::Iso => "Existing OS" }, r.arch.label(), when, if built { "built" } else { "not built yet" })).color(MUTED));
                ui.horizontal(|ui| {
                    if ui.add(theme::primary("Open and edit")).clicked() { open = Some(path.clone()); }
                    if ui.button("Make a copy").clicked() { copy = Some(path.clone()); }
                    if self.lib_delete.as_deref() == path.to_str() {
                        if ui.add(egui::Button::new(RichText::new("Yes, delete it").color(Color32::WHITE)).fill(DANGER)).clicked() { delete = Some((path.clone(), r.slug())); }
                        if ui.button("Keep it").clicked() { self.lib_delete = None; }
                    } else if ui.button("Delete").clicked() { self.lib_delete = path.to_str().map(String::from); }
                });
            });
        }
        if let Some(p) = open { self.load_recipe(&p, false); }
        if let Some(p) = copy {
            if let Ok(mut r) = Recipe::load(&p) {
                r.name = format!("{} copy", r.name.chars().take(40).collect::<String>());
                let q = dir.join(format!("{}.oskit", r.slug()));
                match r.save(&q) { Ok(()) => self.status = format!("Made \"{}\".", r.name), Err(e) => self.fail(e) }
            }
        }
        if let Some((p, slug)) = delete {
            self.lib_delete = None;
            let builds = self.work.join("builds").join(&slug);
            let _ = std::fs::remove_file(&p);
            if builds.is_dir() && builds.starts_with(&self.work) { let _ = std::fs::remove_dir_all(&builds); }
            self.status = "Deleted.".into();
        }
    }

    fn page_start(&mut self, ui: &mut egui::Ui) {
        heading(ui, "What do you want to make?", "Pick a starting point. You can change everything afterwards.");
        for (name, desc, r) in Recipe::templates() {
            let mut picked = false;
            egui::Frame::new().fill(theme::CARD).stroke(egui::Stroke::new(1.0, BORDER)).corner_radius(10.0).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if ui.add_sized([200.0, 40.0], theme::primary(name)).clicked() { picked = true; }
                    ui.label(RichText::new(desc).color(MUTED));
                });
            });
            if picked {
                self.code_trusted = true; self.recipe = r.clone(); self.saved_path = None; self.image = None; self.error = None; self.step = Step::Basics;
            }
        }
        ui.add_space(8.0);
        card(ui, "Tools OSKit uses", "QEMU runs your system in a virtual machine; the compilers turn your own code into programs. OSKit can install what is missing with your computer's package manager, after you approve the exact commands.", |ui| {
            use oskit_core::tools::{self, Tool};
            let manager = tools::manager();
            for (tool, ok) in self.tool_status.clone() {
                ui.horizontal(|ui| {
                    theme::chip(ui, if ok { "Installed" } else { "Missing" }, if ok { OK } else { WARNING });
                    ui.label(RichText::new(tool.name()).strong());
                    ui.label(RichText::new(tool.used_for()).color(MUTED));
                    if !ok && !self.tool_busy {
                        match manager {
                            Some(m) => {
                                let cmds = tools::commands(tool, m);
                                if cmds.is_empty() { ui.label(RichText::new("install it from its website").color(MUTED)); }
                                else if ui.button("Install").clicked() { self.tool_plan = Some((vec![tool], cmds, m, false)); }
                            }
                            None => { ui.label(RichText::new("no package manager found").color(MUTED)); }
                        }
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let missing: Vec<Tool> = self.tool_status.iter().filter(|(_, ok)| !ok).map(|(t, _)| *t).collect();
                if let (Some(m), false) = (manager, missing.is_empty()) {
                    if ui.add_enabled(!self.tool_busy, theme::primary("Install everything that is missing")).clicked() {
                        let all: Vec<Vec<String>> = missing.iter().flat_map(|t| tools::commands(*t, m)).collect();
                        if !all.is_empty() { self.tool_plan = Some((missing.clone(), all, m, false)); }
                    }
                }
                if ui.button("Check again").clicked() { self.tool_status = Tool::ALL.iter().map(|t| (*t, t.installed())).collect(); }
                let recorded = tools::recorded();
                if let (Some(m), false) = (manager, recorded.is_empty()) {
                    if ui.add_enabled(!self.tool_busy, egui::Button::new("Remove the tools OSKit installed")).clicked() {
                        let cmds: Vec<Vec<String>> = recorded.iter().flat_map(|t| tools::removal_commands(*t, m)).collect();
                        self.tool_plan = Some((recorded, cmds, m, true));
                    }
                }
                if self.tool_busy { ui.spinner(); ui.label("Working... this can take several minutes."); }
            });
            if let Some((list, cmds, m, remove)) = self.tool_plan.clone() {
                ui.separator();
                ui.label(RichText::new(format!("These commands will be run with {}:", m.label())).strong());
                ui.add(egui::TextEdit::multiline(&mut tools::describe(&cmds, m).as_str()).code_editor().desired_rows(cmds.len().clamp(2, 8)).desired_width(f32::INFINITY));
                muted(ui, if remove { "Only programs that OSKit itself installed are removed. Linux asks for your password in its own window: OSKit never sees it." } else { "They download programs from the internet. Windows and macOS may ask for permission, and Linux asks for your password in its own window: OSKit never sees it." });
                ui.horizontal(|ui| {
                    if ui.add(theme::primary("Run these commands")).clicked() {
                        self.tool_plan = None; self.tool_busy = true; self.error = None;
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let r = if remove {
                                let failed = tools::remove_recorded(m, &|_| {});
                                if failed.is_empty() { Ok(()) } else { Err(format!("Could not remove everything:\n{}", failed.join("\n"))) }
                            } else { tools::install(&list, m, &|_| {}).map_err(|e| format!("{e:#}")) };
                            let _ = tx.send(Msg::Tools(r));
                        });
                    }
                    if ui.button("Cancel").clicked() { self.tool_plan = None; }
                });
            }
        });
        card(ui, "Already have a recipe?", "A recipe is a small file holding every choice.", |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open my saved recipe...").clicked() {
                    if let Some(p) = self.pick_file("OSKit recipe", &["oskit", "toml"]) { self.load_recipe(&p, false); }
                }
                if ui.button("Import a recipe someone shared...").clicked() {
                    if let Some(p) = self.pick_file("OSKit recipe", &["oskit", "toml"]) { self.load_recipe(&p, true); }
                }
            });
            muted(ui, "Only open recipes from people you trust: a recipe can contain start-up scripts, extra files and commands.");
        });
    }

    fn page_basics(&mut self, ui: &mut egui::Ui) {
        heading(ui, "The basics", "What is it called, and what kind of computer is it for?");
        card(ui, "Name", "", |ui| { ui.add(egui::TextEdit::singleline(&mut self.recipe.name).desired_width(340.0)); });
        card(ui, "Kind of system", "", |ui| {
            ui.radio_value(&mut self.recipe.kind, Kind::Linux, "Linux-based: real programs and commands, many computers");
            ui.radio_value(&mut self.recipe.kind, Kind::Kernel, "Own kernel: small and simple, with your own code in any language");
            ui.radio_value(&mut self.recipe.kind, Kind::Iso, "Existing OS: Windows, Linux, Android, macOS (Apple hardware only) or another, from its installer file");
        });
        if self.recipe.kind == Kind::Iso {
            card(ui, "Which operating system?", "Use the system's own installer. OSKit does not include or download any of them.", |ui| {
                let before = self.recipe.os_family;
                for f in OsFamily::ALL { ui.radio_value(&mut self.recipe.os_family, f, f.label()); }
                if before != self.recipe.os_family {
                    let (m, c, d) = self.recipe.os_family.suggested();
                    self.recipe.vm.memory_mb = m; self.recipe.vm.cpus = c; self.recipe.vm.disk_gb = d;
                }
                muted(ui, self.recipe.os_family.advice());
                if self.recipe.os_family == OsFamily::Macos {
                    notice(ui, WARNING, "macOS may only run on Apple hardware. OSKit cannot provide or set up macOS for you.");
                }
                ui.horizontal(|ui| {
                    ui.label(self.recipe.iso.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No installer file chosen".into()));
                    if ui.button("Choose installer (ISO) file...").clicked() { self.recipe.iso = self.pick_file("Disc image", &["iso", "img"]); }
                });
                ui.horizontal(|ui| {
                    ui.label("Virtual disk size:");
                    ui.add(egui::DragValue::new(&mut self.recipe.vm.disk_gb).range(1..=2048).suffix(" GB"));
                    muted(ui, "Suggested values were applied for this system.");
                });
            });
        }
        card(ui, "Which computers should it run on?", "", |ui| {
            for a in [Arch::X86_64, Arch::Aarch64] {
                ui.radio_value(&mut self.recipe.arch, a, a.label());
            }
            if self.recipe.arch == Arch::Aarch64 && self.recipe.kind == Kind::Kernel { self.recipe.kernel.standalone = false; }
            if self.recipe.arch != host_arch() && cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
                muted(ui, "This differs from your computer, so the test machine will be slower (it has to imitate the other chip).");
            }
        });
        self.next(ui, if self.recipe.kind == Kind::Iso { Step::Test } else { Step::Boot }, "Next: boot screen  >");
    }

    fn page_boot(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Boot screen designer", "This is what appears when the computer starts.");
        let (mut choose_logo, mut remove_logo) = (false, false);
        ui.columns(2, |cols| {
            let b = &mut self.recipe.boot;
            let ui = &mut cols[0];
            card(ui, "Text", "", |ui| {
                ui.horizontal(|ui| { ui.label("Title:"); ui.text_edit_singleline(&mut b.title); });
                ui.horizontal(|ui| { ui.label("Subtitle:"); ui.text_edit_singleline(&mut b.subtitle); });
                ui.horizontal(|ui| { ui.label("Footer:"); ui.text_edit_singleline(&mut b.footer); });
                ui.horizontal(|ui| { ui.label("Title size:"); ui.add(egui::Slider::new(&mut b.title_scale, 1..=5)); });
            });
            card(ui, "Colours", "", |ui| {
                colour(ui, "Background:", &mut b.background);
                theme::switch(ui, &mut b.gradient, "Fade to a second colour");
                if b.gradient { colour(ui, "Bottom colour:", &mut b.background2); }
                colour(ui, "Text:", &mut b.text);
                colour(ui, "Accent:", &mut b.accent);
            });
            card(ui, "Behaviour", "", |ui| {
                ui.horizontal(|ui| { ui.label("Show for"); ui.add(egui::Slider::new(&mut b.seconds, 0..=10).suffix(" s")); });
                ui.horizontal(|ui| {
                    ui.label("Progress:");
                    for (v, l) in [("bar", "Bar"), ("dots", "Dots"), ("none", "None")] { ui.radio_value(&mut b.progress, v.to_string(), l); }
                });
                ui.horizontal(|ui| {
                    if ui.button("Choose logo...").clicked() { choose_logo = true; }
                    if b.logo.is_some() && ui.button("Remove logo").clicked() { remove_logo = true; }
                });
            });
            self.preview(&mut cols[1]);
        });
        if choose_logo {
            if let Some(p) = rfd::FileDialog::new().add_filter("Picture", &["png", "jpg", "jpeg"]).pick_file() {
                if let Err(e) = self.recipe.set_logo_file(&p) { self.error = Some(format!("{e:#}")); }
            }
        }
        if remove_logo { self.recipe.boot.logo = None; }
        self.next(ui, Step::Menu, "Next: boot menu  >");
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let b = self.recipe.boot.clone();
        if self.logo_texture.as_ref().map(|t| &t.0) != Some(&b.logo) {
            self.logo_texture = self.recipe.logo_rgba().ok().flatten().map(|(w, h, px)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                (b.logo.clone(), ui.ctx().load_texture("logo", img, Default::default()))
            });
        }
        let w = ui.available_width().min(520.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, w * 0.625), egui::Sense::hover());
        let p = ui.painter_at(rect);
        if b.gradient {
            let n = 48;
            for i in 0..n {
                let t = i as f32 / (n - 1) as f32;
                let mix = |a: u8, c: u8| (a as f32 + (c as f32 - a as f32) * t) as u8;
                let col = Color32::from_rgb(mix(b.background[0], b.background2[0]), mix(b.background[1], b.background2[1]), mix(b.background[2], b.background2[2]));
                let h = rect.height() / n as f32;
                p.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + h * i as f32), egui::vec2(rect.width(), h + 1.0)), 0.0, col);
            }
        } else {
            p.rect_filled(rect, 6.0, rgb(b.background));
        }
        let s = w / 1280.0 * 2.0;
        let mid = rect.center().y;
        if let Some((_, t)) = &self.logo_texture {
            let sz = t.resolution_vec2() * s;
            p.image(t.id(), egui::Rect::from_center_size(egui::pos2(rect.center().x, mid - 40.0 * s - sz.y / 2.0), sz),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        p.text(egui::pos2(rect.center().x, mid), egui::Align2::CENTER_CENTER, &b.title, egui::FontId::monospace(16.0 * b.title_scale as f32 * s), rgb(b.text));
        p.text(egui::pos2(rect.center().x, mid + 50.0 * s), egui::Align2::CENTER_CENTER, &b.subtitle, egui::FontId::monospace(16.0 * s), rgb(b.text));
        let y = mid + 90.0 * s;
        match b.progress.as_str() {
            "bar" => { p.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.center().x - 80.0 * s, y), egui::vec2(100.0 * s, 4.0)), 0.0, rgb(b.accent)); }
            "dots" => for d in 0..5 { p.circle_filled(egui::pos2(rect.center().x + (d as f32 - 2.0) * 16.0 * s, y), 3.5, if d == 1 { rgb(b.accent) } else { rgb(b.text) }); },
            _ => {}
        }
        if !b.footer.is_empty() {
            p.text(egui::pos2(rect.center().x, rect.bottom() - 14.0), egui::Align2::CENTER_CENTER, &b.footer, egui::FontId::monospace(11.0 * s), rgb(b.text));
        }
        muted(ui, "Preview (the real screen may use a slightly different font)");
    }

    fn page_menu(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Boot menu", "A menu after the boot screen lets people choose how to start.");
        if self.recipe.kind == Kind::Iso {
            notice(ui, WARNING, "An existing OS has its own boot menu. This page is for Linux-based systems and own kernels.");
            self.next(ui, Step::Advanced, "Next: advanced  >");
            return;
        }
        let kind = self.recipe.kind;
        let m = &mut self.recipe.menu;
        card(ui, "Menu", "", |ui| {
            theme::switch(ui, &mut m.enabled, "Show a boot menu");
            ui.add_enabled_ui(m.enabled, |ui| {
                ui.horizontal(|ui| { ui.label("Title:"); ui.text_edit_singleline(&mut m.title); });
                ui.horizontal(|ui| {
                    ui.label("Start the default entry after");
                    ui.add(egui::Slider::new(&mut m.seconds, 0..=60).suffix(" s"));
                });
                muted(ui, "0 seconds waits until a key is pressed.");
            });
        });
        let mut remove = None;
        let mut swap = None;
        let count = m.entries.len();
        card(ui, "Entries", if kind == Kind::Linux { "Each entry adds kernel parameters, for example nomodeset." } else { "Each entry runs commands at start, separated by ;  for example: about; mem" }, |ui| {
            for (i, e) in m.entries.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut m.default_entry, i, "").on_hover_text("Default entry");
                    ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(200.0).hint_text("Name"));
                    ui.add(egui::TextEdit::singleline(&mut e.parameters).desired_width(260.0).hint_text(if kind == Kind::Linux { "Kernel parameters" } else { "Commands" }));
                    if ui.add_enabled(i > 0, egui::Button::new("^")).clicked() { swap = Some((i - 1, i)); }
                    if ui.add_enabled(i + 1 < count, egui::Button::new("v")).clicked() { swap = Some((i, i + 1)); }
                    if ui.button("Remove").clicked() { remove = Some(i); }
                });
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(count < 9, egui::Button::new("Add entry")).clicked() { m.entries.push(MenuEntry { name: format!("Entry {}", count + 1), parameters: String::new() }); }
                if ui.button("Use suggested entries").clicked() { m.entries = BootMenu::suggested(kind); m.default_entry = 0; m.enabled = true; }
            });
            muted(ui, "Up to 9 entries. The round button marks the default one.");
        });
        if let Some((a, b)) = swap { m.entries.swap(a, b); if m.default_entry == a { m.default_entry = b } else if m.default_entry == b { m.default_entry = a } }
        if let Some(i) = remove { m.entries.remove(i); if m.default_entry >= m.entries.len() { m.default_entry = 0; } }
        self.next(ui, Step::System, "Next: system settings  >");
    }

    fn page_desktop(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Desktop", "Design the graphical desktop of your operating system: wallpaper, taskbar, icons and apps.");
        match self.recipe.kind {
            Kind::Kernel => {}
            Kind::Iso => {
                notice(ui, theme::ACCENT, "An existing OS (Windows, macOS, Android, a Linux desktop...) brings its own desktop, so this design is not used for it. It is used when you switch to the own-kernel system type: the own kernel can have a Windows-, Mac-, Android- or iOS-style desktop of its own, whatever the family you chose on the Basics page.");
                if ui.add(theme::primary("Use my own kernel with this desktop")).clicked() { self.recipe.kind = Kind::Kernel; self.recipe.kernel.desktop = true; }
            }
            Kind::Linux => {
                notice(ui, theme::ACCENT, "The small Linux system OSKit builds is text based and has no desktop. This design is used by the own-kernel system type, which can look like any desktop or phone system. For a full Linux desktop, use \"Existing OS\" with a desktop ISO (Ubuntu, Fedora, Mint...).");
                if ui.add(theme::primary("Use my own kernel with this desktop")).clicked() { self.recipe.kind = Kind::Kernel; self.recipe.kernel.desktop = true; }
            }
        }
        let standalone = self.recipe.kernel.standalone;
        if self.recipe.kind == Kind::Kernel {
            card(ui, "Desktop", "", |ui| {
                ui.add_enabled_ui(!standalone, |ui| { theme::switch(ui, &mut self.recipe.kernel.desktop, "Start with a desktop"); });
                if standalone { muted(ui, "The desktop needs the firmware: turn off standalone mode (System page) to use it."); }
                muted(ui, "Controlled with the keyboard: arrows move, Enter opens, Esc closes. Your boot menu choice, password and own program run before it.");
            });
            card(ui, "Full operating system", "Turn the desktop into a complete system that installs itself on first start.", |ui| {
                let t = &mut self.recipe.kernel.desktop_theme;
                theme::switch(ui, &mut t.full_os, "Full operating system (installer, accounts, settings, files, App Store)");
                if t.full_os {
                    ui.horizontal(|ui| { ui.label("System name:"); ui.add(egui::TextEdit::singleline(&mut t.os_name).desired_width(200.0).hint_text("(the boot screen title)")); });
                    t.os_name = t.os_name.chars().filter(|c| !c.is_control()).take(24).collect();
                    ui.horizontal(|ui| { ui.label("Shortest password:"); ui.add(egui::DragValue::new(&mut t.min_password).range(4..=32).suffix(" characters")); });
                    muted(ui, "The first time it starts from the USB stick or disk, people go through setup: time zone, computer name, an administrator account and network settings. Everything is saved on the stick itself (\\oskit\\data). Then it asks for the password at every start. Settings has accounts, network, look, date and time; Files and the App Store are built in. Use a USB stick or disk image for this: a CD/DVD (.iso) cannot save anything.");
                    muted(ui, "Control: Tab or arrows move, Enter chooses, Esc goes back. A mouse is not supported yet. The network step sets the firmware's own network stack (DHCP or a fixed address); apps that use the internet are not included.");
                }
            });
        }
        card(ui, "Wallpaper picture", "Use your own picture instead of the gradient (PNG or JPEG, up to 5 MB). It is shrunk to fit and stretched to cover the screen.", |ui| {
            ui.horizontal(|ui| {
                if ui.button("Use a picture as wallpaper...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Picture", &["png", "jpg", "jpeg"]).pick_file() {
                        match self.recipe.set_wallpaper_file(&p) { Ok(()) => self.wallpaper_tex = None, Err(e) => self.error = Some(format!("{e:#}")) }
                    }
                }
                if self.recipe.kernel.desktop_theme.wallpaper_image.is_some() {
                    ui.label(RichText::new("A picture is used (it covers the gradient).").color(MUTED));
                    if ui.button("Remove picture").clicked() { self.recipe.kernel.desktop_theme.wallpaper_image = None; self.wallpaper_tex = None; }
                }
            });
            if self.wallpaper_tex.is_none() {
                if let Ok(Some((w, h, rgb))) = self.recipe.wallpaper_rgb() {
                    let img = egui::ColorImage::from_rgb([w as usize, h as usize], &rgb);
                    self.wallpaper_tex = Some(ui.ctx().load_texture("wallpaper", img, Default::default()));
                }
            }
            if let (Some(tex), true) = (&self.wallpaper_tex, self.recipe.kernel.desktop_theme.wallpaper_image.is_some()) {
                ui.add(egui::Image::new(tex).max_height(120.0).corner_radius(8.0));
            }
        });
        let k = &mut self.recipe.kernel;
        let t = &mut k.desktop_theme;
        card(ui, "Preview", "", |ui| { desktop_preview(ui, t, &k.desktop_apps, &self.recipe.boot.title); });
        let t = &mut k.desktop_theme;
        card(ui, "Style", "Start from a style, then change anything. Every style works on any kind of device.", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, lay, corners, left, icons) in [("Laptop / desktop", DesktopLayout::Taskbar, 1u8, false, 2u8), ("Mac-style dock", DesktopLayout::Dock, 2, true, 2), ("Sidebar launcher", DesktopLayout::Sidebar, 1, false, 2), ("Phone / tablet", DesktopLayout::Mobile, 2, false, 3)] {
                    if ui.selectable_label(t.layout == lay, name).clicked() { t.layout = lay; t.corners = corners; t.controls_left = left; t.icon_size = icons; }
                }
            });
            egui::ComboBox::from_label("Layout").selected_text(t.layout.label()).show_ui(ui, |ui| {
                for l in DesktopLayout::ALL { ui.selectable_value(&mut t.layout, l, l.label()); }
            });
            ui.horizontal(|ui| {
                ui.label("Corners:");
                for (n, name) in [(0u8, "Square"), (1, "Rounded"), (2, "Very rounded")] { ui.selectable_value(&mut t.corners, n, name); }
            });
            theme::switch(ui, &mut t.controls_left, "Window buttons on the left");
            theme::switch(ui, &mut t.tray, "Show memory and chip type in the corner");
        });
        card(ui, "Look", "", |ui| {
            theme::switch(ui, &mut t.gradient, "Wallpaper gradient");
            ui.horizontal_wrapped(|ui| {
                colour(ui, if t.gradient { "Wallpaper top" } else { "Wallpaper" }, &mut t.wallpaper);
                if t.gradient { colour(ui, "Wallpaper bottom", &mut t.wallpaper2); }
                colour(ui, "Accent", &mut t.accent);
                colour(ui, "Text", &mut t.text);
                colour(ui, "Taskbar", &mut t.taskbar);
                colour(ui, "Windows", &mut t.window);
            });
            ui.horizontal(|ui| {
                ui.label("Icon size:");
                for (n, name) in [(1u8, "Small"), (2, "Normal"), (3, "Large")] { ui.selectable_value(&mut t.icon_size, n, name); }
            });
            if ui.button("Reset the look").clicked() { let keep = (t.wallpaper_image.clone(), t.full_os, t.os_name.clone(), t.min_password); *t = DesktopTheme::default(); (t.wallpaper_image, t.full_os, t.os_name, t.min_password) = keep; }
        });
        card(ui, "Bar and clock", "", |ui| {
            ui.horizontal(|ui| { ui.label("Text at the left:"); ui.add(egui::TextEdit::singleline(&mut t.label).desired_width(200.0).hint_text("(the system name)")); });
            t.label = t.label.chars().filter(|c| !c.is_control()).take(24).collect();
            if t.layout == DesktopLayout::Taskbar { theme::switch(ui, &mut t.taskbar_top, "Taskbar at the top"); }
            theme::switch(ui, &mut t.clock, "Show the clock");
            theme::switch(ui, &mut t.hint, "Show the key hints");
        });
        card(ui, "Apps", "Icons on the desktop. An app can show text, or run a command from the kernel (for example sysinfo, or one of your own commands).", |ui| {
            theme::switch(ui, &mut t.terminal, "Terminal (the kernel command line)");
            theme::switch(ui, &mut t.system_info, "System info");
            theme::switch(ui, &mut t.about, "About");
            ui.separator();
            let mut remove = None;
            let full = t.full_os;
            for (i, a) in k.desktop_apps.iter_mut().enumerate() {
                egui::Frame::new().fill(Color32::from_white_alpha(6)).corner_radius(8.0).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut a.name).desired_width(150.0).hint_text("App name"));
                        a.name = a.name.chars().filter(|c| !c.is_control() && *c != '=' && *c != ';').take(16).collect();
                        egui::ComboBox::from_id_salt(("appkind", i)).selected_text(a.kind.label()).show_ui(ui, |ui| {
                            for kd in AppKind::ALL { ui.selectable_value(&mut a.kind, kd, kd.label()); }
                        });
                        if ui.button("Remove").clicked() { remove = Some(i); }
                    });
                    match a.kind {
                        AppKind::Text => {
                            ui.add(egui::TextEdit::multiline(&mut a.text).desired_rows(3).desired_width(f32::INFINITY).hint_text("Text shown in the window"));
                        }
                        AppKind::Command => {
                            command_picker(ui, ("cmd", i), &mut a.command);
                        }
                        AppKind::Menu => {
                            let mut del = None;
                            for (n, m) in a.items.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.add(egui::TextEdit::singleline(&mut m.label).desired_width(140.0).hint_text("Entry name"));
                                    m.label = m.label.chars().filter(|c| !c.is_control() && *c != '=' && *c != ';').take(24).collect();
                                    command_picker(ui, ("menu", i * 100 + n), &mut m.command);
                                    if ui.small_button("x").clicked() { del = Some(n); }
                                });
                            }
                            if let Some(n) = del { a.items.remove(n); }
                            if a.items.len() < 8 && ui.button("Add an entry").clicked() { a.items.push(MenuItem { label: "System info".into(), command: "sysinfo".into() }); }
                        }
                        AppKind::Notes => { muted(ui, if full { "A notepad. What is typed is saved as a file you can find in Files." } else { "A notepad (text is kept only in the full operating system; here it is a page)." }); }
                        AppKind::Calc => { muted(ui, "A calculator: + - * / % and brackets (whole numbers). Full operating system only."); }
                        AppKind::Monitor => { muted(ui, "Shows memory, screen, accounts and network adapters. Full operating system only."); }
                    }
                    if full {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut a.description).desired_width(260.0).hint_text("One line for the App Store"));
                            a.description = a.description.chars().filter(|c| !c.is_control()).take(60).collect();
                            theme::switch(ui, &mut a.in_store, "Install from the App Store");
                        });
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(i) = remove { k.desktop_apps.remove(i); }
            if k.desktop_apps.len() < 24 && ui.button("Add an app").clicked() {
                k.desktop_apps.push(DesktopApp { name: "Notes".into(), text: "Write something here.".into(), ..Default::default() });
            }
        });
        self.next(ui, Step::System, "Next: system  >");
    }

    fn page_system(&mut self, ui: &mut egui::Ui) {
        heading(ui, "System settings", "Choose how your system behaves.");
        let arch = self.recipe.arch;
        let cmdline = image_builder::linux_cmdline(&self.recipe);
        match self.recipe.kind {
            Kind::Linux => {
                let l = &mut self.recipe.linux;
                card(ui, "Identity", "", |ui| {
                    ui.horizontal(|ui| { ui.label("Computer name:"); ui.text_edit_singleline(&mut l.hostname); });
                    ui.horizontal(|ui| { ui.label("Prompt:"); ui.text_edit_singleline(&mut l.prompt); });
                    muted(ui, "\\h is the computer name and \\w the current folder.");
                    ui.label("Welcome message:");
                    ui.add(egui::TextEdit::multiline(&mut l.welcome).desired_rows(3).desired_width(f32::INFINITY));
                    ui.horizontal(|ui| {
                        ui.label("Time zone:");
                        let current = ZONES.iter().find(|z| z.0 == l.timezone).map(|z| z.1).unwrap_or("Custom");
                        egui::ComboBox::from_id_salt("tz").selected_text(current).show_ui(ui, |ui| {
                            for (code, name) in ZONES { ui.selectable_value(&mut l.timezone, code.to_string(), *name); }
                        });
                        ui.add(egui::TextEdit::singleline(&mut l.timezone).desired_width(140.0));
                    });
                });
                card(ui, "Start-up", "Runs as administrator every time the system starts.", |ui| {
                    theme::switch(ui, &mut l.network, "Connect to the internet automatically");
                    ui.label("Commands to run at every start (optional):");
                    ui.add(egui::TextEdit::multiline(&mut l.startup_script).desired_rows(4).desired_width(f32::INFINITY).code_editor());
                    ui.label("Environment variables (one NAME=value per line):");
                    ui.add(egui::TextEdit::multiline(&mut l.environment).desired_rows(3).desired_width(f32::INFINITY).code_editor());
                });
                card(ui, "Extra files", "Place your own files inside the system, for example /etc/motd or /home/hello.sh.", |ui| {
                    let mut remove = None;
                    for (i, f) in l.files.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut f.path).desired_width(300.0).hint_text("/path/to/file"));
                            if ui.button("Remove").clicked() { remove = Some(i); }
                        });
                        ui.add(egui::TextEdit::multiline(&mut f.content).desired_rows(3).desired_width(f32::INFINITY).code_editor());
                        ui.separator();
                    }
                    if let Some(i) = remove { l.files.remove(i); }
                    if ui.button("Add file").clicked() { l.files.push(ExtraFile { path: "/etc/hello.txt".into(), content: String::new() }); }
                    muted(ui, "A file starting with #! becomes a program you can run.");
                });
                card(ui, "Kernel settings", "", |ui| {
                    theme::switch(ui, &mut l.quiet, "Quiet start-up (hide technical messages)");
                    theme::switch(ui, &mut l.safe_graphics, "Safe graphics mode (use if the screen stays black)");
                    theme::switch(ui, &mut l.single_cpu, "Use only one processor core");
                    theme::switch(ui, &mut l.acpi, "Power management (ACPI)");
                    ui.horizontal(|ui| { ui.label("Message detail:"); ui.add(egui::Slider::new(&mut l.log_level, 0..=7)); });
                    ui.horizontal(|ui| { ui.label("Restart after a crash in"); ui.add(egui::Slider::new(&mut l.panic_seconds, 0..=60).suffix(" s")); });
                    ui.horizontal(|ui| { ui.label("Use at most"); ui.add(egui::DragValue::new(&mut l.memory_limit_mb).range(0..=262144).speed(64).suffix(" MB")); muted(ui, "0 = all memory"); });
                    ui.horizontal(|ui| { ui.label("Screen size:"); ui.add(egui::TextEdit::singleline(&mut l.video).desired_width(120.0).hint_text("1280x720")); });
                    ui.collapsing("Advanced: extra kernel parameters", |ui| {
                        ui.label("For experts. Added to the Linux kernel's command line.");
                        ui.text_edit_singleline(&mut l.extra_parameters);
                    });
                    ui.label(RichText::new(format!("Command line: {cmdline}")).color(MUTED).small());
                });
            }
            Kind::Kernel => {
                let k = &mut self.recipe.kernel;
                card(ui, "Messages", "", |ui| {
                    ui.horizontal(|ui| { ui.label("Welcome message:"); ui.text_edit_singleline(&mut k.welcome); });
                    ui.horizontal(|ui| { ui.label("Prompt:"); ui.text_edit_singleline(&mut k.prompt); });
                    ui.horizontal(|ui| { ui.label("Run at start:"); ui.text_edit_singleline(&mut k.autorun); });
                    muted(ui, "Several commands can be separated with ;  for example:  about; mem");
                    ui.horizontal(|ui| { ui.label("Text size:"); ui.add(egui::Slider::new(&mut k.text_scale, 1..=3)); });
                });
                card(ui, "Commands people can use", "", |ui| {
                    egui::Grid::new("kernel-commands").num_columns(4).spacing([28.0, 10.0]).min_col_width(150.0).show(ui, |ui| {
                        for (i, c) in KERNEL_COMMANDS.iter().enumerate() {
                            let mut on = k.commands.iter().any(|x| x == c);
                            if theme::switch(ui, &mut on, *c).changed() {
                                k.commands.retain(|x| x != c);
                                if on { k.commands.push(c.to_string()); }
                            }
                            if i % 4 == 3 { ui.end_row(); }
                        }
                    });
                    muted(ui, "help, copy, paste, set, unset, alias, history, source, reboot and shutdown are always there.");
                });
                card(ui, "Your own commands", "Type the name to run it. Use plain text, or write code in OSKit Script: OSKit turns it into a small program the kernel runs.", |ui| {
                    let mut remove = None;
                    for (i, c) in k.custom_commands.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(140.0).hint_text("name"));
                            c.name = c.name.chars().map(|ch| if ch == ' ' { '-' } else { ch }).filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').take(16).collect();
                            let mut code = !c.script.is_empty();
                            if ui.selectable_label(!code, "Text").clicked() { code = false; c.script.clear(); }
                            if ui.selectable_label(code, "Code").clicked() && !code { code = true; c.script = SCRIPT_EXAMPLE.to_string(); }
                            let _ = code;
                            if ui.button("Remove").clicked() { remove = Some(i); }
                        });
                        if c.name.is_empty() { ui.label(RichText::new("Give the command a name (letters, numbers, - and _).").color(WARNING)); }
                        if c.script.is_empty() {
                            ui.add(egui::TextEdit::multiline(&mut c.output).desired_rows(2).desired_width(f32::INFINITY).hint_text("Text to print"));
                        } else {
                            ui.add(egui::TextEdit::multiline(&mut c.script).code_editor().desired_rows(7).desired_width(f32::INFINITY));
                            match script::compile(&c.script) {
                                Ok(b) => { theme::chip(ui, &format!("Code OK  -  {} of {} bytes", b.len(), script::MAX_BYTECODE), OK); }
                                Err(e) => { ui.label(RichText::new(e).color(DANGER)); }
                            }
                            ui.collapsing("Try it here", |ui| {
                                let id = egui::Id::new(("try-args", i));
                                let mut args: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_else(|| "5".to_string());
                                ui.horizontal(|ui| { ui.label("Words typed after the name:"); ui.add(egui::TextEdit::singleline(&mut args).desired_width(160.0)); });
                                ui.data_mut(|d| d.insert_temp(id, args.clone()));
                                let words: Vec<&str> = args.split_whitespace().collect();
                                match script::compile(&c.script).map_err(|e| e).and_then(|b| script::simulate(&b, &words, &[5])) {
                                    Ok(t) => { ui.add(egui::TextEdit::multiline(&mut t.as_str()).code_editor().desired_rows(3).desired_width(f32::INFINITY)); muted(ui, "Commands started with run, and colours, are not shown here; ask() answers 5 in this preview."); }
                                    Err(e) => { ui.label(RichText::new(e).color(DANGER)); }
                                }
                            });
                        }
                        ui.separator();
                    }
                    if let Some(i) = remove { k.custom_commands.remove(i); }
                    ui.horizontal(|ui| {
                        if ui.button("Add text command").clicked() { k.custom_commands.push(CustomCommand { name: "hello".into(), output: "Hello from my OS!".into(), script: String::new() }); }
                        if ui.button("Add code command").clicked() { k.custom_commands.push(CustomCommand { name: "sum".into(), output: String::new(), script: SCRIPT_EXAMPLE.to_string() }); }
                    });
                    ui.collapsing("OSKit Script reference", |ui| { ui.label(RichText::new(SCRIPT_HELP).monospace().size(13.0)); });
                });
                card(ui, "Files in memory", "The kernel has a small memory disk (ls, cat, write, rm, source). Files you add here exist at start-up, so you can ship notes or start-up scripts (run one with: source NAME).", |ui| {
                    let mut remove = None;
                    for (i, f) in k.files.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(150.0).hint_text("file name"));
                            f.name = f.name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(16).collect();
                            if ui.button("Remove").clicked() { remove = Some(i); }
                        });
                        ui.add(egui::TextEdit::multiline(&mut f.text).code_editor().desired_rows(3).desired_width(f32::INFINITY));
                        f.text = f.text.chars().filter(|c| c.is_ascii() && (*c == '\n' || !c.is_control())).take(2000).collect();
                    }
                    if let Some(i) = remove { k.files.remove(i); }
                    ui.horizontal(|ui| {
                        if k.files.len() < 12 && ui.button("Add a file").clicked() {
                            k.files.push(KernelFile { name: format!("notes{}.txt", k.files.len() + 1), text: "Hello from a file in memory.".into() });
                        }
                        if k.files.len() < 12 && ui.button("Upload a file from my computer...").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_file() {
                                match std::fs::read(&p) {
                                    Ok(bytes) if bytes.len() <= 2000 && bytes.is_ascii() => {
                                        let name: String = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                                            .chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).take(16).collect();
                                        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
                                        k.files.push(KernelFile { name: if name.is_empty() { "upload.txt".into() } else { name }, text });
                                        self.error = None;
                                    }
                                    Ok(_) => self.error = Some("That file cannot be added: it must be plain English text of at most 2000 characters.".into()),
                                    Err(e) => self.error = Some(format!("The file could not be read: {e}")),
                                }
                            }
                        }
                    });
                    muted(ui, "Up to 12 files, 2000 plain characters each (you can upload text files). The kernel also has variables (set NAME=value, then $NAME), aliases, history with the Up and Down keys, Tab completion, > and >> to save output, and lspci.");
                });
                muted(ui, "The desktop (windows, icons, taskbar) has its own step: Desktop.");
                card(ui, "Experimental", "", |ui| {
                    ui.add_enabled_ui(arch == Arch::X86_64, |ui| {
                        theme::switch(ui, &mut self.recipe.kernel.standalone, "Standalone mode: the kernel uses its own drivers instead of the computer's firmware");
                    });
                    muted(ui, "Standalone mode needs a PS/2 keyboard or the computer's USB keyboard emulation, and is only available for Intel / AMD.");
                });
            }
            Kind::Iso => { muted(ui, "An existing OS keeps its own settings. You can change how much memory the test machine gets on the Test page."); }
        }
        self.next(ui, Step::Security, "Next: security  >");
    }

    fn page_code(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Your own code", "Write programs in the language you like. OSKit compiles them with compilers already on this computer; it never downloads one.");
        let arch = self.recipe.arch;
        if image_builder::has_code(&self.recipe) && !self.code_trusted {
            notice(ui, WARNING, "This recipe came from a file and contains program code. Read it below. Building runs compilers on your computer and puts the programs into the system.");
            if ui.add(theme::primary("I have read it - approve")).clicked() { self.code_trusted = true; }
            ui.add_space(6.0);
        }
        let mut check: Option<(Lang, String, String, Target)> = None;
        match self.recipe.kind {
            Kind::Linux => {
                card(ui, "Programs inside your Linux system", "Each program is placed in /bin, so you can type its name. Use any language that makes a static Linux program.", |ui| {
                    let mut remove = None;
                    for (i, p) in self.recipe.programs.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(160.0).hint_text("program name"));
                            p.name = p.name.chars().map(|c| if c == ' ' { '-' } else { c }).filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(32).collect();
                            if ui.button("Remove program").clicked() { remove = Some(i); }
                        });
                        if code_box(ui, format!("prog{i}"), &mut p.lang, &mut p.source, &mut p.binary, Target::Linux, arch) {
                            check = Some((p.lang, p.source.clone(), p.binary.clone(), Target::Linux));
                        }
                        ui.separator();
                    }
                    if let Some(i) = remove { self.recipe.programs.remove(i); }
                    if self.recipe.programs.len() < 16 && ui.button("Add a program").clicked() {
                        self.recipe.programs.push(Program { name: format!("hello{}", self.recipe.programs.len() + 1), lang: Lang::C, source: toolchain::starter(Lang::C, Target::Linux).to_string(), binary: String::new() });
                    }
                });
            }
            Kind::Kernel => {
                card(ui, "Your own boot program or kernel", "Instead of (or before) the OSKit command line, OSKit can start a program you made in the OSKit language (one source that becomes C, C++, Rust, Go or Zig), in C, C++, Rust or Zig directly, or a finished file from another language. It runs after the boot screen, menu and password. When it returns, OSKit's command line follows.", |ui| {
                    let standalone = self.recipe.kernel.standalone;
                    ui.add_enabled_ui(!standalone, |ui| { theme::switch(ui, &mut self.recipe.kernel.custom.enabled, "Start my own program"); });
                    if standalone { muted(ui, "Turn off standalone mode (System page) to use your own program."); }
                    let ck = &mut self.recipe.kernel.custom;
                    if ck.enabled {
                        if code_box(ui, "kernel".to_string(), &mut ck.lang, &mut ck.source, &mut ck.binary, Target::Uefi, arch) {
                            check = Some((ck.lang, ck.source.clone(), ck.binary.clone(), Target::Uefi));
                        }
                        muted(ui, "The menu entry you choose is given to your program as its load options (text).");
                    }
                });
            }
            Kind::Iso => { notice(ui, theme::ACCENT, "An existing OS comes with its own software. Install your programs inside it."); }
        }
        if let Some((lang, source, binary, target)) = check {
            self.compile_out = None;
            self.busy = Some("Compiling...".into());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let r = if lang == Lang::Prebuilt {
                    base64_len(&binary)
                } else {
                    toolchain::compile(lang, target, arch, &source, &|_| {}).map(|b| b.len()).map_err(|e| format!("{e:#}"))
                };
                let _ = tx.send(Msg::Compiled(r));
            });
        }
        if let Some((ok, text)) = &self.compile_out {
            card(ui, if *ok { "Build result" } else { "The build did not work" }, "", |ui| {
                ui.label(RichText::new(text).color(if *ok { OK } else { DANGER }).monospace().size(13.0));
            });
        }
        card(ui, "Good to know", "", |ui| {
            muted(ui, "Linux programs must be static (no extra libraries): Zig or gcc for C and C++, Go with CGO off, Rust for the musl target.");
            muted(ui, "A ready-made file can come from any language, for example TinyGo, Nim, D or Odin.");
            muted(ui, "Program code in a shared recipe runs compilers on your computer when you build: only approve code you have read.");
        });
        self.next(ui, Step::Security, "Next: security  >");
    }

    fn page_security(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Security", "Protect the system you are building. Settings here are checked at the bottom.");
        let kind = self.recipe.kind;
        if kind == Kind::Iso {
            notice(ui, theme::ACCENT, "An existing OS has its own security. After installing it, use its accounts, updates and disk encryption.");
        } else {
            let has_pw = self.recipe.security.password_required;
            card(ui, "Password", "People must type it before they can use the system. Only a scrambled form is saved, never the password itself.", |ui| {
                ui.horizontal(|ui| { ui.label("New password:"); ui.add(egui::TextEdit::singleline(&mut self.pw1).password(true).desired_width(220.0)); });
                ui.horizontal(|ui| { ui.label("Repeat it:"); ui.add(egui::TextEdit::singleline(&mut self.pw2).password(true).desired_width(220.0)); });
                ui.horizontal(|ui| {
                    if ui.button(if has_pw { "Change password" } else { "Set password" }).clicked() {
                        if self.pw1 != self.pw2 { self.pw_msg = Some((false, "The two passwords are not the same.".into())); }
                        else {
                            match self.recipe.set_password(&self.pw1) {
                                Ok(()) => { self.pw_msg = Some((true, "Password saved.".into())); self.pw1.clear(); self.pw2.clear(); }
                                Err(e) => self.pw_msg = Some((false, format!("{e:#}"))),
                            }
                        }
                    }
                    if has_pw && ui.button("Remove password").clicked() {
                        let s = &mut self.recipe.security;
                        s.password_required = false; s.lock_menu = false; s.salt.clear(); s.hash.clear();
                        self.pw_msg = Some((true, "Password removed.".into()));
                    }
                });
                if let Some((ok, m)) = &self.pw_msg { ui.label(RichText::new(m).color(if *ok { OK } else { DANGER })); }
                if has_pw {
                    let s = &mut self.recipe.security;
                    ui.horizontal(|ui| { ui.label("Wrong tries before waiting:"); ui.add(egui::Slider::new(&mut s.max_attempts, 1..=10)); });
                    ui.horizontal(|ui| { ui.label("Waiting time:"); ui.add(egui::Slider::new(&mut s.lock_seconds, 0..=120).suffix(" s")); });
                    theme::switch(ui, &mut s.lock_menu, "Ask for the password to pick any boot menu entry except the default");
                }
            });
            if kind == Kind::Linux {
                let s = &mut self.recipe.security;
                card(ui, "Hardening", "Extra protection built into the Linux system.", |ui| {
                    theme::switch(ui, &mut s.hardened_kernel, "Hardened kernel: clear memory on use, randomise layout, switch off debugging");
                    theme::switch(ui, &mut s.hardened_settings, "Hardened settings: hide kernel addresses, limit debugging, SysRq, BPF and risky network features");
                    theme::switch(ui, &mut s.limit_tools, "Remove wget, dd, mount and fdisk after start-up");
                    theme::switch(ui, &mut s.serial_shell, "Offer a shell on the serial port (turn off for computers others can plug into)");
                    muted(ui, "The internet connection can be turned off on the System page.");
                });
            }
        }
        let findings = security::audit(&self.recipe);
        card(ui, "Security check", "What is and is not protected right now.", |ui| {
            for f in &findings {
                let (mark, colour) = match f.level { Level::Good => ("OK", OK), Level::Note => ("i", MUTED), Level::Warning => ("!", WARNING) };
                ui.horizontal_wrapped(|ui| { ui.label(RichText::new(mark).color(colour).strong()); ui.label(&f.text); });
            }
        });
        self.next(ui, Step::Advanced, "Next: advanced  >");
    }

    fn page_advanced(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Advanced", "Build options and the raw recipe for experts.");
        let b = &mut self.recipe.build;
        card(ui, "Build", "", |ui| {
            ui.horizontal(|ui| {
                ui.label("Boot partition size:");
                ui.add(egui::DragValue::new(&mut b.image_size_mb).range(0..=16384).speed(8).suffix(" MB"));
                muted(ui, "0 = automatic");
            });
            ui.horizontal(|ui| {
                ui.label("Disk name:");
                ui.add(egui::TextEdit::singleline(&mut b.volume_label).desired_width(140.0).char_limit(11));
                muted(ui, "Up to 11 letters and numbers.");
            });
        });
        card(ui, "Recipe text", "The whole recipe as text. Edit it and press Apply.", |ui| {
            ui.horizontal(|ui| {
                if ui.button("Show current recipe").clicked() {
                    match self.recipe.to_text() { Ok(t) => { self.raw_text = t; self.raw_error = None; } Err(e) => self.raw_error = Some(format!("{e:#}")) }
                }
                if ui.add_enabled(!self.raw_text.is_empty(), egui::Button::new("Apply")).clicked() {
                    match Recipe::from_text(&self.raw_text) {
                        Ok(mut r) => { r.iso = self.recipe.iso.clone(); match r.validate() { Ok(()) => { if image_builder::has_code(&r) && r.programs != self.recipe.programs || r.kernel.custom != self.recipe.kernel.custom { self.code_trusted = false; } self.recipe = r; self.raw_error = None; self.status = "Recipe updated.".into(); } Err(e) => self.raw_error = Some(format!("{e:#}")) } }
                        Err(e) => self.raw_error = Some(format!("{e:#}")),
                    }
                }
            });
            if let Some(e) = &self.raw_error { ui.label(RichText::new(e).color(DANGER)); }
            ui.add(egui::TextEdit::multiline(&mut self.raw_text).code_editor().desired_rows(16).desired_width(f32::INFINITY));
        });
        self.next(ui, Step::Test, "Next: test it  >");
    }

    fn page_test(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Test it in a virtual machine", "A virtual machine is a pretend computer in a window. Nothing on your real computer can be harmed.");
        let checks = vm::check(self.recipe.arch);
        if checks.qemu.is_none() || checks.firmware.is_none() {
            notice(ui, WARNING, &format!("The virtual machine program (QEMU) is needed first.\n{}{}", vm::qemu_install_hint(),
                if checks.qemu.is_some() { "\nQEMU is installed, but its start-up firmware (OVMF / AAVMF) is missing." } else { "" }));
            ui.add_space(6.0);
        }
        let v = &mut self.recipe.vm;
        card(ui, "Virtual machine", "", |ui| {
            ui.label("Memory:");
            ui.horizontal_wrapped(|ui| {
                for &mb in MEMORY_STEPS { ui.selectable_value(&mut v.memory_mb, mb, mem_label(mb)); }
            });
            ui.horizontal(|ui| {
                ui.label("Exact:");
                ui.add(egui::DragValue::new(&mut v.memory_mb).range(256..=65536).speed(64).suffix(" MB"));
                if ui.button("-256").clicked() { v.memory_mb = v.memory_mb.saturating_sub(256).max(256); }
                if ui.button("+256").clicked() { v.memory_mb = (v.memory_mb + 256).min(65536); }
                muted(ui, &format!("= {}", mem_label(v.memory_mb)));
            });
            ui.horizontal(|ui| {
                ui.label("Processors:");
                ui.add(egui::DragValue::new(&mut v.cpus).range(1..=32));
                ui.label("Extra disk:");
                ui.add(egui::DragValue::new(&mut v.extra_disk_gb).range(0..=1024).suffix(" GB"));
                muted(ui, "0 = none");
            });
            theme::switch(ui, &mut v.network, "Network card (reaches the internet through your computer)");
            theme::switch(ui, &mut v.acceleration, "Use hardware acceleration when possible (much faster)");
        });
        let can_run = checks.qemu.is_some() && checks.firmware.is_some() && self.busy.is_none();
        ui.horizontal(|ui| {
            if self.vm.is_none() {
                let label = if self.image_is_current() || self.recipe.kind == Kind::Iso { "Start the virtual machine" } else { "Build and start" };
                if ui.add_enabled(can_run, theme::primary(label)).clicked() {
                    if self.image_is_current() { self.start_vm(); } else { self.start_build(); self.vm_started = None; self.status = "Will start when ready.".into(); }
                }
            } else {
                if ui.add(theme::danger("Stop")).clicked() { self.stop_vm(); }
                if ui.button("Restart fresh").clicked() { self.restart_from_snapshot(None); }
            }
        });
        // Start automatically once a build kicked off from this page finishes.
        if self.vm.is_none() && self.busy.is_none() && self.image_is_current() && self.status == "Will start when ready." && self.error.is_none() {
            self.status = "Ready.".into();
            self.start_vm();
        }
        if self.recipe.kind == Kind::Iso && self.recipe.iso.is_some() && self.image.is_none() {
            muted(ui, &format!("The installer boots in a test machine with an empty {} GB virtual disk to install onto.", self.recipe.vm.disk_gb));
        }
        card(ui, "Snapshots", "A snapshot saves the test disk so you can go back to it later.", |ui| {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut self.snapshot_name);
                if ui.add_enabled(self.session.is_some(), egui::Button::new("Save snapshot")).on_hover_text("Stops the machine to save it safely").clicked() {
                    self.stop_vm();
                    let n = self.snapshot_name.clone();
                    if let Some(Err(e)) = self.session.as_ref().map(|s| s.save_snapshot(&n)) { self.fail(e); }
                    else { self.status = format!("Saved \"{n}\"."); }
                }
            });
            let names = self.session.as_ref().map(|s| s.snapshots()).unwrap_or_default();
            let mut restore = None;
            for n in &names { ui.horizontal(|ui| { ui.label(n); if ui.button("Go back to this").clicked() { restore = Some(n.clone()); } }); }
            if let Some(n) = restore { self.restart_from_snapshot(Some(&n)); }
        });
        card(ui, "Log", "", |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = self.vm_started { if self.vm.is_some() { ui.label(RichText::new(format!("running for {}s", t.elapsed().as_secs())).color(OK)); } }
                if ui.button("Copy log").clicked() { ui.ctx().copy_text(self.log_text.clone()); }
                if ui.button("Save log...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name("oskit-log.txt").save_file() { let _ = std::fs::write(p, &self.log_text); }
                }
            });
            egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                let mut t = if self.log_text.trim().is_empty() { "The log shows messages from the system's serial port. It stays empty until something is written there.".to_string() } else { self.log_text.clone() };
                ui.add(egui::TextEdit::multiline(&mut t).code_editor().desired_width(f32::INFINITY).interactive(false));
            });
        });
        self.next(ui, Step::Usb, "Next: USB stick  >");
    }

    fn page_usb(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Put it on a USB stick", "The finished stick starts a computer directly. Turn off Secure Boot in the computer's settings if it will not start.");
        let iso_direct = self.recipe.kind == Kind::Iso;
        let source: Option<PathBuf> = if iso_direct { self.recipe.iso.clone() } else { self.image.clone().filter(|_| self.image_is_current()) };
        if source.is_none() {
            ui.label(if iso_direct { "Choose the ISO file on the Basics page first." } else { "Build your system first." });
            if !iso_direct && ui.add_enabled(self.busy.is_none(), egui::Button::new("Build now")).clicked() { self.start_build(); }
            return;
        }
        let source = source.unwrap();
        ui.horizontal(|ui| {
            if ui.add_enabled(self.busy.is_none(), egui::Button::new("Look for USB sticks")).clicked() {
                self.busy = Some("Looking for USB sticks...".into());
                let tx = self.tx.clone();
                std::thread::spawn(move || { let _ = tx.send(Msg::Drives(usb::list_drives().map_err(|e| format!("{e:#}")))); });
            }
        });
        card(ui, "Save as a disk or disc image", "Pick a format for virtual machines, other tools or a CD/DVD.", |ui| {
            use oskit_core::export::Format;
            egui::ComboBox::from_label("Format").selected_text(self.export_format.label()).width(380.0).show_ui(ui, |ui| {
                for f in Format::ALL { ui.selectable_value(&mut self.export_format, f, f.label()); }
            });
            if self.export_format == Format::Iso { muted(ui, "A disc cannot be written to, so a full operating system started from it cannot save its accounts or files. Use .img or a USB stick for that."); }
            if self.export_format == Format::Ffu { muted(ui, "Experimental: the file is not signed and has not been checked with Microsoft's tools."); }
            if self.export_format == Format::Vmdk { muted(ui, "This makes two files side by side: NAME.vmdk and NAME-flat.vmdk. Keep them together."); }
            if ui.add_enabled(self.busy.is_none(), theme::primary("Save as...")).clicked() {
                let f = self.export_format;
                if let Some(p) = rfd::FileDialog::new().add_filter(f.ext(), &[f.ext()]).set_file_name(format!("{}.{}", self.recipe.slug(), f.ext())).save_file() {
                    let p = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(f.ext())) { p } else { p.with_extension(f.ext()) };
                    self.busy = Some("Saving...".into());
                    let (tx, src) = (self.tx.clone(), source.clone());
                    std::thread::spawn(move || { let _ = tx.send(Msg::Exported(oskit_core::export::export(&src, f, &p).map(|_| p.display().to_string()).map_err(|e| format!("{e:#}")))); });
                }
            }
        });
        if self.drives.is_empty() { ui.label("No USB sticks found. Plug one in and click \"Look for USB sticks\"."); }
        for (i, d) in self.drives.iter().enumerate() {
            ui.radio_value(&mut self.selected_drive, Some(i), d.label());
        }
        if let Some(d) = self.selected_drive.and_then(|i| self.drives.get(i)).cloned() {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Everything on \"{}\" will be erased.", d.name)).color(Color32::from_rgb(255, 140, 90)).strong());
            if iso_direct && !image_builder::iso_is_usb_bootable(&source).unwrap_or(false) {
                ui.label(RichText::new("This ISO is not made to boot from a USB stick, so the result may not start.").color(Color32::YELLOW));
            }
            ui.horizontal(|ui| { ui.label("Type ERASE to confirm:"); ui.text_edit_singleline(&mut self.usb_confirm); });
            if ui.add_enabled(self.usb_confirm.trim() == "ERASE" && self.busy.is_none(), egui::Button::new(RichText::new("Write to USB stick").size(18.0))).clicked() {
                self.usb_confirm.clear();
                self.busy = Some("Writing... a password may be requested. Do not remove the stick.".into());
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let r = usb::write_image_elevated(&source, &d);
                    let _ = tx.send(Msg::UsbDone(r.map_err(|e| format!("{e:#}"))));
                });
            }
        }
    }

    fn page_share(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Save and share", "A recipe is one small file with all your choices. Anyone with OSKit can rebuild your system from it.");
        ui.horizontal(|ui| {
            if ui.button("Save recipe...").clicked() {
                let start = self.saved_path.clone();
                let dlg = rfd::FileDialog::new().add_filter("OSKit recipe", &["oskit"]).set_file_name(format!("{}.oskit", self.recipe.slug()));
                if let Some(p) = dlg.save_file().or(start.filter(|_| false)) {
                    match self.recipe.save(&p) { Ok(()) => { self.status = format!("Saved {}", p.display()); self.saved_path = Some(p); } Err(e) => self.fail(e) }
                }
            }
            if ui.button("Open or import a recipe...").clicked() {
                if let Some(p) = self.pick_file("OSKit recipe", &["oskit", "toml"]) { self.load_recipe(&p, true); }
            }
        });
        ui.label(RichText::new("Shared recipes never include your files, and an imported recipe cannot point to files on your computer.").weak());
    }
}

/// A command typed by hand or picked from the kernel's list, so nobody has to remember names.
fn command_picker(ui: &mut egui::Ui, id: (&str, usize), value: &mut String) {
    ui.add(egui::TextEdit::singleline(value).desired_width(150.0).hint_text("command"));
    *value = value.chars().filter(|c| !c.is_control() && *c != ';').take(100).collect();
    egui::ComboBox::from_id_salt(id).selected_text("pick").width(90.0).show_ui(ui, |ui| {
        for c in KERNEL_COMMANDS.iter().copied().chain(ALWAYS_COMMANDS.iter().copied()) {
            if ui.selectable_label(false, c).clicked() { *value = c.to_string(); }
        }
    });
}

fn host_arch() -> Arch {
    if std::env::consts::ARCH == "aarch64" { Arch::Aarch64 } else { Arch::X86_64 }
}
