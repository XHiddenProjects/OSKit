//! Builds an image for each system type and boots it in QEMU.
//! Usage: boottest <x86_64|aarch64> <linux|kernel|standalone> [screenshot.ppm]
use oskit_core::{image_builder, vm, Arch, Kind, Recipe};
use std::time::Duration;

/// A password made up for each run (letters and digits only, so the test can type it).
fn test_password() -> String {
    format!("pw{:08}x", std::process::id())
}

fn main() -> anyhow::Result<()> {
    if let Ok(d) = std::env::var("OSKIT_SIGN_DIR") {
        oskit_core::secureboot::set_signing(Some(std::path::PathBuf::from(d)));
    }
    let a: Vec<String> = std::env::args().collect();
    let arch = if a[1] == "aarch64" { Arch::Aarch64 } else { Arch::X86_64 };
    let mut r = Recipe { arch, ..Recipe::default() };
    r.boot.seconds = 1;
    r.linux.startup_script = "echo startup-script-ran".into();
    match a[2].as_str() {
        "linux" => {}
        "kernel" | "blink" => r.kind = Kind::Kernel,
        "menu" | "menutimeout" => {
            r.kind = Kind::Kernel;
            r.menu.enabled = true;
            r.menu.entries = oskit_core::recipe::BootMenu::suggested(Kind::Kernel);
            r.menu.seconds = if a[2] == "menu" { 120 } else { 3 };
            r.menu.default_entry = 2;
            r.kernel.custom_commands = vec![oskit_core::recipe::CustomCommand { name: "hi".into(), output: "Hello from a custom command".into(), script: String::new() }];
            r.kernel.text_scale = 2;
            r.boot.gradient = true;
            r.boot.footer = "OSKit test build".into();
        }
        "script" => {
            r.kind = Kind::Kernel;
            r.kernel.standalone = true;
            r.kernel.custom_commands = vec![oskit_core::recipe::CustomCommand {
                name: "sum".into(),
                output: String::new(),
                script: "let t = 0\nfor i in 1..arg(1) + 1 { t += i }\nprint \"Sum is\", t".into(),
            }];
        }
        "programs" => {
            use oskit_core::recipe::{Lang, Program};
            use oskit_core::toolchain::{starter, Target};
            r.linux.startup_script = "{ hello-c; hello-go; hello-rs; hello-osl; echo programs-done; } > /dev/ttyS0 2>&1".into();
            r.programs = [(Lang::C, "hello-c"), (Lang::Go, "hello-go"), (Lang::Rust, "hello-rs"), (Lang::Osl, "hello-osl")]
                .iter()
                .map(|(l, n)| Program { name: n.to_string(), lang: *l, source: starter(*l, Target::Linux).to_string(), binary: String::new() })
                .collect();
        }
        "oslboot" => {
            r.kind = Kind::Kernel;
            r.kernel.custom.enabled = true;
            r.kernel.custom.lang = oskit_core::recipe::Lang::Osl;
            r.kernel.custom.source = oskit_core::osl::SAMPLE.replace("fn main() {", "fn main() {\n    write(\"Name? \")\n    let who = input()\n    print(\"Hi\", who)").to_string();
        }
        "custom" => {
            r.kind = Kind::Kernel;
            r.kernel.custom.enabled = true;
            r.kernel.custom.lang = oskit_core::recipe::Lang::C;
            r.kernel.custom.source = oskit_core::toolchain::starter(oskit_core::recipe::Lang::C, oskit_core::toolchain::Target::Uefi).to_string();
        }
        "login" => {
            r.kind = Kind::Kernel;
            r.set_password(&test_password())?;
        }
        "desktop" => {
            r.kind = Kind::Kernel;
            r.kernel.desktop = true;
            r.boot.gradient = true;
            r.kernel.desktop_apps = vec![oskit_core::recipe::DesktopApp { name: "Notes".into(), text: "Hello from a desktop app.\nSecond line.".into(), ..Default::default() }];
        }
        "deskdock" | "desksidebar" | "deskmobile" => {
            use oskit_core::recipe::DesktopLayout;
            r.kind = Kind::Kernel;
            r.kernel.desktop = true;
            let t = &mut r.kernel.desktop_theme;
            t.layout = match a[2].as_str() { "deskdock" => DesktopLayout::Dock, "desksidebar" => DesktopLayout::Sidebar, _ => DesktopLayout::Mobile };
            t.corners = 2;
            t.controls_left = a[2] == "deskdock";
            t.icon_size = if a[2] == "deskmobile" { 3 } else { 2 };
            r.kernel.desktop_apps = vec![oskit_core::recipe::DesktopApp { name: "Notes".into(), text: "Hello from a desktop app.\nSecond line.".into(), ..Default::default() }];
        }
        "fullos" | "installdisk" | "mouse" | "browser" | "server" => {
            r = Recipe::templates().into_iter().find(|t| t.0 == "Full operating system").unwrap().2;
            r.arch = arch;
            r.boot.seconds = 1;
            r.kernel.desktop_theme.min_password = 8;
            let wp = std::env::temp_dir().join(format!("wall-{}.png", std::process::id()));
            image::RgbImage::from_fn(640, 360, |x, y| image::Rgb([(x / 3) as u8, (y / 2) as u8, 160])).save(&wp).unwrap();
            r.set_wallpaper_file(&wp).unwrap();
        }
        "desk2" => {
            use oskit_core::recipe::DesktopApp;
            r.kind = Kind::Kernel;
            r.kernel.desktop = true;
            let t = &mut r.kernel.desktop_theme;
            t.terminal = false;
            t.taskbar_top = true;
            t.icon_size = 3;
            t.accent = [255, 140, 60];
            t.wallpaper = [20, 10, 40];
            t.wallpaper2 = [90, 30, 90];
            t.label = "My Desk".into();
            r.kernel.desktop_apps = vec![
                DesktopApp { name: "Notes".into(), text: "note".into(), ..Default::default() },
                DesktopApp { name: "Sys".into(), command: "sysinfo".into(), ..Default::default() },
            ];
        }
        "advanced" => {
            use oskit_core::recipe::KernelFile;
            r.kind = Kind::Kernel;
            r.kernel.standalone = true;
            r.kernel.files = vec![
                KernelFile { name: "README".into(), text: "preloaded-ok".into() },
                KernelFile { name: "boot.sh".into(), text: "echo sourced-ok\nset Y=9".into() },
            ];
        }
        "secure" => {
            r.set_password(&test_password())?;
            r.security.hardened_kernel = true;
            r.security.hardened_settings = true;
            r.security.limit_tools = true;
        }
        _ => {
            r.kind = Kind::Kernel;
            r.kernel.standalone = true;
        }
    }
    let dir = std::env::temp_dir().join(format!("oskit-bt-{}-{}", a[1], a[2]));
    std::fs::create_dir_all(&dir)?;
    let img = dir.join("os.img");
    image_builder::build_with(&r, &img, &|s| eprintln!("build: {s}"), true)?;
    let sess = vm::Session::new(&dir, &img)?;
    sess.reset()?;
    let mut o = vm::Options::new(arch, 1024, 2, dir.join("serial.log"));
    o.headless = true;
    o.pointer = a[2] == "mouse";
    if a[2] == "server" {
        o.forward = Some((18080, 8080));
    }
    if a[2] == "installdisk" {
        o.extra_disk = sess.extra_disk(1)?;
    }
    o.qmp_port = Some(14000 + std::process::id() as u16 % 1000);
    let mut v = vm::Vm::start(Some(&sess.layer()), &dir, &o)?;
    let want = if a[2] == "programs" { "programs-done" } else if a[2] == "login" { "OSKIT_UNLOCKED" } else if a[2] == "desktop" || a[2].starts_with("desk") && a[2] != "desk2" { "OSKIT_APP Notes" } else if a[2] == "desk2" { "OSKIT_APP Sys" } else if a[2] == "secure" { "Password:" } else if a[2] == "fullos" || a[2] == "installdisk" || a[2] == "mouse" || a[2] == "browser" || a[2] == "server" { "OSKIT_OS" } else if a[2] == "menu" { "OSKIT_MENU entry=1" } else if a[2] == "menutimeout" { "OSKIT_MENU entry=2" } else if r.kind == Kind::Linux { "BusyBox v1" } else if r.kernel.standalone { "OSKIT_STANDALONE" } else { "OSKIT_READY" };
    let t = if arch == Arch::Aarch64 { 300 } else { 120 };
    std::thread::sleep(Duration::from_millis(500));
    eprintln!("qemu said: {}", v.error_text());
    if a[2] == "menu" {
        // Wait for the menu, then choose the second entry with the keyboard.
        v.wait_for("OSKIT_BOOT", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(8));
        // Default is entry 2; one "up" selects entry 1.
        v.send_key("up")?;
        std::thread::sleep(Duration::from_millis(300));
        v.send_key("ret")?;
    }
    if a[2] == "blink" {
        v.wait_for("OSKIT_READY", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(4));
        let mut shots = Vec::new();
        for i in 0..6 {
            let p = dir.join(format!("blink{i}.ppm"));
            v.screenshot(&p)?;
            shots.push(std::fs::read(&p)?);
            std::thread::sleep(Duration::from_millis(250));
        }
        let distinct = shots.iter().enumerate().filter(|(i, x)| !shots[..*i].contains(x)).count();
        eprintln!("{}", if distinct >= 2 { format!("PASS: cursor blinks ({distinct} different frames)") } else { "FAIL: the screen never changed".to_string() });
        std::process::exit(i32::from(distinct < 2));
    }
    if a[2] == "custom" || a[2] == "oslboot" {
        let started = v.wait_for("OSKIT_CUSTOM_START", Duration::from_secs(90));
        std::thread::sleep(Duration::from_secs(3));
        if a[2] == "oslboot" {
            v.send_text("bob\n")?;
            std::thread::sleep(Duration::from_secs(2));
        }
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(p))?;
        }
        if a[2] == "custom" {
            v.send_key("ret")?;
        }
        let returned = v.wait_for("OSKIT_CUSTOM_RETURNED", Duration::from_secs(30));
        eprintln!("started: {started}, returned: {returned}");
        eprintln!("{}", if started && returned { "PASS: own C program ran" } else { "FAIL: own program" });
        std::process::exit(i32::from(!(started && returned)));
    }
    if a[2] == "script" {
        v.wait_for("OSKIT_STANDALONE", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(4));
        v.send_text("sum 5\n")?;
        let a1 = v.wait_for("Sum is 15", Duration::from_secs(20));
        // Copy and paste: type, cut with Ctrl+X, press Enter on the empty line, paste with Ctrl+V.
        v.send_text("echo pasted-ok")?;
        v.send_chord(&["ctrl", "x"])?;
        std::thread::sleep(Duration::from_millis(300));
        v.send_text("\n")?;
        std::thread::sleep(Duration::from_millis(500));
        v.send_chord(&["ctrl", "v"])?;
        v.send_text("\n")?;
        let a2 = v.wait_for("pasted-ok", Duration::from_secs(20));
        eprintln!("script: {a1}, clipboard: {a2}");
        eprintln!("--- serial log ---\n{}\n------------------", v.log_text());
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(p))?;
        }
        eprintln!("{}", if a1 && a2 { "PASS: script and clipboard" } else { "FAIL: script or clipboard" });
        std::process::exit(if a1 && a2 { 0 } else { 1 });
    }
    if a[2] == "login" {
        v.wait_for("OSKIT_READY", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(3));
        v.send_text("wrong-password\n")?;
        if !v.wait_for("OSKIT_WRONG_PASSWORD", Duration::from_secs(60)) {
            eprintln!("FAIL: a wrong password was not refused");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_secs(2));
        v.send_text(&format!("{}\n", test_password()))?;
    }
    if a[2] == "fullos" || a[2] == "installdisk" || a[2] == "mouse" || a[2] == "browser" || a[2] == "server" {
        let pw = test_password();
        v.wait_for("OSKIT_OS", Duration::from_secs(90));
        std::thread::sleep(Duration::from_secs(3));
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.1welcome.ppm")))?;
        }
        let key = |v: &vm::Vm, k: &str| -> anyhow::Result<()> { v.send_key(k)?; std::thread::sleep(Duration::from_millis(350)); Ok(()) };
        key(&v, "ret")?; // Get started
        for _ in 0..3 { key(&v, "ret")?; } // region: zone, clock, continue
        if a[2] == "server" { for _ in 0..3 { key(&v, "right")?; } } // use: Server
        for _ in 0..2 { key(&v, "ret")?; } // how it will be used: pick, continue
        for _ in 0..2 { key(&v, "ret")?; } // computer name: field, continue
        v.send_text("Tester")?; key(&v, "tab")?;
        v.send_text("tester")?; key(&v, "tab")?;
        v.send_text(&pw)?; key(&v, "tab")?;
        v.send_text(&pw)?; key(&v, "tab")?;
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.2account.ppm")))?;
        }
        key(&v, "ret")?; // create account
        for _ in 0..4 { key(&v, "ret")?; } // privacy: three picks, continue
        key(&v, "esc")?; // skip network
        for _ in 0..5 { key(&v, "ret")?; } // apps
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.3apps.ppm")))?;
        }
        key(&v, "ret")?; // continue -> review
        if let Some(p) = a.get(3) {
            std::thread::sleep(Duration::from_millis(500));
            v.screenshot(std::path::Path::new(&format!("{p}.3review.ppm")))?;
        }
        key(&v, "ret")?; // Install
        let installed = v.wait_for("OSKIT_INSTALLED", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(1));
        key(&v, "ret")?; // all done
        let signin = v.wait_for("OSKIT_SIGNIN", Duration::from_secs(20));
        std::thread::sleep(Duration::from_secs(1));
        v.send_text("wrong-password-1")?; key(&v, "ret")?; key(&v, "ret")?;
        std::thread::sleep(Duration::from_secs(2));
        let refused = !v.log_text().contains("OSKIT_SIGNED_IN");
        v.send_text(&pw)?; key(&v, "ret")?; key(&v, "ret")?;
        let signed = v.wait_for("OSKIT_SIGNED_IN", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(1));
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.4home.ppm")))?;
        }
        if a[2] == "server" {
            for _ in 0..10 { key(&v, "right")?; }
            key(&v, "ret")?; // Network and Servers
            std::thread::sleep(Duration::from_secs(1));
            for _ in 0..4 { key(&v, "down")?; }
            key(&v, "ret")?; // Open: web server
            std::thread::sleep(Duration::from_secs(1));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.5ask.ppm")))?; }
            key(&v, "ret")?; // Turn on
            std::thread::sleep(Duration::from_secs(8));
            let get = |path: &str| -> String {
                use std::io::{Read, Write};
                let Ok(mut s) = std::net::TcpStream::connect("127.0.0.1:18080") else { return "connect failed".into() };
                let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
                let _ = s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes());
                let mut o = String::new();
                let _ = s.read_to_string(&mut o);
                o
            };
            let r1 = get("/");
            std::thread::sleep(Duration::from_secs(1));
            let r2 = get("/..%2f..%2fusers.txt");
            std::thread::sleep(Duration::from_secs(1));
            let r3 = get("/nothing.txt");
            eprintln!("--- {}\n--- {}\n--- {}", r1.lines().next().unwrap_or(""), r2.lines().next().unwrap_or(""), r3.lines().next().unwrap_or(""));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.6served.ppm")))?; }
            for _ in 0..2 { key(&v, "down")?; }
            key(&v, "ret")?; // Open: privacy tunnel notice
            std::thread::sleep(Duration::from_secs(1));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7notice.ppm")))?; }
            let ok = r1.starts_with("HTTP/1.1 200") && r1.contains("Shared files") && r2.starts_with("HTTP/1.1 400") && r3.starts_with("HTTP/1.1 404");
            eprintln!("{}", if ok { "PASS: web server answered" } else { "FAIL: web server" });
            std::process::exit(i32::from(!ok));
        }
        if a[2] == "browser" {
            let mut srv = std::process::Command::new("python3").args(["-m", "http.server", "80", "--directory", "/tmp/www"]).stdout(std::process::Stdio::null()).stderr(std::fs::File::create("/tmp/http-test.log")?).spawn()?;
            std::thread::sleep(Duration::from_secs(1));
            for _ in 0..8 { key(&v, "right")?; }
            key(&v, "ret")?; // Browser (home page cannot be reached: a notice appears)
            std::thread::sleep(Duration::from_secs(40));
            key(&v, "ret")?; // close the notice
            std::thread::sleep(Duration::from_secs(1));
            key(&v, "ret")?; // menu
            key(&v, "ret")?; // Go to address
            v.send_text("10.0.2.2")?; key(&v, "tab")?; key(&v, "ret")?;
            std::thread::sleep(Duration::from_secs(8));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.5browser.ppm")))?; }
            v.send_text("1")?;
            std::thread::sleep(Duration::from_secs(25));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.6link.ppm")))?; }
            let mut relay = std::process::Command::new("python3").args(["docs/relay/oskit-relay.py", "--port", "8088", "--allow-private"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()?;
            std::thread::sleep(Duration::from_secs(1));
            key(&v, "ret")?; // menu
            std::thread::sleep(Duration::from_millis(700));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7menu.ppm")))?; }
            for _ in 0..8 { key(&v, "down")?; }
            key(&v, "ret")?; // Settings and privacy
            for _ in 0..6 { key(&v, "tab")?; }
            v.send_text("10.0.2.2:8088")?;
            key(&v, "tab")?; key(&v, "right")?; // Hide my IP: On
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7settings.ppm")))?; }
            key(&v, "tab")?; key(&v, "tab")?; key(&v, "ret")?; // Save
            std::thread::sleep(Duration::from_secs(1));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7saved.ppm")))?; }
            key(&v, "ret")?; std::thread::sleep(Duration::from_millis(700));
            key(&v, "ret")?; std::thread::sleep(Duration::from_millis(700)); // menu > Go to address
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7goto.ppm")))?; }
            v.send_text("oskit.test")?; key(&v, "tab")?; key(&v, "ret")?;
            std::thread::sleep(Duration::from_secs(10));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7relay.ppm")))?; }
            let _ = relay.kill();
            let _ = srv.kill();
            println!("DONE: browser screenshots saved");
            std::process::exit(0);
        }
        if a[2] == "mouse" {
            let mv = |v: &vm::Vm, x: f64, y: f64| { let r = v.qmp("input-send-event", serde_json::json!({"events":[{"type":"abs","data":{"axis":"x","value":(x/1280.0*32767.0) as i64}},{"type":"abs","data":{"axis":"y","value":(y/800.0*32767.0) as i64}}]})); eprintln!("qmp: {:?}", r.map(|j| j.to_string())); std::thread::sleep(Duration::from_millis(400)); };
            let click = |v: &vm::Vm| { let _ = v.qmp("input-send-event", serde_json::json!({"events":[{"type":"btn","data":{"down":true,"button":"left"}}]})); std::thread::sleep(Duration::from_millis(150)); let _ = v.qmp("input-send-event", serde_json::json!({"events":[{"type":"btn","data":{"down":false,"button":"left"}}]})); std::thread::sleep(Duration::from_millis(600)); };
            mv(&v, 1000.0, 500.0); // arrow over empty desktop
            for _ in 0..5 { let r = v.qmp("human-monitor-command", serde_json::json!({"command-line":"mouse_move 30 20"})); eprintln!("rel: {:?}", r.map(|j| j.to_string())); std::thread::sleep(Duration::from_millis(200)); }
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.4cursor.ppm")))?; }
            mv(&v, 105.0, 124.0);
            let _ = v.qmp("input-send-event", serde_json::json!({"events":[{"type":"btn","data":{"down":true,"button":"right"}}]})); std::thread::sleep(Duration::from_millis(150));
            let _ = v.qmp("input-send-event", serde_json::json!({"events":[{"type":"btn","data":{"down":false,"button":"right"}}]})); std::thread::sleep(Duration::from_millis(800));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.4ctx.ppm")))?; }
            key(&v, "down")?; key(&v, "ret")?; // Pin to taskbar
            std::thread::sleep(Duration::from_millis(800));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.4pinned.ppm")))?; }
            mv(&v, 275.0, 124.0); click(&v); // Settings icon (second)
            let settings = v.wait_for("OSKIT_APP Settings", Duration::from_secs(10));
            // Click the "x" close button of the card at its top-right, then the Calculator icon.
            std::thread::sleep(Duration::from_secs(1));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.4settings.ppm")))?; }
            mv(&v, 640.0, 400.0); click(&v);
            let before = v.log_text().len();
            let _ = before;
            eprintln!("mouse: settings-by-click={settings}");
            std::thread::sleep(Duration::from_millis(500));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.4after.ppm")))?; }
            if settings { println!("PASS: mouse clicks work"); std::process::exit(0); } else { println!("FAIL: mouse"); std::process::exit(1); }
        }
        key(&v, "ret")?; // Files
        let files = v.wait_for("OSKIT_APP Files", Duration::from_secs(10));
        std::thread::sleep(Duration::from_secs(1));
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.5files.ppm")))?;
        }
        key(&v, "esc")?;
        key(&v, "right")?; key(&v, "ret")?; // Settings
        let settings = v.wait_for("OSKIT_APP Settings", Duration::from_secs(10));
        key(&v, "ret")?; // Accounts
        std::thread::sleep(Duration::from_secs(1));
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.6accounts.ppm")))?;
        }
        eprintln!("installed={installed} signin={signin} wrong-refused={refused} signed={signed} files={files} settings={settings}");
        let first = installed && signin && refused && signed && files && settings;
        if a[2] == "installdisk" {
            key(&v, "esc")?;
            for _ in 0..5 { key(&v, "down")?; }
            key(&v, "ret")?; // Install on this computer
            std::thread::sleep(Duration::from_secs(1));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.7disks.ppm")))?; }
            key(&v, "ret")?; // choose the first disk
            v.send_text("ERASE")?; key(&v, "tab")?;
            v.send_text(&pw)?; key(&v, "tab")?;
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.8confirm.ppm")))?; }
            key(&v, "ret")?;
            let done = v.wait_for("OSKIT_INSTALL_DONE", Duration::from_secs(240));
            std::thread::sleep(Duration::from_secs(2));
            if let Some(p) = a.get(3) { v.screenshot(std::path::Path::new(&format!("{p}.9done.ppm")))?; }
            drop(v);
            std::thread::sleep(Duration::from_secs(2));
            // Start again with ONLY the new disk (the USB stick is "taken out").
            let vars = std::fs::read(dir.join("firmware-vars.fd")).unwrap_or_default();
            let utf16: Vec<u8> = "Boot0100".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
            let entry = vars.windows(utf16.len()).any(|w| w == utf16.as_slice());
            let mut o2 = vm::Options::new(arch, 1024, 2, dir.join("serial2.log"));
            o2.headless = true;
            o2.qmp_port = Some(15000 + std::process::id() as u16 % 1000);
            let disk = sess.extra_disk(1)?.unwrap();
            let mut v2 = vm::Vm::start(Some(&disk), &dir, &o2)?;
            let again = v2.wait_for("OSKIT_SIGNIN", Duration::from_secs(120));
            std::thread::sleep(Duration::from_secs(2));
            v2.send_text(&pw)?; key(&v2, "ret")?; key(&v2, "ret")?;
            let in2 = v2.wait_for("OSKIT_SIGNED_IN", Duration::from_secs(60));
            eprintln!("install: done={done} boot-entry-saved={entry} booted-from-new-disk={again} signed-in={in2}");
            let ok = first && done && again && in2;
            eprintln!("{}", if ok { "PASS: installed to a disk and booted from it" } else { "FAIL: install to disk" });
            std::process::exit(i32::from(!ok));
        }
        // Second start from the same disk: it must remember the account and not install again.
        drop(v);
        std::thread::sleep(Duration::from_secs(2));
        let mut o2 = vm::Options::new(arch, 1024, 2, dir.join("serial2.log"));
        o2.headless = true;
        o2.qmp_port = Some(15000 + std::process::id() as u16 % 1000);
        let mut v2 = vm::Vm::start(Some(&sess.layer()), &dir, &o2)?;
        let again = v2.wait_for("OSKIT_SIGNIN", Duration::from_secs(90));
        let reinstalled = v2.log_text().contains("OSKIT_INSTALLED");
        std::thread::sleep(Duration::from_secs(2));
        v2.send_text(&pw)?; key(&v2, "ret")?; key(&v2, "ret")?;
        let again_in = v2.wait_for("OSKIT_SIGNED_IN", Duration::from_secs(60));
        eprintln!("second boot: signin={again} reinstalled={reinstalled} signed={again_in}");
        let ok = first && again && !reinstalled && again_in;
        eprintln!("{}", if ok { "PASS: full operating system installed, signed in, remembered" } else { "FAIL: full operating system" });
        std::process::exit(i32::from(!ok));
    }
    if a[2] == "advanced" {
        v.wait_for("OSKIT_STANDALONE", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(4));
        let mut steps: Vec<(&str, &str)> = vec![
            ("set X=7\n", ""),
            ("echo val $X\n", "val 7"),
            ("alias hi2=echo aliased\n", ""),
            ("hi2 now\n", "aliased now"),
            ("echo made $X > a.txt\n", "Saved a.txt"),
            ("cat a.txt\n", "made 7"),
            ("cat README\n", "preloaded-ok"),
            ("source boot.sh\n", "sourced-ok"),
            ("echo $Y\n", ""),
            ("ls\n", "3 file(s)"),
            ("lspci\n", "device(s)"),
            ("hexdump a.txt\n", "6d 61 64 65"),
        ];
        let mut ok = true;
        for (cmd, expect) in steps.drain(..) {
            v.send_text(cmd)?;
            let got = expect.is_empty() || v.wait_for(expect, Duration::from_secs(15));
            std::thread::sleep(Duration::from_millis(400));
            eprintln!("{} {:?}", if got { "ok  " } else { "FAIL" }, cmd);
            ok &= got;
        }
        // Tab completion
        v.send_text("sysi")?;
        v.send_key("tab")?;
        std::thread::sleep(Duration::from_millis(300));
        v.send_text("\n")?;
        let tab = v.wait_for("Kernel:", Duration::from_secs(15));
        eprintln!("{} tab completion", if tab { "ok  " } else { "FAIL" });
        // History: type a line, press Up, Enter.
        v.send_text("echo recalled\n")?;
        std::thread::sleep(Duration::from_millis(600));
        v.send_key("up")?;
        std::thread::sleep(Duration::from_millis(300));
        v.send_key("ret")?;
        std::thread::sleep(Duration::from_secs(1));
        let log = v.log_text();
        let hist = log.matches("recalled").count() >= 4;
        eprintln!("{} history (Up key)", if hist { "ok  " } else { "FAIL" });
        eprintln!("--- serial log ---\n{log}\n------------------");
        ok &= tab && hist;
        eprintln!("{}", if ok { "PASS: advanced kernel" } else { "FAIL: advanced kernel" });
        std::process::exit(i32::from(!ok));
    }
    if a[2] == "desktop" || a[2].starts_with("desk") {
        v.wait_for("OSKIT_DESKTOP", Duration::from_secs(60));
        std::thread::sleep(Duration::from_secs(2));
        if let Some(p) = a.get(3) {
            v.screenshot(std::path::Path::new(&format!("{p}.closed.ppm")))?;
        }
        let n = if a[2] == "desk2" { 3 } else { 3 };
        for k in std::iter::repeat_n("right", n).chain(["ret"]) {
            v.send_key(k)?;
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let ok = v.wait_for(want, Duration::from_secs(t));
    eprintln!("--- serial log ---\n{}\n------------------", v.log_text());
    if ok && r.kind == Kind::Kernel && !(["login", "desktop"].contains(&a[2].as_str()) || a[2].starts_with("desk")) {
        std::thread::sleep(Duration::from_secs(4));
        v.send_text(if a[2].starts_with("menu") { "hi\nsysinfo\n" } else { "calc 6 + 7\n" })?;
        std::thread::sleep(Duration::from_secs(3));
    }
    if let Some(p) = a.get(3) {
        v.screenshot(std::path::Path::new(p))?;
    }
    let ok = ok && (a[2] != "programs" || v.log_text().contains("Sum of the first ten Fibonacci numbers: 143"));
    eprintln!("{}", if ok { format!("PASS: saw {want}") } else { format!("FAIL: never saw {want}") });
    std::process::exit(if ok { 0 } else { 1 });
}
