//! OSKit: build your own operating system, test it in a virtual machine, put it on a USB stick.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod theme;
mod ui;

use oskit_core::{image_builder, usb, Recipe};
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Command-line helpers: used by the app itself (to write USB sticks with administrator
    // rights) and handy for automation.
    match args.first().map(String::as_str) {
        Some("write-usb") if args.len() == 3 || args.len() == 4 => {
            let log = args.get(3).map(PathBuf::from);
            let r = usb::write_device(&PathBuf::from(&args[1]), &args[2], log.as_deref());
            if let Err(e) = r {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
            return Ok(());
        }
        Some("install-tools") | Some("remove-tools") => {
            // Used by the Windows setup program and by people who prefer a terminal.
            let Some(m) = oskit_core::tools::manager() else {
                eprintln!("No package manager (winget, Homebrew, apt, dnf, pacman or zypper) was found.");
                std::process::exit(1);
            };
            if args.first().map(String::as_str) == Some("install-tools") {
                let r = oskit_core::tools::install(&oskit_core::tools::Tool::ALL, m, &|s| println!("{s}"));
                if let Err(e) = r {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            } else {
                let failed = oskit_core::tools::remove_recorded(m, &|s| println!("{s}"));
                for f in &failed {
                    eprintln!("Could not remove {f}");
                }
                if !failed.is_empty() {
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        Some("build") if args.len() == 3 || args.len() == 4 => {
            let r = Recipe::import(&PathBuf::from(&args[1])).and_then(|r| image_builder::build_with(&r, &PathBuf::from(&args[2]), &|s| println!("{s}"), args.get(3).map(String::as_str) == Some("--trust-code")));
            if let Err(e) = r {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
            return Ok(());
        }
        _ => {}
    }
    // The same picture as the app icon on disk; shown in the title bar, taskbar and dock.
    let icon = image::load_from_memory(include_bytes!("../../packaging/icons/oskit-256.png"))
        .ok()
        .map(|i| i.to_rgba8())
        .map(|i| egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1100.0, 720.0]).with_min_inner_size([800.0, 560.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native("OSKit", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))))
}
