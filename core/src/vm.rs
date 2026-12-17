//! Runs a disk image in QEMU (a free virtual machine) and keeps snapshots and logs.
use crate::Arch;
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn exe_name(base: &str) -> String {
    if cfg!(windows) { format!("{base}.exe") } else { base.to_string() }
}

/// Finds a QEMU program in the PATH, next to the app, or where installers put it.
pub fn find_tool(base: &str) -> Option<PathBuf> {
    let name = exe_name(base);
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(d) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        dirs.push(d.join("qemu"));
        dirs.push(d.join("../Resources/qemu"));
    }
    for d in ["C:\\Program Files\\qemu", "/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"] {
        dirs.push(d.into());
    }
    dirs.into_iter().map(|d| d.join(&name)).find(|p| p.is_file())
}

/// QEMU treats commas in option values as separators; a doubled comma is a literal one.
fn q(p: &Path) -> String {
    p.display().to_string().replace(',', ",,")
}

pub fn qemu_name(arch: Arch) -> &'static str {
    match arch {
        Arch::X86_64 => "qemu-system-x86_64",
        Arch::Aarch64 => "qemu-system-aarch64",
    }
}

pub fn qemu_install_hint() -> &'static str {
    if cfg!(windows) {
        "Install QEMU from qemu.org (or run: winget install SoftwareFreedomConservancy.QEMU), then restart OSKit."
    } else if cfg!(target_os = "macos") {
        "Install QEMU by running: brew install qemu"
    } else {
        "Install QEMU with your package manager, for example: sudo apt install qemu-system-x86 qemu-system-arm ovmf qemu-efi-aarch64"
    }
}

/// The start-up firmware that lets the virtual machine boot from a GPT/EFI disk.
pub fn find_firmware(arch: Arch, qemu: &Path) -> Option<PathBuf> {
    let share = qemu.parent().map(|p| p.join("share"));
    let share_up = qemu.parent().and_then(Path::parent).map(|p| p.join("share/qemu"));
    let names: &[&str] = match arch {
        Arch::X86_64 => &["OVMF_CODE_4M.fd", "OVMF_CODE.fd", "edk2-x86_64-code.fd", "OVMF.fd"],
        Arch::Aarch64 => &["AAVMF_CODE.fd", "QEMU_EFI.fd", "edk2-aarch64-code.fd"],
    };
    let mut dirs: Vec<PathBuf> = ["/usr/share/OVMF", "/usr/share/AAVMF", "/usr/share/qemu", "/usr/share/edk2/ovmf",
        "/usr/share/edk2/aarch64", "/usr/share/edk2-ovmf/x64", "/usr/share/qemu-efi-aarch64",
        "/opt/homebrew/share/qemu", "/usr/local/share/qemu", "C:\\Program Files\\qemu\\share"]
        .iter().map(PathBuf::from).collect();
    dirs.extend(share);
    dirs.extend(share_up);
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

pub struct Checks {
    pub qemu: Option<PathBuf>,
    pub qemu_img: Option<PathBuf>,
    pub firmware: Option<PathBuf>,
}

pub fn check(arch: Arch) -> Checks {
    let qemu = find_tool(qemu_name(arch));
    let firmware = qemu.as_deref().and_then(|q| find_firmware(arch, q));
    Checks { qemu, qemu_img: find_tool("qemu-img"), firmware }
}

pub struct Options {
    pub arch: Arch,
    pub memory_mb: u32,
    pub cpus: u8,
    /// No window: used for automatic tests.
    pub headless: bool,
    /// Where the log of the virtual machine's serial port is written.
    pub log: PathBuf,
    pub qmp_port: Option<u16>,
    /// Extra bootable ISO, for the "existing OS" mode.
    pub cdrom: Option<PathBuf>,
}

pub struct Vm {
    child: Child,
    pub log: PathBuf,
    pub qmp_port: Option<u16>,
    _vars: PathBuf,
}

fn host_matches(arch: Arch) -> bool {
    matches!((arch, std::env::consts::ARCH), (Arch::X86_64, "x86_64") | (Arch::Aarch64, "aarch64"))
}

impl Vm {
    /// Starts the machine. `disk` is changed while it runs; pass a copy (see `Session`).
    pub fn start(disk: Option<&Path>, work: &Path, o: &Options) -> Result<Vm> {
        let c = check(o.arch);
        let qemu = c.qemu.with_context(|| format!("QEMU is not installed. {}", qemu_install_hint()))?;
        let fw = c.firmware.context("The virtual machine's start-up firmware (OVMF/AAVMF) was not found. Install the QEMU package that includes it.")?;
        // The firmware keeps settings in a writable file; give each run its own.
        let vars = work.join("firmware-vars.fd");
        let vars_src = fw.with_file_name(
            fw.file_name().unwrap().to_string_lossy().replace("CODE", "VARS"),
        );
        if vars_src.is_file() && vars_src != fw {
            std::fs::copy(&vars_src, &vars)?;
        } else {
            std::fs::write(&vars, vec![0u8; 64 << 20])?;
        }
        let mut a: Vec<String> = vec!["-m".into(), o.memory_mb.to_string(), "-smp".into(), o.cpus.to_string(), "-nodefaults".into()];
        let accel = if host_matches(o.arch) {
            if cfg!(target_os = "linux") { "kvm:tcg" } else if cfg!(target_os = "macos") { "hvf:tcg" } else { "whpx:tcg" }
        } else {
            "tcg"
        };
        for name in accel.split(':') {
            a.extend(["-accel".to_string(), name.to_string()]);
        }
        match o.arch {
            Arch::X86_64 => a.extend(["-machine", "q35", "-cpu", "max", "-device", "VGA"].map(String::from)),
            Arch::Aarch64 => a.extend(["-machine", "virt", "-cpu", if accel == "tcg" { "max" } else { "host" },
                "-device", "virtio-gpu-pci", "-device", "qemu-xhci", "-device", "usb-kbd"].map(String::from)),
        }
        // On Intel/AMD the virtual keyboard is a classic PS/2 one, like most real PCs
        // offer, so the standalone kernel (which has no USB driver) can read it too.
        a.extend(["-drive".into(), format!("if=pflash,format=raw,unit=0,readonly=on,file={}", q(&fw))]);
        a.extend(["-drive".into(), format!("if=pflash,format=raw,unit=1,file={}", q(&vars))]);
        if let Some(d) = disk {
            a.extend(["-drive".into(), format!("if=virtio,format=qcow2,file={}", q(d))]);
        }
        if let Some(iso) = &o.cdrom {
            a.extend(["-drive".into(), format!("if=none,id=cd,media=cdrom,readonly=on,file={}", q(iso))]);
            a.extend(["-device", "virtio-scsi-pci,id=scsi", "-device", "scsi-cd,drive=cd,bootindex=0"].map(String::from));
        }
        a.extend(["-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0"].map(String::from));
        a.extend(["-serial".into(), format!("file:{}", q(&o.log))]);
        a.extend(["-display".into(), if o.headless { "none".into() } else { default_display().into() }]);
        if let Some(p) = o.qmp_port {
            a.extend(["-qmp".into(), format!("tcp:127.0.0.1:{p},server=on,wait=off")]);
        }
        let _ = std::fs::write(&o.log, b"");
        let child = Command::new(&qemu).args(&a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn().with_context(|| format!("Could not start {}", qemu.display()))?;
        Ok(Vm { child, log: o.log.clone(), qmp_port: o.qmp_port, _vars: vars })
    }

    /// What QEMU complained about, once it has stopped.
    pub fn error_text(&mut self) -> String {
        let mut text = String::new();
        if !self.is_running() {
            if let Some(e) = self.child.stderr.as_mut() {
                let _ = e.read_to_string(&mut text);
            }
        }
        text
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn log_text(&self) -> String {
        String::from_utf8_lossy(&std::fs::read(&self.log).unwrap_or_default()).replace('\r', "")
    }

    /// Waits until the log contains `needle`, the machine stops, or time runs out.
    pub fn wait_for(&mut self, needle: &str, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if self.log_text().contains(needle) {
                return true;
            }
            if !self.is_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        self.log_text().contains(needle)
    }

    /// Runs one QMP command (QEMU's control channel).
    pub fn qmp(&self, command: &str, args: serde_json::Value) -> Result<serde_json::Value> {
        let port = self.qmp_port.context("Remote control is not enabled for this machine.")?;
        let mut s = TcpStream::connect(("127.0.0.1", port))?;
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        let mut buf = vec![0u8; 65536];
        let mut read = |s: &mut TcpStream| -> Result<String> {
            let n = s.read(&mut buf)?;
            Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
        };
        read(&mut s)?; // greeting
        s.write_all(br#"{"execute":"qmp_capabilities"}"#)?;
        read(&mut s)?;
        s.write_all(serde_json::json!({"execute": command, "arguments": args}).to_string().as_bytes())?;
        let reply = read(&mut s)?;
        let v: serde_json::Value = reply.lines().filter_map(|l| serde_json::from_str(l).ok())
            .find(|v: &serde_json::Value| v.get("return").is_some() || v.get("error").is_some())
            .context("No answer from the virtual machine.")?;
        if let Some(e) = v.get("error") {
            bail!("The virtual machine refused: {e}");
        }
        Ok(v["return"].clone())
    }

    /// Saves what the virtual screen shows as a PPM picture.
    pub fn screenshot(&self, path: &Path) -> Result<()> {
        self.qmp("screendump", serde_json::json!({"filename": path.to_string_lossy()}))?;
        Ok(())
    }

    pub fn send_text(&self, text: &str) -> Result<()> {
        for c in text.chars() {
            let key = match c {
                'a'..='z' | '0'..='9' => c.to_string(),
                ' ' => "spc".into(),
                '\n' => "ret".into(),
                '+' => "kp_add".into(),
                '-' => "minus".into(),
                '*' => "kp_multiply".into(),
                '/' => "slash".into(),
                _ => continue,
            };
            self.qmp("send-key", serde_json::json!({"keys": [{"type": "qcode", "data": key}]}))?;
            std::thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        self.stop();
    }
}

fn default_display() -> &'static str {
    if cfg!(target_os = "macos") { "cocoa" } else if cfg!(windows) { "sdl" } else { "gtk" }
}

/// A test session: the built image is never changed. The machine writes to a
/// throw-away layer on top, which can be saved as snapshots.
pub struct Session {
    pub dir: PathBuf,
    base: PathBuf,
}

impl Session {
    pub fn new(dir: &Path, image: &Path) -> Result<Session> {
        std::fs::create_dir_all(dir.join("snapshots"))?;
        Ok(Session { dir: dir.to_path_buf(), base: image.canonicalize()? })
    }

    pub fn layer(&self) -> PathBuf {
        self.dir.join("current.qcow2")
    }

    /// Starts again from the pristine image.
    pub fn reset(&self) -> Result<()> {
        let img = find_tool("qemu-img").context("qemu-img was not found.")?;
        let _ = std::fs::remove_file(self.layer());
        let out = Command::new(img).args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(&self.base)
            .arg(self.layer()).output()?;
        if !out.status.success() {
            bail!("Could not prepare the test disk: {}", String::from_utf8_lossy(&out.stderr));
        }
        Ok(())
    }

    /// Call while the machine is stopped.
    pub fn save_snapshot(&self, name: &str) -> Result<()> {
        std::fs::copy(self.layer(), self.snapshot_path(name)?)?;
        Ok(())
    }

    pub fn restore_snapshot(&self, name: &str) -> Result<()> {
        std::fs::copy(self.snapshot_path(name)?, self.layer())?;
        Ok(())
    }

    pub fn snapshots(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.dir.join("snapshots")).into_iter().flatten().flatten()
            .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned())).collect();
        v.sort();
        v
    }

    fn snapshot_path(&self, name: &str) -> Result<PathBuf> {
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_') {
            bail!("Snapshot names may only use letters, numbers, spaces and dashes.");
        }
        Ok(self.dir.join("snapshots").join(format!("{name}.qcow2")))
    }
}
