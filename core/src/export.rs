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

/// A file or folder of the boot partition, copied into the disc's file tree so that tools which
/// extract an ISO (Rufus in "ISO image mode", Ventoy, 7-Zip) get a working FAT stick.
struct Node {
    name: String,
    dir: bool,
    data: Vec<u8>,
    kids: Vec<Node>,
}

fn read_tree(dir: fatfs::Dir<'_, std::io::Cursor<Vec<u8>>>, depth: usize) -> Result<Vec<Node>> {
    ensure!(depth < 12, "The boot partition has too many nested folders.");
    let mut v = Vec::new();
    for e in dir.iter() {
        let e = e?;
        let name = e.file_name();
        if name == "." || name == ".." {
            continue;
        }
        if e.is_dir() {
            v.push(Node { name, dir: true, data: Vec::new(), kids: read_tree(e.to_dir(), depth + 1)? });
        } else {
            let mut data = Vec::new();
            e.to_file().read_to_end(&mut data)?;
            v.push(Node { name, dir: false, data, kids: Vec::new() });
        }
    }
    Ok(v)
}

/// ISO 9660 identifier: upper case d-characters, at most 30 long.
fn iso_name(n: &str, dir: bool) -> Vec<u8> {
    let up: String = n.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_uppercase() } else if c == '.' { '.' } else { '_' }).collect();
    let (base, ext) = match up.rsplit_once('.') {
        Some((b, e)) if !dir => (b.to_string(), format!(".{}", &e[..e.len().min(3)])),
        _ => (up.clone(), String::new()),
    };
    let base: String = base.chars().take(27).collect();
    if dir { format!("{base}").into_bytes() } else { format!("{base}{ext};1").into_bytes() }
}

fn joliet_name(n: &str) -> Vec<u8> {
    n.encode_utf16().take(64).flat_map(|u| u.to_be_bytes()).collect()
}

/// One tree (primary or Joliet): every folder as a list of (identifier, node index) children.
struct Tree {
    /// Folder number -> (parent folder number, identifier, sorted children (identifier, is_dir, index into `nodes`/`dirs`))
    dirs: Vec<(usize, Vec<u8>, Vec<(Vec<u8>, bool, usize)>)>,
    extent: Vec<u32>,
    size: Vec<u32>,
}

fn rec_len(ident: usize) -> usize {
    (33 + ident + if ident % 2 == 0 { 1 } else { 0 }).max(34)
}

fn dir_size(kids: &[(Vec<u8>, bool, usize)]) -> u32 {
    let mut sectors = 1u32;
    let mut used = rec_len(1) * 2;
    for k in kids {
        let l = rec_len(k.0.len());
        if used + l > 2048 {
            sectors += 1;
            used = 0;
        }
        used += l;
    }
    sectors * 2048
}

/// Walks `nodes`, giving folders numbers in breadth-first order and files an index into `files`.
fn build_tree(nodes: &[Node], name: &dyn Fn(&str, bool) -> Vec<u8>, files: &mut Vec<*const Node>, collect_files: bool) -> Tree {
    let mut t = Tree { dirs: vec![(0, vec![0], Vec::new())], extent: Vec::new(), size: Vec::new() };
    let mut queue: Vec<(usize, &[Node])> = vec![(0, nodes)];
    let mut qi = 0;
    while qi < queue.len() {
        let (id, kids) = (queue[qi].0, queue[qi].1);
        qi += 1;
        let mut list = Vec::new();
        for k in kids {
            let ident = name(&k.name, k.dir);
            if k.dir {
                t.dirs.push((id, ident.clone(), Vec::new()));
                let nid = t.dirs.len() - 1;
                queue.push((nid, &k.kids));
                list.push((ident, true, nid));
            } else {
                if collect_files {
                    files.push(k as *const Node);
                }
                list.push((ident, false, files.iter().position(|f| std::ptr::eq(*f, k)).unwrap_or(0)));
            }
        }
        list.sort_by(|a, b| a.0.cmp(&b.0));
        t.dirs[id].2 = list;
    }
    t
}

fn crc32(b: &[u8]) -> u32 {
    crc32fast::hash(b)
}

fn iso(raw: &Path, out: &Path) -> Result<()> {
    let (start, len) = first_partition(raw)?;
    let mut part = vec![0u8; len as usize];
    {
        let mut f = std::fs::File::open(raw)?;
        f.seek(SeekFrom::Start(start))?;
        f.read_exact(&mut part).context("The disk image ended early.")?;
    }
    let fs = fatfs::FileSystem::new(std::io::Cursor::new(part.clone()), fatfs::FsOptions::new()).context("The boot partition is not a FAT disk.")?;
    let mut root = read_tree(fs.root_dir(), 0)?;
    let readme = b"This disc starts an operating system built with OSKit.\r\nIt boots on UEFI computers and virtual machines.\r\nTo put it on a USB stick, write the .iso in DD mode, or let a tool such as Rufus extract it.\r\nA disc is read-only: systems that save their own data (accounts, files) need the stick as a normal drive.\r\n".to_vec();
    root.push(Node { name: "README.TXT".into(), dir: false, data: readme, kids: Vec::new() });
    drop(fs);

    // Two trees over the same file data.
    let mut files: Vec<*const Node> = Vec::new();
    let prim = build_tree(&root, &|n, d| iso_name(n, d), &mut files, true);
    let mut files2: Vec<*const Node> = Vec::new();
    let _ = &mut files2;
    let jol = build_tree(&root, &|n, _| joliet_name(n), &mut files, false);
    // The file index lookup in the second tree uses the first tree's list (same nodes, same order of discovery).

    // Layout (2048-byte sectors).
    let path_table_size = |t: &Tree| -> u32 { t.dirs.iter().map(|d| { let l = 8 + d.1.len(); (l + l % 2) as u32 }).sum() };
    let (pt_p, pt_j) = (path_table_size(&prim), path_table_size(&jol));
    let sec = |n: u32| n.div_ceil(2048).max(1);
    let mut next = 20u32;
    let (p_l, p_m, j_l, j_m) = (next, next + sec(pt_p), next + 2 * sec(pt_p), next + 2 * sec(pt_p) + sec(pt_j));
    next += 2 * sec(pt_p) + 2 * sec(pt_j);
    let tree_extents = |t: &Tree, next: &mut u32| -> (Vec<u32>, Vec<u32>) {
        let mut e = Vec::new();
        let mut sz = Vec::new();
        for d in &t.dirs {
            let size = dir_size(&d.2);
            e.push(*next);
            sz.push(size);
            *next += size / 2048;
        }
        (e, sz)
    };
    let (mut prim, mut jol) = (prim, jol);
    let (e, z) = tree_extents(&prim, &mut next);
    prim.extent = e;
    prim.size = z;
    let (e, z) = tree_extents(&jol, &mut next);
    jol.extent = e;
    jol.size = z;
    let catalog = next;
    next += 1;
    let mut file_extent = Vec::new();
    for f in &files {
        // SAFETY: the pointers refer to nodes inside `root`, which lives for this whole function.
        let n = unsafe { &**f };
        file_extent.push(next);
        next += (n.data.len() as u32).div_ceil(2048).max(1);
    }
    let bootimg = next;
    let image_sectors = (len as u32).div_ceil(2048);
    next += image_sectors;
    let total = next; // volume size in sectors

    // GPT in the system area so a USB stick written in DD mode boots (the partition is the boot image).
    let iso_512 = total as u64 * 4;
    let disk_512 = (iso_512 + 33).next_multiple_of(4);
    let last = disk_512 - 1;
    let mut entries = vec![0u8; 128 * 128];
    let esp_type: [u8; 16] = [0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];
    entries[..16].copy_from_slice(&esp_type);
    let guid = |tag: u8| -> [u8; 16] {
        let h = Sha256::digest([&len.to_le_bytes()[..], &[tag], &total.to_le_bytes()].concat());
        let mut g = [0u8; 16];
        g.copy_from_slice(&h[..16]);
        g[7] = (g[7] & 0x0f) | 0x40;
        g[8] = (g[8] & 0x3f) | 0x80;
        g
    };
    entries[16..32].copy_from_slice(&guid(1));
    entries[32..40].copy_from_slice(&(bootimg as u64 * 4).to_le_bytes());
    entries[40..48].copy_from_slice(&(bootimg as u64 * 4 + len / 512 - 1).to_le_bytes());
    for (i, u) in "EFI System".encode_utf16().enumerate() {
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&u.to_le_bytes());
    }
    let ecrc = crc32(&entries);
    let header = |my: u64, alt: u64, table: u64| -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&my.to_le_bytes());
        h[32..40].copy_from_slice(&alt.to_le_bytes());
        h[40..48].copy_from_slice(&34u64.to_le_bytes());
        h[48..56].copy_from_slice(&(last - 33).to_le_bytes());
        h[56..72].copy_from_slice(&guid(2));
        h[72..80].copy_from_slice(&table.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&ecrc.to_le_bytes());
        let c = crc32(&h[..92]);
        h[16..20].copy_from_slice(&c.to_le_bytes());
        h
    };
    let mut sysarea = vec![0u8; 2048 * 16];
    // Protective MBR.
    sysarea[446 + 4] = 0xEE;
    sysarea[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    sysarea[446 + 12..446 + 16].copy_from_slice(&((disk_512 - 1).min(0xFFFF_FFFF) as u32).to_le_bytes());
    sysarea[510] = 0x55;
    sysarea[511] = 0xAA;
    sysarea[512..1024].copy_from_slice(&header(1, last, 2));
    sysarea[1024..1024 + entries.len()].copy_from_slice(&entries);

    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    f.write_all(&sysarea)?;
    let vd = |kind: u8, joliet: bool, t: &Tree, l: u32, m: u32, pt: u32| -> Vec<u8> {
        let mut v = vec![0u8; 2048];
        v[0] = kind;
        v[1..6].copy_from_slice(b"CD001");
        v[6] = 1;
        let label = |s: &str, n: usize| -> Vec<u8> {
            if joliet {
                let mut b: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
                while b.len() < n { b.extend([0, 0x20]); }
                b.truncate(n);
                b
            } else { pad(s, n) }
        };
        v[8..40].copy_from_slice(&label("OSKIT", 32));
        v[40..72].copy_from_slice(&label("OSKIT", 32));
        v[80..88].copy_from_slice(&both32(total));
        if joliet { v[88..91].copy_from_slice(b"%/E"); }
        v[120..124].copy_from_slice(&both16(1));
        v[124..128].copy_from_slice(&both16(1));
        v[128..132].copy_from_slice(&both16(2048));
        v[132..140].copy_from_slice(&both32(pt));
        v[140..144].copy_from_slice(&l.to_le_bytes());
        v[148..152].copy_from_slice(&m.to_be_bytes());
        let r = dir_record(t.extent[0], t.size[0], true, &[0]);
        v[156..156 + r.len()].copy_from_slice(&r);
        for (at, n) in [(190, 128), (318, 128), (446, 128), (574, 128)] { v[at..at + n].fill(b' '); }
        for at in [702, 739, 776] { v[at..at + 37].fill(b' '); }
        for at in [813, 830, 847, 864] { v[at..at + 16].fill(b'0'); }
        v[881] = 1;
        v
    };
    f.write_all(&vd(1, false, &prim, p_l, p_m, pt_p))?;
    let mut br = vec![0u8; 2048];
    br[1..6].copy_from_slice(b"CD001");
    br[6] = 1;
    br[7..7 + 23].copy_from_slice(b"EL TORITO SPECIFICATION");
    br[71..75].copy_from_slice(&catalog.to_le_bytes());
    f.write_all(&br)?;
    f.write_all(&vd(2, true, &jol, j_l, j_m, pt_j))?;
    let mut t = vec![0u8; 2048];
    t[0] = 255;
    t[1..6].copy_from_slice(b"CD001");
    t[6] = 1;
    f.write_all(&t)?;

    let write_tree = |f: &mut std::io::BufWriter<std::fs::File>, t: &Tree, l: u32, m: u32, pt: u32, file_extent: &[u32], files: &[*const Node]| -> Result<()> {
        // Path tables.
        for big in [false, true] {
            let mut b = Vec::new();
            for (i, d) in t.dirs.iter().enumerate() {
                b.push(d.1.len() as u8);
                b.push(0);
                if big { b.extend(t.extent[i].to_be_bytes()); b.extend(((d.0 + 1) as u16).to_be_bytes()); } else { b.extend(t.extent[i].to_le_bytes()); b.extend(((d.0 + 1) as u16).to_le_bytes()); }
                b.extend(&d.1);
                if d.1.len() % 2 == 1 { b.push(0); }
            }
            debug_assert_eq!(b.len() as u32, pt);
            b.resize(pt.div_ceil(2048).max(1) as usize * 2048, 0);
            f.write_all(&b)?;
        }
        let _ = (l, m);
        for (i, d) in t.dirs.iter().enumerate() {
            let mut b = dir_record(t.extent[i], t.size[i], true, &[0]);
            b.extend(dir_record(t.extent[d.0], t.size[d.0], true, &[1]));
            let mut used = b.len();
            for k in &d.2 {
                let rec = if k.1 {
                    dir_record(t.extent[k.2], t.size[k.2], true, &k.0)
                } else {
                    // SAFETY: see above.
                    let n = unsafe { &*files[k.2] };
                    dir_record(file_extent[k.2], n.data.len() as u32, false, &k.0)
                };
                if used + rec.len() > 2048 {
                    b.resize(b.len().next_multiple_of(2048), 0);
                    used = 0;
                }
                used += rec.len();
                b.extend(rec);
            }
            b.resize(t.size[i] as usize, 0);
            f.write_all(&b)?;
        }
        Ok(())
    };
    // Path tables of both trees first (they are laid out before the folders), then the folders.
    let path_only = |t: &Tree, pt: u32| -> Vec<Vec<u8>> {
        [false, true].iter().map(|&big| {
            let mut b = Vec::new();
            for (i, d) in t.dirs.iter().enumerate() {
                b.push(d.1.len() as u8);
                b.push(0);
                if big { b.extend(t.extent[i].to_be_bytes()); b.extend(((d.0 + 1) as u16).to_be_bytes()); } else { b.extend(t.extent[i].to_le_bytes()); b.extend(((d.0 + 1) as u16).to_le_bytes()); }
                b.extend(&d.1);
                if d.1.len() % 2 == 1 { b.push(0); }
            }
            b.resize(pt.div_ceil(2048).max(1) as usize * 2048, 0);
            b
        }).collect()
    };
    for pt in path_only(&prim, pt_p) { f.write_all(&pt)?; }
    for pt in path_only(&jol, pt_j) { f.write_all(&pt)?; }
    // Folders only (the helper above also writes path tables; skip those by writing folders directly).
    let folders = |f: &mut std::io::BufWriter<std::fs::File>, t: &Tree, file_extent: &[u32], files: &[*const Node]| -> Result<()> {
        for (i, d) in t.dirs.iter().enumerate() {
            let mut b = dir_record(t.extent[i], t.size[i], true, &[0]);
            b.extend(dir_record(t.extent[d.0], t.size[d.0], true, &[1]));
            let mut used = b.len();
            for k in &d.2 {
                let rec = if k.1 {
                    dir_record(t.extent[k.2], t.size[k.2], true, &k.0)
                } else {
                    // SAFETY: the pointers refer to nodes inside `root`, alive for this whole function.
                    let n = unsafe { &*files[k.2] };
                    dir_record(file_extent[k.2], n.data.len() as u32, false, &k.0)
                };
                if used + rec.len() > 2048 {
                    b.resize(b.len().next_multiple_of(2048), 0);
                    used = 0;
                }
                used += rec.len();
                b.extend(rec);
            }
            b.resize(t.size[i] as usize, 0);
            f.write_all(&b)?;
        }
        Ok(())
    };
    let _ = write_tree;
    folders(&mut f, &prim, &file_extent, &files)?;
    folders(&mut f, &jol, &file_extent, &files)?;

    // Boot catalog: validation entry plus one UEFI entry that points at the boot partition.
    let mut cat = vec![0u8; 64];
    cat[0] = 1;
    cat[1] = 0xEF;
    cat[4..4 + 5].copy_from_slice(b"OSKIT");
    cat[30] = 0x55;
    cat[31] = 0xAA;
    let sum = (0..16).fold(0u16, |a, i| a.wrapping_add(u16::from_le_bytes([cat[i * 2], cat[i * 2 + 1]])));
    cat[28..30].copy_from_slice(&0u16.wrapping_sub(sum).to_le_bytes());
    cat[32] = 0x88;
    cat[38..40].copy_from_slice(&((len / 512).min(0xFFFF) as u16).to_le_bytes());
    cat[40..44].copy_from_slice(&bootimg.to_le_bytes());
    cat.resize(2048, 0);
    f.write_all(&cat)?;
    for fp in &files {
        // SAFETY: see above.
        let n = unsafe { &**fp };
        f.write_all(&n.data)?;
        let padded = (n.data.len() as u64).div_ceil(2048).max(1) * 2048;
        std::io::copy(&mut std::io::repeat(0).take(padded - n.data.len() as u64), &mut f)?;
    }
    f.write_all(&part)?;
    std::io::copy(&mut std::io::repeat(0).take(u64::from(image_sectors) * 2048 - len), &mut f)?;
    // Backup GPT at the end of the disk.
    let tail_start = iso_512 * 512;
    let tail_len = disk_512 * 512 - tail_start;
    let mut tail = vec![0u8; tail_len as usize];
    let ent_at = (last - 32) * 512 - tail_start;
    tail[ent_at as usize..ent_at as usize + entries.len()].copy_from_slice(&entries);
    let hdr = header(last, 1, last - 32);
    let h_at = (last * 512 - tail_start) as usize;
    tail[h_at..h_at + 512].copy_from_slice(&hdr);
    f.write_all(&tail)?;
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
        {
            let mut part = std::io::Cursor::new(vec![0u8; 5953 * 512]);
            fatfs::format_volume(&mut part, fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat16)).unwrap();
            {
                let fs = fatfs::FileSystem::new(&mut part, fatfs::FsOptions::new()).unwrap();
                let efi = fs.root_dir().create_dir("EFI").unwrap().create_dir("BOOT").unwrap();
                efi.create_file("BOOTX64.EFI").unwrap().write_all(b"BOOTMARK-0123456789").unwrap();
            }
            d[2048 * 512..2048 * 512 + 5953 * 512].copy_from_slice(&part.into_inner());
        }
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
        // ISO: descriptors in place, GPT in the system area, and the boot partition copied.
        let iso = std::fs::read(dir.join("out.iso")).unwrap();
        assert_eq!(&iso[16 * 2048 + 1..16 * 2048 + 6], b"CD001");
        assert_eq!(&iso[17 * 2048 + 7..17 * 2048 + 30], b"EL TORITO SPECIFICATION");
        assert_eq!(iso[18 * 2048], 2, "Joliet descriptor");
        assert_eq!(&iso[512..520], b"EFI PART");
        assert_eq!(&iso[iso.len() - 512..iso.len() - 504], b"EFI PART");
        assert_eq!(iso.len() % 2048, 0);
        let cat_sector = u32::from_le_bytes(iso[17 * 2048 + 71..17 * 2048 + 75].try_into().unwrap()) as usize;
        let cat = &iso[cat_sector * 2048..cat_sector * 2048 + 32];
        let sum = (0..16).fold(0u16, |a, i| a.wrapping_add(u16::from_le_bytes([cat[i * 2], cat[i * 2 + 1]])));
        assert_eq!(sum, 0);
        let boot = u32::from_le_bytes(iso[cat_sector * 2048 + 40..cat_sector * 2048 + 44].try_into().unwrap()) as usize;
        assert_eq!(iso[boot * 2048], 0xEB, "FAT boot sector");
        let hay = String::from_utf8_lossy(&iso).into_owned();
        assert!(hay.matches("BOOTMARK-0123456789").count() >= 2, "file is in the tree and in the boot partition");
        // FFU: security and image headers.
        let ffu = std::fs::read(dir.join("out.ffu")).unwrap();
        assert_eq!(&ffu[4..16], b"SignedImage ");
        assert_eq!(Format::from_path(Path::new("x.VHD")), Some(Format::Vhd));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
