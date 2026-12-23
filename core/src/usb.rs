//! Finds USB sticks and writes an image to one. Writing erases the stick, so the
//! rules here are strict: only removable/USB disks are offered, and the app must
//! confirm the exact device it was shown.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// Device path: /dev/sdb, /dev/rdisk4 or \\.\PhysicalDrive2.
    pub device: String,
    pub name: String,
    pub size: u64,
}

impl Drive {
    pub fn label(&self) -> String {
        format!("{} ({:.1} GB) - {}", self.name, self.size as f64 / 1e9, self.device)
    }
}

pub fn list_drives() -> Result<Vec<Drive>> {
    if cfg!(target_os = "linux") {
        linux_drives()
    } else if cfg!(target_os = "macos") {
        mac_drives()
    } else {
        windows_drives()
    }
}

#[derive(Deserialize)]
struct Lsblk {
    blockdevices: Vec<LsblkDev>,
}
#[derive(Deserialize)]
struct LsblkDev {
    name: String,
    size: u64,
    rm: Option<bool>,
    tran: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    model: Option<String>,
    vendor: Option<String>,
    ro: Option<bool>,
}

fn parse_lsblk(json: &str) -> Result<Vec<Drive>> {
    let l: Lsblk = serde_json::from_str(json)?;
    Ok(l.blockdevices.into_iter()
        .filter(|d| d.kind == "disk" && d.size > 0 && d.ro != Some(true) && (d.tran.as_deref() == Some("usb") || d.rm == Some(true)))
        .map(|d| Drive {
            device: format!("/dev/{}", d.name),
            name: format!("{} {}", d.vendor.unwrap_or_default().trim(), d.model.unwrap_or_else(|| "USB drive".into()).trim()).trim().to_string(),
            size: d.size,
        })
        .collect())
}

fn linux_drives() -> Result<Vec<Drive>> {
    let out = crate::quiet::command("lsblk").args(["-b", "-J", "-d", "-o", "NAME,SIZE,RM,TRAN,TYPE,MODEL,VENDOR,RO"]).output()
        .context("Could not list drives (is 'lsblk' installed?)")?;
    parse_lsblk(&String::from_utf8_lossy(&out.stdout))
}

fn mac_drives() -> Result<Vec<Drive>> {
    let out = crate::quiet::command("diskutil").args(["list", "external", "physical"]).output().context("Could not run diskutil")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut drives = Vec::new();
    for line in text.lines().filter(|l| l.starts_with("/dev/disk")) {
        let id = line.split_whitespace().next().unwrap_or("").trim_start_matches("/dev/");
        let info = crate::quiet::command("diskutil").args(["info", id]).output()?;
        let info = String::from_utf8_lossy(&info.stdout);
        let field = |k: &str| info.lines().find(|l| l.trim_start().starts_with(k)).and_then(|l| l.split_once(':')).map(|x| x.1.trim().to_string());
        let size = field("Disk Size").and_then(|s| s.split('(').nth(1)?.split_whitespace().next()?.parse().ok()).unwrap_or(0);
        if size > 0 {
            drives.push(Drive { device: format!("/dev/r{id}"), name: field("Device / Media Name").unwrap_or_else(|| "USB drive".into()), size });
        }
    }
    Ok(drives)
}

fn windows_drives() -> Result<Vec<Drive>> {
    let script = "Get-Disk | Where-Object { $_.BusType -eq 'USB' } | Select-Object Number,FriendlyName,Size | ConvertTo-Json -Compress";
    let out = crate::quiet::command("powershell").args(["-NoProfile", "-Command", script]).output().context("Could not run PowerShell")?;
    let text = String::from_utf8_lossy(&out.stdout);
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct D { number: u32, friendly_name: String, size: u64 }
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let items = if v.is_array() { v } else { serde_json::Value::Array(vec![v]) };
    Ok(serde_json::from_value::<Vec<D>>(items)?.into_iter()
        .map(|d| Drive { device: format!("\\\\.\\PhysicalDrive{}", d.number), name: d.friendly_name, size: d.size })
        .collect())
}

const CHUNK: usize = 4 << 20;

/// Writes `image` to a drive or file, then reads it back and compares checksums.
/// `progress` gets (fraction done, step description).
pub fn write_image(image: &Path, target: &Path, progress: &dyn Fn(f32, &str)) -> Result<()> {
    let total = std::fs::metadata(image)?.len();
    ensure!(total > 0, "The image is empty.");
    let mut src = std::fs::File::open(image)?;
    let mut dst = std::fs::OpenOptions::new().write(true).open(target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            anyhow::anyhow!("Permission denied. Writing to a USB stick needs administrator rights.")
        } else {
            anyhow::anyhow!("Cannot open {}: {e}", target.display())
        }
    })?;
    let (mut buf, mut done, mut hash) = (vec![0u8; CHUNK], 0u64, Sha256::new());
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        // Raw devices on macOS and Windows only accept whole sectors.
        let padded = n.next_multiple_of(512);
        buf[n..padded].fill(0);
        dst.write_all(&buf[..padded])?;
        done += n as u64;
        progress(done as f32 / total as f32 * 0.8, "Writing");
    }
    dst.sync_all()?;
    drop(dst);
    let expected = hash.finalize();
    progress(0.8, "Checking");
    let mut check = std::fs::File::open(target)?;
    check.seek(SeekFrom::Start(0))?;
    let (mut left, mut h) = (total, Sha256::new());
    while left > 0 {
        let want = (left as usize).min(CHUNK);
        check.read_exact(&mut buf[..want])?;
        h.update(&buf[..want]);
        left -= want as u64;
        progress(0.8 + 0.2 * (1.0 - left as f32 / total as f32), "Checking");
    }
    if h.finalize() != expected {
        bail!("The stick did not keep the data correctly. Try another USB stick.");
    }
    Ok(())
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Quotes for the shell command that macOS runs as administrator.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Asks the operating system for administrator rights and re-runs this program
/// as `<exe> write-usb <image> <device>`.
pub fn write_image_elevated(image: &Path, drive: &Drive) -> Result<()> {
    // The helper writes what went wrong into this file so the message can be specific.
    let log = std::env::temp_dir().join(format!("oskit-usb-{}-{}.log", std::process::id(), crate::security::new_salt()[..8].to_string()));
    let _ = std::fs::remove_file(&log);
    let r = elevated_inner(image, drive, &log);
    let reason = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    match r {
        Err(e) if !reason.trim().is_empty() => bail!("{} ({e})", reason.trim()),
        r => r,
    }
}

/// Runs inside the administrator helper: frees the drive, then writes and verifies.
pub fn write_device(image: &Path, device: &str, log: Option<&Path>) -> Result<()> {
    // Only drives OSKit itself lists (USB / removable) may be written, whatever the command line says.
    let allowed = list_drives().map(|d| d.iter().any(|x| x.device == device)).unwrap_or(false);
    let r = (if allowed { Ok(()) } else { Err(anyhow::anyhow!("{device} is not a USB or removable drive that OSKit offers.")) })
        .and_then(|_| prepare_device(device)).and_then(|_| write_image(image, Path::new(device), &|_, _| {}));
    if let (Err(e), Some(log)) = (&r, log) {
        let _ = std::fs::write(log, format!("{e:#}"));
    }
    r
}

fn elevated_inner(image: &Path, drive: &Drive, log: &Path) -> Result<()> {
    // Inside an AppImage the program lives in a mount that administrator accounts cannot
    // enter, so run the .AppImage file itself.
    let exe = match std::env::var_os("APPIMAGE") {
        Some(p) if cfg!(target_os = "linux") => std::path::PathBuf::from(p),
        _ => std::env::current_exe()?,
    };
    let (image, exe_s, log_s) = (image.to_string_lossy().into_owned(), exe.to_string_lossy().into_owned(), log.to_string_lossy().into_owned());
    let ok = if cfg!(target_os = "linux") {
        crate::quiet::command("pkexec").arg(&exe).args(["write-usb", &image, &drive.device, &log_s]).status()?.success()
    } else if cfg!(target_os = "macos") {
        let sh = format!("{} write-usb {} {} {}", sh_quote(&exe_s), sh_quote(&image), sh_quote(&drive.device), sh_quote(&log_s));
        let script = format!("do shell script \"{}\" with administrator privileges", sh.replace('\\', "\\\\").replace('"', "\\\""));
        crate::quiet::command("osascript").args(["-e", &script]).status()?.success()
    } else {
        let args = ["write-usb", &image, &drive.device, &log_s].map(ps_quote).join(",");
        let cmd = format!("$p = Start-Process -FilePath {} -ArgumentList {args} -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode", ps_quote(&exe_s));
        crate::quiet::command("powershell").args(["-NoProfile", "-Command", &cmd]).status()?.success()
    };
    ensure!(ok, "The USB stick was not written (administrator permission was not given, or writing failed).");
    Ok(())
}

/// Windows: remove old partitions so the system does not lock the disk.
pub fn prepare_drive(drive: &Drive) -> Result<()> {
    prepare_device(&drive.device)
}

pub fn prepare_device(device: &str) -> Result<()> {
    if cfg!(target_os = "macos") {
        let id = device.trim_start_matches("/dev/r");
        crate::quiet::command("diskutil").args(["unmountDisk", id]).status()?;
    } else if cfg!(windows) {
        let n = device.trim_start_matches("\\\\.\\PhysicalDrive");
        ensure!(!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()), "Unexpected drive name.");
        crate::quiet::command("powershell").args(["-NoProfile", "-Command",
            &format!("Clear-Disk -Number {n} -RemoveData -RemoveOEM -Confirm:$false")]).status()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsblk_only_offers_usb_disks() {
        let json = r#"{"blockdevices":[
          {"name":"nvme0n1","size":500000000000,"rm":false,"tran":"nvme","type":"disk","model":"SSD","vendor":null,"ro":false},
          {"name":"sdb","size":16000000000,"rm":true,"tran":"usb","type":"disk","model":"Cruzer","vendor":"SanDisk ","ro":false},
          {"name":"loop0","size":1000,"rm":false,"tran":null,"type":"loop","model":null,"vendor":null,"ro":true}]}"#;
        let d = parse_lsblk(json).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].device, "/dev/sdb");
        assert_eq!(d[0].name, "SanDisk Cruzer");
    }

    #[test]
    fn quoting_survives_odd_paths() {
        assert_eq!(ps_quote("C:\\it's.img"), "'C:\\it''s.img'");
        assert_eq!(sh_quote("/tmp/it's"), "'/tmp/it'\\''s'");
    }

    #[test]
    fn write_and_verify_to_file() {
        let dir = std::env::temp_dir().join(format!("oskit-usb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (img, dev) = (dir.join("a.img"), dir.join("dev"));
        std::fs::write(&img, vec![7u8; 5_000_001]).unwrap();
        std::fs::write(&dev, vec![0u8; 6_000_000]).unwrap();
        write_image(&img, &dev, &|_, _| {}).unwrap();
        assert_eq!(&std::fs::read(&dev).unwrap()[..5_000_001], &vec![7u8; 5_000_001][..]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
