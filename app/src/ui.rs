use egui::{Color32, RichText};
use oskit_core::recipe::KERNEL_COMMANDS;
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
    System,
    Test,
    Usb,
    Share,
}

const STEPS: &[(Step, &str, &str)] = &[
    (Step::Start, "1  Start", "Pick a starting point"),
    (Step::Basics, "2  Basics", "Name and computer type"),
    (Step::Boot, "3  Boot screen", "Design what people see first"),
    (Step::System, "4  System", "Kernel and system settings"),
    (Step::Test, "5  Test", "Try it in a virtual machine"),
    (Step::Usb, "6  USB stick", "Make it bootable"),
    (Step::Share, "7  Share", "Save or share your recipe"),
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
}

fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = home.join(".oskit");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let mut style = (*cc.egui_ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(14.0, 7.0);
        for (_, f) in style.text_styles.iter_mut() {
            f.size *= 1.12;
        }
        cc.egui_ctx.set_global_style(style);
        let (tx, rx) = channel();
        let work = data_dir();
        let step = match std::env::var("OSKIT_STEP").as_deref() { Ok("basics") => Step::Basics, Ok("boot") => Step::Boot, Ok("system") => Step::System, Ok("test") => Step::Test, Ok("usb") => Step::Usb, Ok("share") => Step::Share, _ => Step::Start };
        App {
            step, recipe: Recipe::default(), saved_path: None, work, rx, tx,
            status: String::new(), error: None, busy: None, image: None, image_recipe: None, vm: None, session: None,
            vm_started: None, log_text: String::new(), snapshot_name: "Snapshot 1".into(), drives: vec![], selected_drive: None,
            usb_confirm: String::new(), usb_progress: None, logo_texture: None,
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
            let o = vm::Options {
                arch: r.arch, memory_mb: r.vm.memory_mb, cpus: r.vm.cpus, headless: false, log: dir.join("serial.log"),
                qmp_port: None, cdrom: if r.kind == Kind::Iso { r.iso.clone() } else { None },
            };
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
        let o = vm::Options {
            arch: r.arch, memory_mb: r.vm.memory_mb, cpus: r.vm.cpus, headless: false, log: dir.join("serial.log"),
            qmp_port: None, cdrom: if r.kind == Kind::Iso { r.iso.clone() } else { None },
        };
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

fn heading(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.label(RichText::new(title).size(26.0).strong());
    ui.label(RichText::new(sub).weak());
    ui.add_space(8.0);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        egui::Panel::left("steps").exact_size(220.0).show(ui, |ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("OSKit").size(28.0).strong());
            ui.label(RichText::new("Build your own operating system").weak());
            ui.add_space(16.0);
            for (s, name, hint) in STEPS {
                let sel = self.step == *s;
                if ui.add_sized([200.0, 44.0], egui::Button::selectable(sel, RichText::new(*name).size(17.0))).on_hover_text(*hint).clicked() {
                    self.step = *s;
                }
            }
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(b) = &self.busy { ui.spinner(); ui.label(b); }
                else if let Some((f, s)) = &self.usb_progress { ui.add(egui::ProgressBar::new(*f).text(s.as_str()).desired_width(300.0)); }
                else { ui.label(&self.status); }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Some(e) = self.error.clone() {
                    egui::Frame::group(ui.style()).fill(Color32::from_rgb(90, 30, 30)).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(&e).color(Color32::WHITE));
                            if ui.button("Dismiss").clicked() { self.error = None; }
                        });
                    });
                }
                match self.step {
                    Step::Start => self.page_start(ui),
                    Step::Basics => self.page_basics(ui),
                    Step::Boot => self.page_boot(ui),
                    Step::System => self.page_system(ui),
                    Step::Test => self.page_test(ui),
                    Step::Usb => self.page_usb(ui),
                    Step::Share => self.page_share(ui),
                }
            });
        });
    }
}

impl App {
    fn next(&mut self, ui: &mut egui::Ui, to: Step, label: &str) {
        ui.add_space(12.0);
        if ui.button(RichText::new(label).size(17.0)).clicked() { self.step = to; }
    }

    fn page_start(&mut self, ui: &mut egui::Ui) {
        heading(ui, "What do you want to make?", "Pick a starting point. You can change everything afterwards.");
        for (name, desc, r) in Recipe::templates() {
            ui.horizontal(|ui| {
                if ui.add_sized([210.0, 52.0], egui::Button::new(RichText::new(name).size(17.0).strong())).clicked() {
                    self.recipe = r.clone(); self.saved_path = None; self.image = None; self.error = None; self.step = Step::Basics;
                }
                ui.label(desc);
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Open my saved recipe...").clicked() {
                if let Some(p) = self.pick_file("OSKit recipe", &["oskit", "toml"]) { self.load_recipe(&p, false); }
            }
            if ui.button("Import a recipe someone shared...").clicked() {
                if let Some(p) = self.pick_file("OSKit recipe", &["oskit", "toml"]) { self.load_recipe(&p, true); }
            }
        });
        ui.label(RichText::new("Only open recipes from people you trust: a recipe can contain a start-up script.").weak());
    }

    fn page_basics(&mut self, ui: &mut egui::Ui) {
        heading(ui, "The basics", "What is it called, and what kind of computer is it for?");
        ui.horizontal(|ui| { ui.label("Name:"); ui.text_edit_singleline(&mut self.recipe.name); });
        ui.label("Kind of system:");
        ui.radio_value(&mut self.recipe.kind, Kind::Linux, "Linux-based: real programs and commands, many computers");
        ui.radio_value(&mut self.recipe.kind, Kind::Kernel, "Own kernel: written from scratch in Rust, small and simple");
        ui.radio_value(&mut self.recipe.kind, Kind::Iso, "Existing OS: use an installer (ISO) such as Windows, Ubuntu or any Linux");
        if self.recipe.kind == Kind::Iso {
            ui.horizontal(|ui| {
                ui.label(self.recipe.iso.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "No ISO chosen".into()));
                if ui.button("Choose ISO file...").clicked() { self.recipe.iso = self.pick_file("Disc image", &["iso", "img"]); }
            });
        }
        ui.add_space(6.0);
        ui.label("Which computers should it run on?");
        for a in [Arch::X86_64, Arch::Aarch64] {
            ui.radio_value(&mut self.recipe.arch, a, a.label());
        }
        if self.recipe.arch == Arch::Aarch64 && self.recipe.kind == Kind::Kernel { self.recipe.kernel.standalone = false; }
        if self.recipe.arch != host_arch() && cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            ui.label(RichText::new("This differs from your computer, so the test machine will be slower (it has to imitate the other chip).").weak());
        }
        self.next(ui, if self.recipe.kind == Kind::Iso { Step::Test } else { Step::Boot }, "Next: boot screen  >");
    }

    fn page_boot(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Boot screen designer", "This is what appears when the computer starts.");
        ui.columns(2, |cols| {
            let b = &mut self.recipe.boot;
            let ui = &mut cols[0];
            ui.horizontal(|ui| { ui.label("Title:"); ui.text_edit_singleline(&mut b.title); });
            ui.horizontal(|ui| { ui.label("Subtitle:"); ui.text_edit_singleline(&mut b.subtitle); });
            colour(ui, "Background:", &mut b.background);
            colour(ui, "Text:", &mut b.text);
            colour(ui, "Accent:", &mut b.accent);
            ui.horizontal(|ui| { ui.label("Show for"); ui.add(egui::Slider::new(&mut b.seconds, 0..=10).suffix(" s")); });
            ui.horizontal(|ui| {
                ui.label("Progress:");
                for (v, l) in [("bar", "Bar"), ("dots", "Dots"), ("none", "None")] { ui.radio_value(&mut b.progress, v.to_string(), l); }
            });
            ui.horizontal(|ui| {
                if ui.button("Choose logo...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("Picture", &["png", "jpg", "jpeg"]).pick_file() {
                        if let Err(e) = self.recipe.set_logo_file(&p) { self.error = Some(format!("{e:#}")); }
                    }
                }
                if self.recipe.boot.logo.is_some() && ui.button("Remove logo").clicked() { self.recipe.boot.logo = None; }
            });
            self.preview(&mut cols[1]);
        });
        self.next(ui, Step::System, "Next: system settings  >");
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let b = self.recipe.boot.clone();
        if self.logo_texture.as_ref().map(|t| &t.0) != Some(&b.logo) {
            self.logo_texture = self.recipe.logo_rgba().ok().flatten().map(|(w, h, px)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                (b.logo.clone(), ui.ctx().load_texture("logo", img, Default::default()))
            });
            if self.logo_texture.is_none() { self.logo_texture = None; }
        }
        let w = ui.available_width().min(520.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, w * 0.625), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 6.0, rgb(b.background));
        let s = w / 1280.0;
        let mid = rect.center().y;
        if let Some((_, t)) = &self.logo_texture {
            let sz = t.resolution_vec2() * s * 2.0;
            p.image(t.id(), egui::Rect::from_center_size(egui::pos2(rect.center().x, mid - 40.0 * s * 2.0 - sz.y / 2.0), sz),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        p.text(egui::pos2(rect.center().x, mid), egui::Align2::CENTER_CENTER, &b.title, egui::FontId::monospace(48.0 * s * 2.0), rgb(b.text));
        p.text(egui::pos2(rect.center().x, mid + 50.0 * s * 2.0), egui::Align2::CENTER_CENTER, &b.subtitle, egui::FontId::monospace(16.0 * s * 2.0), rgb(b.text));
        let y = mid + 90.0 * s * 2.0;
        match b.progress.as_str() {
            "bar" => { p.rect_filled(egui::Rect::from_min_size(egui::pos2(rect.center().x - 80.0 * s * 2.0, y), egui::vec2(100.0 * s * 2.0, 4.0)), 0.0, rgb(b.accent)); }
            "dots" => for d in 0..5 { p.circle_filled(egui::pos2(rect.center().x + (d as f32 - 2.0) * 16.0 * s * 2.0, y), 3.5, if d == 1 { rgb(b.accent) } else { rgb(b.text) }); },
            _ => {}
        }
        ui.label(RichText::new("Preview (the real screen may use a slightly different font)").weak());
    }

    fn page_system(&mut self, ui: &mut egui::Ui) {
        heading(ui, "System settings", "Choose how your system behaves.");
        match self.recipe.kind {
            Kind::Linux => {
                let l = &mut self.recipe.linux;
                ui.horizontal(|ui| { ui.label("Computer name:"); ui.text_edit_singleline(&mut l.hostname); });
                ui.label("Welcome message:");
                ui.add(egui::TextEdit::multiline(&mut l.welcome).desired_rows(3).desired_width(480.0));
                ui.checkbox(&mut l.network, "Connect to the internet automatically");
                ui.label("Commands to run at every start (optional):");
                ui.add(egui::TextEdit::multiline(&mut l.startup_script).desired_rows(4).desired_width(480.0).code_editor());
                ui.separator();
                ui.label(RichText::new("Kernel settings").strong());
                ui.checkbox(&mut l.quiet, "Quiet start-up (hide technical messages)");
                ui.checkbox(&mut l.safe_graphics, "Safe graphics mode (use if the screen stays black)");
                ui.checkbox(&mut l.single_cpu, "Use only one processor core");
                ui.collapsing("Advanced: extra kernel parameters", |ui| {
                    ui.label("For experts. Added to the Linux kernel's command line.");
                    ui.text_edit_singleline(&mut l.extra_parameters);
                });
                ui.label(RichText::new(format!("Command line: {}", image_builder::linux_cmdline(&self.recipe))).weak().small());
            }
            Kind::Kernel => {
                let k = &mut self.recipe.kernel;
                ui.horizontal(|ui| { ui.label("Welcome message:"); ui.text_edit_singleline(&mut k.welcome); });
                ui.horizontal(|ui| { ui.label("Prompt:"); ui.text_edit_singleline(&mut k.prompt); });
                ui.horizontal(|ui| { ui.label("Run at start:"); ui.text_edit_singleline(&mut k.autorun); });
                ui.label(RichText::new("Several commands can be separated with ;  for example:  about; mem").weak());
                ui.label("Commands people can use:");
                for c in KERNEL_COMMANDS {
                    let mut on = k.commands.iter().any(|x| x == c);
                    if ui.checkbox(&mut on, *c).changed() {
                        k.commands.retain(|x| x != c);
                        if on { k.commands.push(c.to_string()); }
                    }
                }
                ui.separator();
                ui.add_enabled_ui(self.recipe.arch == Arch::X86_64, |ui| {
                    ui.checkbox(&mut self.recipe.kernel.standalone, "Standalone mode (experimental): the kernel uses its own drivers instead of the computer's firmware");
                });
                ui.label(RichText::new("Standalone mode needs a PS/2 keyboard or the computer's USB keyboard emulation, and is only available for Intel / AMD.").weak());
            }
            Kind::Iso => { ui.label("An existing OS keeps its own settings. You can change how much memory the test machine gets on the Test page."); }
        }
        self.next(ui, Step::Test, "Next: test it  >");
    }

    fn page_test(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Test it in a virtual machine", "A virtual machine is a pretend computer in a window. Nothing on your real computer can be harmed.");
        let checks = vm::check(self.recipe.arch);
        if checks.qemu.is_none() || checks.firmware.is_none() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new("The virtual machine program (QEMU) is needed first.").strong());
                ui.label(vm::qemu_install_hint());
                if checks.qemu.is_some() { ui.label("QEMU is installed, but its start-up firmware (OVMF / AAVMF) is missing."); }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Memory:");
            ui.add(egui::Slider::new(&mut self.recipe.vm.memory_mb, 256..=16384).logarithmic(true).suffix(" MB"));
            ui.label("Processors:");
            ui.add(egui::DragValue::new(&mut self.recipe.vm.cpus).range(1..=16));
        });
        let can_run = checks.qemu.is_some() && checks.firmware.is_some() && self.busy.is_none();
        ui.horizontal(|ui| {
            if self.vm.is_none() {
                let label = if self.image_is_current() { "Start the virtual machine" } else if self.recipe.kind == Kind::Iso { "Start the virtual machine" } else { "Build and start" };
                if ui.add_enabled(can_run, egui::Button::new(RichText::new(label).size(18.0))).clicked() {
                    if self.image_is_current() { self.start_vm(); } else { self.start_build(); self.vm_started = None; self.status = "Will start when ready.".into(); }
                }
            } else {
                if ui.button(RichText::new("Stop").size(18.0)).clicked() { self.stop_vm(); }
                if ui.button("Restart fresh").clicked() { self.restart_from_snapshot(None); }
            }
        });
        // Start automatically once a build kicked off from this page finishes.
        if self.vm.is_none() && self.busy.is_none() && self.image_is_current() && self.status == "Will start when ready." && self.error.is_none() {
            self.status = "Ready.".into();
            self.start_vm();
        }
        if self.recipe.kind == Kind::Iso && self.recipe.iso.is_some() && self.image.is_none() {
            ui.label(RichText::new("The ISO boots in a test machine with an empty 16 GB virtual disk to install onto.").weak());
        }
        ui.separator();
        ui.label(RichText::new("Snapshots").strong());
        ui.label(RichText::new("A snapshot saves the test disk so you can go back to it later.").weak());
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
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Log").strong());
            if let Some(t) = self.vm_started { if self.vm.is_some() { ui.label(format!("running for {}s", t.elapsed().as_secs())); } }
            if ui.button("Copy log").clicked() { ui.ctx().copy_text(self.log_text.clone()); }
            if ui.button("Save log...").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_file_name("oskit-log.txt").save_file() { let _ = std::fs::write(p, &self.log_text); }
            }
        });
        egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
            let mut t = if self.log_text.trim().is_empty() { "The log shows messages from the system's serial port. It stays empty until something is written there.".to_string() } else { self.log_text.clone() };
            ui.add(egui::TextEdit::multiline(&mut t).code_editor().desired_width(f32::INFINITY).interactive(false));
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
