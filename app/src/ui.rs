use crate::theme::{self, card, muted, notice, ACCENT, BORDER, DANGER, MUTED, OK, WARNING};
use egui::{Color32, RichText};
use oskit_core::recipe::{BootMenu, CustomCommand, ExtraFile, MenuEntry, KERNEL_COMMANDS, MEMORY_STEPS};
use oskit_core::usb::{self, Drive};
use oskit_core::vm::{self, Session, Vm};
use oskit_core::{image_builder, Arch, Kind, Recipe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum Step {
    Start,
    Basics,
    Boot,
    Menu,
    System,
    Advanced,
    Test,
    Usb,
    Share,
}

const STEPS: &[(Step, &str, &str)] = &[
    (Step::Start, "Start", "Pick a starting point"),
    (Step::Basics, "Basics", "Name and computer type"),
    (Step::Boot, "Boot screen", "Design what people see first"),
    (Step::Menu, "Boot menu", "Choices at start-up"),
    (Step::System, "System", "Kernel and system settings"),
    (Step::Advanced, "Advanced", "Build options and the recipe text"),
    (Step::Test, "Test", "Try it in a virtual machine"),
    (Step::Usb, "USB stick", "Make it bootable"),
    (Step::Share, "Share", "Save or share your recipe"),
];

enum Msg {
    Built(Result<PathBuf, String>),
    Step(String),
    UsbDone(Result<(), String>),
    Drives(Result<Vec<Drive>, String>),
}

pub struct App {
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
        let (tx, rx) = channel();
        let work = data_dir();
        let step = match std::env::var("OSKIT_STEP").as_deref() { Ok("basics") => Step::Basics, Ok("boot") => Step::Boot, Ok("menu") => Step::Menu, Ok("advanced") => Step::Advanced, Ok("system") => Step::System, Ok("test") => Step::Test, Ok("usb") => Step::Usb, Ok("share") => Step::Share, _ => Step::Start };
        App {
            step, recipe: Recipe::default(), saved_path: None, work, rx, tx,
            status: String::new(), error: None, busy: None, image: None, image_recipe: None, vm: None, session: None,
            vm_started: None, log_text: String::new(), snapshot_name: "Snapshot 1".into(), drives: vec![], selected_drive: None,
            usb_confirm: String::new(), usb_progress: None, logo_texture: None, raw_text: String::new(), raw_error: None,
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
        let dir = self.work.join("builds").join(r.slug());
        let tx = self.tx.clone();
        self.busy = Some("Building...".into());
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<PathBuf> {
                std::fs::create_dir_all(&dir)?;
                if r.kind == Kind::Iso {
                    // Test disk for installing the ISO onto.
                    let disk = dir.join("blank.img");
                    if !disk.exists() {
                        std::fs::File::create(&disk)?.set_len(16 << 30)?;
                    }
                    return Ok(disk);
                }
                let out = dir.join(format!("{}-{}.img", r.slug(), r.arch.name()));
                let t = tx.clone();
                image_builder::build(&r, &out, &move |s| {
                    let _ = t.send(Msg::Step(s.to_string()));
                })?;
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
            self.vm = Some(Vm::start(Some(&session.layer()), &dir, &o)?);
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
        match Recipe::import(path) {
            Ok(r) => {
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
                Msg::Built(Ok(p)) => { self.busy = None; self.image = Some(p); self.image_recipe = Some(self.recipe.clone()); self.status = "Ready.".into(); }
                Msg::Built(Err(e)) => { self.busy = None; self.error = Some(e); }
                Msg::UsbDone(r) => {
                    self.usb_progress = None; self.busy = None;
                    match r { Ok(()) => self.status = "Done! Your USB stick is ready. Remove it safely, then boot a computer from it.".into(), Err(e) => self.error = Some(e) }
                }
                Msg::Drives(r) => { self.busy = None; match r { Ok(d) => { self.drives = d; self.selected_drive = None; } Err(e) => self.error = Some(e) } }
            }
        }
        if let Some(v) = self.vm.as_mut() {
            if let Ok(t) = std::fs::read(&v.log) { self.log_text = String::from_utf8_lossy(&t).replace('\r', "").replace("\x1b", ""); }
            if !v.is_running() {
                let err = v.error_text();
                self.vm = None;
                if !err.trim().is_empty() { self.error = Some(format!("The virtual machine stopped: {}", err.trim())); }
            }
        }
        if self.busy.is_some() || self.vm.is_some() || self.usb_progress.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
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
            ui.label(RichText::new("OSKit").size(30.0).strong().color(ACCENT));
            muted(ui, "Build your own operating system");
            ui.add_space(14.0);
            for (n, (s, name, hint)) in STEPS.iter().enumerate() {
                let sel = self.step == *s;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 42.0), egui::Sense::click());
                let p = ui.painter();
                if sel { p.rect_filled(rect, 8.0, Color32::from_rgb(28, 40, 66)); }
                else if resp.hovered() { p.rect_filled(rect, 8.0, Color32::from_rgb(22, 30, 48)); }
                let c = egui::pos2(rect.left() + 22.0, rect.center().y);
                p.circle_filled(c, 13.0, if sel { ACCENT } else { Color32::from_rgb(34, 44, 66) });
                p.text(c, egui::Align2::CENTER_CENTER, (n + 1).to_string(), egui::FontId::proportional(14.0), if sel { Color32::BLACK } else { MUTED });
                p.text(egui::pos2(rect.left() + 46.0, rect.center().y), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(16.0), if sel { Color32::WHITE } else { theme::TEXT });
                if resp.on_hover_text(*hint).clicked() { self.step = *s; }
            }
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
                    Step::Basics => self.page_basics(ui),
                    Step::Boot => self.page_boot(ui),
                    Step::Menu => self.page_menu(ui),
                    Step::System => self.page_system(ui),
                    Step::Advanced => self.page_advanced(ui),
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
                self.recipe = r.clone(); self.saved_path = None; self.image = None; self.error = None; self.step = Step::Basics;
            }
        }
        ui.add_space(8.0);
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
            ui.radio_value(&mut self.recipe.kind, Kind::Kernel, "Own kernel: written from scratch in Rust, small and simple");
            ui.radio_value(&mut self.recipe.kind, Kind::Iso, "Existing OS: use an installer (ISO) such as Windows, Ubuntu or any Linux");
            if self.recipe.kind == Kind::Iso {
                ui.horizontal(|ui| {
                    ui.label(self.recipe.iso.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No ISO chosen".into()));
                    if ui.button("Choose ISO file...").clicked() { self.recipe.iso = self.pick_file("Disc image", &["iso", "img"]); }
                });
            }
        });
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
                ui.checkbox(&mut b.gradient, "Fade to a second colour");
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
            ui.checkbox(&mut m.enabled, "Show a boot menu");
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
                    ui.checkbox(&mut l.network, "Connect to the internet automatically");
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
                    ui.checkbox(&mut l.quiet, "Quiet start-up (hide technical messages)");
                    ui.checkbox(&mut l.safe_graphics, "Safe graphics mode (use if the screen stays black)");
                    ui.checkbox(&mut l.single_cpu, "Use only one processor core");
                    ui.checkbox(&mut l.acpi, "Power management (ACPI)");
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
                    ui.horizontal_wrapped(|ui| {
                        for c in KERNEL_COMMANDS {
                            let mut on = k.commands.iter().any(|x| x == c);
                            if ui.checkbox(&mut on, *c).changed() {
                                k.commands.retain(|x| x != c);
                                if on { k.commands.push(c.to_string()); }
                            }
                        }
                    });
                });
                card(ui, "Your own commands", "Typing the name prints the text.", |ui| {
                    let mut remove = None;
                    for (i, c) in k.custom_commands.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(120.0).hint_text("name"));
                            ui.add(egui::TextEdit::singleline(&mut c.output).desired_width(380.0).hint_text("text to print"));
                            if ui.button("Remove").clicked() { remove = Some(i); }
                        });
                    }
                    if let Some(i) = remove { k.custom_commands.remove(i); }
                    if ui.button("Add command").clicked() { k.custom_commands.push(CustomCommand { name: "hello".into(), output: "Hello from my OS!".into() }); }
                });
                card(ui, "Experimental", "", |ui| {
                    ui.add_enabled_ui(arch == Arch::X86_64, |ui| {
                        ui.checkbox(&mut self.recipe.kernel.standalone, "Standalone mode: the kernel uses its own drivers instead of the computer's firmware");
                    });
                    muted(ui, "Standalone mode needs a PS/2 keyboard or the computer's USB keyboard emulation, and is only available for Intel / AMD.");
                });
            }
            Kind::Iso => { muted(ui, "An existing OS keeps its own settings. You can change how much memory the test machine gets on the Test page."); }
        }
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
                        Ok(mut r) => { r.iso = self.recipe.iso.clone(); match r.validate() { Ok(()) => { self.recipe = r; self.raw_error = None; self.status = "Recipe updated.".into(); } Err(e) => self.raw_error = Some(format!("{e:#}")) } }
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
            ui.checkbox(&mut v.network, "Network card (reaches the internet through your computer)");
            ui.checkbox(&mut v.acceleration, "Use hardware acceleration when possible (much faster)");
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
            muted(ui, "The ISO boots in a test machine with an empty 16 GB virtual disk to install onto.");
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
            if ui.button("Save as disk image (.img)...").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_file_name(format!("{}.img", self.recipe.slug())).save_file() {
                    match std::fs::copy(&source, &p) { Ok(_) => self.status = format!("Saved {}", p.display()), Err(e) => self.fail(e) }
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
                    let r = usb::prepare_drive(&d).and_then(|_| usb::write_image_elevated(&source, &d));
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

fn host_arch() -> Arch {
    if std::env::consts::ARCH == "aarch64" { Arch::Aarch64 } else { Arch::X86_64 }
}
