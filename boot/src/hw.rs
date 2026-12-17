//! Our own drivers, used once the firmware is gone: serial port and PS/2 keyboard.
#[cfg(target_arch = "x86_64")]
mod imp {
    use core::arch::asm;

    unsafe fn inb(port: u16) -> u8 {
        let v: u8;
        asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack));
        v
    }
    unsafe fn outb(port: u16, v: u8) {
        asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack));
    }

    const COM1: u16 = 0x3f8;
    static mut SHIFT: bool = false;

    pub fn disable_interrupts() {
        // SAFETY: we poll all devices and install no interrupt handlers.
        unsafe { asm!("cli", options(nomem, nostack)) }
    }

    pub fn serial_write(b: u8) {
        // SAFETY: standard PC serial ports; the wait is bounded in case none exists.
        unsafe {
            for _ in 0..100_000 {
                if inb(COM1 + 5) & 0x20 != 0 {
                    break;
                }
            }
            outb(COM1, b);
        }
    }

    pub fn read_key() -> Option<char> {
        const LOW: &[u8] = b"\0\x001234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
        const UP: &[u8] = b"\0\x00!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
        // SAFETY: standard i8042 and COM1 ports.
        unsafe {
            let line = inb(COM1 + 5);
            if line != 0xff && line & 1 != 0 {
                return Some(match inb(COM1) {
                    b'\r' => '\n',
                    127 => '\x08',
                    b => b as char,
                });
            }
            let status = inb(0x64);
            if status == 0xff || status & 1 == 0 {
                return None;
            }
            let code = inb(0x60);
            if status & 0x20 != 0 {
                return None; // mouse data
            }
            match code {
                0x2a | 0x36 => SHIFT = true,
                0xaa | 0xb6 => SHIFT = false,
                0x4e => return Some('+'),
                0x4a => return Some('-'),
                c if (c as usize) < LOW.len() => {
                    let shift = SHIFT;
                    let b = if shift { UP[c as usize] } else { LOW[c as usize] };
                    if b != 0 {
                        return Some(b as char);
                    }
                }
                _ => {}
            }
            None
        }
    }
}

/// Standalone mode is only offered on Intel/AMD PCs; ARM always keeps the firmware.
#[cfg(not(target_arch = "x86_64"))]
mod imp {
    pub fn disable_interrupts() {}
    pub fn serial_write(_: u8) {}
    pub fn read_key() -> Option<char> {
        None
    }
}

pub use imp::*;
