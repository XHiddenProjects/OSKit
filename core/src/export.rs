//! Disk image formats the finished system can be saved as.
//!
//! * `.img`  the raw disk (what is written to a USB stick)
//! * `.iso`  a bootable CD/DVD image (UEFI, El Torito). It is read-only: systems that save
//!           data (the full operating system's accounts and files) cannot do so from it.
//! * `.vhd`  fixed Virtual Hard Disk (Hyper-V, Windows, VirtualBox)
//! * `.vmdk` VMware / VirtualBox disk (a small description file plus `NAME-flat.vmdk`)
//! * `.ffu`  Full Flash Update. EXPERIMENTAL: OSKit writes the layout but it is unsigned and has
//!           not been checked with Microsoft's tools.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Img,
    Iso,
    Vhd,
    Vmdk,
    Ffu,
}

impl Format {
    pub const ALL: [Format; 5] = [Format::Img, Format::Iso, Format::Vhd, Format::Vmdk, Format::Ffu];
    pub fn ext(self) -> &'static str {
        match self {
            Format::Img => "img",
            Format::Iso => "iso",
            Format::Vhd => "vhd",
            Format::Vmdk => "vmdk",
            Format::Ffu => "ffu",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Format::Img => ".img  raw disk (USB sticks, QEMU, dd)",
            Format::Iso => ".iso  CD/DVD image (read-only; bootable in UEFI)",
            Format::Vhd => ".vhd  Hyper-V / Windows / VirtualBox disk",
            Format::Vmdk => ".vmdk  VMware / VirtualBox disk",
            Format::Ffu => ".ffu  Full Flash Update (experimental, unsigned)",
        }
    }
    pub fn from_path(p: &Path) -> Option<Format> {
        let e = p.extension()?.to_str()?.to_ascii_lowercase();
        Format::ALL.into_iter().find(|f| f.ext() == e)
    }
}

/// Converts the raw disk image at `raw` into `format`, written to `out`.
pub fn export(raw: &Path, format: Format, out: &Path) -> Result<()> {
    let size = std::fs::metadata(raw).context("The disk image is missing. Build it first.")?.len();
    ensure!(size >= 1 << 20, "The disk image looks empty.");
    match format {
        Format::Img => {
            std::fs::copy(raw, out)?;
        }
        Format::Vhd => vhd(raw, size, out)?,
        Format::Vmdk => vmdk(raw, size, out)?,
        Format::Iso => iso(raw, out)?,
        Format::Ffu => ffu(raw, size, out)?,
    }
    Ok(())
}

/// Every file an export creates (for messages and for deleting).
pub fn output_files(format: Format, out: &Path) -> Vec<PathBuf> {
    if format == Format::Vmdk {
        vec![out.to_path_buf(), flat_path(out)]
    } else {
        vec![out.to_path_buf()]
    }
}

fn flat_path(out: &Path) -> PathBuf {
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("disk");
    out.with_file_name(format!("{stem}-flat.vmdk"))
}

fn copy_padded(raw: &Path, out: &mut impl Write, pad_to: u64) -> Result<u64> {
    let mut f = std::fs::File::open(raw)?;
    let n = std::io::copy(&mut f, out)?;
    let padded = n.next_multiple_of(pad_to);
    std::io::copy(&mut std::io::repeat(0).take(padded - n), out)?;
    Ok(padded)
}

/// CHS geometry from the Virtual Hard Disk specification.
fn chs(sectors: u64) -> (u16, u8, u8) {
    let total = sectors.min(65535 * 16 * 255);
    let (mut spt, mut heads, mut cth);
    if total >= 65535 * 16 * 63 {
        spt = 255;
        heads = 16;
        cth = total / spt;
    } else {
        spt = 17;
        cth = total / spt;
        heads = ((cth + 1023) / 1024).max(4);
        if cth >= heads * 1024 || heads > 16 {
            spt = 31;
            heads = 16;
            cth = total / spt;
        }
        if cth >= heads * 1024 {
            spt = 63;
            heads = 16;
            cth = total / spt;
        }
    }
    ((cth / heads) as u16, heads as u8, spt as u8)
}

fn vhd(raw: &Path, size: u64, out: &Path) -> Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    let padded = copy_padded(raw, &mut f, 512)?;
    let (c, h, s) = chs(padded / 512);
    let mut ft = [0u8; 512];
    ft[0..8].copy_from_slice(b"conectix");
    ft[8..12].copy_from_slice(&2u32.to_be_bytes()); // features: reserved bit
    ft[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    ft[16..24].copy_from_slice(&u64::MAX.to_be_bytes()); // fixed disk: no next header
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    ft[24..28].copy_from_slice(&(now.saturating_sub(946_684_800) as u32).to_be_bytes()); // seconds since 2000-01-01
    ft[28..32].copy_from_slice(b"oskt");
    ft[32..36].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    ft[36..40].copy_from_slice(b"Wi2k");
    ft[40..48].copy_from_slice(&padded.to_be_bytes());
    ft[48..56].copy_from_slice(&padded.to_be_bytes());
    ft[56..58].copy_from_slice(&c.to_be_bytes());
    ft[58] = h;
    ft[59] = s;
    ft[60..64].copy_from_slice(&2u32.to_be_bytes()); // fixed
    let id = Sha256::digest([&size.to_le_bytes()[..], &now.to_le_bytes()].concat());
    ft[68..84].copy_from_slice(&id[..16]);
    let sum: u32 = ft.iter().fold(0u32, |a, b| a.wrapping_add(*b as u32));
    ft[64..68].copy_from_slice(&(!sum).to_be_bytes());
    f.write_all(&ft)?;
    f.flush()?;
    Ok(())
}

fn vmdk(raw: &Path, size: u64, out: &Path) -> Result<()> {
    let flat = flat_path(out);
    let mut f = std::io::BufWriter::new(std::fs::File::create(&flat)?);
    let padded = copy_padded(raw, &mut f, 512)?;
    f.flush()?;
    let sectors = padded / 512;
    let (c, h, s) = (sectors / (255 * 63), 255, 63);
    let _ = size;
    let name = flat.file_name().and_then(|n| n.to_str()).unwrap_or("disk-flat.vmdk");
    let d = format!(
        "# Disk DescriptorFile\nversion=1\nCID=fffffffe\nparentCID=ffffffff\ncreateType=\"monolithicFlat\"\n\n# Extent description\nRW {sectors} FLAT \"{name}\" 0\n\n# The Disk Data Base\n#DDB\n\nddb.virtualHWVersion = \"4\"\nddb.geometry.cylinders = \"{c}\"\nddb.geometry.heads = \"{h}\"\nddb.geometry.sectors = \"{s}\"\nddb.adapterType = \"ide\"\n"
    );
    std::fs::write(out, d)?;
    Ok(())
}

// ---------------------------------------------------------------- ISO 9660 + El Torito

fn both32(v: u32) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&v.to_le_bytes());
    b[4..].copy_from_slice(&v.to_be_bytes());
    b
}

fn both16(v: u16) -> [u8; 4] {
    let mut b = [0u8; 4];
    b[..2].copy_from_slice(&v.to_le_bytes());
    b[2..].copy_from_slice(&v.to_be_bytes());
    b
}

fn dir_record(extent: u32, len: u32, dir: bool, name: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; 33];
    r[2..10].copy_from_slice(&both32(extent));
    r[10..18].copy_from_slice(&both32(len));
    r[18..25].copy_from_slice(&[126, 1, 1, 0, 0, 0, 0]); // 2026-01-01 00:00:00
    r[25] = if dir { 2 } else { 0 };
    r[28..32].copy_from_slice(&both16(1));
    r[32] = name.len() as u8;
    r.extend_from_slice(name);
    if r.len() % 2 == 1 {
        r.push(0);
    }
    r[0] = r.len() as u8;
    r
}

fn pad(s: &str, n: usize) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.resize(n, b' ');
    v
}

/// The first partition (the boot partition) of a GPT disk image: (first byte, length).
fn first_partition(raw: &Path) -> Result<(u64, u64)> {
    let mut f = std::fs::File::open(raw)?;
    let mut hdr = [0u8; 512];
    f.seek(SeekFrom::Start(512))?;
    f.read_exact(&mut hdr)?;
    ensure!(&hdr[..8] == b"EFI PART", "The image has no GPT partition table.");
    let table_lba = u64::from_le_bytes(hdr[72..80].try_into()?);
    f.seek(SeekFrom::Start(table_lba * 512))?;
    let mut e = [0u8; 128];
    f.read_exact(&mut e)?;
    let (first, last) = (u64::from_le_bytes(e[32..40].try_into()?), u64::from_le_bytes(e[40..48].try_into()?));
    ensure!(last >= first, "The boot partition is damaged.");
    Ok((first * 512, (last - first + 1) * 512))
}

fn iso(raw: &Path, out: &Path) -> Result<()> {
    let (start, len) = first_partition(raw)?;
    let image_sectors = len.div_ceil(2048) as u32;
    let readme = b"This disc starts an operating system built with OSKit.\r\nIt boots on UEFI computers and virtual machines. A disc is read-only, so\r\nsystems that save their own data should be started from a USB stick or disk image instead.\r\n";
    const ROOT: u32 = 21;
    const CATALOG: u32 = 22;
    const README: u32 = 23;
    const BOOTIMG: u32 = 24;
    let total = BOOTIMG + image_sectors;
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    let sector = |data: &[u8]| -> Vec<u8> {
        let mut s = data.to_vec();
        s.resize(2048, 0);
        s
    };
    f.write_all(&vec![0u8; 2048 * 16])?;
    // Primary volume descriptor.
    let mut pvd = vec![0u8; 2048];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].copy_from_slice(&pad("OSKIT", 32));
    pvd[40..72].copy_from_slice(&pad("OSKIT", 32));
    pvd[80..88].copy_from_slice(&both32(total));
    pvd[120..124].copy_from_slice(&both16(1));
    pvd[124..128].copy_from_slice(&both16(1));
    pvd[128..132].copy_from_slice(&both16(2048));
    pvd[132..140].copy_from_slice(&both32(10));
    pvd[140..144].copy_from_slice(&19u32.to_le_bytes());
    pvd[148..152].copy_from_slice(&20u32.to_be_bytes());
    let root = dir_record(ROOT, 2048, true, &[0]);
    pvd[156..156 + root.len()].copy_from_slice(&root);
    for (at, n) in [(190, 128), (318, 128), (446, 128), (574, 128)] {
        pvd[at..at + n].fill(b' ');
    }
    pvd[574..574 + 5].copy_from_slice(b"OSKIT");
    for at in [702, 739, 776] {
        pvd[at..at + 37].fill(b' ');
    }
    for at in [813, 830, 847, 864] {
        pvd[at..at + 16].fill(b'0');
    }
    pvd[881] = 1;
    f.write_all(&pvd)?;
    // El Torito boot record.
    let mut br = vec![0u8; 2048];
    br[1..6].copy_from_slice(b"CD001");
    br[6] = 1;
    br[7..7 + 23].copy_from_slice(b"EL TORITO SPECIFICATION");
    br[71..75].copy_from_slice(&CATALOG.to_le_bytes());
    f.write_all(&br)?;
    // Terminator.
    let mut t = vec![0u8; 2048];
    t[0] = 255;
    t[1..6].copy_from_slice(b"CD001");
    t[6] = 1;
    f.write_all(&t)?;
    // Path tables (just the root).
    let mut pt = vec![1u8, 0];
    pt.extend(ROOT.to_le_bytes());
    pt.extend(1u16.to_le_bytes());
    pt.extend([0, 0]);
    f.write_all(&sector(&pt))?;
    let mut pt = vec![1u8, 0];
    pt.extend(ROOT.to_be_bytes());
    pt.extend(1u16.to_be_bytes());
    pt.extend([0, 0]);
    f.write_all(&sector(&pt))?;
    // Root directory.
    let mut dir = dir_record(ROOT, 2048, true, &[0]);
    dir.extend(dir_record(ROOT, 2048, true, &[1]));
    dir.extend(dir_record(README, readme.len() as u32, false, b"README.TXT;1"));
    dir.extend(dir_record(BOOTIMG, len as u32, false, b"EFIBOOT.IMG;1"));
    f.write_all(&sector(&dir))?;
    // Boot catalog: validation entry, then one UEFI entry that points at the boot partition.
    let mut cat = vec![0u8; 64];
    cat[0] = 1;
    cat[1] = 0xEF; // UEFI
    cat[4..4 + 5].copy_from_slice(b"OSKIT");
    cat[30] = 0x55;
    cat[31] = 0xAA;
    let sum = (0..16).fold(0u16, |a, i| a.wrapping_add(u16::from_le_bytes([cat[i * 2], cat[i * 2 + 1]])));
    cat[28..30].copy_from_slice(&0u16.wrapping_sub(sum).to_le_bytes());
    cat[32] = 0x88; // bootable
    cat[33] = 0; // no emulation
    cat[38..40].copy_from_slice(&((len / 512).min(0xFFFF) as u16).to_le_bytes());
    cat[40..44].copy_from_slice(&BOOTIMG.to_le_bytes());
    f.write_all(&sector(&cat))?;
    f.write_all(&sector(readme))?;
    // The boot partition itself.
    let mut src = std::fs::File::open(raw)?;
    src.seek(SeekFrom::Start(start))?;
    let copied = std::io::copy(&mut src.take(len), &mut f)?;
    ensure!(copied == len, "The disk image ended early.");
    std::io::copy(&mut std::io::repeat(0).take(u64::from(image_sectors) * 2048 - len), &mut f)?;
    f.flush()?;
    Ok(())
}

// ---------------------------------------------------------------- FFU (experimental)

fn ffu(raw: &Path, size: u64, out: &Path) -> Result<()> {
    const BLOCK: usize = 128 * 1024;
    let chunk_kb = 128u32;
    let blocks = (size as usize).div_ceil(BLOCK) as u32;
    // Store header and write descriptors: one descriptor per block, each written at that block of the disk.
    let manifest = b"[FullFlash]\r\nVersion=2.0\r\nDevicePlatformId0=OSKit.Generic\r\n";
    let mut store = Vec::new();
    store.extend(0u32.to_le_bytes()); // full flash
    store.extend(1u16.to_le_bytes());
    store.extend(0u16.to_le_bytes());
    store.extend(2u16.to_le_bytes());
    store.extend(0u16.to_le_bytes());
    let mut platform = [0u8; 192];
    platform[..13].copy_from_slice(b"OSKit.Generic");
    store.extend(platform);
    store.extend((BLOCK as u32).to_le_bytes());
    store.extend(blocks.to_le_bytes());
    let desc_len = blocks * 16;
    store.extend(desc_len.to_le_bytes());
    store.extend(0u32.to_le_bytes());
    store.extend(0u32.to_le_bytes());
    store.extend(0u32.to_le_bytes()); // initial table index
    store.extend(0u32.to_le_bytes());
    store.extend(0u32.to_le_bytes()); // flash-only table
    store.extend(blocks.to_le_bytes());
    store.extend(0u32.to_le_bytes()); // final table
    store.extend(0u32.to_le_bytes());
    for i in 0..blocks {
        store.extend(1u32.to_le_bytes()); // one location
        store.extend(1u32.to_le_bytes()); // one block
        store.extend(0u32.to_le_bytes()); // from the start of the disk
        store.extend(i.to_le_bytes());
    }
    let chunk = chunk_kb as usize * 1024;
    let pad_to = |v: &mut Vec<u8>| v.resize(v.len().next_multiple_of(chunk), 0);
    let mut image_header = Vec::new();
    image_header.extend(24u32.to_le_bytes());
    image_header.extend(b"ImageFlash  ");
    image_header.extend((manifest.len() as u32).to_le_bytes());
    image_header.extend(chunk_kb.to_le_bytes());
    image_header.extend(manifest);
    pad_to(&mut image_header);
    pad_to(&mut store);
    let mut body = image_header;
    body.extend(store);
    // Hash table: SHA-256 of every chunk after the security header.
    let mut payload = Vec::new();
    std::fs::File::open(raw)?.read_to_end(&mut payload)?;
    payload.resize(blocks as usize * BLOCK, 0);
    let all: Vec<u8> = body.iter().chain(payload.iter()).copied().collect();
    let mut hashes = Vec::new();
    for c in all.chunks(chunk) {
        hashes.extend(Sha256::digest(c));
    }
    let mut sec = Vec::new();
    sec.extend(32u32.to_le_bytes());
    sec.extend(b"SignedImage ");
    sec.extend(chunk_kb.to_le_bytes());
    sec.extend(0x0000_800cu32.to_le_bytes()); // SHA-256
    sec.extend(0u32.to_le_bytes()); // no catalog: the image is not signed
    sec.extend((hashes.len() as u32).to_le_bytes());
    sec.extend(&hashes);
    pad_to(&mut sec);
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    f.write_all(&sec)?;
    f.write_all(&all)?;
    f.flush()?;
    if size == 0 {
        bail!("empty");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_gpt(dir: &Path) -> PathBuf {
        let p = dir.join("disk.img");
        let mut d = vec![0u8; 4 << 20];
        d[512..520].copy_from_slice(b"EFI PART");
        d[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        let e = 1024;
        d[e + 32..e + 40].copy_from_slice(&2048u64.to_le_bytes());
        d[e + 40..e + 48].copy_from_slice(&7000u64.to_le_bytes());
        d[2048 * 512..2048 * 512 + 4].copy_from_slice(b"BOOT");
        std::fs::write(&p, d).unwrap();
        p
    }

    #[test]
    fn every_format_is_written_and_sane() {
        let dir = std::env::temp_dir().join(format!("oskit-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = fake_gpt(&dir);
        let raw_len = std::fs::metadata(&raw).unwrap().len();
        for f in Format::ALL {
            let out = dir.join(format!("out.{}", f.ext()));
            export(&raw, f, &out).unwrap();
            assert!(out.exists(), "{f:?}");
        }
        // VHD: raw data plus a 512 byte footer that starts with the cookie and has a valid checksum.
        let vhd = std::fs::read(dir.join("out.vhd")).unwrap();
        assert_eq!(vhd.len() as u64, raw_len + 512);
        let ft = &vhd[vhd.len() - 512..];
        assert_eq!(&ft[..8], b"conectix");
        let mut copy = ft.to_vec();
        copy[64..68].fill(0);
        let sum: u32 = copy.iter().fold(0u32, |a, b| a.wrapping_add(*b as u32));
        assert_eq!(!sum, u32::from_be_bytes(ft[64..68].try_into().unwrap()));
        // VMDK: description plus flat extent.
        assert!(std::fs::read_to_string(dir.join("out.vmdk")).unwrap().contains("monolithicFlat"));
        assert_eq!(std::fs::metadata(dir.join("out-flat.vmdk")).unwrap().len(), raw_len);
        // ISO: descriptors in place and the boot image copied.
        let iso = std::fs::read(dir.join("out.iso")).unwrap();
        assert_eq!(&iso[16 * 2048 + 1..16 * 2048 + 6], b"CD001");
        assert_eq!(&iso[17 * 2048 + 7..17 * 2048 + 30], b"EL TORITO SPECIFICATION");
        assert_eq!(&iso[24 * 2048..24 * 2048 + 4], b"BOOT");
        assert_eq!(iso.len() % 2048, 0);
        // Boot catalog checksum adds up to zero.
        let cat = &iso[22 * 2048..22 * 2048 + 32];
        let s = (0..16).fold(0u16, |a, i| a.wrapping_add(u16::from_le_bytes([cat[i * 2], cat[i * 2 + 1]])));
        assert_eq!(s, 0);
        // FFU: security and image headers.
        let ffu = std::fs::read(dir.join("out.ffu")).unwrap();
        assert_eq!(&ffu[4..16], b"SignedImage ");
        assert_eq!(Format::from_path(Path::new("x.VHD")), Some(Format::Vhd));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
