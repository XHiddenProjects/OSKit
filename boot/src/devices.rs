//! Lists what the firmware found (PCI, storage, network, display, USB, input) and loads extra
//! UEFI drivers (`.efi` files) from `\oskit\drivers`.
use alloc::{format, string::{String, ToString}, vec::Vec};
use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::proto::console::gop::GraphicsOutput;
use uefi::proto::media::block::BlockIO;
use uefi::proto::network::snp::SimpleNetwork;
use uefi::proto::pci::root_bridge::PciRootBridgeIo;
use uefi::proto::usb::io::UsbIo;

fn shared<P: uefi::proto::ProtocolPointer + ?Sized>(h: uefi::Handle) -> Option<ScopedProtocol<P>> {
    // SAFETY: read-only look at a device the firmware owns.
    unsafe { boot::open_protocol::<P>(OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None }, OpenProtocolAttributes::GetProtocol).ok() }
}

fn vendor(id: u16) -> &'static str {
    match id {
        0x8086 => "Intel",
        0x1022 | 0x1002 => "AMD",
        0x10de => "NVIDIA",
        0x10ec => "Realtek",
        0x14e4 => "Broadcom",
        0x1af4 => "Red Hat (virtio)",
        0x1b36 => "Red Hat (QEMU)",
        0x1234 => "QEMU / Bochs",
        0x15ad => "VMware",
        0x80ee => "VirtualBox",
        0x1b21 => "ASMedia",
        0x144d => "Samsung",
        0x1987 => "Phison",
        0x168c | 0x17cb => "Qualcomm",
        0x1969 => "Qualcomm Atheros",
        0x106b => "Apple",
        0x1414 => "Microsoft",
        _ => "Unknown vendor",
    }
}

fn class_name(class: u8, sub: u8) -> &'static str {
    match (class, sub) {
        (1, 1) => "IDE storage controller",
        (1, 6) => "SATA storage controller",
        (1, 8) => "NVMe storage controller",
        (1, _) => "Storage controller",
        (2, 0) => "Ethernet network controller",
        (2, 0x80) => "Network controller",
        (2, _) => "Network controller",
        (3, _) => "Display controller",
        (4, _) => "Multimedia (audio) device",
        (5, _) => "Memory controller",
        (6, 0) => "Host bridge",
        (6, 1) => "ISA bridge",
        (6, 4) => "PCI bridge",
        (6, _) => "Bridge",
        (7, _) => "Communication controller",
        (8, _) => "System peripheral",
        (0xc, 3) => "USB controller",
        (0xc, 5) => "SMBus controller",
        (0xc, _) => "Serial bus controller",
        (0xd, _) => "Wireless controller",
        _ => "Other device",
    }
}

/// (category, description) for everything found.
pub fn list() -> Vec<(&'static str, String)> {
    let mut v: Vec<(&'static str, String)> = Vec::new();
    // PCI
    if let Ok(hs) = boot::find_handles::<PciRootBridgeIo>() {
        for h in hs {
            let Some(mut rb) = shared::<PciRootBridgeIo>(h) else { continue };
            let Ok(tree) = rb.enumerate() else { continue };
            let addrs: Vec<_> = tree.iter().copied().collect();
            for a in addrs {
                let id: u32 = rb.pci().read_one(a).unwrap_or(0xffff_ffff);
                if id == 0xffff_ffff || id == 0 {
                    continue;
                }
                let mut ca = a;
                ca.reg = 8;
                let cls: u32 = rb.pci().read_one(ca).unwrap_or(0);
                let (ven, dev) = ((id & 0xffff) as u16, (id >> 16) as u16);
                let (c, s) = ((cls >> 24) as u8, (cls >> 16) as u8);
                v.push(("PCI", format!("{:02x}:{:02x}.{}  {} - {}  [{ven:04x}:{dev:04x}]", a.bus, a.dev, a.fun, class_name(c, s), vendor(ven))));
            }
        }
    }
    // Storage
    if let Ok(hs) = boot::find_handles::<BlockIO>() {
        let mut n = 0;
        for h in hs {
            let Some(b) = shared::<BlockIO>(h) else { continue };
            let m = b.media();
            if m.is_logical_partition() || !m.is_media_present() {
                continue;
            }
            n += 1;
            let mb = (m.last_block() + 1) * m.block_size() as u64 / 1_000_000;
            v.push(("Storage", format!("Disk {n}  {} MB  {}  {}", mb, if m.is_removable_media() { "removable" } else { "fixed" }, if m.is_read_only() { "read only" } else { "read/write" })));
        }
    }
    // Network
    if let Ok(hs) = boot::find_handles::<SimpleNetwork>() {
        for h in hs {
            let Some(n) = shared::<SimpleNetwork>(h) else { continue };
            let m = n.mode();
            let a = m.current_address.0;
            let mac = format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", a[0], a[1], a[2], a[3], a[4], a[5]);
            v.push(("Network", format!("Adapter {mac}  {}", if bool::from(m.media_present) { "cable in" } else { "cable out" })));
        }
    }
    // Display
    if let Ok(hs) = boot::find_handles::<GraphicsOutput>() {
        for h in hs {
            let Some(g) = shared::<GraphicsOutput>(h) else { continue };
            let (w, hh) = g.current_mode_info().resolution();
            v.push(("Display", format!("Graphics output {w}x{hh}")));
        }
    }
    // USB
    if let Ok(hs) = boot::find_handles::<UsbIo>() {
        for h in hs {
            let Some(mut u) = shared::<UsbIo>(h) else { continue };
            if let (Ok(d), Ok(i)) = (u.device_descriptor(), u.interface_descriptor()) {
                let what = match (i.interface_class, i.interface_subclass, i.interface_protocol) {
                    (3, 1, 1) => "keyboard",
                    (3, 1, 2) => "mouse",
                    (3, _, _) => "input device (tablet / touch / other)",
                    (8, _, _) => "storage",
                    (9, _, _) => "hub",
                    (0xe0, _, _) => "wireless",
                    _ => "device",
                };
                v.push(("USB", format!("{what}  [{:04x}:{:04x}]  {}", { d.id_vendor }, { d.id_product }, vendor(d.id_vendor))));
            }
        }
    }
    v.push(("Input", "Keyboard (firmware text input)".to_string()));
    let drivers = boot::find_handles::<uefi::proto::driver::ComponentName2>().map(|x| x.len()).unwrap_or(0);
    v.push(("Drivers", format!("{drivers} firmware drivers are running (plus any you load below)")));
    v
}

/// Driver files that are on the drive.
pub fn driver_files(files: impl Fn(&str) -> Vec<(String, bool)>) -> Vec<String> {
    files("\\oskit\\drivers").into_iter().filter(|(n, d)| !d && n.to_lowercase().ends_with(".efi")).map(|x| x.0).collect()
}

/// Loads and starts a UEFI driver image, then lets it attach to devices.
pub fn load_driver(image: &[u8]) -> Result<(), String> {
    let h = boot::load_image(boot::image_handle(), boot::LoadImageSource::FromBuffer { buffer: image, file_path: None }).map_err(|e| format!("The driver could not be loaded ({:?}). Secure Boot or a wrong file type can cause this.", e.status()))?;
    let is_driver = shared_li(h);
    if !is_driver {
        let _ = boot::unload_image(h);
        return Err("That file is a program, not a driver.".to_string());
    }
    boot::start_image(h).map_err(|e| format!("The driver did not start ({:?}).", e.status()))?;
    if let Ok(all) = boot::locate_handle_buffer(boot::SearchType::AllHandles) {
        for x in all.iter() {
            let _ = boot::connect_controller(*x, &[], None, true);
        }
    }
    Ok(())
}

fn shared_li(h: uefi::Handle) -> bool {
    use uefi::proto::loaded_image::LoadedImage;
    // Boot-service and runtime drivers have these code types (3 and 4); applications are 1.
    shared::<LoadedImage>(h).map(|li| matches!(li.code_type().0, 3 | 4 | 5)).unwrap_or(false)
}

/// Looks for a battery in the firmware's SMBIOS table (type 22, "Portable Battery").
/// Firmware cannot tell us the charge level or whether it is charging: that lives behind
/// the laptop's embedded controller, which this boot program cannot read. So this only
/// answers "is there a battery?" and never invents a percentage.
pub fn battery_present() -> bool {
    use uefi::table::cfg::ConfigTableEntry;
    let (addr, len) = uefi::system::with_config_table(|t| {
        for e in t {
            if e.guid == ConfigTableEntry::SMBIOS3_GUID {
                let p = e.address as *const u8;
                // SAFETY: firmware-provided entry point, read within its documented size.
                unsafe {
                    if core::slice::from_raw_parts(p, 5) == b"_SM3_" {
                        let max = core::ptr::read_unaligned(p.add(0x0c) as *const u32) as usize;
                        let a = core::ptr::read_unaligned(p.add(0x10) as *const u64) as usize;
                        return (a, max);
                    }
                }
            }
        }
        for e in t {
            if e.guid == ConfigTableEntry::SMBIOS_GUID {
                let p = e.address as *const u8;
                // SAFETY: as above.
                unsafe {
                    if core::slice::from_raw_parts(p, 4) == b"_SM_" {
                        let l = core::ptr::read_unaligned(p.add(0x16) as *const u16) as usize;
                        let a = core::ptr::read_unaligned(p.add(0x18) as *const u32) as usize;
                        return (a, l);
                    }
                }
            }
        }
        (0, 0)
    });
    if addr == 0 || len == 0 || len > 1 << 20 {
        return false;
    }
    // SAFETY: the table is `len` bytes long per the entry point.
    let t = unsafe { core::slice::from_raw_parts(addr as *const u8, len) };
    let mut i = 0;
    while i + 4 <= t.len() {
        let (ty, l) = (t[i], t[i + 1] as usize);
        if ty == 22 {
            return true;
        }
        if ty == 127 || l < 4 {
            break;
        }
        let mut j = i + l;
        while j + 1 < t.len() && !(t[j] == 0 && t[j + 1] == 0) {
            j += 1;
        }
        i = j + 2;
    }
    false
}
