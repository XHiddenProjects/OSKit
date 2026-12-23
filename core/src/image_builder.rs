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
    let mut s = format!("initrd=\\oskit\\initrd.img console={serial} console=tty0 rdinit=/init panic={}", l.panic_seconds);
    if l.quiet {
        s.push_str(" quiet");
    }
    s.push_str(&format!(" loglevel={}", l.log_level.min(7)));
    if !l.acpi {
        s.push_str(" acpi=off");
    }
    if l.memory_limit_mb > 0 {
        s.push_str(&format!(" mem={}M", l.memory_limit_mb));
    }
    if !l.video.trim().is_empty() {
        s.push_str(&format!(" video={}", l.video.trim()));
    }
    if l.safe_graphics {
        s.push_str(" nomodeset");
    }
    if l.single_cpu {
        s.push_str(" maxcpus=1");
    }
    if r.security.hardened_kernel {
        s.push_str(" slab_nomerge init_on_alloc=1 init_on_free=1 page_alloc.shuffle=1 randomize_kstack_offset=on debugfs=off");
        if r.arch == Arch::X86_64 {
            s.push_str(" vsyscall=none pti=on");
        }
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
        format!("title_scale={}", b.title_scale.clamp(1, 5)),
        format!("gradient={}", u8::from(b.gradient)),
        format!("bg2={}", hex(b.background2)),
        format!("footer={}", one_line(&b.footer)),
    ];
    let m = &r.menu;
    if m.enabled && !m.entries.is_empty() {
        lines.push("menu=1".into());
        lines.push(format!("menu_title={}", one_line(&m.title)));
        lines.push(format!("menu_seconds={}", m.seconds));
        lines.push(format!("menu_default={}", m.default_entry.min(m.entries.len() - 1)));
        lines.push(format!("menu_count={}", m.entries.len().min(9)));
        for (i, e) in m.entries.iter().take(9).enumerate() {
            lines.push(format!("menu{i}_name={}", one_line(&e.name)));
            lines.push(format!("menu{i}_args={}", one_line(&e.parameters)));
        }
    }
    let sec = &r.security;
    if sec.lock_menu {
        lines.push("sec_menu=1".into());
    }
    if sec.password_required || sec.lock_menu {
        lines.push(format!("sec_salt={}", sec.salt));
        lines.push(format!("sec_hash={}", sec.hash));
        lines.push(format!("sec_iter={}", crate::security::ITERATIONS));
        lines.push(format!("sec_attempts={}", sec.max_attempts));
        lines.push(format!("sec_lock={}", sec.lock_seconds));
    }
    if r.kind == Kind::Linux {
        lines.push(format!("cmdline={}", linux_cmdline(r)));
    } else {
        let k = &r.kernel;
        lines.push(format!("welcome={}", one_line(&k.welcome)));
        lines.push(format!("prompt={}", one_line(&k.prompt)));
        lines.push(format!("autorun={}", one_line(&k.autorun)));
        lines.push(format!("commands={}", one_line(&k.commands.join(","))));
        lines.push(format!("hardware={}", if k.standalone { "standalone" } else { "compatible" }));
        lines.push(format!("text_scale={}", k.text_scale.clamp(1, 3)));
        if sec.password_required {
            lines.push("sec_login=1".into());
        }
        if k.custom.enabled && !k.standalone {
            lines.push("custom=1".into());
        }
        if k.desktop && !k.standalone {
            lines.push("desktop=1".into());
            let t = &k.desktop_theme;
            lines.push(format!("dk_layout={}", t.layout.key()));
            lines.push(format!("dk_round={}", t.corners.min(2)));
            lines.push(format!("dk_ctrl_left={}", u8::from(t.controls_left)));
            lines.push(format!("dk_tray={}", u8::from(t.tray)));
            lines.push(format!("dk_wallpaper={}", hex(t.wallpaper)));
            lines.push(format!("dk_wallpaper2={}", hex(t.wallpaper2)));
            lines.push(format!("dk_gradient={}", u8::from(t.gradient)));
            lines.push(format!("dk_text={}", hex(t.text)));
            lines.push(format!("dk_accent={}", hex(t.accent)));
            lines.push(format!("dk_taskbar={}", hex(t.taskbar)));
            lines.push(format!("dk_window={}", hex(t.window)));
            if !t.label.trim().is_empty() {
                lines.push(format!("dk_label={}", one_line(&t.label)));
            }
            lines.push(format!("dk_clock={}", u8::from(t.clock)));
            lines.push(format!("dk_hint={}", u8::from(t.hint)));
            lines.push(format!("dk_top={}", u8::from(t.taskbar_top)));
            lines.push(format!("dk_icons={}", t.icon_size.clamp(1, 3)));
            lines.push(format!("dk_terminal={}", u8::from(t.terminal)));
            lines.push(format!("dk_info={}", u8::from(t.system_info)));
            lines.push(format!("dk_about={}", u8::from(t.about)));
            if t.full_os {
                lines.push("os_full=1".into());
                lines.push(format!("os_min_pw={}", t.min_password.clamp(4, 32)));
                if !t.os_name.trim().is_empty() {
                    lines.push(format!("os_name={}", one_line(&t.os_name)));
                }
                lines.push(format!("os_host={}", host_name(&r.name)));
            }
            lines.push(format!("app_count={}", k.desktop_apps.len().min(24)));
            for (i, a) in k.desktop_apps.iter().take(24).enumerate() {
                let kind = if a.kind == crate::recipe::AppKind::Text && !a.command.trim().is_empty() { crate::recipe::AppKind::Command } else { a.kind };
                lines.push(format!("app{i}_kind={}", kind.key()));
                lines.push(format!("app{i}_store={}", u8::from(a.in_store)));
                if !a.description.trim().is_empty() {
                    lines.push(format!("app{i}_desc={}", one_line(&a.description)));
                }
                if !a.items.is_empty() {
                    let items: Vec<String> = a.items.iter().take(8).map(|m| format!("{}={}", one_line(&m.label), one_line(&m.command))).collect();
                    lines.push(format!("app{i}_items={}", items.join(";")));
                }
                if !a.command.trim().is_empty() {
                    lines.push(format!("app{i}_cmd={}", one_line(&a.command)));
                }
                lines.push(format!("app{i}_name={}", one_line(&a.name)));
                lines.push(format!("app{i}_text={}", a.text.replace("\r\n", "\n").replace('\r', "").replace('\n', "\\n")));
            }
        }
        for f in k.files.iter().take(12) {
            lines.push(format!("file.{}={}", f.name, f.text.replace("\r\n", "\n").replace('\r', "").replace('\n', "\\n")));
        }
        for c in &k.custom_commands {
            // A real line break would end the setting, so it is written as the two characters \n.
            let text = c.output.replace("\r\n", "\n").replace('\r', "").replace('\n', "\\n");
            match crate::script::compile(&c.script) {
                Ok(code) if !c.script.trim().is_empty() => lines.push(format!("script.{}={}", c.name, crate::script::to_hex(&code))),
                _ => lines.push(format!("cmd.{}={}", c.name, text)),
            }
        }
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
[ -f /etc/sysctl.sh ] && sh /etc/sysctl.sh
[ -f /etc/startup.sh ] && sh /etc/startup.sh
[ -f /etc/limit.sh ] && sh /etc/limit.sh
SH="sh -l"; [ -f /etc/login.sh ] && SH="sh /etc/login.sh"
for s in /dev/ttyS0 /dev/ttyAMA0; do
    if (echo OSKIT_READY > $s) 2>/dev/null; then
        [ -f /etc/no-serial-shell ] || (while :; do setsid sh -c "exec $SH <$s >$s 2>&1"; sleep 1; done) &
    fi
done
while :; do setsid cttyhack $SH </dev/tty1 >/dev/tty1 2>&1; sleep 1; done
"#;

const UDHCPC: &str = r#"#!/bin/sh
[ "$1" = bound ] || [ "$1" = renew ] || exit 0
ip addr add "$ip/${mask:-24}" dev "$interface"
[ -n "$router" ] && ip route add default via "${router%% *}"
for d in $dns; do echo "nameserver $d"; done > /etc/resolv.conf
"#;

/// Asks for the password. The scrambling matches `security::hash_password`.
const LOGIN: &str = r#"#!/bin/sh
. /etc/security.conf
tries=0
while :; do
    printf 'Password: '
    stty -echo 2>/dev/null
    IFS= read -r pw
    stty echo 2>/dev/null
    echo
    h=$(printf '%s%s' "$SALT" "$pw" | sha256sum); h=${h%% *}
    i=1
    while [ "$i" -lt "$ITER" ]; do
        h=$(printf '%s%s%s' "$h" "$SALT" "$pw" | sha256sum); h=${h%% *}
        i=$((i + 1))
    done
    pw=
    [ "$h" = "$HASH" ] && exec sh -l
    tries=$((tries + 1))
    echo "Wrong password."
    if [ "$tries" -ge "$MAXTRY" ]; then
        echo "Too many wrong tries. Please wait $LOCK seconds."
        sleep "$LOCK"
        tries=0
    else
        sleep 1
    fi
done
"#;

/// Restricts what programs can see and do.
const SYSCTL: &str = r#"#!/bin/sh
w() { [ -w "$1" ] && echo "$2" > "$1"; }
w /proc/sys/kernel/kptr_restrict 2
w /proc/sys/kernel/dmesg_restrict 1
w /proc/sys/kernel/sysrq 0
w /proc/sys/kernel/unprivileged_bpf_disabled 1
w /proc/sys/kernel/yama/ptrace_scope 2
w /proc/sys/kernel/kexec_load_disabled 1
w /proc/sys/net/core/bpf_jit_harden 2
w /proc/sys/net/ipv4/tcp_syncookies 1
w /proc/sys/net/ipv4/conf/all/rp_filter 1
w /proc/sys/net/ipv4/conf/default/rp_filter 1
w /proc/sys/net/ipv4/conf/all/accept_redirects 0
w /proc/sys/net/ipv4/conf/all/send_redirects 0
w /proc/sys/net/ipv4/conf/all/accept_source_route 0
w /proc/sys/net/ipv4/icmp_echo_ignore_broadcasts 1
w /proc/sys/net/ipv6/conf/all/accept_redirects 0
w /proc/sys/net/ipv6/conf/all/accept_source_route 0
w /proc/sys/fs/protected_symlinks 1
w /proc/sys/fs/protected_hardlinks 1
w /proc/sys/fs/suid_dumpable 0
:
"#;

/// Removes tools that move data or change drives, once the system is up.
const LIMIT: &str = "#!/bin/sh\nrm -f /bin/wget /bin/dd /bin/fdisk /bin/insmod /bin/modprobe /bin/mount /bin/umount\n";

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
    "chmod", "chown", "stty", "sha256sum", "id", "whoami", "pwd", "touch", "wc", "sort", "dd", "lsblk", "lsmod", "lspci", "lsusb",
];

/// What every shell reads at start: prompt, time zone and the recipe's environment.
fn profile(l: &crate::recipe::LinuxSettings) -> String {
    let quote = |v: &str| format!("'{}'", v.replace('\'', "'\\''"));
    let mut p = format!("export PATH=/bin HOME=/root PS1={}\nexport TZ={}\n", quote(&one_line(&l.prompt)), quote(&one_line(&l.timezone)));
    for line in l.environment.lines().map(str::trim).filter(|x| !x.is_empty()) {
        if let Some((k, v)) = line.split_once('=') {
            p.push_str(&format!("export {k}={}\n", quote(v)));
        }
    }
    p.push_str("alias poweroff='poweroff -f'\nalias reboot='reboot -f'\ncd\n");
    p
}

pub fn build_initramfs(r: &Recipe, busybox: &[u8], modules: &[(String, Vec<u8>)], programs: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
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
    for (name, bytes) in programs {
        ensure!(!APPLETS.contains(&name.as_str()) && !["busybox", "help", "init"].contains(&name.as_str()), "The program name \"{name}\" is already used by a built-in Linux tool. Choose another name.");
        c.file(&format!("bin/{name}"), 0o755, bytes);
    }
    // busybox has no built-in power-off without an init process, so force it.
    c.file("bin/help", 0o755, HELP.as_bytes());
    c.file("init", 0o755, INIT.as_bytes());
    c.file("etc/hostname", 0o644, format!("{}\n", l.hostname).as_bytes());
    c.file("etc/motd", 0o644, format!("{}\n\n", l.welcome).as_bytes());
    c.file("etc/passwd", 0o644, b"root:x:0:0:root:/root:/bin/sh\n");
    c.file("etc/udhcpc.sh", 0o755, UDHCPC.as_bytes());
    c.file("etc/profile", 0o644, profile(l).as_bytes());
    if l.network {
        c.file("etc/network-on", 0o644, b"");
    }
    if !l.startup_script.trim().is_empty() {
        // Windows line endings would break the shell.
        c.file("etc/startup.sh", 0o755, l.startup_script.replace('\r', "").as_bytes());
    }
    let sec = &r.security;
    if sec.password_required {
        let conf = format!("SALT='{}'\nHASH='{}'\nITER={}\nMAXTRY={}\nLOCK={}\n", sec.salt, sec.hash, crate::security::ITERATIONS, sec.max_attempts, sec.lock_seconds);
        c.file("etc/security.conf", 0o600, conf.as_bytes());
        c.file("etc/login.sh", 0o755, LOGIN.as_bytes());
    }
    if sec.hardened_settings {
        c.file("etc/sysctl.sh", 0o755, SYSCTL.as_bytes());
    }
    if sec.limit_tools {
        c.file("etc/limit.sh", 0o755, LIMIT.as_bytes());
    }
    if !sec.serial_shell {
        c.file("etc/no-serial-shell", 0o644, b"");
    }
    for (name, data) in modules {
        c.file(&format!("modules/{name}"), 0o644, data);
    }
    // Extra files come last so they can replace the defaults (for example /etc/motd).
    let mut made: std::collections::HashSet<String> = ["bin", "dev", "etc", "proc", "sys", "mnt", "tmp", "root", "modules"].iter().map(|d| d.to_string()).collect();
    for f in &l.files {
        let rel = f.path.trim_start_matches('/');
        let mut dir = String::new();
        let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !dir.is_empty() {
                dir.push('/');
            }
            dir.push_str(part);
            if made.insert(dir.clone()) {
                c.dir(&dir);
            }
        }
        let text = f.content.replace('\r', "");
        c.file(&parts.join("/"), if text.starts_with("#!") { 0o755 } else { 0o644 }, text.as_bytes());
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&c.finish())?;
    Ok(gz.finish()?)
}

/// Every file that goes on the boot partition.
fn host_name(n: &str) -> String {
    let h: String = n.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let h = h.trim_matches('-');
    if h.is_empty() { "oskit".into() } else { h.chars().take(20).collect() }
}

fn collect_files(r: &Recipe, base: Option<&BasePack>, code: &Compiled) -> Result<Vec<(String, Vec<u8>)>> {
    let (efi_name, efi) = match r.arch {
        Arch::X86_64 => ("BOOTX64.EFI", BOOT_X64),
        Arch::Aarch64 => ("BOOTAA64.EFI", BOOT_AA64),
    };
    let mut efi = efi.to_vec();
    let mut key_files: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(dir) = crate::secureboot::signing_dir() {
        efi = crate::secureboot::sign(&dir, &efi)?;
        key_files.push(("oskit/keys/oskit-secure-boot.cer".into(), crate::secureboot::certificate(&dir)?));
    }
    let mut files = vec![
        (format!("EFI/BOOT/{efi_name}"), efi),
        ("oskit/config.txt".to_string(), boot_config(r).into_bytes()),
        ("oskit/recipe.oskit".to_string(), toml::to_string_pretty(r)?.into_bytes()),
    ];
    files.extend(key_files);
    if let Some((w, h, rgba)) = r.logo_rgba()? {
        let mut raw = [w.to_le_bytes(), h.to_le_bytes()].concat();
        raw.extend(rgba);
        files.push(("oskit/logo.raw".into(), raw));
    }
    if r.kernel.desktop {
        if let Some((w, h, rgb)) = r.wallpaper_rgb()? {
            let mut raw = [(w as u16).to_le_bytes(), (h as u16).to_le_bytes()].concat();
            raw.extend(rgb);
            files.push(("oskit/wallpaper.raw".into(), raw));
        }
    }
    if r.kind == Kind::Linux {
        let base = base.context("Linux base files are required.")?;
        let busybox = std::fs::read(base.dir.join("busybox"))?;
        files.push(("oskit/vmlinuz".into(), std::fs::read(base.dir.join("vmlinuz"))?));
        files.push(("oskit/initrd.img".into(), build_initramfs(r, &busybox, &base.modules()?, &code.programs)?));
    }
    if let Some(k) = &code.kernel {
        files.push(("oskit/custom.efi".into(), k.clone()));
    }
    Ok(files)
}

/// The 11-character, upper-case, space-padded name FAT file systems use.
fn volume_label(label: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    for (slot, c) in out.iter_mut().zip(label.chars().filter(char::is_ascii_alphanumeric)) {
        *slot = c.to_ascii_uppercase() as u8;
    }
    out
}

fn write_fat(files: &[(String, Vec<u8>)], size: u64, label: &str) -> Result<Vec<u8>> {
    let mut disk = Cursor::new(vec![0u8; size as usize]);
    let opts = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_cluster(512)
        .volume_label(volume_label(label));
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
/// Your own programs, ready to be placed into the image.
#[derive(Default)]
pub struct Compiled {
    pub programs: Vec<(String, Vec<u8>)>,
    pub kernel: Option<Vec<u8>>,
}

/// True when the recipe carries programs of any kind.
pub fn has_code(r: &Recipe) -> bool {
    !r.programs.is_empty() || (r.kernel.custom.enabled && r.kind == Kind::Kernel)
}

fn compile_code(r: &Recipe, trusted: bool, progress: &dyn Fn(&str)) -> Result<Compiled> {
    use crate::recipe::Lang;
    use crate::toolchain::{self, Target};
    let mut out = Compiled::default();
    if !has_code(r) {
        return Ok(out);
    }
    ensure!(trusted, "This recipe contains program code. Review it on the Code page and approve it before building: compilers run on your computer.");
    let get = |lang: Lang, source: &str, binary: &str, target: Target, what: &str| -> Result<Vec<u8>> {
        if lang == Lang::Prebuilt {
            Ok(base64::Engine::decode(&base64::engine::general_purpose::STANDARD, binary.trim())?)
        } else {
            toolchain::compile(lang, target, r.arch, source, progress).with_context(|| format!("Could not build {what}."))
        }
    };
    if r.kind == Kind::Linux {
        for p in &r.programs {
            out.programs.push((p.name.clone(), get(p.lang, &p.source, &p.binary, Target::Linux, &format!("the program \"{}\"", p.name))?));
        }
    }
    if r.kind == Kind::Kernel && r.kernel.custom.enabled {
        let k = &r.kernel.custom;
        out.kernel = Some(get(k.lang, &k.source, &k.binary, Target::Uefi, "your own boot program")?);
    }
    Ok(out)
}

pub fn build(r: &Recipe, out: &Path, progress: &dyn Fn(&str)) -> Result<()> {
    build_with(r, out, progress, false)
}

/// `trusted` says the person has reviewed and approved any program code in the recipe.
pub fn build_with(r: &Recipe, out: &Path, progress: &dyn Fn(&str), trusted: bool) -> Result<()> {
    r.validate()?;
    if r.kind == Kind::Iso {
        bail!("An imported ISO is already bootable; there is nothing to build.");
    }
    let code = compile_code(r, trusted, progress)?;
    progress("Collecting files");
    let base = if r.kind == Kind::Linux { Some(BasePack::find(r.arch)?) } else { None };
    let files = collect_files(r, base.as_ref(), &code)?;
    let content: u64 = files.iter().map(|f| f.1.len() as u64).sum();
    // FAT32 needs at least 65525 clusters; leave some free room as well.
    let auto = (content + content / 8 + (16 << 20)).max(48 << 20).next_multiple_of(1 << 20);
    let size = if r.build.image_size_mb == 0 {
        auto
    } else {
        let want = u64::from(r.build.image_size_mb) << 20;
        let needed = content + content / 16 + (4 << 20);
        ensure!(want >= needed, "The boot partition is too small: this system needs at least {} MB.", needed.div_ceil(1 << 20));
        want.next_multiple_of(1 << 20)
    };
    ensure!(size < 2 << 30, "The system is too large.");
    progress("Creating the boot partition");
    let partition = write_fat(&files, size, &r.build.volume_label)?;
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
    fn extra_files_environment_and_menu_are_written() {
        let mut r = Recipe::default();
        r.linux.environment = "EDITOR=vi\nGREETING=it's me".into();
        r.linux.files = vec![crate::recipe::ExtraFile { path: "/opt/tools/hello.sh".into(), content: "#!/bin/sh\necho hi\n".into() }];
        let cpio = build_initramfs(&r, b"bb", &[], &[]).unwrap();
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(&cpio[..]).read_to_end(&mut raw).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("opt/tools/hello.sh") && text.contains("echo hi"));
        assert!(text.contains("export GREETING='it'\\''s me'"));
        assert!(text.contains("export TZ='UTC'"));
        let mut k = Recipe { kind: Kind::Kernel, ..Recipe::default() };
        k.menu.enabled = true;
        k.menu.entries = crate::recipe::BootMenu::suggested(Kind::Kernel);
        k.kernel.custom_commands = vec![crate::recipe::CustomCommand { name: "hi".into(), output: "line1\nline2".into(), script: String::new() }];
        let cfg = boot_config(&k);
        assert!(cfg.contains("menu_count=3\n") && cfg.contains("menu1_args=sysinfo; cpu\n"));
        assert!(cfg.contains("cmd.hi=line1\\nline2\n"), "{cfg}");
    }

    #[test]
    fn security_settings_reach_the_system() {
        let mut r = Recipe::default();
        r.security.hardened_kernel = true;
        r.security.lock_menu = true;
        r.menu.enabled = true;
        r.menu.entries = crate::recipe::BootMenu::suggested(Kind::Linux);
        let pw = crate::security::new_salt();
        r.set_password(&pw).unwrap();
        let cmd = linux_cmdline(&r);
        assert!(cmd.contains("init_on_alloc=1") && cmd.contains("slab_nomerge"));
        let cfg = boot_config(&r);
        assert!(cfg.contains("sec_menu=1") && cfg.contains(&format!("sec_hash={}", r.security.hash)));
        assert!(!cfg.contains("correct horse"));
        let gz = build_initramfs(&r, b"bb", &[], &[]).unwrap();
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&gz[..]), &mut raw).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("etc/login.sh") && text.contains("etc/security.conf"));
        assert!(!text.contains("correct horse"));
    }

    #[test]
    fn scripts_are_compiled_into_the_config() {
        let mut r = Recipe::default();
        r.kind = Kind::Kernel;
        r.kernel.custom_commands = vec![crate::recipe::CustomCommand { name: "sum".into(), output: String::new(), script: "print 1 + 2".into() }];
        r.validate().unwrap();
        let cfg = boot_config(&r);
        let hex = cfg.lines().find_map(|l| l.strip_prefix("script.sum=")).expect("script line");
        let bytes: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
        assert_eq!(crate::script::simulate(&bytes, &[], &[]).unwrap(), "3\n");
        r.kernel.custom_commands[0].script = "print (".into();
        assert!(r.validate().unwrap_err().to_string().contains("sum"));
        r.kernel.custom_commands[0].script = "print 1".into();
        r.kernel.custom_commands.push(r.kernel.custom_commands[0].clone());
        assert!(r.validate().is_err(), "duplicate names");
    }

    #[test]
    fn program_code_needs_approval_and_valid_names() {
        use crate::recipe::{Lang, Program};
        let mut r = Recipe::default();
        r.programs = vec![Program { name: "hello".into(), lang: Lang::C, source: "int main(){}".into(), binary: String::new() }];
        r.validate().unwrap();
        let out = std::env::temp_dir().join("oskit-approval-test.img");
        let err = build(&r, &out, &|_| {}).unwrap_err().to_string();
        assert!(err.contains("approve"), "{err}");
        for bad in ["", "a b", "../x", ".hidden", "x/y"] {
            r.programs[0].name = bad.into();
            assert!(r.validate().is_err(), "{bad:?}");
        }
        r.programs[0].name = "ls".into();
        assert!(build_initramfs(&r, b"bb", &[], &[("ls".into(), vec![1])]).is_err(), "built-in tool names are protected");
    }

    #[test]
    fn desktop_is_written_for_the_kernel() {
        let mut r = Recipe::default();
        r.kind = Kind::Kernel;
        r.kernel.desktop = true;
        r.kernel.desktop_apps = vec![crate::recipe::DesktopApp { name: "Notes".into(), text: "a\nb".into(), ..Default::default() }];
        let cfg = boot_config(&r);
        assert!(cfg.contains("desktop=1") && cfg.contains("app0_name=Notes") && cfg.contains("app0_text=a\\nb"));
    }

    #[test]
    fn volume_label_is_padded_upper_case() {
        assert_eq!(&volume_label("my os1"), b"MYOS1      ");
    }

    #[test]
    fn too_small_partition_is_refused_in_plain_words() {
        let out = std::env::temp_dir().join(format!("oskit-small-{}.img", std::process::id()));
        let mut r = Recipe { kind: Kind::Kernel, ..Recipe::default() };
        r.build.image_size_mb = 48;
        build(&r, &out, &|_| {}).unwrap();
        std::fs::remove_file(&out).unwrap();
        r.build.image_size_mb = 1;
        assert!(r.validate().is_err());
    }

    #[test]
    fn line_breaks_cannot_inject_boot_settings() {
        let mut r = Recipe { kind: Kind::Kernel, ..Recipe::default() };
        r.boot.title = "x\nmode=linux".into();
        assert_eq!(boot_config(&r).lines().filter(|l| l.starts_with("mode=")).count(), 1);
    }
}
