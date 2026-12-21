//! One console over screen + serial, with keyboard input from either the
//! firmware or our own drivers.
use crate::{hw, screen::Screen};
use core::fmt::{self, Write};
use uefi::proto::console::text::Key;
use uefi::{boot, system};

pub const CLIP: usize = 1024;

pub struct Console {
    pub screen: Option<Screen>,
    /// True after `exit_boot_services`.
    pub standalone: bool,
    clip: [u8; CLIP],
    clip_len: usize,
    last: [u8; CLIP],
    last_len: usize,
    capture: bool,
    muted: bool,
}

impl Console {
    pub const fn new() -> Console {
        Console { screen: None, standalone: false, clip: [0; CLIP], clip_len: 0, last: [0; CLIP], last_len: 0, capture: false, muted: false }
    }

    /// Puts plain text on the clipboard (printable characters only, newlines become spaces).
    pub fn copy(&mut self, text: &[u8]) {
        self.clip_len = 0;
        for &b in text.iter().take(CLIP) {
            self.clip[self.clip_len] = if (b' '..=b'~').contains(&b) { b } else if b == b'\n' { b' ' } else { continue };
            self.clip_len += 1;
        }
    }

    pub fn clipboard(&self) -> &[u8] {
        &self.clip[..self.clip_len]
    }

    /// Starts remembering what is printed, so `copy` can copy the last output.
    pub fn begin_capture(&mut self) {
        self.last_len = 0;
        self.capture = true;
    }

    pub fn end_capture(&mut self) {
        self.capture = false;
    }

    /// While muted, output is only captured, not shown (used for `> file`).
    pub fn mute(&mut self, on: bool) {
        self.muted = on;
    }

    pub fn captured(&self) -> &[u8] {
        &self.last[..self.last_len]
    }

    pub fn copy_last_output(&mut self) {
        let (buf, len) = (self.last, self.last_len);
        self.copy(&buf[..len]);
    }

    pub fn clear(&mut self) {
        if let Some(s) = self.screen.as_mut() {
            s.clear();
        }
    }

    /// Mirrors output to the serial line once we own the hardware.
    fn serial(&mut self, c: char) {
        if self.standalone {
            if c == '\n' {
                hw::serial_write(b'\r');
            }
            hw::serial_write(if c.is_ascii() { c as u8 } else { b'?' });
        }
    }

    /// A line for the builder app's log. Call it before drawing: under firmware
    /// it also appears on screen.
    pub fn log(&mut self, text: &str) {
        if self.standalone {
            text.chars().chain("\n".chars()).for_each(|c| self.serial(c));
        } else {
            system::with_stdout(|o| {
                let _ = writeln!(o, "{text}");
            });
        }
    }

    pub fn put(&mut self, c: char) {
        if self.capture && self.last_len < CLIP && (c.is_ascii() && (c >= ' ' || c == '\n')) {
            self.last[self.last_len] = c as u8;
            self.last_len += 1;
        }
        if self.muted {
            return;
        }
        self.serial(c);
        if let Some(s) = self.screen.as_mut() {
            s.put(c);
        }
    }

    /// One key if one is waiting.
    pub fn poll_key(&mut self) -> Option<char> {
        if let Some(s) = self.screen.as_mut() {
            s.flush();
        }
        if self.standalone {
            return hw::read_key();
        }
        match system::with_stdin(|i| i.read_key()) {
            Ok(Some(Key::Printable(c))) => Some(match char::from(c) {
                '\r' => '\n',
                c => c,
            }),
            Ok(Some(Key::Special(uefi::proto::console::text::ScanCode::UP))) => Some('\x10'),
            Ok(Some(Key::Special(uefi::proto::console::text::ScanCode::DOWN))) => Some('\x0e'),
            _ => None,
        }
    }

    fn cursor(&mut self, on: bool) {
        if let Some(s) = self.screen.as_mut() {
            s.cursor(on);
        }
    }

    /// Waits for a key while blinking the cursor.
    pub fn read_key(&mut self) -> char {
        let (mut on, mut us, mut last) = (true, 0u32, hw::timer());
        self.cursor(true);
        loop {
            if let Some(c) = self.poll_key() {
                self.cursor(false);
                return c;
            }
            if self.standalone {
                let now = hw::timer();
                us = us.saturating_add(u32::from(last.wrapping_sub(now)) * 1000 / 1193);
                last = now;
                core::hint::spin_loop();
            } else {
                boot::stall(core::time::Duration::from_millis(10));
                us += 10_000;
            }
            if us >= 530_000 {
                us = 0;
                on = !on;
                self.cursor(on);
            }
        }
    }
}

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        s.chars().for_each(|c| self.put(c));
        Ok(())
    }
}
