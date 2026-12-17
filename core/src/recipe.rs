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
        }
    }
}

pub const KERNEL_COMMANDS: &[&str] = &["about", "clear", "echo", "calc", "time", "mem", "color"];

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
}

impl Default for KernelSettings {
    fn default() -> Self {
        KernelSettings {
            welcome: "Welcome! Type help to begin.".into(),
            prompt: "> ".into(),
            autorun: String::new(),
            commands: KERNEL_COMMANDS.iter().map(|s| s.to_string()).collect(),
            standalone: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct VmSettings {
    pub memory_mb: u32,
    pub cpus: u8,
}

impl Default for VmSettings {
    fn default() -> Self {
        VmSettings { memory_mb: 2048, cpus: 2 }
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
        let mut r: Recipe = toml::from_str(&text).context("That file is not a valid OSKit recipe.")?;
        r.iso = None;
        Ok(r)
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
