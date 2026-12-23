//! Compiles your own programs, in the language you like, with compilers already
//! installed on this computer. OSKit never downloads a compiler.
//!
//! Two kinds of output:
//! * a **Linux program** (a static executable placed in `/bin` of a Linux system);
//! * a **UEFI program** (an `.efi` file the boot program starts as your own kernel).
//!
//! Compiler commands are fixed: recipe text can never add compiler options.
use crate::recipe::{Arch, Lang};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

pub const MAX_SOURCE: usize = 200_000;
pub const MAX_BINARY: usize = 8 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// A static program for the Linux systems OSKit builds.
    Linux,
    /// A UEFI application that the boot program starts.
    Uefi,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::C => "C",
            Lang::Cpp => "C++",
            Lang::Rust => "Rust",
            Lang::Zig => "Zig",
            Lang::Go => "Go",
            Lang::Osl => "OSKit language (OSL)",
            Lang::Prebuilt => "Ready-made file (any language)",
        }
    }

    pub fn file_name(self) -> &'static str {
        match self {
            Lang::C => "main.c",
            Lang::Cpp => "main.cpp",
            Lang::Rust => "main.rs",
            Lang::Zig => "main.zig",
            Lang::Go => "main.go",
            Lang::Osl => "main.osl",
            Lang::Prebuilt => "",
        }
    }

    /// Languages that can produce this kind of program.
    pub fn supports(self, target: Target) -> bool {
        match (self, target) {
            (Lang::Go, Target::Uefi) => false,
            _ => true,
        }
    }
}

struct Plan {
    tool: &'static str,
    args: Vec<String>,
    env: Vec<(&'static str, String)>,
}

fn arch_name(a: Arch) -> &'static str {
    match a {
        Arch::X86_64 => "x86_64",
        Arch::Aarch64 => "aarch64",
    }
}

fn host_arch() -> Arch {
    if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 }
}

/// Programs installed after OSKit started are not on this program's PATH yet. This adds the
/// system's current PATH and the usual install folders, so a fresh install is found without
/// restarting. It only ever adds folders that exist.
pub fn refresh_path() {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(h) = &home {
        extra.push(h.join(".cargo").join("bin"));
    }
    if cfg!(windows) {
        for hive in ["HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment", "HKCU\\Environment"] {
            if let Ok(o) = crate::quiet::command("reg").args(["query", hive, "/v", "Path"]).stdin(Stdio::null()).output() {
                for line in String::from_utf8_lossy(&o.stdout).lines() {
                    if let Some(v) = line.trim().strip_prefix("Path").and_then(|r| r.split_once("REG_")).map(|(_, r)| r) {
                        let v = v.split_once(char::is_whitespace).map(|(_, x)| x.trim()).unwrap_or("");
                        for part in v.split(';').filter(|p| !p.is_empty()) {
                            extra.push(PathBuf::from(expand_vars(part)));
                        }
                    }
                }
            }
        }
        for pf in ["ProgramFiles", "ProgramW6432"] {
            if let Some(p) = std::env::var_os(pf).map(PathBuf::from) {
                for d in ["LLVM\\bin", "qemu", "Go\\bin", "Zig", "Git\\usr\\bin"] {
                    extra.push(p.join(d));
                }
            }
        }
        if let Some(l) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            extra.push(l.join("Microsoft\\WinGet\\Links"));
        }
    } else {
        for d in ["/usr/local/bin", "/opt/homebrew/bin", "/opt/homebrew/opt/llvm/bin", "/usr/local/opt/llvm/bin", "/usr/local/go/bin", "/usr/lib/llvm/bin", "/snap/bin"] {
            extra.push(PathBuf::from(d));
        }
    }
    for d in extra {
        if d.is_dir() && !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if let Ok(joined) = std::env::join_paths(dirs) {
        std::env::set_var("PATH", joined);
    }
}

fn expand_vars(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        match rest[i + 1..].find('%') {
            Some(j) => {
                let name = &rest[i + 1..i + 1 + j];
                out.push_str(&std::env::var(name).unwrap_or_else(|_| format!("%{name}%")));
                rest = &rest[i + j + 2..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn on_path(tool: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p).find_map(|d| exts.iter().map(|e| d.join(format!("{tool}{e}"))).find(|f| f.is_file()))
    })
}

fn s(x: &str) -> String {
    x.to_string()
}

/// Commands to try, best first.
fn plans(lang: Lang, target: Target, arch: Arch, src: &str, out: &str) -> Vec<Plan> {
    let a = arch_name(arch);
    let mut v = Vec::new();
    let host_linux_same = cfg!(target_os = "linux") && host_arch() == arch;
    match (target, lang) {
        (Target::Linux, Lang::C | Lang::Cpp) => {
            let (zig_mode, native) = if lang == Lang::C { ("cc", ["cc", "gcc"]) } else { ("c++", ["c++", "g++"]) };
            v.push(Plan { tool: "zig", args: vec![s(zig_mode), s("-target"), format!("{a}-linux-musl"), s("-static"), s("-Os"), s(src), s("-o"), s(out)], env: vec![] });
            if host_linux_same {
                for t in native {
                    v.push(Plan { tool: t, args: vec![s("-static"), s("-Os"), s(src), s("-o"), s(out)], env: vec![] });
                }
            }
        }
        (Target::Linux, Lang::Rust) => {
            v.push(Plan { tool: "rustc", args: vec![s("--edition"), s("2021"), s("-C"), s("opt-level=s"), s("-C"), s("strip=symbols"), s("--target"), format!("{a}-unknown-linux-musl"), s(src), s("-o"), s(out)], env: vec![] });
            if host_linux_same {
                v.push(Plan { tool: "rustc", args: vec![s("--edition"), s("2021"), s("-C"), s("opt-level=s"), s("-C"), s("strip=symbols"), s("-C"), s("target-feature=+crt-static"), s(src), s("-o"), s(out)], env: vec![] });
            }
        }
        (Target::Linux, Lang::Go) => {
            let goarch = if arch == Arch::X86_64 { "amd64" } else { "arm64" };
            v.push(Plan {
                tool: "go",
                args: vec![s("build"), s("-trimpath"), s("-ldflags"), s("-s -w"), s("-o"), s(out), s(src)],
                env: vec![("GOOS", s("linux")), ("GOARCH", s(goarch)), ("CGO_ENABLED", s("0")), ("GOTOOLCHAIN", s("local")), ("GOPROXY", s("off")), ("GOFLAGS", s("-mod=mod"))],
            });
        }
        (Target::Linux, Lang::Zig) => {
            v.push(Plan { tool: "zig", args: vec![s("build-exe"), s(src), s("-target"), format!("{a}-linux-musl"), s("-O"), s("ReleaseSmall"), s("-fstrip"), format!("-femit-bin={out}")], env: vec![] });
        }
        (Target::Uefi, Lang::C | Lang::Cpp) => {
            let tool = if lang == Lang::C { "clang" } else { "clang++" };
            let mut args = vec![format!("--target={a}-unknown-windows"), s("-ffreestanding"), s("-fshort-wchar"), s("-fno-stack-protector"), s("-fno-builtin"), s("-nostdlib"), s("-O2"), s("-fuse-ld=lld-link")];
            if lang == Lang::Cpp {
                args.extend([s("-fno-exceptions"), s("-fno-rtti")]);
            }
            if arch == Arch::X86_64 {
                args.push(s("-mno-red-zone"));
            }
            args.extend([s("-Wl,/subsystem:efi_application"), s("-Wl,/entry:efi_main"), s("-o"), s(out), s(src)]);
            v.push(Plan { tool, args, env: vec![] });
        }
        (Target::Uefi, Lang::Rust) => {
            v.push(Plan { tool: "rustc", args: vec![s("--edition"), s("2021"), s("-C"), s("opt-level=s"), s("-C"), s("panic=abort"), s("--target"), format!("{a}-unknown-uefi"), s(src), s("-o"), s(out)], env: vec![] });
        }
        (Target::Uefi, Lang::Zig) => {
            v.push(Plan { tool: "zig", args: vec![s("build-exe"), s(src), s("-target"), format!("{a}-uefi"), s("-O"), s("ReleaseSmall"), format!("-femit-bin={out}")], env: vec![] });
        }
        _ => {}
    }
    v
}

/// What to install when no compiler works.
pub fn install_hint(lang: Lang, target: Target) -> &'static str {
    match (lang, target) {
        (Lang::C | Lang::Cpp, Target::Linux) => "Install Zig (ziglang.org, or `winget install zig.zig`, `brew install zig`), which compiles for Linux from any computer. On Linux, gcc also works for the same chip type.",
        (Lang::C | Lang::Cpp, Target::Uefi) => "Install LLVM with clang and lld (`winget install LLVM.LLVM`, `brew install llvm lld`, or `sudo apt install clang lld`).",
        (Lang::Rust, Target::Linux) => "Install Rust from rustup.rs, then run: rustup target add x86_64-unknown-linux-musl (or aarch64-unknown-linux-musl).",
        (Lang::Rust, Target::Uefi) => "Install Rust from rustup.rs, then run: rustup target add x86_64-unknown-uefi (or aarch64-unknown-uefi).",
        (Lang::Go, _) => "Install Go from go.dev.",
        (Lang::Zig, _) => "Install Zig from ziglang.org.",
        (Lang::Osl, _) => "OSL needs a compiler for any one of C, C++, Rust, Go or Zig. Easiest: install Zig (ziglang.org). Boot programs need clang and lld.",
        (Lang::Prebuilt, _) => "",
    }
}

/// Whether a compiler for this language is installed.
pub fn available(lang: Lang, target: Target, arch: Arch) -> bool {
    // Boot programs in C/C++ also need the LLVM linker (lld-link), which is a separate install.
    if target == Target::Uefi && matches!(lang, Lang::C | Lang::Cpp) && on_path("lld-link").is_none() {
        return false;
    }
    if lang == Lang::Osl {
        return osl_backends(target).iter().any(|b| available(*b, target, arch));
    }
    lang == Lang::Prebuilt || plans(lang, target, arch, "x", "y").iter().any(|p| ready(p).is_some())
}

/// True when a Rust compile target (like `x86_64-unknown-uefi`) is installed for this `rustc`.
pub fn rust_target_installed(rustc: &Path, target: &str) -> bool {
    let Ok(out) = crate::quiet::command(rustc).args(["--print", "target-libdir", "--target", target]).stdin(Stdio::null()).output() else { return false };
    if !out.status.success() {
        return false;
    }
    let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    std::fs::read_dir(dir).map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("libcore"))).unwrap_or(false)
}

/// A plan can only work when its tool exists and, for Rust, its target is installed.
fn ready(p: &Plan) -> Option<PathBuf> {
    let tool = on_path(p.tool)?;
    if p.tool == "rustc" {
        if let Some(i) = p.args.iter().position(|a| a == "--target") {
            if !rust_target_installed(&tool, &p.args[i + 1]) {
                return None;
            }
        }
    }
    Some(tool)
}

fn limited(mut t: String) -> String {
    if t.len() > 6000 {
        t.truncate(6000);
        t.push_str("\n...");
    }
    t
}

fn run(tool: &Path, plan: &Plan, dir: &Path) -> Result<String> {
    let mut cmd = crate::quiet::command(tool);
    cmd.args(&plan.args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in &plan.env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().with_context(|| format!("Could not start {}", tool.display()))?;
    let (mut o, mut e) = (child.stdout.take(), child.stderr.take());
    let t1 = std::thread::spawn(move || {
        let mut b = String::new();
        if let Some(x) = o.as_mut() { let _ = std::io::Read::read_to_string(x, &mut b); }
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = String::new();
        if let Some(x) = e.as_mut() { let _ = std::io::Read::read_to_string(x, &mut b); }
        b
    });
    let end = Instant::now() + Duration::from_secs(180);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            bail!("The compiler ran for more than 3 minutes and was stopped.");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = format!("{}{}", t1.join().unwrap_or_default(), t2.join().unwrap_or_default());
    if status.success() { Ok(text) } else { bail!("{}", limited(text)) }
}

/// The languages OSL can be turned into for this kind of program, best first.
pub fn osl_backends(target: Target) -> &'static [Lang] {
    match target {
        Target::Linux => &[Lang::C, Lang::Rust, Lang::Go, Lang::Cpp, Lang::Zig],
        Target::Uefi => &[Lang::C, Lang::Cpp],
    }
}

/// Compiles an OSL program with the first language whose compiler is installed
/// (or only `only`, when given).
pub fn compile_osl(target: Target, arch: Arch, source: &str, only: Option<Lang>, progress: &dyn Fn(&str)) -> Result<Vec<u8>> {
    let program = crate::osl::parse(source).map_err(|e| anyhow::anyhow!(e))?;
    let flavor = if target == Target::Uefi { crate::osl::Flavor::Uefi } else { crate::osl::Flavor::Hosted };
    let mut errors = Vec::new();
    for lang in osl_backends(target).iter().copied().filter(|l| only.is_none_or(|o| o == *l)) {
        if !available(lang, target, arch) {
            continue;
        }
        let code = crate::osl::generate(&program, lang, flavor).map_err(|e| anyhow::anyhow!(e))?;
        progress(&format!("Turning the OSKit language into {}", lang.label()));
        match compile(lang, target, arch, &code, progress) {
            Ok(b) => return Ok(b),
            Err(e) => errors.push(format!("{}: {e}", lang.label())),
        }
    }
    if errors.is_empty() {
        bail!("No compiler was found for the OSKit language. {}", install_hint(Lang::Osl, target));
    }
    bail!("OSKit made the code but no compiler could build it.\n{}", errors.join("\n\n"))
}

/// Compiles `source` and returns the program's bytes.
pub fn compile(lang: Lang, target: Target, arch: Arch, source: &str, progress: &dyn Fn(&str)) -> Result<Vec<u8>> {
    if lang == Lang::Osl {
        return compile_osl(target, arch, source, None, progress);
    }
    if !lang.supports(target) {
        bail!("{} cannot make this kind of program. Compile it elsewhere and add the finished file instead.", lang.label());
    }
    if source.len() > MAX_SOURCE {
        bail!("The source code is too long (at most {} characters).", MAX_SOURCE);
    }
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("oskit-code-{}-{}", std::process::id(), COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&dir)?;
    let _cleanup = Cleanup(dir.clone());
    let src_name = lang.file_name();
    std::fs::write(dir.join(src_name), source)?;
    let out_name = if target == Target::Uefi { "out.efi" } else { "out.bin" };
    let candidates = plans(lang, target, arch, src_name, out_name);
    let mut last_error = None;
    let mut tried_any = false;
    for plan in &candidates {
        let Some(tool) = ready(plan) else { continue };
        if target == Target::Uefi && matches!(lang, Lang::C | Lang::Cpp) && on_path("lld-link").is_none() {
            bail!("clang was found but the LLVM linker (lld-link) was not. {}", install_hint(lang, target));
        }
        tried_any = true;
        progress(&format!("Compiling {} with {}", lang.label(), plan.tool));
        let _ = std::fs::remove_file(dir.join(out_name));
        match run(&tool, plan, &dir) {
            Ok(_) => {
                let bytes = std::fs::read(dir.join(out_name)).context("The compiler finished but made no program.")?;
                if bytes.is_empty() || bytes.len() > MAX_BINARY {
                    bail!("The compiled program has a bad size ({} bytes; at most {}).", bytes.len(), MAX_BINARY);
                }
                return Ok(bytes);
            }
            Err(e) => last_error = Some(format!("{} said:\n{e}", plan.tool)),
        }
    }
    match (tried_any, last_error) {
        (true, Some(e)) => bail!("{e}\n\n{}", install_hint(lang, target)),
        _ => bail!("No {} compiler was found on this computer. {}", lang.label(), install_hint(lang, target)),
    }
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A small working program to start from.
pub fn starter(lang: Lang, target: Target) -> &'static str {
    match (lang, target) {
        (Lang::C, Target::Linux) => "#include <stdio.h>\n\nint main(void) {\n    puts(\"Hello from my own C program!\");\n    return 0;\n}\n",
        (Lang::Cpp, Target::Linux) => "#include <iostream>\n\nint main() {\n    std::cout << \"Hello from my own C++ program!\\n\";\n}\n",
        (Lang::Rust, Target::Linux) => "fn main() {\n    println!(\"Hello from my own Rust program!\");\n}\n",
        (Lang::Go, Target::Linux) => "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"Hello from my own Go program!\")\n}\n",
        (Lang::Zig, Target::Linux) => "const std = @import(\"std\");\n\npub fn main() !void {\n    try std.fs.File.stdout().writeAll(\"Hello from my own Zig program!\\n\");\n}\n",
        (Lang::C, Target::Uefi) => UEFI_C,
        (Lang::Cpp, Target::Uefi) => UEFI_CPP,
        (Lang::Rust, Target::Uefi) => UEFI_RUST,
        (Lang::Zig, Target::Uefi) => UEFI_ZIG,
        (Lang::Osl, Target::Linux) => crate::osl::SAMPLE,
        (Lang::Osl, Target::Uefi) => crate::osl::SAMPLE_BOOT,
        _ => "",
    }
}

const UEFI_C: &str = r#"// A UEFI program: OSKit starts it after the boot screen, menu and password.
// It uses no libraries. When it returns, OSKit continues with its own command line.
typedef unsigned long long UINTN, UINT64, EFI_STATUS;
typedef unsigned short CHAR16, UINT16;
typedef void *EFI_HANDLE;

typedef struct { UINT16 ScanCode; CHAR16 UnicodeChar; } EFI_INPUT_KEY;
typedef struct EFI_IN {
    void *Reset;
    EFI_STATUS (*ReadKeyStroke)(struct EFI_IN *, EFI_INPUT_KEY *);
} EFI_IN;
typedef struct EFI_OUT {
    void *Reset;
    EFI_STATUS (*OutputString)(struct EFI_OUT *, const CHAR16 *);
} EFI_OUT;
typedef struct {
    char Header[24];
    CHAR16 *FirmwareVendor;
    unsigned int FirmwareRevision;
    EFI_HANDLE ConsoleInHandle;
    EFI_IN *ConIn;
    EFI_HANDLE ConsoleOutHandle;
    EFI_OUT *ConOut;
} EFI_SYSTEM_TABLE;

#ifdef __cplusplus
extern "C"
#endif
EFI_STATUS efi_main(EFI_HANDLE image, EFI_SYSTEM_TABLE *st) {
    st->ConOut->OutputString(st->ConOut, u"Hello from my own program!\r\nPress any key to continue.\r\n");
    EFI_INPUT_KEY key;
    while (st->ConIn->ReadKeyStroke(st->ConIn, &key) != 0) { }
    return 0;
}
"#;

const UEFI_CPP: &str = UEFI_C;

const UEFI_RUST: &str = r#"// A UEFI program in Rust (needs: rustup target add x86_64-unknown-uefi).
#![no_std]
#![no_main]

#[repr(C)]
struct Key { scan: u16, ch: u16 }
#[repr(C)]
struct In { reset: usize, read_key: extern "efiapi" fn(*mut In, *mut Key) -> usize }
#[repr(C)]
struct Out { reset: usize, output: extern "efiapi" fn(*mut Out, *const u16) -> usize }
#[repr(C)]
struct Table { header: [u8; 24], vendor: usize, revision: u32, in_handle: usize, con_in: *mut In, out_handle: usize, con_out: *mut Out }

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }

static MESSAGE: [u16; 19] = [72, 101, 108, 108, 111, 32, 102, 114, 111, 109, 32, 82, 117, 115, 116, 33, 13, 10, 0];

#[no_mangle]
pub extern "efiapi" fn efi_main(_image: usize, table: *mut Table) -> usize {
    unsafe {
        let t = &*table;
        ((*t.con_out).output)(t.con_out, MESSAGE.as_ptr());
        let mut key = Key { scan: 0, ch: 0 };
        while ((*t.con_in).read_key)(t.con_in, &mut key) != 0 {}
    }
    0
}
"#;

const UEFI_ZIG: &str = r#"// A UEFI program in Zig.
const std = @import("std");
const uefi = std.os.uefi;

pub fn main() void {
    const out = uefi.system_table.con_out.?;
    _ = out.outputString(&[_:0]u16{ 'H', 'e', 'l', 'l', 'o', ' ', 'f', 'r', 'o', 'm', ' ', 'Z', 'i', 'g', '!', '\r', '\n' });
    const input = uefi.system_table.con_in.?;
    _ = input.waitForKey();
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_compiles_to_a_linux_program_when_a_compiler_exists() {
        let arch = host_arch();
        if !available(Lang::C, Target::Linux, arch) {
            return;
        }
        let bytes = compile(Lang::C, Target::Linux, arch, starter(Lang::C, Target::Linux), &|_| {}).unwrap();
        assert!(bytes.starts_with(b"\x7fELF"));
    }

    #[test]
    fn c_compiles_to_a_uefi_program_when_clang_exists() {
        if !available(Lang::C, Target::Uefi, Arch::X86_64) {
            return;
        }
        let bytes = compile(Lang::C, Target::Uefi, Arch::X86_64, starter(Lang::C, Target::Uefi), &|_| {}).unwrap();
        assert!(bytes.starts_with(b"MZ"));
    }

    #[test]
    fn compiler_errors_are_shown() {
        let arch = host_arch();
        if !available(Lang::C, Target::Linux, arch) {
            return;
        }
        let e = compile(Lang::C, Target::Linux, arch, "int main( { oops", &|_| {}).unwrap_err().to_string();
        assert!(e.contains("error"), "{e}");
    }

    #[test]
    fn unsupported_and_oversized_code_is_refused() {
        assert!(compile(Lang::Go, Target::Uefi, Arch::X86_64, "x", &|_| {}).is_err());
        assert!(compile(Lang::C, Target::Linux, Arch::X86_64, &"a".repeat(MAX_SOURCE + 1), &|_| {}).is_err());
    }
}
