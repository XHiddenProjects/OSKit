//! Builds an image for each system type and boots it in QEMU.
//! Usage: boottest <x86_64|aarch64> <linux|kernel|standalone> [screenshot.ppm]
use oskit_core::{image_builder, vm, Arch, Kind, Recipe};
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let arch = if a[1] == "aarch64" { Arch::Aarch64 } else { Arch::X86_64 };
    let mut r = Recipe { arch, ..Recipe::default() };
    r.boot.seconds = 1;
    r.linux.startup_script = "echo startup-script-ran".into();
    match a[2].as_str() {
        "linux" => {}
        "kernel" => r.kind = Kind::Kernel,
        "menu" | "menutimeout" => {
            r.kind = Kind::Kernel;
            r.menu.enabled = true;
            r.menu.entries = oskit_core::recipe::BootMenu::suggested(Kind::Kernel);
            r.menu.seconds = if a[2] == "menu" { 120 } else { 3 };
            r.menu.default_entry = 2;
            r.kernel.custom_commands = vec![oskit_core::recipe::CustomCommand { name: "hi".into(), output: "Hello from a custom command".into() }];
            r.kernel.text_scale = 2;
            r.boot.gradient = true;
            r.boot.footer = "OSKit test build".into();
        }
        _ => {
            r.kind = Kind::Kernel;
            r.kernel.standalone = true;
        }
    }
    let dir = std::env::temp_dir().join(format!("oskit-bt-{}-{}", a[1], a[2]));
    std::fs::create_dir_all(&dir)?;
    let img = dir.join("os.img");
    image_builder::build(&r, &img, &|s| eprintln!("build: {s}"))?;
    let sess = vm::Session::new(&dir, &img)?;
    sess.reset()?;
    let mut o = vm::Options::new(arch, 1024, 2, dir.join("serial.log"));
    o.headless = true;
    o.qmp_port = Some(14000 + std::process::id() as u16 % 1000);
    let mut v = vm::Vm::start(Some(&sess.layer()), &dir, &o)?;
    let want = if a[2] == "menu" { "OSKIT_MENU entry=1" } else if a[2] == "menutimeout" { "OSKIT_MENU entry=2" } else if r.kind == Kind::Linux { "BusyBox v1" } else if r.kernel.standalone { "OSKIT_STANDALONE" } else { "OSKIT_READY" };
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
    let ok = v.wait_for(want, Duration::from_secs(t));
    eprintln!("--- serial log ---\n{}\n------------------", v.log_text());
    if ok && r.kind == Kind::Kernel {
        std::thread::sleep(Duration::from_secs(4));
        v.send_text(if a[2].starts_with("menu") { "hi\nsysinfo\n" } else { "calc 6 + 7\n" })?;
        std::thread::sleep(Duration::from_secs(3));
    }
    if let Some(p) = a.get(3) {
        v.screenshot(std::path::Path::new(p))?;
    }
    eprintln!("{}", if ok { format!("PASS: saw {want}") } else { format!("FAIL: never saw {want}") });
    std::process::exit(if ok { 0 } else { 1 });
}
