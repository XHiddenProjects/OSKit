//! A "recipe" is everything needed to rebuild an OS. It is also the share format.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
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

pub const KERNEL_COMMANDS: &[&str] = &["about", "clear", "echo", "calc", "time", "mem", "color", "sysinfo", "cpu"];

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
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CustomCommand {
    pub name: String,
    pub output: String,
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
}

impl Default for VmSettings {
    fn default() -> Self {
        VmSettings { memory_mb: 2048, cpus: 2, network: true, extra_disk_gb: 0, acceleration: true }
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
        }
    }
}

const MAX_RECIPE_BYTES: u64 = 4 << 20;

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

    /// Checks with messages meant for non-developers.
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
        for c in &self.kernel.custom_commands {
            ensure!(
                !c.name.is_empty() && c.name.len() <= 16 && c.name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'),
                "A custom command name may only use letters, numbers, - and _ (up to 16)."
            );
            ensure!(!KERNEL_COMMANDS.contains(&c.name.as_str()) && !["help", "reboot", "shutdown"].contains(&c.name.as_str()), "\"{}\" is already a built-in command.", c.name);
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
        vec![
            ("Mini Linux", "A small, fast, text-based Linux you can customize.", base),
            ("My own kernel", "A from-scratch OS with its own command line, written in Rust.", tiny),
            ("Rescue stick", "Linux preset for looking after a broken computer.", rescue),
            ("Use an existing OS", "Test and copy to USB any installer file (ISO) you have.", iso),
        ]
    }
}

#[cfg(test)]
mod tests {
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
