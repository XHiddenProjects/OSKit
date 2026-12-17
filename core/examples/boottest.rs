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
    let o = vm::Options { arch, memory_mb: 1024, cpus: 2, headless: true, log: dir.join("serial.log"), qmp_port: Some(14000 + std::process::id() as u16 % 1000), cdrom: None };
    let mut v = vm::Vm::start(Some(&sess.layer()), &dir, &o)?;
    let want = if r.kind == Kind::Linux { "BusyBox v1" } else if r.kernel.standalone { "OSKIT_STANDALONE" } else { "OSKIT_READY" };
    let t = if arch == Arch::Aarch64 { 300 } else { 120 };
    std::thread::sleep(Duration::from_millis(500));
    eprintln!("qemu said: {}", v.error_text());
    let ok = v.wait_for(want, Duration::from_secs(t));
    eprintln!("--- serial log ---\n{}\n------------------", v.log_text());
    if ok && r.kind == Kind::Kernel {
        std::thread::sleep(Duration::from_secs(4));
        v.send_text("calc 6 + 7\n")?;
        std::thread::sleep(Duration::from_secs(3));
    }
    if let Some(p) = a.get(3) {
        v.screenshot(std::path::Path::new(p))?;
    }
    eprintln!("{}", if ok { format!("PASS: saw {want}") } else { format!("FAIL: never saw {want}") });
    std::process::exit(if ok { 0 } else { 1 });
}
