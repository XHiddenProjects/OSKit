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

    unsafe fn outl(port: u16, v: u32) {
        asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack));
    }
    unsafe fn inl(port: u16) -> u32 {
        let v: u32;
        asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack));
        v
    }

    /// Reads a 32-bit value from a PCI device's configuration space.
    pub fn pci_read(bus: u8, dev: u8, func: u8, offset: u8) -> u32 {
        let addr = 0x8000_0000u32 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (offset & 0xfc) as u32;
        // SAFETY: the standard PCI configuration ports.
        unsafe {
            outl(0xcf8, addr);
            inl(0xcfc)
        }
    }
    pub const HAS_PCI: bool = true;

    const COM1: u16 = 0x3f8;
    static mut EXT: bool = false;
    static mut SHIFT: bool = false;
    static mut CTRL: bool = false;

    /// The timer chip's down-counter (about 1.19 million ticks per second, wraps every 55 ms).
    pub fn timer() -> u16 {
        // SAFETY: reading the PIT counter has no side effects.
        unsafe {
            outb(0x43, 0);
            let lo = inb(0x40) as u16;
            lo | (inb(0x40) as u16) << 8
        }
    }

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
            let ext = EXT;
            EXT = code == 0xe0;
            if code == 0xe0 {
                return None;
            }
            if ext {
                return match code {
                    0x48 => Some('\x10'), // up
                    0x50 => Some('\x0e'), // down
                    0x1d => {
                        CTRL = true;
                        None
                    }
                    0x9d => {
                        CTRL = false;
                        None
                    }
                    _ => None,
                };
            }
            match code {
                0x2a | 0x36 => SHIFT = true,
                0xaa | 0xb6 => SHIFT = false,
                0x1d => CTRL = true,
                0x9d => CTRL = false,
                0x4e => return Some('+'),
                0x4a => return Some('-'),
                c if (c as usize) < LOW.len() => {
                    let shift = SHIFT;
                    let b = if shift { UP[c as usize] } else { LOW[c as usize] };
                    if b != 0 {
                        if CTRL && b.is_ascii_alphabetic() {
                            return Some((b.to_ascii_lowercase() & 0x1f) as char);
                        }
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
    pub fn pci_read(_: u8, _: u8, _: u8, _: u8) -> u32 {
        0xffff_ffff
    }
    pub const HAS_PCI: bool = false;
    pub fn serial_write(_: u8) {}
    pub fn timer() -> u16 {
        0
    }
    pub fn read_key() -> Option<char> {
        None
    }
}

pub use imp::*;
