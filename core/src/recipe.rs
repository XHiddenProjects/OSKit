//! A "recipe" is everything needed to rebuild an OS. It is also the share format.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use crate::toolchain::Target;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Linux,
    Kernel,
    Iso,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
}

impl Arch {
    pub fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Arch::X86_64 => "Intel / AMD (most PCs)",
            Arch::Aarch64 => "ARM64",
        }
    }
}

/// Programming languages for your own programs.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    C,
    Cpp,
    Rust,
    Zig,
    Go,
    /// The OSKit language: one program that becomes C, C++, Rust, Go or Zig.
    #[default]
    Osl,
    /// A finished file made elsewhere, in any language that can make the right kind of program.
    Prebuilt,
}

impl Lang {
    pub const ALL: [Lang; 7] = [Lang::Osl, Lang::C, Lang::Cpp, Lang::Rust, Lang::Go, Lang::Zig, Lang::Prebuilt];
}

/// A program of your own that is placed inside a Linux system (in /bin).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Program {
    pub name: String,
    pub lang: Lang,
    pub source: String,
    /// The finished program (base64) when `lang` is `Prebuilt`.
    pub binary: String,
}

/// Your own kernel or boot-time program in any language, started by the boot program
/// after the boot screen, menu and password. When it returns, OSKit's command line follows.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CustomKernel {
    pub enabled: bool,
    pub lang: Lang,
    pub source: String,
    /// The finished UEFI program (base64) when `lang` is `Prebuilt`.
    pub binary: String,
}

/// Which kind of existing operating system an installer file belongs to.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum OsFamily {
    #[default]
    Linux,
    Windows,
    Macos,
    Android,
    Other,
}

impl OsFamily {
    pub const ALL: [OsFamily; 5] = [OsFamily::Linux, OsFamily::Windows, OsFamily::Macos, OsFamily::Android, OsFamily::Other];

    pub fn label(self) -> &'static str {
        match self {
            OsFamily::Linux => "Linux (Ubuntu, Debian, Fedora, Mint, ...)",
            OsFamily::Windows => "Windows",
            OsFamily::Macos => "macOS",
            OsFamily::Android => "Android / mobile",
            OsFamily::Other => "Another operating system (BSD, ReactOS, Haiku, ...)",
        }
    }

    /// Memory, processors and disk size that suit the system.
    pub fn suggested(self) -> (u32, u8, u32) {
        match self {
            OsFamily::Linux => (4096, 2, 32),
            OsFamily::Windows => (4096, 4, 64),
            OsFamily::Macos => (8192, 4, 64),
            OsFamily::Android => (4096, 4, 32),
            OsFamily::Other => (2048, 2, 16),
        }
    }

    /// Needs devices every installer already knows (SATA/NVMe, Intel network card).
    pub fn compatible_devices(self) -> bool {
        !matches!(self, OsFamily::Linux | OsFamily::Android)
    }

    /// Plain-language advice shown next to the choice.
    pub fn advice(self) -> &'static str {
        match self {
            OsFamily::Linux => "Download an installer (ISO) from the distribution's website, for example ubuntu.com or debian.org. Pick the one that matches the computer type chosen on the Basics page.",
            OsFamily::Windows => "Download a Windows ISO from microsoft.com and use your own licence. Windows 11 asks for a security chip (TPM) and Secure Boot: on the \"This PC can't run Windows 11\" screen press Shift+F10, run regedit and add the BypassTPMCheck, BypassSecureBootCheck and BypassRAMCheck values under HKLM\\SYSTEM\\Setup\\LabConfig (DWORD 1), or use Windows 10. For ARM64 use Microsoft's ARM64 ISO.",
            OsFamily::Macos => "Apple only allows macOS on Apple hardware, and does not offer an installer that starts in a standard virtual machine. OSKit never downloads or includes Apple software. If you have your own bootable macOS image on a Mac, you can try it here, but it often needs extra setup that OSKit does not do.",
            OsFamily::Android => "Use an Android installer for PCs, such as Android-x86 or Bliss OS (Intel / AMD), or an ARM64 Android image. Phone-only images cannot be copied to a phone with OSKit: phones need their maker's own tools, and unlocking a phone can void its warranty.",
            OsFamily::Other => "Any installer that starts on a standard PC (UEFI) works: FreeBSD, OpenBSD, ReactOS, Haiku and many more.",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct BootScreen {
    pub title: String,
    pub subtitle: String,
    pub background: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
    pub seconds: u8,
    /// "bar", "dots" or "none".
    pub progress: String,
    /// PNG or JPEG, base64, so a shared recipe is self-contained.
    pub logo: Option<String>,
    /// Size of the title: 1 (small) to 5 (huge).
    pub title_scale: u8,
    /// Fade the background from `background` (top) to `background2` (bottom).
    pub gradient: bool,
    pub background2: [u8; 3],
    /// Small line at the bottom of the screen, such as a version or a web address.
    pub footer: String,
}

impl Default for BootScreen {
    fn default() -> Self {
        BootScreen {
            title: "My OS".into(),
            subtitle: "Starting up".into(),
            background: [16, 24, 40],
            text: [255, 255, 255],
            accent: [79, 156, 255],
            seconds: 2,
            progress: "bar".into(),
            logo: None,
            title_scale: 3,
            gradient: false,
            background2: [40, 70, 140],
            footer: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct LinuxSettings {
    pub hostname: String,
    pub welcome: String,
    /// Shell script run as administrator at every start.
    pub startup_script: String,
    pub network: bool,
    pub quiet: bool,
    pub safe_graphics: bool,
    pub single_cpu: bool,
    pub extra_parameters: String,
    /// What the command line looks like. `\h` is the computer name and `\w` the folder.
    pub prompt: String,
    /// Time zone name such as UTC, EST5EDT or CET-1CEST.
    pub timezone: String,
    /// One `NAME=value` per line, set for every program.
    pub environment: String,
    /// Extra files placed in the system (path and text).
    pub files: Vec<ExtraFile>,
    /// How many kernel messages to show: 0 (none) to 7 (everything).
    pub log_level: u8,
    /// Screen size request for the kernel, for example `1280x720`. Empty for automatic.
    pub video: String,
    /// Seconds before the computer restarts after a crash (0 = never).
    pub panic_seconds: u8,
    /// Turn ACPI (power management) off; helps some old computers.
    pub acpi: bool,
    /// Use at most this much memory, in MB (0 = all of it).
    pub memory_limit_mb: u32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ExtraFile {
    pub path: String,
    pub content: String,
}

impl Default for LinuxSettings {
    fn default() -> Self {
        LinuxSettings {
            hostname: "myos".into(),
            welcome: "Welcome to your own operating system!\nType 'help' to see what you can do.".into(),
            startup_script: String::new(),
            network: true,
            quiet: true,
            safe_graphics: false,
            single_cpu: false,
            extra_parameters: String::new(),
            prompt: "\\h:\\w# ".into(),
            timezone: "UTC".into(),
            environment: String::new(),
            files: Vec::new(),
            log_level: 3,
            video: String::new(),
            panic_seconds: 10,
            acpi: true,
            memory_limit_mb: 0,
        }
    }
}

pub const KERNEL_COMMANDS: &[&str] = &["about", "clear", "echo", "calc", "time", "date", "uptime", "mem", "color", "sysinfo", "cpu", "lspci", "ls", "cat", "write", "append", "rm", "hexdump"];

/// Commands that are always there (they cannot be switched off).
pub const ALWAYS_COMMANDS: &[&str] = &["help", "reboot", "shutdown", "copy", "paste", "set", "unset", "alias", "history", "source"];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct KernelSettings {
    pub welcome: String,
    pub prompt: String,
    /// Commands separated by `;`, run at start.
    pub autorun: String,
    pub commands: Vec<String>,
    /// Shut the firmware down and use the kernel's own drivers (x86_64 only).
    pub standalone: bool,
    /// Size of the text: 1 (normal) to 3 (large).
    pub text_scale: u8,
    /// Commands you invent: typing the name prints the text.
    pub custom_commands: Vec<CustomCommand>,
    /// Show a desktop with windows and your own apps instead of a bare command line.
    pub desktop: bool,
    /// Apps on the desktop that open a window with your text.
    pub desktop_apps: Vec<DesktopApp>,
    /// Colours and layout of the desktop.
    pub desktop_theme: DesktopTheme,
    /// Files that already exist in the kernel's memory disk when it starts.
    pub files: Vec<KernelFile>,
    /// Your own code instead of (or before) the OSKit command line.
    pub custom: CustomKernel,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopApp {
    pub name: String,
    pub text: String,
    /// A kernel command to run when the app opens (shown instead of the text when set).
    pub command: String,
    /// What kind of app this is (ready-made kinds need no code).
    pub kind: AppKind,
    /// One line about the app (shown in the App Store).
    pub description: String,
    /// For a menu app: the entries.
    pub items: Vec<MenuItem>,
    /// Full operating system only: offer the app in the App Store instead of installing it from the start.
    pub in_store: bool,
}

/// Ready-made kinds of apps, so nobody has to write code for them.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppKind {
    /// Shows a page of text.
    #[default]
    Text,
    /// Runs a kernel command.
    Command,
    /// A list of entries, each running a kernel command.
    Menu,
    /// A notepad whose text is kept.
    Notes,
    /// A calculator.
    Calc,
    /// Memory, network and accounts (full operating system).
    Monitor,
}

impl AppKind {
    pub const ALL: [AppKind; 6] = [AppKind::Text, AppKind::Command, AppKind::Menu, AppKind::Notes, AppKind::Calc, AppKind::Monitor];
    pub fn key(self) -> &'static str {
        match self {
            AppKind::Text => "text",
            AppKind::Command => "command",
            AppKind::Menu => "menu",
            AppKind::Notes => "notes",
            AppKind::Calc => "calc",
            AppKind::Monitor => "monitor",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            AppKind::Text => "Page of text",
            AppKind::Command => "Runs a command",
            AppKind::Menu => "Menu of commands",
            AppKind::Notes => "Notepad (text is kept)",
            AppKind::Calc => "Calculator",
            AppKind::Monitor => "System monitor",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MenuItem {
    pub label: String,
    pub command: String,
}

/// The overall arrangement of the desktop.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum DesktopLayout {
    /// Icons on the desktop and a bar with clock (laptop and desktop computers).
    #[default]
    Taskbar,
    /// A slim top bar and a floating dock of apps.
    Dock,
    /// A list of apps on the left and a big clock.
    Sidebar,
    /// Status bar, app grid and navigation bar (phones and tablets).
    Mobile,
}

impl DesktopLayout {
    pub const ALL: [DesktopLayout; 4] = [DesktopLayout::Taskbar, DesktopLayout::Dock, DesktopLayout::Sidebar, DesktopLayout::Mobile];
    pub fn key(self) -> &'static str {
        match self {
            DesktopLayout::Taskbar => "taskbar",
            DesktopLayout::Dock => "dock",
            DesktopLayout::Sidebar => "sidebar",
            DesktopLayout::Mobile => "mobile",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DesktopLayout::Taskbar => "Taskbar (Windows, Linux, ChromeOS style)",
            DesktopLayout::Dock => "Dock (macOS style)",
            DesktopLayout::Sidebar => "Sidebar (launcher on the left)",
            DesktopLayout::Mobile => "Mobile (Android, iOS style: phone and tablet)",
        }
    }
}

/// Look and layout of the kernel's desktop.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopTheme {
    pub layout: DesktopLayout,
    /// 0 square, 1 slightly rounded, 2 very rounded.
    pub corners: u8,
    /// Window buttons on the left (macOS style) instead of the right.
    pub controls_left: bool,
    /// Memory and chip type in the corner.
    pub tray: bool,
    pub wallpaper: [u8; 3],
    pub wallpaper2: [u8; 3],
    pub gradient: bool,
    pub text: [u8; 3],
    pub accent: [u8; 3],
    pub taskbar: [u8; 3],
    pub window: [u8; 3],
    /// Text at the left of the taskbar (empty = the system name).
    pub label: String,
    pub clock: bool,
    pub hint: bool,
    pub taskbar_top: bool,
    /// 1 small, 2 normal, 3 large.
    pub icon_size: u8,
    pub terminal: bool,
    pub system_info: bool,
    pub about: bool,
    /// A full operating system: first-start installer, accounts, settings, files and an App Store.
    pub full_os: bool,
    /// Name shown by the full operating system (empty = the boot screen title).
    pub os_name: String,
    /// Shortest password the installer accepts (4 to 32).
    pub min_password: u8,
    /// A picture used as the wallpaper (the file's bytes, base64).
    pub wallpaper_image: Option<String>,
}

impl Default for DesktopTheme {
    fn default() -> Self {
        DesktopTheme {
            layout: DesktopLayout::Taskbar,
            corners: 1,
            controls_left: false,
            tray: true,
            wallpaper: [16, 24, 40],
            wallpaper2: [40, 70, 140],
            gradient: true,
            text: [255, 255, 255],
            accent: [79, 156, 255],
            taskbar: [11, 18, 32],
            window: [15, 23, 38],
            label: String::new(),
            clock: true,
            hint: true,
            taskbar_top: false,
            icon_size: 2,
            terminal: true,
            system_info: true,
            about: true,
            full_os: false,
            os_name: String::new(),
            min_password: 8,
            wallpaper_image: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct KernelFile {
    pub name: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CustomCommand {
    pub name: String,
    /// Plain text printed when the command runs (used when `script` is empty).
    pub output: String,
    /// OSKit Script code. The builder compiles it into the kernel's own program format.
    pub script: String,
}

impl Default for KernelSettings {
    fn default() -> Self {
        KernelSettings {
            welcome: "Welcome! Type help to begin.".into(),
            prompt: "> ".into(),
            autorun: String::new(),
            commands: KERNEL_COMMANDS.iter().map(|s| s.to_string()).collect(),
            standalone: false,
            text_scale: 1,
            custom_commands: Vec::new(),
            desktop: false,
            desktop_apps: Vec::new(),
            desktop_theme: DesktopTheme::default(),
            files: Vec::new(),
            custom: CustomKernel::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct VmSettings {
    pub memory_mb: u32,
    pub cpus: u8,
    /// Give the test machine a network card.
    pub network: bool,
    /// Add a second, empty disk of this many GB (0 = none) that survives restarts.
    pub extra_disk_gb: u32,
    /// Use the processor's virtualization when the chip types match (much faster).
    pub acceleration: bool,
    /// Size of the empty disk an existing OS is installed onto.
    pub disk_gb: u32,
}

impl Default for VmSettings {
    fn default() -> Self {
        VmSettings { memory_mb: 2048, cpus: 2, network: true, extra_disk_gb: 0, acceleration: true, disk_gb: 16 }
    }
}

/// Sizes offered for the test machine's memory, in MB.
pub const MEMORY_STEPS: &[u32] = &[256, 512, 1024, 2048, 3072, 4096, 6144, 8192, 12288, 16384];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct BuildSettings {
    /// Size of the boot partition in MB (0 = automatic).
    pub image_size_mb: u32,
    /// Disk name, up to 11 letters and numbers.
    pub volume_label: String,
}

impl Default for BuildSettings {
    fn default() -> Self {
        BuildSettings { image_size_mb: 0, volume_label: "OSKIT".into() }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MenuEntry {
    pub name: String,
    /// Linux: extra kernel parameters. Own kernel: commands to run at start (separated by `;`).
    pub parameters: String,
}

/// The menu shown after the boot screen, where people choose how to start.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct BootMenu {
    pub enabled: bool,
    pub title: String,
    /// Seconds before the default entry starts by itself (0 = wait for a key).
    pub seconds: u8,
    /// Position of the default entry, starting at 0.
    pub default_entry: usize,
    pub entries: Vec<MenuEntry>,
}

impl Default for BootMenu {
    fn default() -> Self {
        BootMenu { enabled: false, title: "Choose how to start".into(), seconds: 5, default_entry: 0, entries: Vec::new() }
    }
}

impl BootMenu {
    /// A good starting set of entries for the kind of system.
    pub fn suggested(kind: Kind) -> Vec<MenuEntry> {
        let e = |n: &str, p: &str| MenuEntry { name: n.into(), parameters: p.into() };
        match kind {
            Kind::Kernel => vec![e("Start normally", ""), e("Show system information", "sysinfo; cpu"), e("Calculator ready", "echo Try: calc 6 * 7")],
            _ => vec![e("Start normally", ""), e("Safe graphics", "nomodeset"), e("Verbose (show all messages)", "loglevel=7"), e("One processor core", "maxcpus=1")],
        }
    }
}

/// Protection for the system you build.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct SecuritySettings {
    /// Ask for a password before anyone can use the system.
    pub password_required: bool,
    /// Random text mixed into the password before it is scrambled (hex, set by the app).
    pub salt: String,
    /// The scrambled password (hex). The password itself is never stored.
    pub hash: String,
    /// Wrong tries before the system makes people wait.
    pub max_attempts: u8,
    /// Seconds people must wait after too many wrong tries.
    pub lock_seconds: u8,
    /// Ask for the password to choose any boot menu entry other than the default.
    pub lock_menu: bool,
    /// Linux: turn on the kernel's extra memory and attack protections.
    pub hardened_kernel: bool,
    /// Linux: restrict what normal programs can see and do (kernel pointers, ptrace, BPF, SysRq...).
    pub hardened_settings: bool,
    /// Linux: remove tools such as wget, dd, mount and fdisk once the system has started.
    pub limit_tools: bool,
    /// Linux: allow a shell on the serial port (turn off for real computers you hand to others).
    pub serial_shell: bool,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        SecuritySettings {
            password_required: false,
            salt: String::new(),
            hash: String::new(),
            max_attempts: 3,
            lock_seconds: 10,
            lock_menu: false,
            hardened_kernel: false,
            hardened_settings: false,
            limit_tools: false,
            serial_shell: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    pub kind: Kind,
    pub arch: Arch,
    pub iso: Option<PathBuf>,
    pub boot: BootScreen,
    pub linux: LinuxSettings,
    pub kernel: KernelSettings,
    pub vm: VmSettings,
    pub menu: BootMenu,
    pub build: BuildSettings,
    pub security: SecuritySettings,
    /// For an existing OS: what it is, which decides the virtual machine's devices.
    pub os_family: OsFamily,
    /// Programs of your own for a Linux system, in any language.
    pub programs: Vec<Program>,
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe {
            name: "My OS".into(),
            kind: Kind::Linux,
            arch: Arch::X86_64,
            iso: None,
            boot: BootScreen::default(),
            linux: LinuxSettings::default(),
            kernel: KernelSettings::default(),
            vm: VmSettings::default(),
            menu: BootMenu::default(),
            build: BuildSettings::default(),
            security: SecuritySettings::default(),
            os_family: OsFamily::default(),
            programs: Vec::new(),
        }
    }
}

const MAX_RECIPE_BYTES: u64 = 40 << 20;

impl Recipe {
    /// File-name-safe version of the OS name.
    pub fn slug(&self) -> String {
        let s: String = self
            .name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        let s = s.trim_matches('-');
        if s.is_empty() { "my-os".into() } else { s.chars().take(40).collect() }
    }

    /// Stores the scrambled form of a new password with a fresh random salt.
    pub fn set_password(&mut self, password: &str) -> Result<()> {
        ensure!(password.chars().count() >= 8, "Use at least 8 characters for the password.");
        ensure!(password.len() <= 128 && !password.chars().any(char::is_control), "The password may be up to 128 characters and cannot contain control characters.");
        let salt = crate::security::new_salt();
        self.security.hash = crate::security::hash_password(&salt, password);
        self.security.salt = salt;
        self.security.password_required = true;
        Ok(())
    }

    /// Checks with messages meant for non-developers.
    /// A command an app runs must exist and be switched on, or the app would only print "Unknown command".
    fn check_command(&self, line: &str, owner: &str) -> Result<()> {
        let word = line.split_whitespace().next().unwrap_or("");
        let ok = word.is_empty()
            || ALWAYS_COMMANDS.contains(&word)
            || self.kernel.commands.iter().any(|c| c == word) && KERNEL_COMMANDS.contains(&word)
            || self.kernel.custom_commands.iter().any(|c| c.name == word);
        ensure!(ok, "\"{owner}\" runs the command \"{word}\", which does not exist or is switched off on the System step.");
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), "Give your operating system a name.");
        ensure!(self.vm.memory_mb >= 256, "The test machine needs at least 256 MB of memory.");
        ensure!(self.vm.cpus >= 1, "The test machine needs at least one processor.");
        ensure!(["bar", "dots", "none"].contains(&self.boot.progress.as_str()), "Unknown progress style.");
        ensure!((1..=5).contains(&self.boot.title_scale), "The title size must be between 1 and 5.");
        ensure!((1..=3).contains(&self.kernel.text_scale), "The text size must be between 1 and 3.");
        ensure!(self.vm.memory_mb <= 262_144, "That is more memory than a test machine can have.");
        ensure!(self.vm.extra_disk_gb <= 512, "The extra disk can be at most 512 GB.");
        ensure!(self.build.image_size_mb == 0 || self.build.image_size_mb >= 48, "The boot partition must be at least 48 MB (or 0 for automatic).");
        ensure!(self.build.image_size_mb <= 2000, "The boot partition can be at most 2000 MB.");
        let label = &self.build.volume_label;
        ensure!(!label.is_empty() && label.len() <= 11 && label.chars().all(|c| c.is_ascii_alphanumeric()), "The disk name must be 1 to 11 letters or numbers.");
        if self.menu.enabled {
            ensure!(!self.menu.entries.is_empty(), "The boot menu needs at least one entry.");
            ensure!(self.menu.entries.len() <= 9, "The boot menu can have at most 9 entries.");
            ensure!(self.menu.default_entry < self.menu.entries.len(), "The default boot menu entry does not exist.");
            ensure!(self.menu.entries.iter().all(|e| !e.name.trim().is_empty()), "Every boot menu entry needs a name.");
        }
        let sec = &self.security;
        ensure!(sec.max_attempts >= 1 && sec.max_attempts <= 10, "Wrong tries before waiting must be 1 to 10.");
        ensure!(sec.lock_seconds <= 120, "The waiting time can be at most 120 seconds.");
        let is_hex = |t: &str, n: usize| t.len() == n && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if sec.password_required || sec.lock_menu {
            ensure!(is_hex(&sec.salt, 32) && is_hex(&sec.hash, 64), "Set a password on the Security page first.");
        }
        ensure!(self.vm.disk_gb >= 1 && self.vm.disk_gb <= 2048, "The virtual disk must be 1 to 2048 GB.");
        ensure!(self.kernel.desktop_apps.len() <= 24, "The desktop can have at most 24 apps.");
        ensure!(self.kernel.files.len() <= 12, "The kernel can start with at most 12 files.");
        for f in &self.kernel.files {
            ensure!(
                !f.name.is_empty() && f.name.len() <= 16 && f.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
                "The file name \"{}\" is not allowed. Use 1 to 16 letters, numbers, . _ or -.",
                f.name
            );
            ensure!(self.kernel.files.iter().filter(|o| o.name == f.name).count() == 1, "Two kernel files are called \"{}\".", f.name);
            ensure!(f.text.len() <= 2000 && f.text.is_ascii(), "The text of the file \"{}\" must be plain English letters and at most 2000 characters.", f.name);
        }
        ensure!(self.kernel.desktop_theme.corners <= 2, "The desktop corners must be 0, 1 or 2.");
        ensure!((1..=3).contains(&self.kernel.desktop_theme.icon_size), "The desktop icon size must be 1, 2 or 3.");
        ensure!(self.kernel.desktop_theme.label.chars().count() <= 24 && !self.kernel.desktop_theme.label.contains(['\n', '\r']), "The taskbar text can be at most 24 characters on one line.");
        ensure!((4..=32).contains(&self.kernel.desktop_theme.min_password), "The shortest password must be 4 to 32 characters.");
        ensure!(self.kernel.desktop_theme.os_name.chars().count() <= 24 && !self.kernel.desktop_theme.os_name.contains(['\n', '\r']), "The system name can be at most 24 characters on one line.");
        ensure!(self.kernel.desktop_theme.wallpaper_image.as_ref().is_none_or(|w| w.len() <= 8 << 20), "The wallpaper picture is too big (5 MB at most).");
        for a in &self.kernel.desktop_apps {
            ensure!(a.items.len() <= 8, "A menu app can have at most 8 entries.");
            ensure!(a.description.chars().count() <= 60 && !a.description.contains(['\n', '\r']), "An app description is one line of at most 60 characters.");
            if a.kind == AppKind::Command || !a.command.trim().is_empty() {
                self.check_command(&a.command, &a.name)?;
            }
            for i in &a.items {
                self.check_command(&i.command, &i.label)?;
                ensure!(!i.label.trim().is_empty() && i.label.chars().count() <= 24 && !i.label.contains(['\n', '\r', ';', '=']), "A menu entry needs a short name without ; or =.");
                ensure!(i.command.len() <= 100 && !i.command.contains(['\n', '\r', ';']), "A menu entry's command must be one line of at most 100 characters, without ;.");
            }
            ensure!(!a.name.trim().is_empty() && a.name.chars().count() <= 16 && !a.name.contains(['\n', '\r']), "Every desktop app needs a short name (up to 16 characters, one line).");
            ensure!(a.text.len() <= 2000, "A desktop app's text can be at most 2000 characters.");
            ensure!(a.command.len() <= 100 && !a.command.contains(['\n', '\r']), "A desktop app's command must be one line of at most 100 characters.");
        }
        if self.kernel.desktop {
            ensure!(!self.kernel.standalone, "The desktop needs the computer's firmware. Turn off standalone mode.");
        }
        ensure!(self.programs.len() <= 16, "At most 16 programs can be added.");
        for p in &self.programs {
            ensure!(
                !p.name.is_empty() && p.name.len() <= 32 && p.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !p.name.starts_with('.'),
                "The program name \"{}\" is not allowed. Use 1 to 32 letters, numbers, - _ or . (no spaces).",
                p.name
            );
            ensure!(self.programs.iter().filter(|o| o.name == p.name).count() == 1, "Two programs are called \"{}\".", p.name);
            ensure!(p.lang.supports(Target::Linux), "{} cannot make a Linux program here. Use a ready-made file.", p.lang.label());
            check_code(p.lang, &p.source, &p.binary, &p.name)?;
        }
        let ck = &self.kernel.custom;
        if ck.enabled {
            ensure!(self.kind == Kind::Kernel, "Your own boot program only works with the own-kernel system type.");
            ensure!(!self.kernel.standalone, "Your own boot program needs the firmware. Turn off standalone mode.");
            ensure!(ck.lang.supports(Target::Uefi), "{} cannot make a boot program here. Use a ready-made file.", ck.lang.label());
            check_code(ck.lang, &ck.source, &ck.binary, "your boot program")?;
        }
        for c in &self.kernel.custom_commands {
            ensure!(
                !c.name.is_empty() && c.name.len() <= 16 && c.name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'),
                "The custom command name \"{}\" is not allowed. Use 1 to 16 letters, numbers, - or _ (no spaces).",
                c.name
            );
            if !c.script.trim().is_empty() {
                if let Err(e) = crate::script::compile(&c.script) {
                    bail!("The code of the command \"{}\" has a problem. {e}", c.name);
                }
            }
            ensure!(
                self.kernel.custom_commands.iter().filter(|o| o.name == c.name).count() == 1,
                "Two custom commands are called \"{}\".",
                c.name
            );
            ensure!(!KERNEL_COMMANDS.contains(&c.name.as_str()) && !ALWAYS_COMMANDS.contains(&c.name.as_str()), "\"{}\" is already a built-in command.", c.name);
        }
        match self.kind {
            Kind::Iso => {
                let iso = self.iso.as_ref().context("Choose an ISO file first.")?;
                ensure!(iso.is_file(), "The ISO file {} was not found.", iso.display());
            }
            Kind::Linux => {
                let h = &self.linux.hostname;
                ensure!(
                    !h.is_empty() && h.len() <= 63 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
                    "The computer name may only use letters, numbers and dashes."
                );
                ensure!(
                    !self.linux.extra_parameters.contains(['\n', '\r']),
                    "Extra kernel settings must be on one line."
                );
                ensure!(self.linux.log_level <= 7, "The log level must be 0 to 7.");
                ensure!(
                    self.linux.timezone.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-:,.".contains(c)),
                    "The time zone may only contain letters, numbers and / _ + - : , ."
                );
                ensure!(
                    self.linux.video.chars().all(|c| c.is_ascii_alphanumeric() || "x-@:,".contains(c)),
                    "The screen size should look like 1280x720."
                );
                for line in self.linux.environment.lines().filter(|l| !l.trim().is_empty()) {
                    let ok = line.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
                    ensure!(ok, "Each environment line must look like NAME=value (letters, numbers and _ in the name).");
                }
                for f in &self.linux.files {
                    ensure!(
                        f.path.starts_with('/') && !f.path.contains("..") && !f.path.contains(['\n', '\r', '\0']) && f.path.len() > 1 && !f.path.ends_with('/'),
                        "Extra file paths must start with / and name a file (no ..): {}", f.path
                    );
                    ensure!(!f.path.starts_with("/dev") && !f.path.starts_with("/proc") && !f.path.starts_with("/sys") && f.path != "/init", "{} cannot be replaced.", f.path);
                    ensure!(f.content.len() <= 1 << 20, "An extra file may be at most 1 MB.");
                }
                ensure!(self.linux.files.len() <= 64, "At most 64 extra files.");
                if self.linux.extra_parameters.split_whitespace().any(|p| p.starts_with("initrd=")) {
                    bail!("'initrd=' is set automatically; remove it from the extra settings.");
                }
            }
            Kind::Kernel => {}
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, toml::to_string_pretty(self)?)
            .with_context(|| format!("Could not save {}", path.display()))
    }

    /// Loads a recipe the person saved themselves (keeps the ISO path).
    pub fn load(path: &Path) -> Result<Recipe> {
        let len = std::fs::metadata(path)?.len();
        ensure!(len <= MAX_RECIPE_BYTES, "That file is too large to be a recipe.");
        toml::from_str(&std::fs::read_to_string(path)?).context("That is not a valid OSKit recipe.")
    }

    /// Loads a recipe, which may come from a stranger. The ISO path is dropped:
    /// a shared file must not point at files on this computer.
    pub fn import(path: &Path) -> Result<Recipe> {
        let len = std::fs::metadata(path).with_context(|| format!("Could not open {}", path.display()))?.len();
        ensure!(len <= MAX_RECIPE_BYTES, "That file is too large to be a recipe.");
        let text = std::fs::read_to_string(path).context("That file is not a recipe.")?;
        Recipe::from_text(&text)
    }

    /// Reads a recipe from text (the same format as a saved file). The ISO path is dropped.
    pub fn from_text(text: &str) -> Result<Recipe> {
        ensure!(text.len() as u64 <= MAX_RECIPE_BYTES, "That text is too large to be a recipe.");
        let mut r: Recipe = toml::from_str(text).context("That is not a valid OSKit recipe.")?;
        r.iso = None;
        Ok(r)
    }

    /// The recipe as text, for the advanced editor.
    pub fn to_text(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn set_logo_file(&mut self, path: &Path) -> Result<()> {
        let bytes = std::fs::read(path)?;
        ensure!(bytes.len() <= 2 << 20, "Choose a picture smaller than 2 MB.");
        image::load_from_memory(&bytes).context("Only PNG and JPEG pictures work.")?;
        self.boot.logo = Some(STANDARD.encode(bytes));
        Ok(())
    }

    pub fn set_wallpaper_file(&mut self, path: &Path) -> Result<()> {
        let bytes = std::fs::read(path).with_context(|| format!("Cannot read {}", path.display()))?;
        ensure!(bytes.len() <= 5 << 20, "The picture is bigger than 5 MB. Choose a smaller one.");
        let mut r = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        r.limits(limits);
        r.decode().context("That file is not a picture OSKit can read (use PNG or JPEG).")?;
        self.kernel.desktop_theme.wallpaper_image = Some(STANDARD.encode(bytes));
        Ok(())
    }

    /// The wallpaper picture shrunk to at most 800x450, as width, height and RGB bytes.
    pub fn wallpaper_rgb(&self) -> Result<Option<(u32, u32, Vec<u8>)>> {
        let Some(b64) = &self.kernel.desktop_theme.wallpaper_image else { return Ok(None) };
        let bytes = STANDARD.decode(b64).context("The wallpaper is damaged.")?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
        reader.limits(limits);
        let img = reader.decode().context("The wallpaper could not be read.")?;
        let img = if img.width() > 800 || img.height() > 450 { img.thumbnail(800, 450) } else { img };
        let rgb = img.to_rgb8();
        Ok(Some((rgb.width(), rgb.height(), rgb.into_raw())))
    }

    /// The logo shrunk to fit the boot screen, as width, height and RGBA pixels.
    pub fn logo_rgba(&self) -> Result<Option<(u32, u32, Vec<u8>)>> {
        let Some(b64) = &self.boot.logo else { return Ok(None) };
        let bytes = STANDARD.decode(b64).context("The logo is damaged.")?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
        reader.limits(limits);
        let img = reader.decode().context("The logo could not be read.")?;
        let img = if img.width() > 192 || img.height() > 192 { img.thumbnail(192, 192) } else { img };
        let rgba = img.to_rgba8();
        Ok(Some((rgba.width(), rgba.height(), rgba.into_raw())))
    }

    pub fn templates() -> Vec<(&'static str, &'static str, Recipe)> {
        let base = Recipe::default();
        let mut tiny = base.clone();
        tiny.name = "Tiny Kernel".into();
        tiny.kind = Kind::Kernel;
        tiny.boot.title = "Tiny Kernel".into();
        tiny.boot.background = [0, 0, 0];
        tiny.boot.accent = [0, 220, 120];
        let mut rescue = base.clone();
        rescue.name = "Rescue Stick".into();
        rescue.linux.hostname = "rescue".into();
        rescue.linux.welcome = "Rescue system ready. Your computer's drives are not touched until you say so.".into();
        rescue.boot.title = "Rescue Stick".into();
        rescue.boot.background = [60, 20, 20];
        rescue.boot.accent = [255, 170, 60];
        rescue.menu.enabled = true;
        rescue.menu.title = "Rescue stick".into();
        rescue.menu.entries = BootMenu::suggested(Kind::Linux);
        let mut iso = base.clone();
        iso.name = "Imported OS".into();
        iso.kind = Kind::Iso;
        iso.vm.memory_mb = 4096;
        let mut desk = tiny.clone();
        desk.name = "Desktop Kernel".into();
        desk.boot.title = "Desktop Kernel".into();
        desk.boot.gradient = true;
        desk.kernel.desktop = true;
        desk.kernel.desktop_apps = vec![DesktopApp { name: "Notes".into(), text: "This is a desktop app.\nEdit its name and text in OSKit.".into(), ..Default::default() }];
        let mut fullos = desk.clone();
        fullos.name = "Full Operating System".into();
        fullos.boot.title = "My OS".into();
        fullos.kernel.desktop_theme.full_os = true;
        fullos.kernel.desktop_theme.os_name = "My OS".into();
        fullos.kernel.desktop_apps = vec![
            DesktopApp { name: "Tools".into(), description: "Quick commands.".into(), kind: AppKind::Menu, items: vec![MenuItem { label: "System info".into(), command: "sysinfo".into() }, MenuItem { label: "Memory".into(), command: "mem".into() }], ..Default::default() },
            DesktopApp { name: "Journal".into(), description: "A private notepad.".into(), kind: AppKind::Notes, in_store: true, ..Default::default() },
        ];
        let mut secure = base.clone();
        secure.name = "Secure Linux".into();
        secure.boot.title = "Secure Linux".into();
        secure.linux.hostname = "secure".into();
        secure.linux.welcome = "Authorised use only.".into();
        secure.security.hardened_kernel = true;
        secure.security.hardened_settings = true;
        secure.security.limit_tools = true;
        secure.security.serial_shell = false;
        vec![
            ("Mini Linux", "A small, fast, text-based Linux you can customize.", base),
            ("My own kernel", "A from-scratch OS with its own command line, written in Rust.", tiny),
            ("Rescue stick", "Linux preset for looking after a broken computer.", rescue),
            ("Desktop kernel", "Your own kernel with a desktop, windows and apps (keyboard controlled).", desk),
            ("Full operating system", "Installs itself on first start: account, network, settings, files and an App Store.", fullos),
            ("Secure Linux", "Linux with password, hardened kernel and fewer tools. Set the password on the Security page.", secure),
            ("Use an existing OS", "Windows, Linux, Android or another system from an installer file (ISO).", iso),
        ]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn wallpaper_picture_round_trips_and_rejects_non_pictures() {
        let dir = std::env::temp_dir().join(format!("oskit-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("w.png");
        image::RgbImage::from_pixel(1600, 900, image::Rgb([10, 120, 200])).save(&png).unwrap();
        let mut r = Recipe::default();
        r.set_wallpaper_file(&png).unwrap();
        let (w, h, rgb) = r.wallpaper_rgb().unwrap().unwrap();
        assert!(w <= 800 && h <= 450 && rgb.len() == (w * h * 3) as usize);
        assert_eq!(&rgb[..3], &[10, 120, 200]);
        let junk = dir.join("junk.png");
        std::fs::write(&junk, b"not a picture").unwrap();
        assert!(r.set_wallpaper_file(&junk).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn full_os_template_is_valid_and_menu_entries_are_checked() {
        let mut r = Recipe::templates().into_iter().find(|t| t.0 == "Full operating system").unwrap().2;
        r.validate().unwrap();
        assert!(r.kernel.desktop_theme.full_os);
        r.kernel.desktop_apps[0].items[0].command = "a;b".into();
        assert!(r.validate().is_err());
        r.kernel.desktop_apps[0].items[0].command = "sysinfo".into();
        r.kernel.desktop_apps[0].items[0].command = "nope".into();
        assert!(r.validate().is_err());
        r.kernel.desktop_apps[0].items[0].command = "sysinfo".into();
        r.kernel.desktop_theme.min_password = 2;
        assert!(r.validate().is_err());
    }

    use super::*;

    #[test]
    fn templates_are_valid_and_round_trip() {
        for (_, _, r) in Recipe::templates() {
            if r.kind != Kind::Iso {
                r.validate().unwrap();
            }
            assert_eq!(toml::from_str::<Recipe>(&toml::to_string(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn logo_is_shrunk_and_bad_files_rejected() {
        let dir = std::env::temp_dir().join(format!("oskit-logo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("l.png");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([255, 0, 0, 255])).save(&png).unwrap();
        let mut r = Recipe::default();
        r.set_logo_file(&png).unwrap();
        let (w, h, px) = r.logo_rgba().unwrap().unwrap();
        assert_eq!((w, h, px.len() as u32), (192, 96, 192 * 96 * 4));
        std::fs::write(dir.join("x.png"), b"not a picture").unwrap();
        assert!(r.set_logo_file(&dir.join("x.png")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn import_drops_iso_path_and_rejects_unknown_fields() {
        let dir = std::env::temp_dir().join(format!("oskit-recipe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("r.oskit");
        let r = Recipe { iso: Some("/etc/passwd".into()), ..Recipe::default() };
        r.save(&p).unwrap();
        assert_eq!(Recipe::import(&p).unwrap().iso, None);
        std::fs::write(&p, "surprise = 1").unwrap();
        assert!(Recipe::import(&p).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

fn check_code(lang: Lang, source: &str, binary: &str, what: &str) -> Result<()> {
    if lang == Lang::Prebuilt {
        let bytes = STANDARD.decode(binary.trim()).with_context(|| format!("The file for {what} is damaged."))?;
        ensure!(!bytes.is_empty(), "No file was chosen for {what}.");
        ensure!(bytes.len() <= crate::toolchain::MAX_BINARY, "The file for {what} is larger than {} MB.", crate::toolchain::MAX_BINARY >> 20);
    } else {
        ensure!(!source.trim().is_empty(), "There is no code for {what}.");
        if lang == Lang::Osl {
            crate::osl::parse(source).map_err(|e| anyhow::anyhow!("The code for {what} has a problem. {e}"))?;
        }
        ensure!(source.len() <= crate::toolchain::MAX_SOURCE, "The code for {what} is too long.");
    }
    Ok(())
}

/// Base64 helpers for ready-made program files stored inside a recipe.
pub fn b64_encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn b64_decode(text: &str) -> Result<Vec<u8>> {
    Ok(STANDARD.decode(text.trim())?)
}
