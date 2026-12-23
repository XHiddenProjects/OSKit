//! Runs a disk image in QEMU (a free virtual machine) and keeps snapshots and logs.
use crate::Arch;
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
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

/// Names a firmware file's writable "variables" partner can have.
/// Ubuntu: OVMF_CODE_4M.fd + OVMF_VARS_4M.fd. QEMU for Windows and macOS:
/// edk2-x86_64-code.fd + edk2-i386-vars.fd, edk2-aarch64-code.fd + edk2-arm-vars.fd.
fn vars_names(code: &str) -> Vec<String> {
    let mut v = Vec::new();
    for (from, to) in [("CODE", "VARS"), ("code", "vars")] {
        if code.contains(from) {
            v.push(code.replace(from, to));
        }
    }
    match code {
        "edk2-x86_64-code.fd" => v.push("edk2-i386-vars.fd".into()),
        "edk2-aarch64-code.fd" => v.push("edk2-arm-vars.fd".into()),
        _ => {}
    }
    v
}

/// The template the machine's firmware settings file is copied from.
pub fn find_vars(fw: &Path) -> Option<PathBuf> {
    let name = fw.file_name()?.to_string_lossy().into_owned();
    let dir = fw.parent()?;
    vars_names(&name).into_iter().map(|n| dir.join(n)).find(|p| p.is_file() && p != fw)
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
    /// Give the machine a network card (reaches the internet through your computer).
    pub network: bool,
    /// Use the processor's virtualization (KVM, HVF, WHPX) when the chip types match.
    pub acceleration: bool,
    /// A second, empty disk (see `Session::extra_disk`).
    pub extra_disk: Option<PathBuf>,
    /// Use devices every installer has drivers for (SATA/NVMe disk, Intel network card),
    /// needed by Windows and other systems that do not know the faster virtual ones.
    pub compat: bool,
    /// Add a mouse/touch pointer (needed by graphical systems).
    pub pointer: bool,
    /// Forward a port of this computer to a port in the virtual machine (host, guest).
    pub forward: Option<(u16, u16)>,
}

impl Options {
    pub fn new(arch: Arch, memory_mb: u32, cpus: u8, log: PathBuf) -> Options {
        Options { arch, memory_mb, cpus, headless: false, log, qmp_port: None, cdrom: None, network: true, acceleration: true, extra_disk: None, compat: false, pointer: false, forward: None }
    }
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
        // The firmware keeps settings in a writable file; give each run its own copy of
        // the matching template. (A wrongly sized file makes QEMU refuse to start, with
        // "combined size of system firmware exceeds 8388608 bytes".)
        let vars = work.join("firmware-vars.fd");
        let single_file_firmware = !fw.file_name().is_some_and(|n| n.to_string_lossy().contains("CODE") || n.to_string_lossy().contains("code"));
        match find_vars(&fw) {
            Some(template) => {
                std::fs::copy(&template, &vars)?;
            }
            // ARM64 firmware and its settings are both 64 MB, so a blank one is valid there.
            None if o.arch == Arch::Aarch64 => std::fs::write(&vars, vec![0u8; 64 << 20])?,
            None if single_file_firmware => {}
            None => bail!("The firmware settings file that belongs to {} was not found next to it. Reinstall QEMU so both files are present.", fw.display()),
        }
        let mut a: Vec<String> = vec!["-m".into(), o.memory_mb.to_string(), "-smp".into(), o.cpus.to_string(), "-nodefaults".into()];
        let accel = if o.acceleration && host_matches(o.arch) {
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
        if o.pointer {
            if o.arch == Arch::X86_64 {
                a.extend(["-device", "qemu-xhci"].map(String::from));
            }
            a.extend(["-device", "usb-tablet,id=tablet0"].map(String::from));
        }
        // On Intel/AMD the virtual keyboard is a classic PS/2 one, like most real PCs
        // offer, so the standalone kernel (which has no USB driver) can read it too.
        if vars.is_file() {
            a.extend(["-drive".into(), format!("if=pflash,format=raw,unit=0,readonly=on,file={}", q(&fw))]);
            a.extend(["-drive".into(), format!("if=pflash,format=raw,unit=1,file={}", q(&vars))]);
        } else {
            // A single combined firmware file (OVMF.fd).
            a.extend(["-bios".into(), fw.display().to_string()]);
        }
        if let Some(d) = disk {
            if o.compat {
                a.extend(["-drive".into(), format!("if=none,id=hd0,format=qcow2,file={}", q(d))]);
                a.extend(["-device", "nvme,drive=hd0,serial=oskit0,bootindex=1"].map(String::from));
            } else {
                a.extend(["-drive".into(), format!("if=virtio,format=qcow2,file={}", q(d))]);
            }
        }
        if let Some(iso) = &o.cdrom {
            a.extend(["-drive".into(), format!("if=none,id=cd,media=cdrom,readonly=on,file={}", q(iso))]);
            if !o.compat {
                a.extend(["-device", "virtio-scsi-pci,id=scsi", "-device", "scsi-cd,drive=cd,bootindex=0"].map(String::from));
            } else if o.arch == Arch::X86_64 {
                a.extend(["-device", "ide-cd,drive=cd,bootindex=0"].map(String::from));
            } else {
                a.extend(["-device", "usb-storage,drive=cd,bootindex=0"].map(String::from));
            }
        }
        if o.network {
            let nic = if o.compat { "e1000e" } else { "virtio-net-pci" };
            a.extend(["-netdev".to_string(), match o.forward { Some((h, g)) => format!("user,id=n0,hostfwd=tcp:127.0.0.1:{h}-:{g}"), None => "user,id=n0".to_string() }, "-device".to_string(), format!("{nic},netdev=n0")]);
        }
        if let Some(extra) = &o.extra_disk {
            if o.compat {
                a.extend(["-drive".into(), format!("if=none,id=hd1,format=qcow2,file={}", q(extra))]);
                a.extend(["-device", "nvme,drive=hd1,serial=oskit1"].map(String::from));
            } else {
                a.extend(["-drive".into(), format!("if=virtio,format=qcow2,file={}", q(extra))]);
            }
        }
        a.extend(["-serial".into(), format!("file:{}", q(&o.log))]);
        a.extend(["-display".into(), if o.headless && o.pointer { format!("vnc=127.0.0.1:{}", 100 + std::process::id() % 100) } else if o.headless { "none".into() } else { default_display().into() }]);
        if let Some(p) = o.qmp_port {
            a.extend(["-qmp".into(), format!("tcp:127.0.0.1:{p},server=on,wait=off")]);
        }
        let _ = std::fs::write(&o.log, b"");
        let child = crate::quiet::command(&qemu).args(&a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn().with_context(|| format!("Could not start {}", qemu.display()))?;
        Ok(Vm { child, log: o.log.clone(), qmp_port: o.qmp_port, _vars: vars })
    }

    /// What QEMU complained about, once it has stopped. QEMU prints harmless
    /// "warning:" lines (for example about interrupt vectors); those are left out.
    pub fn error_text(&mut self) -> String {
        let mut text = String::new();
        if !self.is_running() {
            if let Some(e) = self.child.stderr.as_mut() {
                let _ = e.read_to_string(&mut text);
            }
        }
        text.lines().filter(|l| !l.contains("warning:") && !l.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// True when QEMU stopped with an error code (not when the guest simply shut down or the window was closed).
    pub fn failed(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(s)) if !s.success())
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
        qmp_call(port, command, args)
    }

    /// Presses a key now and then for a while. Windows installers show "Press any key to
    /// boot from CD or DVD" for a few seconds right after start-up, and without a key the
    /// firmware moves on to its text shell.
    pub fn tap_keys(&self, key: &'static str, every_ms: u64, seconds: u64) {
        let Some(port) = self.qmp_port else { return };
        std::thread::spawn(move || {
            let end = std::time::Instant::now() + Duration::from_secs(seconds);
            while std::time::Instant::now() < end {
                let _ = qmp_call(port, "send-key", serde_json::json!({ "keys": [{"type": "qcode", "data": key}] }));
                std::thread::sleep(Duration::from_millis(every_ms));
            }
        });
    }
}

fn qmp_call(port: u16, command: &str, args: serde_json::Value) -> Result<serde_json::Value> {
    {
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
}

impl Vm {

    /// Saves what the virtual screen shows as a PPM picture.
    pub fn screenshot(&self, path: &Path) -> Result<()> {
        self.qmp("screendump", serde_json::json!({"filename": path.to_string_lossy()}))?;
        Ok(())
    }

    /// Presses one key by its QEMU name, for example "ret", "down" or "esc".
    pub fn send_key(&self, name: &str) -> Result<()> {
        self.qmp("send-key", serde_json::json!({"keys": [{"type": "qcode", "data": name}]}))?;
        Ok(())
    }

    /// Presses several keys together, e.g. `["ctrl", "c"]`.
    pub fn send_chord(&self, keys: &[&str]) -> Result<()> {
        let list: Vec<_> = keys.iter().map(|k| serde_json::json!({"type": "qcode", "data": k})).collect();
        self.qmp("send-key", serde_json::json!({ "keys": list }))?;
        Ok(())
    }

    pub fn send_text(&self, text: &str) -> Result<()> {
        for c in text.chars() {
            let keys: Vec<String> = match c {
                'a'..='z' | '0'..='9' => vec![c.to_string()],
                'A'..='Z' => vec!["shift".into(), c.to_ascii_lowercase().to_string()],
                ' ' => vec!["spc".into()],
                '\n' => vec!["ret".into()],
                '+' => vec!["kp_add".into()],
                '-' => vec!["minus".into()],
                '*' => vec!["kp_multiply".into()],
                '/' => vec!["slash".into()],
                '=' => vec!["equal".into()],
                '.' => vec!["dot".into()],
                ',' => vec!["comma".into()],
                ';' => vec!["semicolon".into()],
                ':' => vec!["shift".into(), "semicolon".into()],
                '$' => vec!["shift".into(), "4".into()],
                '>' => vec!["shift".into(), "dot".into()],
                '_' => vec!["shift".into(), "minus".into()],
                _ => continue,
            };
            let list: Vec<_> = keys.iter().map(|k| serde_json::json!({"type": "qcode", "data": k})).collect();
            self.qmp("send-key", serde_json::json!({ "keys": list }))?;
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
        let out = crate::quiet::command(img).args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(&self.base)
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

    /// An empty disk of `gb` gigabytes that stays between runs (created on first use).
    pub fn extra_disk(&self, gb: u32) -> Result<Option<PathBuf>> {
        if gb == 0 {
            return Ok(None);
        }
        let path = self.dir.join(format!("extra-{gb}gb.qcow2"));
        if !path.exists() {
            let img = find_tool("qemu-img").context("qemu-img was not found.")?;
            let out = crate::quiet::command(img).args(["create", "-q", "-f", "qcow2"]).arg(&path).arg(format!("{gb}G")).output()?;
            if !out.status.success() {
                bail!("Could not create the extra disk: {}", String::from_utf8_lossy(&out.stderr));
            }
        }
        Ok(Some(path))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("oskit-vm-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_the_settings_file_for_qemu_windows_and_macos_names() {
        // The layout of QEMU for Windows: this is the case that produced
        // "combined size of system firmware exceeds 8388608 bytes".
        let d = temp("win");
        for f in ["edk2-x86_64-code.fd", "edk2-i386-vars.fd", "edk2-aarch64-code.fd", "edk2-arm-vars.fd"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(find_vars(&d.join("edk2-x86_64-code.fd")), Some(d.join("edk2-i386-vars.fd")));
        assert_eq!(find_vars(&d.join("edk2-aarch64-code.fd")), Some(d.join("edk2-arm-vars.fd")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn finds_the_settings_file_for_linux_names() {
        let d = temp("linux");
        for f in ["OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd", "AAVMF_CODE.fd", "AAVMF_VARS.fd", "OVMF.fd"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(find_vars(&d.join("OVMF_CODE_4M.fd")), Some(d.join("OVMF_VARS_4M.fd")));
        assert_eq!(find_vars(&d.join("AAVMF_CODE.fd")), Some(d.join("AAVMF_VARS.fd")));
        assert_eq!(find_vars(&d.join("OVMF.fd")), None); // one combined file: no partner
        std::fs::remove_dir_all(d).unwrap();
    }
}
