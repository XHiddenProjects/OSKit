//! The programs OSKit uses (QEMU and compilers): what is installed and how to
//! install the rest with the computer's package manager. Nothing is installed
//! without the person approving the exact commands first.
use crate::recipe::{Arch, Lang};
use crate::toolchain::{self, Target};
use anyhow::{bail, Context, Result};
use std::process::Stdio;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Qemu,
    Clang,
    Zig,
    Go,
    Rust,
    Tor,
}

impl Tool {
    pub const ALL: [Tool; 6] = [Tool::Qemu, Tool::Clang, Tool::Zig, Tool::Go, Tool::Rust, Tool::Tor];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Qemu => "QEMU (virtual machine) and start-up firmware",
            Tool::Clang => "C and C++ compiler (clang, lld)",
            Tool::Zig => "Zig",
            Tool::Go => "Go",
            Tool::Rust => "Rust (with the boot and Linux targets)",
            Tool::Tor => "Tor (private browsing through other countries)",
        }
    }

    pub fn used_for(self) -> &'static str {
        match self {
            Tool::Qemu => "Testing your system in a virtual machine",
            Tool::Clang => "Boot programs and kernels written in C, C++ or the OSKit language",
            Tool::Zig => "Programs for Linux from any computer (C, C++, Zig, OSKit language)",
            Tool::Go => "Programs in Go (and the OSKit language)",
            Tool::Rust => "Programs in Rust (and the OSKit language)",
            Tool::Tor => "The Privacy relay: leaving from a country you choose",
        }
    }

    pub fn installed(self) -> bool {
        toolchain::refresh_path();
        match self {
            Tool::Qemu => {
                let c = crate::vm::check(Arch::X86_64);
                c.qemu.is_some() && c.qemu_img.is_some() && c.firmware.is_some()
            }
            Tool::Clang => toolchain::available(Lang::C, Target::Uefi, Arch::X86_64),
            Tool::Zig => toolchain::available(Lang::Zig, Target::Linux, Arch::X86_64),
            Tool::Go => toolchain::available(Lang::Go, Target::Linux, Arch::X86_64),
            Tool::Rust => toolchain::available(Lang::Rust, Target::Uefi, Arch::X86_64) && toolchain::available(Lang::Rust, Target::Linux, Arch::X86_64),
            Tool::Tor => crate::relay::find_tor().is_some(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Manager {
    Winget,
    Brew,
    Apt,
    Dnf,
    Pacman,
    Zypper,
}

impl Manager {
    pub fn label(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::Brew => "Homebrew",
            Manager::Apt => "apt",
            Manager::Dnf => "dnf",
            Manager::Pacman => "pacman",
            Manager::Zypper => "zypper",
        }
    }
}

/// The package manager of this computer, if one is found.
pub fn manager() -> Option<Manager> {
    let has = |t: &str| toolchain::on_path(t).is_some();
    if cfg!(windows) {
        has("winget").then_some(Manager::Winget)
    } else if cfg!(target_os = "macos") {
        has("brew").then_some(Manager::Brew)
    } else if has("apt-get") {
        Some(Manager::Apt)
    } else if has("dnf") {
        Some(Manager::Dnf)
    } else if has("pacman") {
        Some(Manager::Pacman)
    } else if has("zypper") {
        Some(Manager::Zypper)
    } else {
        None
    }
}

fn v(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn system(m: Manager, packages: &[&str]) -> Vec<String> {
    let mut c = match m {
        Manager::Winget => return packages.iter().flat_map(|p| v(&["winget", "install", "--id", p, "-e", "--accept-package-agreements", "--accept-source-agreements", "--silent", ";"])).collect(),
        Manager::Brew => v(&["brew", "install"]),
        Manager::Apt => v(&["apt-get", "install", "-y"]),
        Manager::Dnf => v(&["dnf", "install", "-y"]),
        Manager::Pacman => v(&["pacman", "-S", "--needed", "--noconfirm"]),
        Manager::Zypper => v(&["zypper", "--non-interactive", "install"]),
    };
    c.extend(packages.iter().map(|s| s.to_string()));
    c
}

/// The commands that would install `tool`. Each inner list is one command.
/// An empty list means this computer has no way OSKit can do it for you.
pub fn commands(tool: Tool, m: Manager) -> Vec<Vec<String>> {
    let split = |flat: Vec<String>| -> Vec<Vec<String>> { flat.split(|s| s == ";").filter(|c| !c.is_empty()).map(|c| c.to_vec()).collect() };
    let one = |pk: &[&str]| split(system(m, pk));
    let rust_targets = v(&["rustup", "target", "add", "x86_64-unknown-uefi", "aarch64-unknown-uefi", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]);
    match (tool, m) {
        (Tool::Qemu, Manager::Winget) => one(&["SoftwareFreedomConservancy.QEMU"]),
        (Tool::Qemu, Manager::Brew) => one(&["qemu"]),
        (Tool::Qemu, Manager::Apt) => one(&["qemu-system-x86", "qemu-system-arm", "qemu-utils", "ovmf", "qemu-efi-aarch64"]),
        (Tool::Qemu, Manager::Dnf) => one(&["qemu-system-x86", "qemu-system-aarch64", "qemu-img", "edk2-ovmf", "edk2-aarch64"]),
        (Tool::Qemu, Manager::Pacman) => one(&["qemu-system-x86", "qemu-system-aarch64", "qemu-img", "edk2-ovmf", "edk2-aarch64"]),
        (Tool::Qemu, Manager::Zypper) => one(&["qemu-x86", "qemu-arm", "qemu-tools", "qemu-ovmf-x86_64", "qemu-uefi-aarch64"]),
        (Tool::Clang, Manager::Winget) => one(&["LLVM.LLVM"]),
        (Tool::Clang, Manager::Brew) => one(&["llvm", "lld"]),
        (Tool::Clang, Manager::Apt) => one(&["clang", "lld", "gcc", "g++"]),
        (Tool::Clang, Manager::Dnf) => one(&["clang", "lld", "gcc", "gcc-c++"]),
        (Tool::Clang, Manager::Pacman) => one(&["clang", "lld", "gcc"]),
        (Tool::Clang, Manager::Zypper) => one(&["clang", "lld", "gcc", "gcc-c++"]),
        (Tool::Zig, Manager::Winget) => one(&["zig.zig"]),
        // Windows: Tor Browser carries its own tor program, which OSKit finds in its folder.
        (Tool::Tor, Manager::Winget) => one(&["TorProject.TorBrowser"]),
        (Tool::Tor, _) => one(&["tor"]),
        (Tool::Zig, Manager::Brew) => one(&["zig"]),
        (Tool::Zig, Manager::Pacman) => one(&["zig"]),
        (Tool::Zig, _) => Vec::new(),
        (Tool::Go, Manager::Winget) => one(&["GoLang.Go"]),
        (Tool::Go, Manager::Brew) => one(&["go"]),
        (Tool::Go, Manager::Apt | Manager::Dnf | Manager::Zypper) => one(&["golang"]),
        (Tool::Go, Manager::Pacman) => one(&["go"]),
        (Tool::Rust, Manager::Winget) => {
            let mut c = one(&["Rustlang.Rustup"]);
            c.extend([v(&["rustup", "default", "stable"]), rust_targets]);
            c
        }
        (Tool::Rust, Manager::Brew) => {
            let mut c = one(&["rustup"]);
            c.extend([v(&["rustup-init", "-y", "--no-modify-path"]), rust_targets]);
            c
        }
        (Tool::Rust, Manager::Apt | Manager::Pacman | Manager::Dnf | Manager::Zypper) => {
            let mut c = one(&["rustup"]);
            c.extend([v(&["rustup", "default", "stable"]), rust_targets]);
            c
        }
    }
}

/// Writes the commands the way a person would type them.
pub fn describe(cmds: &[Vec<String>], m: Manager) -> String {
    cmds.iter().map(|c| format!("{}{}", if needs_admin(&c[0], m) { "(as administrator) " } else { "" }, c.join(" "))).collect::<Vec<_>>().join("\n")
}

fn needs_admin(program: &str, m: Manager) -> bool {
    matches!(m, Manager::Apt | Manager::Dnf | Manager::Pacman | Manager::Zypper) && matches!(program, "apt-get" | "dnf" | "pacman" | "zypper")
}

/// Runs the commands one after another. `say` receives progress text.
/// Only call this after the person approved the exact commands.
pub fn run(cmds: &[Vec<String>], m: Manager, say: &dyn Fn(&str)) -> Result<()> {
    for c in cmds {
        say(&format!("Running: {}", c.join(" ")));
        let mut args = c.clone();
        if needs_admin(&c[0], m) {
            // The system asks for the password itself; OSKit never sees it.
            let helper = if toolchain::on_path("pkexec").is_some() { "pkexec" } else { "sudo" };
            args.insert(0, helper.into());
        }
        let out = crate::quiet::command(&args[0]).args(&args[1..]).stdin(Stdio::null()).output().with_context(|| format!("Could not start {}", args[0]))?;
        if !out.status.success() {
            // winget returns an error when the program is already installed and current.
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            if m == Manager::Winget && (text.contains("already installed") || text.contains("No available upgrade")) {
                continue;
            }
            let tail: String = text.chars().rev().take(1500).collect::<Vec<_>>().into_iter().rev().collect();
            bail!("{} did not finish:\n{tail}", c.join(" "));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- remembering and removing

/// Where OSKit writes down which tools it installed itself.
pub fn manifest_path() -> std::path::PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("OSKit")
    } else {
        std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join(".config").join("oskit")
    };
    base.join("installed-tools.txt")
}

/// The tools OSKit installed (only those that were missing before).
pub fn recorded() -> Vec<Tool> {
    let text = std::fs::read_to_string(manifest_path()).unwrap_or_default();
    Tool::ALL.iter().copied().filter(|t| text.lines().any(|l| l.trim() == t.name())).collect()
}

fn record(tools: &[Tool]) {
    let mut all = recorded();
    for t in tools {
        if !all.contains(t) {
            all.push(*t);
        }
    }
    let p = manifest_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, all.iter().map(|t| t.name()).collect::<Vec<_>>().join("\n"));
}

/// Installs these tools and remembers the ones that were missing, so removing OSKit can take them away again.
/// Only call this after the person approved the commands.
pub fn install(tools: &[Tool], m: Manager, say: &dyn Fn(&str)) -> Result<()> {
    let missing: Vec<Tool> = tools.iter().copied().filter(|t| !t.installed()).collect();
    let mut cmds = Vec::new();
    for t in &missing {
        cmds.extend(commands(*t, m));
    }
    let result = run(&cmds, m, say);
    toolchain::refresh_path();
    let now: Vec<Tool> = missing.into_iter().filter(|t| t.installed()).collect();
    record(&now);
    result
}

/// The commands that undo `commands(tool, m)`.
pub fn removal_commands(tool: Tool, m: Manager) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    if tool == Tool::Rust {
        out.push(v(&["rustup", "self", "uninstall", "-y"]));
    }
    for c in commands(tool, m) {
        let mut c = c;
        match (m, c[0].as_str()) {
            (_, "rustup" | "rustup-init") => continue,
            (Manager::Winget, _) => {
                c[1] = "uninstall".into();
                c.retain(|a| !matches!(a.as_str(), "--accept-package-agreements" | "--accept-source-agreements"));
            }
            (Manager::Brew, _) => c[1] = "uninstall".into(),
            (Manager::Apt, _) => c[1] = "remove".into(),
            (Manager::Dnf, _) => c[1] = "remove".into(),
            (Manager::Zypper, _) => {
                if let Some(i) = c.iter().position(|a| a == "install") {
                    c[i] = "remove".into();
                }
            }
            (Manager::Pacman, _) => {
                if let Some(i) = c.iter().position(|a| a == "-S") {
                    c[i] = "-R".into();
                }
            }
        }
        out.push(c);
    }
    out
}

/// Removes what `install` recorded. Keeps going when one step fails; returns what could not be removed.
pub fn remove_recorded(m: Manager, say: &dyn Fn(&str)) -> Vec<String> {
    let mut failed = Vec::new();
    for t in recorded() {
        for c in removal_commands(t, m) {
            if let Err(e) = run(std::slice::from_ref(&c), m, say) {
                let first = format!("{e:#}").lines().next().unwrap_or("").to_string();
                failed.push(format!("{}: {first}", t.name()));
            }
        }
    }
    if failed.is_empty() {
        let _ = std::fs::remove_file(manifest_path());
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_plan_or_an_honest_empty_answer() {
        for m in [Manager::Winget, Manager::Brew, Manager::Apt, Manager::Dnf, Manager::Pacman, Manager::Zypper] {
            for t in Tool::ALL {
                for c in commands(t, m) {
                    assert!(!c.is_empty());
                    assert!(!c.contains(&";".to_string()));
                }
            }
        }
        assert!(commands(Tool::Zig, Manager::Apt).is_empty());
        assert!(commands(Tool::Qemu, Manager::Winget)[0].contains(&"SoftwareFreedomConservancy.QEMU".to_string()));
        assert_eq!(commands(Tool::Clang, Manager::Winget).len(), 1);
    }

    #[test]
    fn removal_mirrors_installation() {
        let w = removal_commands(Tool::Qemu, Manager::Winget);
        assert_eq!(w[0][..3], ["winget".to_string(), "uninstall".to_string(), "--id".to_string()]);
        let a = removal_commands(Tool::Clang, Manager::Apt);
        assert_eq!(a[0][..2], ["apt-get".to_string(), "remove".to_string()]);
        assert_eq!(removal_commands(Tool::Rust, Manager::Brew)[0][0], "rustup");
        assert!(removal_commands(Tool::Rust, Manager::Brew).iter().all(|c| c[0] != "rustup-init"));
    }

    #[test]
    fn linux_commands_run_as_administrator_but_user_tools_do_not() {
        let apt = commands(Tool::Qemu, Manager::Apt);
        assert!(describe(&apt, Manager::Apt).starts_with("(as administrator)"));
        let rust = commands(Tool::Rust, Manager::Apt);
        assert!(!describe(&rust[1..], Manager::Apt).contains("administrator"));
    }
}
