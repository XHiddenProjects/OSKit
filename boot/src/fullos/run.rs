//! Running programs from the file manager: UEFI programs (.efi, or a .exe that is really one) and scripts.
use super::*;

/// How a file can be run, if at all.
pub enum Runnable {
    Efi,
    Script,
    WrongSystem(&'static str),
}

pub fn kind_of(name: &str, data: &[u8]) -> Option<Runnable> {
    let n = name.to_lowercase();
    // Windows PE files: the "subsystem" field says whether it is a UEFI program (10 to 13) or a Windows one.
    if data.len() > 0x40 && &data[..2] == b"MZ" {
        let pe = u32::from_le_bytes(data[0x3c..0x40].try_into().ok()?) as usize;
        if data.len() > pe + 0x5c && &data[pe..pe + 4] == b"PE\0\0" {
            let sub = u16::from_le_bytes([data[pe + 0x5c], data[pe + 0x5d]]);
            return Some(if (10..=13).contains(&sub) { Runnable::Efi } else { Runnable::WrongSystem("This is a Windows program. Windows programs need Windows: this system runs UEFI programs (.efi) and scripts. No Windows compatibility layer is included.") });
        }
    }
    if data.starts_with(b"\x7fELF") {
        return Some(Runnable::WrongSystem("This is a Linux program. It needs Linux: this system runs UEFI programs (.efi) and scripts. No Linux compatibility layer is included."));
    }
    if data.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) || data.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return Some(Runnable::WrongSystem("This is a macOS program. It needs macOS: this system runs UEFI programs (.efi) and scripts."));
    }
    if n.ends_with(".efi") {
        return Some(Runnable::Efi);
    }
    if [".sh", ".bat", ".cmd", ".osk", ".run"].iter().any(|e| n.ends_with(e)) {
        return Some(Runnable::Script);
    }
    None
}

pub fn run_efi(ui: &mut Ui, name: &str, data: &[u8]) {
    if !ask(ui, "Run program", &format!("Run {name}? A program runs with full control of the computer and can change or erase anything on it. Run only files you trust."), "Run") {
        return;
    }
    let h = match boot::load_image(boot::image_handle(), boot::LoadImageSource::FromBuffer { buffer: data, file_path: None }) {
        Ok(h) => h,
        Err(e) => {
            notice(ui, "Run program", &format!("It could not be loaded ({:?}). With Secure Boot on, only signed programs can run.", e.status()));
            return;
        }
    };
    ui.out.log(&format!("OSKIT_RUN_EFI {name}"));
    if let Some(s) = ui.out.screen.as_mut() {
        s.direct();
    }
    ui.out.clear();
    let r = boot::start_image(h);
    if let Some(s) = ui.out.screen.as_mut() {
        s.use_back_buffer();
    }
    let msg = match r {
        Ok(()) => format!("{name} finished."),
        Err(e) => format!("{name} stopped with {:?}.", e.status()),
    };
    notice(ui, "Run program", &msg);
}

pub fn run_script(ui: &mut Ui, name: &str, text: &str) {
    if let Some(s) = ui.out.screen.as_mut() {
        s.direct();
    }
    ui.out.clear();
    ui.out.log(&format!("OSKIT_RUN_SCRIPT {name}"));
    let _ = writeln!(ui.out, "Running {name}\n");
    let mut lines = 0;
    for l in text.lines() {
        let l = l.trim();
        let low = l.to_lowercase();
        if l.is_empty() || l.starts_with('#') || low.starts_with("rem ") || low.starts_with("@echo") || low.starts_with("#!") || low.starts_with("::") {
            continue;
        }
        lines += 1;
        if lines > 500 {
            let _ = writeln!(ui.out, "Stopped after 500 lines.");
            break;
        }
        let l = l.trim_start_matches('@');
        let _ = writeln!(ui.out, "> {l}");
        shell::run_line(ui.out, ui.cfg, ui.m, l);
    }
    let _ = writeln!(ui.out, "\nDone. Press a key.");
    let _ = ui.out.read_key();
    if let Some(s) = ui.out.screen.as_mut() {
        s.use_back_buffer();
    }
}
