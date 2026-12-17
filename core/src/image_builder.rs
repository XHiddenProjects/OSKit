//! Turns a recipe into a bootable disk image: GPT with one FAT32 EFI partition.
use crate::{cpio::Cpio, Arch, Kind, Recipe};
use anyhow::{bail, ensure, Context, Result};
use flate2::{write::GzEncoder, Compression};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const BOOT_X64: &[u8] = include_bytes!("../../assets/bootx64.efi");
const BOOT_AA64: &[u8] = include_bytes!("../../assets/bootaa64.efi");

const SECTOR: u64 = 512;
const FIRST_LBA: u64 = 2048;
const ENTRIES: u64 = 128;
const ENTRY_SECTORS: u64 = ENTRIES * 128 / SECTOR;

/// The Linux pieces a Linux recipe is assembled from.
pub struct BasePack {
    pub dir: PathBuf,
}

impl BasePack {
    /// Looks in `$OSKIT_BASE`, next to the program, and in the current folder.
    pub fn find(arch: Arch) -> Result<BasePack> {
        let mut roots: Vec<PathBuf> = Vec::new();
        roots.extend(std::env::var_os("OSKIT_BASE").map(PathBuf::from));
        if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
            roots.push(dir.join("base"));
            roots.push(dir.join("../Resources/base")); // macOS app bundle
        }
        roots.push("base".into());
        roots
            .into_iter()
            .map(|r| r.join(arch.name()))
            .find(|d| d.join("vmlinuz").is_file() && d.join("busybox").is_file())
            .map(|dir| BasePack { dir })
            .with_context(|| format!("The Linux base files for {} are missing. Keep the 'base' folder next to the app.", arch.label()))
    }

    /// Driver modules in load order (their names start with a number).
    fn modules(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let Ok(entries) = std::fs::read_dir(self.dir.join("modules")) else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for e in entries {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".ko") {
                out.push((name, std::fs::read(e.path())?));
            }
        }
        out.sort();
        Ok(out)
    }
}

fn hex(c: [u8; 3]) -> String {
    format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Values go into a line-based file, so line breaks must not survive.
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

pub fn linux_cmdline(r: &Recipe) -> String {
    let l = &r.linux;
    let serial = match r.arch {
        Arch::X86_64 => "ttyS0,115200",
        Arch::Aarch64 => "ttyAMA0,115200",
    };
    // The last console= becomes /dev/console: the screen.
    let mut s = format!("initrd=\\oskit\\initrd.img console={serial} console=tty0 rdinit=/init panic=10");
    if l.quiet {
        s.push_str(" quiet loglevel=3");
    }
    if l.safe_graphics {
        s.push_str(" nomodeset");
    }
    if l.single_cpu {
        s.push_str(" maxcpus=1");
    }
    if !l.extra_parameters.trim().is_empty() {
        s.push(' ');
        s.push_str(l.extra_parameters.trim());
    }
    s
}

fn boot_config(r: &Recipe) -> String {
    let b = &r.boot;
    let mut lines = vec![
        format!("mode={}", if r.kind == Kind::Linux { "linux" } else { "kernel" }),
        format!("title={}", one_line(&b.title)),
        format!("subtitle={}", one_line(&b.subtitle)),
        format!("bg={}", hex(b.background)),
        format!("fg={}", hex(b.text)),
        format!("accent={}", hex(b.accent)),
        format!("seconds={}", b.seconds),
        format!("progress={}", b.progress),
    ];
    if r.kind == Kind::Linux {
        lines.push(format!("cmdline={}", linux_cmdline(r)));
    } else {
        let k = &r.kernel;
        lines.push(format!("welcome={}", one_line(&k.welcome)));
        lines.push(format!("prompt={}", one_line(&k.prompt)));
        lines.push(format!("autorun={}", one_line(&k.autorun)));
        lines.push(format!("commands={}", one_line(&k.commands.join(","))));
        lines.push(format!("hardware={}", if k.standalone { "standalone" } else { "compatible" }));
    }
    lines.join("\n") + "\n"
}

const INIT: &str = r#"#!/bin/sh
export PATH=/bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mkdir -p /dev/pts && mount -t devpts devpts /dev/pts
for m in /modules/*.ko; do [ -f "$m" ] && insmod "$m" 2>/dev/null; done
hostname "$(cat /etc/hostname)"
ip link set lo up
if [ -f /etc/network-on ]; then
    for i in /sys/class/net/*; do
        i=${i##*/}; [ "$i" = lo ] && continue
        ip link set "$i" up && udhcpc -b -q -i "$i" -s /etc/udhcpc.sh >/dev/null 2>&1 &
    done
fi
clear
cat /etc/motd
[ -f /etc/startup.sh ] && sh /etc/startup.sh
for s in /dev/ttyS0 /dev/ttyAMA0; do
    if (echo OSKIT_READY > $s) 2>/dev/null; then
        (while :; do setsid sh -c "exec sh -l <$s >$s 2>&1"; sleep 1; done) &
    fi
done
while :; do setsid cttyhack sh -l </dev/tty1 >/dev/tty1 2>&1; sleep 1; done
"#;

const UDHCPC: &str = r#"#!/bin/sh
[ "$1" = bound ] || [ "$1" = renew ] || exit 0
ip addr add "$ip/${mask:-24}" dev "$interface"
[ -n "$router" ] && ip route add default via "${router%% *}"
for d in $dns; do echo "nameserver $d"; done > /etc/resolv.conf
"#;

const HELP: &str = r#"#!/bin/sh
cat <<'END'
  ls, cd, cat      look at files
  vi FILE          edit a file
  df, free, top    disk, memory and running programs
  fdisk -l         list drives
  mount DEV /mnt   open a drive
  ip addr          network address
  poweroff         turn off
  reboot           restart
Files made here are forgotten when the computer restarts.
END
"#;

const APPLETS: &[&str] = &[
    "sh", "ash", "mount", "umount", "insmod", "modprobe", "hostname", "ip", "udhcpc", "ping", "wget",
    "clear", "cat", "ls", "cp", "mv", "rm", "mkdir", "rmdir", "ln", "vi", "df", "du", "free", "top", "ps",
    "kill", "dmesg", "fdisk", "blkid", "grep", "sed", "awk", "find", "tar", "gzip", "head", "tail", "less",
    "more", "echo", "sleep", "setsid", "cttyhack", "date", "uname", "poweroff", "reboot", "halt", "sync",
    "chmod", "chown", "id", "whoami", "pwd", "touch", "wc", "sort", "dd", "lsblk", "lsmod", "lspci", "lsusb",
];

pub fn build_initramfs(r: &Recipe, busybox: &[u8], modules: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let l = &r.linux;
    let mut c = Cpio::default();
    for d in ["bin", "dev", "etc", "proc", "sys", "mnt", "tmp", "root", "modules"] {
        c.dir(d);
    }
    c.char_device("dev/console", 5, 1);
    c.file("bin/busybox", 0o755, busybox);
    for a in APPLETS {
        c.symlink(&format!("bin/{a}"), "busybox");
    }
    // busybox has no built-in power-off without an init process, so force it.
    c.file("bin/help", 0o755, HELP.as_bytes());
    c.file("init", 0o755, INIT.as_bytes());
    c.file("etc/hostname", 0o644, format!("{}\n", l.hostname).as_bytes());
    c.file("etc/motd", 0o644, format!("{}\n\n", l.welcome).as_bytes());
    c.file("etc/passwd", 0o644, b"root:x:0:0:root:/root:/bin/sh\n");
    c.file("etc/udhcpc.sh", 0o755, UDHCPC.as_bytes());
    c.file(
        "etc/profile",
        0o644,
        b"export PATH=/bin HOME=/root PS1='\\h:\\w# '\nalias poweroff='poweroff -f'\nalias reboot='reboot -f'\ncd\n",
    );
    if l.network {
        c.file("etc/network-on", 0o644, b"");
    }
    if !l.startup_script.trim().is_empty() {
        // Windows line endings would break the shell.
        c.file("etc/startup.sh", 0o755, l.startup_script.replace('\r', "").as_bytes());
    }
    for (name, data) in modules {
        c.file(&format!("modules/{name}"), 0o644, data);
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&c.finish())?;
    Ok(gz.finish()?)
}

/// Every file that goes on the boot partition.
fn collect_files(r: &Recipe, base: Option<&BasePack>) -> Result<Vec<(String, Vec<u8>)>> {
    let (efi_name, efi) = match r.arch {
        Arch::X86_64 => ("BOOTX64.EFI", BOOT_X64),
        Arch::Aarch64 => ("BOOTAA64.EFI", BOOT_AA64),
    };
    let mut files = vec![
        (format!("EFI/BOOT/{efi_name}"), efi.to_vec()),
        ("oskit/config.txt".to_string(), boot_config(r).into_bytes()),
        ("oskit/recipe.oskit".to_string(), toml::to_string_pretty(r)?.into_bytes()),
    ];
    if let Some((w, h, rgba)) = r.logo_rgba()? {
        let mut raw = [w.to_le_bytes(), h.to_le_bytes()].concat();
        raw.extend(rgba);
        files.push(("oskit/logo.raw".into(), raw));
    }
    if r.kind == Kind::Linux {
        let base = base.context("Linux base files are required.")?;
        let busybox = std::fs::read(base.dir.join("busybox"))?;
        files.push(("oskit/vmlinuz".into(), std::fs::read(base.dir.join("vmlinuz"))?));
        files.push(("oskit/initrd.img".into(), build_initramfs(r, &busybox, &base.modules()?)?));
    }
    Ok(files)
}

fn write_fat(files: &[(String, Vec<u8>)], size: u64) -> Result<Vec<u8>> {
    let mut disk = Cursor::new(vec![0u8; size as usize]);
    let opts = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_cluster(512)
        .volume_label(*b"OSKIT      ");
    fatfs::format_volume(&mut disk, opts).context("Could not format the boot partition")?;
    {
        disk.seek(SeekFrom::Start(0))?;
        let fs = fatfs::FileSystem::new(&mut disk, fatfs::FsOptions::new())?;
        let root = fs.root_dir();
        for (path, data) in files {
            let mut dir = String::new();
            let parts: Vec<&str> = path.split('/').collect();
            for part in &parts[..parts.len() - 1] {
                dir.push_str(part);
                root.create_dir(&dir)?;
                dir.push('/');
            }
            root.create_file(path)?.write_all(data)?;
        }
    }
    Ok(disk.into_inner())
}

fn gpt_header(current: u64, backup: u64, entries_lba: u64, total: u64, entries_crc: u32, disk_id: [u8; 16]) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[0..8].copy_from_slice(b"EFI PART");
    h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&current.to_le_bytes());
    h[32..40].copy_from_slice(&backup.to_le_bytes());
    h[40..48].copy_from_slice(&(2 + ENTRY_SECTORS).to_le_bytes());
    h[48..56].copy_from_slice(&(total - ENTRY_SECTORS - 2).to_le_bytes());
    h[56..72].copy_from_slice(&disk_id);
    h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
    h[80..84].copy_from_slice(&(ENTRIES as u32).to_le_bytes());
    h[84..88].copy_from_slice(&128u32.to_le_bytes());
    h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
    let crc = crc32fast::hash(&h[..92]);
    h[16..20].copy_from_slice(&crc.to_le_bytes());
    h
}

fn write_gpt(out: &mut (impl Write + Seek), partition: &[u8], name: &str) -> Result<()> {
    let part_sectors = partition.len() as u64 / SECTOR;
    let total = FIRST_LBA + part_sectors + 2048;
    // Unique enough for identifying a stick: derived from the content.
    let seed = crc32fast::hash(partition);
    let id = |salt: u8| -> [u8; 16] {
        let mut g = [salt; 16];
        g[..4].copy_from_slice(&seed.to_le_bytes());
        g[7] = 0x40 | (salt & 0x0f);
        g[8] = 0x80 | (salt & 0x3f);
        g
    };

    let mut mbr = [0u8; 512];
    mbr[446..462].copy_from_slice(&[0, 0, 2, 0, 0xee, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0]);
    mbr[458..462].copy_from_slice(&((total - 1).min(u32::MAX as u64) as u32).to_le_bytes());
    mbr[510..].copy_from_slice(&[0x55, 0xaa]);

    let mut entries = vec![0u8; (ENTRIES * 128) as usize];
    // EFI system partition, C12A7328-F81F-11D2-BA4B-00A0C93EC93B.
    entries[..16].copy_from_slice(&[
        0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
    ]);
    entries[16..32].copy_from_slice(&id(1));
    entries[32..40].copy_from_slice(&FIRST_LBA.to_le_bytes());
    entries[40..48].copy_from_slice(&(FIRST_LBA + part_sectors - 1).to_le_bytes());
    for (i, u) in name.encode_utf16().take(36).enumerate() {
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&u.to_le_bytes());
    }
    let crc = crc32fast::hash(&entries);
    let last = total - 1;
    let backup_entries = last - ENTRY_SECTORS;

    let mut put = |lba: u64, data: &[u8]| -> std::io::Result<()> {
        out.seek(SeekFrom::Start(lba * SECTOR))?;
        out.write_all(data)
    };
    put(0, &mbr)?;
    put(1, &gpt_header(1, last, 2, total, crc, id(2)))?;
    put(2, &entries)?;
    put(FIRST_LBA, partition)?;
    put(backup_entries, &entries)?;
    put(last, &gpt_header(last, 1, backup_entries, total, crc, id(2)))?;
    Ok(())
}

/// Builds the image for a Linux or kernel recipe. `progress` receives plain-language steps.
pub fn build(r: &Recipe, out: &Path, progress: &dyn Fn(&str)) -> Result<()> {
    r.validate()?;
    if r.kind == Kind::Iso {
        bail!("An imported ISO is already bootable; there is nothing to build.");
    }
    progress("Collecting files");
    let base = if r.kind == Kind::Linux { Some(BasePack::find(r.arch)?) } else { None };
    let files = collect_files(r, base.as_ref())?;
    let content: u64 = files.iter().map(|f| f.1.len() as u64).sum();
    // FAT32 needs at least 65525 clusters; leave some free room as well.
    let size = (content + content / 8 + (16 << 20)).max(48 << 20).next_multiple_of(1 << 20);
    ensure!(size < 2 << 30, "The system is too large.");
    progress("Creating the boot partition");
    let partition = write_fat(&files, size)?;
    progress("Writing the disk image");
    // Build next to the target and rename, so a failure never leaves half an image.
    let tmp = out.with_extension("part");
    let result = (|| -> Result<()> {
        let mut f = std::fs::File::create(&tmp).with_context(|| format!("Cannot write to {}", out.display()))?;
        write_gpt(&mut f, &partition, &r.name)?;
        f.sync_all()?;
        std::fs::rename(&tmp, out)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result?;
    progress("Done");
    Ok(())
}

/// True for ISO files that also boot when copied byte for byte to a USB stick.
pub fn iso_is_usb_bootable(path: &Path) -> Result<bool> {
    let mut sector = [0u8; 512];
    std::fs::File::open(path)?.read_exact(&mut sector)?;
    let has_partition = (0..4).any(|i| sector[446 + i * 16 + 4] != 0);
    Ok(sector[510..] == [0x55, 0xaa] && has_partition)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_image_has_valid_gpt_and_files() {
        let out = std::env::temp_dir().join(format!("oskit-img-{}.img", std::process::id()));
        let r = Recipe { kind: Kind::Kernel, ..Recipe::default() };
        build(&r, &out, &|_| {}).unwrap();
        let data = std::fs::read(&out).unwrap();
        std::fs::remove_file(&out).unwrap();
        assert_eq!(&data[510..520], b"\x55\xaaEFI PART");
        let mut header = data[512..604].to_vec();
        let crc = u32::from_le_bytes(header[16..20].try_into().unwrap());
        header[16..20].fill(0);
        assert_eq!(crc, crc32fast::hash(&header));
        let part = data[(FIRST_LBA * SECTOR) as usize..data.len() - 2048 * 512].to_vec();
        let fs = fatfs::FileSystem::new(Cursor::new(part), fatfs::FsOptions::new()).unwrap();
        let mut text = String::new();
        fs.root_dir().open_file("oskit/config.txt").unwrap().read_to_string(&mut text).unwrap();
        assert!(text.starts_with("mode=kernel\n"));
        assert!(fs.root_dir().open_file("EFI/BOOT/BOOTX64.EFI").is_ok());
    }

    #[test]
    fn line_breaks_cannot_inject_boot_settings() {
        let mut r = Recipe { kind: Kind::Kernel, ..Recipe::default() };
        r.boot.title = "x\nmode=linux".into();
        assert_eq!(boot_config(&r).lines().filter(|l| l.starts_with("mode=")).count(), 1);
    }
}
