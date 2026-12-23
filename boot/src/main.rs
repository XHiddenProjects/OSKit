//! OSKit boot program: shows the boot screen, then either starts Linux or
//! runs the OSKit kernel.
#![no_std]
#![no_main]
extern crate alloc;

mod config;
mod desktop;
mod devices;
mod fullos;
mod console;
mod hw;
mod linux;
mod menu;
mod pointer;
mod screen;
mod script;
mod security;
mod shell;
mod splash;
mod state;

use alloc::vec::Vec;
use config::Config;
use console::Console;
use uefi::fs::FileSystem;
use uefi::mem::memory_map::{MemoryMap, MemoryType};
use uefi::prelude::*;
use uefi::{boot, system, CString16};

fn read_file(name: &str) -> Option<Vec<u8>> {
    let fs = boot::get_image_file_system(boot::image_handle()).ok()?;
    let name = CString16::try_from(name).ok()?;
    FileSystem::new(fs).read(name.as_ref()).ok()
}

fn usable(map: &impl MemoryMap) -> u64 {
    map.entries()
        .filter(|d| {
            matches!(
                d.ty,
                MemoryType::CONVENTIONAL
                    | MemoryType::BOOT_SERVICES_CODE
                    | MemoryType::BOOT_SERVICES_DATA
                    | MemoryType::LOADER_CODE
                    | MemoryType::LOADER_DATA
            )
        })
        .map(|d| d.page_count * 4096)
        .sum::<u64>()
        >> 20
}

#[entry]
fn main() -> Status {
    // The firmware would otherwise reboot the machine after five minutes.
    let _ = boot::set_watchdog_timer(0, 0x10000, None);

    let mut out = Console::new();
    let Some(cfg) = read_file("\\oskit\\config.txt").map(|b| Config::parse(&b)) else {
        out.log("OSKIT_ERROR config.txt is missing");
        boot::stall(core::time::Duration::from_secs(10));
        return Status::NOT_FOUND;
    };
    let linux = cfg.str("mode", "kernel") == "linux";
    out.log("OSKIT_BOOT");

    out.screen = screen::Screen::open();
    if let Some(s) = out.screen.as_mut() {
        splash::show(s, &cfg, read_file("\\oskit\\logo.raw"));
    }

    // The boot menu comes after the boot screen.
    let chosen = menu::choose(&mut out, &cfg);

    if linux {
        if let Err(e) = linux::boot_linux(cfg.str("cmdline", ""), chosen) {
            out.log("OSKIT_ERROR could not start Linux (is Secure Boot turned off?)");
            out.log(alloc::format!("{:?}", e.status()).as_str());
            boot::stall(core::time::Duration::from_secs(30));
            return e.status();
        }
        return Status::SUCCESS;
    }

    let want_standalone = cfg!(target_arch = "x86_64") && cfg.str("hardware", "compatible") == "standalone";
    out.log("OSKIT_READY");
    if let Some(s) = out.screen.as_mut() {
        s.fg = cfg.color("fg", 0xffffff);
        s.bg = cfg.color("bg", 0x101828);
        s.scale = cfg.num("text_scale", 1).clamp(1, 3) as usize;
        s.clear();
    }

    let usable_mib = if want_standalone {
        // SAFETY: from here on only our own drivers and runtime services are used;
        // nothing allocates, and no protocol handle is still open.
        let map = unsafe { boot::exit_boot_services(None) };
        hw::disable_interrupts();
        out.standalone = true;
        let total = usable(&map);
        core::mem::forget(map);
        out.log("OSKIT_STANDALONE");
        total
    } else {
        boot::memory_map(MemoryType::LOADER_DATA).map(|m| usable(&m)).unwrap_or(0)
    };

    if cfg.num("sec_login", 0) == 1 {
        security::require(&mut out, &cfg);
        out.clear();
    }
    if cfg.num("custom", 0) == 1 && !out.standalone {
        match read_file("\\oskit\\custom.efi") {
            Some(image) => {
                out.log("OSKIT_CUSTOM_START");
                // Opening the screen exclusively switched the firmware's text console off;
                // give it back so the program's text appears.
                if let Ok(h) = boot::get_handle_for_protocol::<uefi::proto::console::gop::GraphicsOutput>() {
                    let _ = boot::connect_controller(h, &[], None, true);
                }
                // Give the program a clean firmware console to write to.
                system::with_stdout(|o| {
                    let _ = o.set_color(uefi::proto::console::text::Color::White, uefi::proto::console::text::Color::Black);
                    let _ = o.clear();
                    let _ = o.enable_cursor(true);
                });
                if let Err(e) = linux::start_custom(&image, chosen) {
                    out.log(alloc::format!("OSKIT_CUSTOM_ERROR {:?}", e.status()).as_str());
                }
                // The program may have used the console; start from a clean screen.
                out.log("OSKIT_CUSTOM_RETURNED");
                out.clear();
            }
            None => out.log("OSKIT_CUSTOM_ERROR custom.efi is missing"),
        }
    }
    let machine = shell::Machine { usable_mib };
    if cfg.num("os_full", 0) == 1 || cfg.num("desktop", 0) == 1 {
        out.log(if out.screen.is_some() { "OSKIT_HAS_SCREEN" } else { "OSKIT_NO_SCREEN" });
        if out.screen.is_none() {
            out.log(&alloc::format!("OSKIT_SCREEN_WHY {}", screen::Screen::why()));
        }
    }
    if cfg.num("os_full", 0) == 1 && !out.standalone && out.screen.is_some() {
        fullos::run(&mut out, &cfg, &machine, chosen);
        out.clear();
    } else if cfg.num("desktop", 0) == 1 && !out.standalone && out.screen.is_some() {
        desktop::run(&mut out, &cfg, &machine, chosen);
    }
    shell::run(&mut out, &cfg, &machine, chosen)
}
