//! Mouse and touch input from the firmware (SimplePointer for mice, AbsolutePointer for
//! touch screens and tablets). Gives positions in screen pixels and button presses.
use alloc::vec::Vec;
use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::proto::console::pointer::{AbsolutePointer, Pointer};
use uefi::proto::usb::io::UsbIo;

/// A USB mouse or tablet read directly (for firmware that has no pointer driver of its own).
struct Hid {
    io: ScopedProtocol<UsbIo>,
    ep: u8,
    tablet: bool,
}

pub enum Ev {
    Move(usize, usize),
    Down(usize, usize),
    Right,
    Wheel(i32),
}

pub struct Pointers {
    rel: Vec<ScopedProtocol<Pointer>>,
    abs: Vec<ScopedProtocol<AbsolutePointer>>,
    hid: Vec<Hid>,
    pub x: usize,
    pub y: usize,
    w: usize,
    h: usize,
    left: bool,
    right: bool,
    /// True once any pointer has been seen moving, so the arrow is only drawn for people who use one.
    pub seen: bool,
    pub nones: u32,
    pub errs: u32,
    pub somes: u32,
    pub rnones: u32,
    pub rerrs: u32,
    pub rsomes: u32,
}

fn open<P: uefi::proto::ProtocolPointer + ?Sized>(h: uefi::Handle) -> Option<ScopedProtocol<P>> {
    // SAFETY: shared access to a pointer device; only read through it by this program.
    unsafe { boot::open_protocol::<P>(OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None }, OpenProtocolAttributes::GetProtocol).ok() }
}

impl Pointers {
    pub fn new(w: usize, h: usize) -> Pointers {
        // Firmware only starts drivers for the devices it needs to boot. Start the rest (USB mice and
        // touch screens) too, then look for pointers.
        if let Ok(all) = boot::locate_handle_buffer(boot::SearchType::AllHandles) {
            for h in all.iter() {
                let _ = boot::connect_controller(*h, &[], None, true);
            }
        }
        boot::stall(core::time::Duration::from_millis(1500));
        let mut p = Pointers { rel: Vec::new(), abs: Vec::new(), hid: Vec::new(), x: w / 2, y: h / 2, w, h, left: false, right: false, seen: false, nones: 0, errs: 0, somes: 0, rnones: 0, rerrs: 0, rsomes: 0 };
        if let Ok(hs) = boot::find_handles::<Pointer>() {
            for h in hs {
                if let Some(mut d) = open::<Pointer>(h) {
                    let _ = d.reset(false);
                    p.rel.push(d);
                }
            }
        }
        if let Ok(hs) = boot::find_handles::<AbsolutePointer>() {
            for h in hs {
                if let Some(mut d) = open::<AbsolutePointer>(h) {
                    let _ = d.reset(false);
                    p.abs.push(d);
                }
            }
        }
        if let Ok(hs) = boot::find_handles::<UsbIo>() {
            for h in hs {
                let Some(mut io) = open::<UsbIo>(h) else { continue };
                let Ok(i) = io.interface_descriptor() else { continue };
                if i.interface_class != 3 {
                    continue;
                }
                let mut ep = 0u8;
                for n in 0..i.num_endpoints.min(8) {
                    if let Ok(e) = io.endpoint_descriptor(n) {
                        if e.attributes & 3 == 3 && e.endpoint_address & 0x80 != 0 {
                            ep = e.endpoint_address & 0x0f;
                            break;
                        }
                    }
                }
                if ep == 0 {
                    continue;
                }
                let boot_mouse = i.interface_subclass == 1 && i.interface_protocol == 2;
                // Boot mice are switched to the simple 3-byte report. Other pointing devices (tablets, touch
                // screens) are read with the common 6-byte layout (buttons, x, y, wheel; 0..32767).
                if boot_mouse {
                    use uefi::proto::usb::io::ControlTransfer;
                    let _ = io.control_transfer(0x21, 0x0b, 0, i.interface_number as u16, ControlTransfer::None, 500);
                    p.hid.push(Hid { io, ep, tablet: false });
                } else if i.interface_protocol == 0 {
                    p.hid.push(Hid { io, ep, tablet: true });
                }
            }
        }
        p
    }

    pub fn describe(&self) -> alloc::string::String {
        let usb = boot::find_handles::<uefi::proto::usb::io::UsbIo>().map(|v| v.len()).unwrap_or(0);
        let mut t = alloc::format!("rel={} abs={} hid={} usbio={usb}", self.rel.len(), self.abs.len(), self.hid.len());
        for d in &self.abs {
            let m = d.mode();
            t += &alloc::format!(" [abs max {}x{} attr {:?}]", m.absolute_max_x, m.absolute_max_y, m.attributes);
        }
        t
    }

    pub fn count(&self) -> usize {
        self.rel.len() + self.abs.len() + self.hid.len()
    }

    /// The next thing that happened, if anything.
    pub fn poll(&mut self) -> Option<Ev> {
        for d in self.rel.iter_mut() {
            let r = d.read_state();
            match &r {
                Ok(None) => self.rnones += 1,
                Err(_) => self.rerrs += 1,
                Ok(Some(_)) => self.rsomes += 1,
            }
            if let Ok(Some(st)) = r {
                let res = d.mode().resolution_x.max(1) as i64;
                // Firmware reports counts; scale a little so the whole screen is reachable.
                let k = if res > 8 { 1 } else { 2 };
                let nx = (self.x as i64 + st.relative_movement_x as i64 * k).clamp(0, self.w as i64 - 1) as usize;
                let ny = (self.y as i64 + st.relative_movement_y as i64 * k).clamp(0, self.h as i64 - 1) as usize;
                let moved = nx != self.x || ny != self.y;
                self.x = nx;
                self.y = ny;
                let (l, r) = (bool::from(st.left_button), bool::from(st.right_button));
                let (dl, dr) = (l && !self.left, r && !self.right);
                self.left = l;
                self.right = r;
                self.seen = true;
                if dl {
                    return Some(Ev::Down(self.x, self.y));
                }
                if dr {
                    return Some(Ev::Right);
                }
                if st.relative_movement_z != 0 {
                    return Some(Ev::Wheel(st.relative_movement_z.signum()));
                }
                if moved {
                    return Some(Ev::Move(self.x, self.y));
                }
            }
        }
        for d in self.abs.iter_mut() {
            let r = d.read_state();
            match &r {
                Ok(None) => self.nones += 1,
                Err(_) => self.errs += 1,
                Ok(Some(_)) => self.somes += 1,
            }
            if let Ok(Some(st)) = r {
                let m = *d.mode();
                let spanx = m.absolute_max_x.saturating_sub(m.absolute_min_x).max(1);
                let spany = m.absolute_max_y.saturating_sub(m.absolute_min_y).max(1);
                let nx = ((st.current_x.saturating_sub(m.absolute_min_x)) * self.w as u64 / spanx) as usize;
                let ny = ((st.current_y.saturating_sub(m.absolute_min_y)) * self.h as u64 / spany) as usize;
                let moved = nx != self.x || ny != self.y;
                self.x = nx.min(self.w - 1);
                self.y = ny.min(self.h - 1);
                let down = st.active_buttons & 1 != 0;
                let dl = down && !self.left;
                self.left = down;
                self.seen = true;
                if dl {
                    return Some(Ev::Down(self.x, self.y));
                }
                if st.active_buttons & 2 != 0 && !self.right {
                    self.right = true;
                    return Some(Ev::Right);
                }
                if st.active_buttons & 2 == 0 {
                    self.right = false;
                }
                if moved {
                    return Some(Ev::Move(self.x, self.y));
                }
            }
        }
        for k in 0..self.hid.len() {
            let mut buf = [0u8; 8];
            let (ep, tablet) = (self.hid[k].ep, self.hid[k].tablet);
            let Ok(n) = self.hid[k].io.sync_interrupt_receive(ep, &mut buf, 1) else { continue };
            if n < 3 {
                continue;
            }
            self.seen = true;
            let l = buf[0] & 1 != 0;
            let (mut moved, mut wheel) = (false, 0i32);
            if tablet && n >= 5 {
                let x = u16::from_le_bytes([buf[1], buf[2]]) as usize;
                let y = u16::from_le_bytes([buf[3], buf[4]]) as usize;
                let (nx, ny) = ((x * self.w / 32768).min(self.w - 1), (y * self.h / 32768).min(self.h - 1));
                moved = nx != self.x || ny != self.y;
                self.x = nx;
                self.y = ny;
                if n >= 6 {
                    wheel = (buf[5] as i8) as i32;
                }
            } else if !tablet {
                self.x = (self.x as i64 + (buf[1] as i8) as i64 * 2).clamp(0, self.w as i64 - 1) as usize;
                self.y = (self.y as i64 + (buf[2] as i8) as i64 * 2).clamp(0, self.h as i64 - 1) as usize;
                moved = buf[1] != 0 || buf[2] != 0;
                if n >= 4 {
                    wheel = (buf[3] as i8) as i32;
                }
            }
            let dl = l && !self.left;
            self.left = l;
            let dr = buf[0] & 2 != 0 && !self.right;
            self.right = buf[0] & 2 != 0;
            if dl {
                return Some(Ev::Down(self.x, self.y));
            }
            if dr {
                return Some(Ev::Right);
            }
            if wheel != 0 {
                return Some(Ev::Wheel(-wheel.signum()));
            }
            if moved {
                return Some(Ev::Move(self.x, self.y));
            }
        }
        None
    }
}
