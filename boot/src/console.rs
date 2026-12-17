//! One console over screen + serial, with keyboard input from either the
//! firmware or our own drivers.
use crate::{hw, screen::Screen};
use core::fmt::{self, Write};
use uefi::proto::console::text::Key;
use uefi::{boot, system};

pub struct Console {
    pub screen: Option<Screen>,
    /// True after `exit_boot_services`.
    pub standalone: bool,
}

impl Console {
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
        self.serial(c);
        if let Some(s) = self.screen.as_mut() {
            s.put(c);
        }
    }

    pub fn read_key(&mut self) -> char {
        loop {
            if self.standalone {
                if let Some(c) = hw::read_key() {
                    return c;
                }
                core::hint::spin_loop();
                continue;
            }
            match system::with_stdin(|i| i.read_key()) {
                Ok(Some(Key::Printable(c))) => match char::from(c) {
                    '\r' => return '\n',
                    c => return c,
                },
                _ => boot::stall(core::time::Duration::from_millis(10)),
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
