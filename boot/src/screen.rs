//! Framebuffer text console. Uses only the raw framebuffer, so it keeps working
//! after the firmware has been shut down.
use noto_sans_mono_bitmap::{get_raster, get_raster_width, FontWeight, RasterHeight};
use uefi::boot;
use uefi::proto::console::gop::{GraphicsOutput, PixelFormat};

const CH: usize = 16;
pub const CW: usize = get_raster_width(FontWeight::Regular, RasterHeight::Size16);
pub const LINE: usize = CH + 2;
const MARGIN: usize = 16;

pub struct Screen {
    fb: *mut u32,
    /// Firmware that only offers block transfers (no direct memory): the picture is sent with `present`.
    gop: Option<uefi::boot::ScopedProtocol<GraphicsOutput>>,
    dirty: bool,
    /// Where to draw the mouse arrow (None = hidden).
    pub pointer: Option<(usize, usize)>,
    /// Off-screen copy used by the full desktop so redraws do not flicker (empty = draw directly).
    back: alloc::vec::Vec<u32>,
    pub w: usize,
    pub h: usize,
    stride: usize,
    bgr: bool,
    pub fg: u32,
    pub bg: u32,
    /// Size of console text: 1 = normal.
    pub scale: usize,
    x: usize,
    y: usize,
}

impl Screen {
    /// `None` when the machine has no linear framebuffer; serial still works then.
    /// Why `open` gives nothing (for the log).
    pub fn why() -> alloc::string::String {
        use alloc::format;
        let Ok(hs) = boot::find_handles::<GraphicsOutput>() else { return "no graphics handles".into() };
        let mut t = format!("{} handles", hs.len());
        for h in hs {
            match boot::open_protocol_exclusive::<GraphicsOutput>(h) {
                Ok(g) => t.push_str(&format!(" [exclusive ok {:?} {:?}]", g.current_mode_info().pixel_format(), g.current_mode_info().resolution())),
                Err(e) => t.push_str(&format!(" [exclusive failed {:?}]", e.status())),
            }
        }
        t
    }

    pub fn open() -> Option<Screen> {
        // Prefer an exclusive open. Some firmware (ARM64) keeps its own console open on the
        // video card, so fall back to sharing it.
        let handles = boot::find_handles::<GraphicsOutput>().ok()?;
        let mut gop = None;
        for h in handles.iter().copied() {
            if let Ok(g) = boot::open_protocol_exclusive::<GraphicsOutput>(h) {
                gop = Some(g);
                break;
            }
        }
        if gop.is_none() {
            for h in handles.iter().copied() {
                // SAFETY: the protocol stays installed while OSKit runs; only this program draws.
                let g = unsafe { boot::open_protocol::<GraphicsOutput>(boot::OpenProtocolParams { handle: h, agent: boot::image_handle(), controller: None }, boot::OpenProtocolAttributes::GetProtocol) };
                if let Ok(g) = g {
                    gop = Some(g);
                    break;
                }
            }
        }
        let mut gop = gop?;
        let info = gop.current_mode_info();
        let (w, h) = info.resolution();
        if info.pixel_format() == PixelFormat::BltOnly {
            let mut s = Screen { fb: core::ptr::null_mut(), gop: Some(gop), dirty: true, pointer: None, back: alloc::vec![0; w * h], w, h, stride: w, bgr: true, fg: 0xffffff, bg: 0, scale: 1, x: 0, y: 0 };
            s.dirty = true;
            return Some(s);
        }
        let bgr = match info.pixel_format() {
            PixelFormat::Bgr => true,
            PixelFormat::Rgb => false,
            _ => return None,
        };
        let fb = gop.frame_buffer().as_mut_ptr().cast::<u32>();
        Some(Screen { fb, gop: None, dirty: false, pointer: None, back: alloc::vec::Vec::new(), w, h, stride: info.stride(), bgr, fg: 0xffffff, bg: 0, scale: 1, x: 0, y: 0 })
    }

    fn native(&self, rgb: u32) -> u32 {
        if self.bgr {
            rgb
        } else {
            (rgb & 0x00ff00) | (rgb >> 16 & 0xff) | (rgb & 0xff) << 16
        }
    }

    /// Draw into memory first; call `present` to show it. Not available after boot services end.
    pub fn use_back_buffer(&mut self) {
        if self.back.is_empty() {
            self.back = alloc::vec![0; self.stride * self.h];
        }
    }

    /// Back to drawing straight onto the screen (needed for text consoles and standalone mode).
    pub fn direct(&mut self) {
        if self.gop.is_none() {
            self.back = alloc::vec::Vec::new();
        }
    }

    /// Copies a ready-made picture (0xRRGGBB values, `self.w * self.h` of them) into the back buffer.
    pub fn blit(&mut self, rgb: &[u32]) {
        if self.back.is_empty() || rgb.len() < self.w * self.h {
            return;
        }
        for y in 0..self.h {
            for x in 0..self.w {
                let v = self.native(rgb[y * self.w + x]);
                self.back[y * self.stride + x] = v;
            }
        }
    }

    /// Fills the screen with a picture (width and height as 2 bytes each, then RGB), scaled to cover it.
    pub fn cover(&mut self, raw: &[u8]) {
        if raw.len() < 4 {
            return;
        }
        let (iw, ih) = (u16::from_le_bytes([raw[0], raw[1]]) as usize, u16::from_le_bytes([raw[2], raw[3]]) as usize);
        if iw == 0 || ih == 0 || raw.len() < 4 + iw * ih * 3 {
            return;
        }
        let scale = (self.w * 1024 / iw).max(self.h * 1024 / ih).max(1);
        let (ox, oy) = ((iw * scale / 1024).saturating_sub(self.w) / 2, (ih * scale / 1024).saturating_sub(self.h) / 2);
        let xs: alloc::vec::Vec<usize> = (0..self.w).map(|x| ((x + ox) * 1024 / scale).min(iw - 1)).collect();
        for y in 0..self.h {
            let sy = ((y + oy) * 1024 / scale).min(ih - 1);
            for x in 0..self.w {
                let sx = xs[x];
                let i = 4 + (sy * iw + sx) * 3;
                self.pixel(x, y, (raw[i] as u32) << 16 | (raw[i + 1] as u32) << 8 | raw[i + 2] as u32);
            }
        }
    }

    /// Sends pending drawing to the screen when the firmware needs that (cheap otherwise).
    pub fn flush(&mut self) {
        if self.gop.is_some() && self.dirty {
            self.present();
        }
    }

    /// Draws an arrow into the back buffer, remembering what was under it.
    fn arrow_on(&mut self) -> alloc::vec::Vec<(usize, u32)> {
        let mut saved = alloc::vec::Vec::new();
        let Some((cx, cy)) = self.pointer else { return saved };
        for row in 0..20usize {
            let width = if row < 14 { row / 2 + 2 } else { 12usize.saturating_sub(row - 12) };
            for col in 0..width.min(13) {
                let (x, y) = (cx + col, cy + row);
                if x >= self.w || y >= self.h {
                    continue;
                }
                let i = y * self.stride + x;
                saved.push((i, self.back[i]));
                let edge = col == 0 || col + 1 == width.min(13) || row == 0 || row == 19;
                self.back[i] = if edge { 0x000000 } else { 0xffffff };
            }
        }
        saved
    }

    pub fn present(&mut self) {
        if self.back.is_empty() {
            return;
        }
        let saved = self.arrow_on();
        self.present_raw();
        for (i, c) in saved {
            self.back[i] = c;
        }
    }

    fn present_raw(&mut self) {
        self.dirty = false;
        if let Some(gop) = self.gop.as_mut() {
            // SAFETY: a BltPixel is four bytes (blue, green, red, reserved), the layout of our 0x00RRGGBB values.
            let px = unsafe { core::slice::from_raw_parts(self.back.as_ptr().cast::<uefi::proto::console::gop::BltPixel>(), self.back.len()) };
            let _ = gop.blt(uefi::proto::console::gop::BltOp::BufferToVideo { buffer: px, src: uefi::proto::console::gop::BltRegion::Full, dest: (0, 0), dims: (self.w, self.h) });
            return;
        }
        for y in 0..self.h {
            // SAFETY: rows are inside the framebuffer the mode describes.
            unsafe {
                core::ptr::copy_nonoverlapping(self.back.as_ptr().add(y * self.stride), self.fb.add(y * self.stride), self.w);
            }
        }
    }

    /// A pixel drawn straight onto the screen even while a back buffer is in use.
    pub fn pixel(&mut self, x: usize, y: usize, rgb: u32) {
        if x < self.w && y < self.h {
            let v = self.native(rgb);
            if !self.back.is_empty() {
                self.back[y * self.stride + x] = v;
                self.dirty = true;
                return;
            }
            // SAFETY: bounds checked against the mode the framebuffer was opened with.
            unsafe { self.fb.add(y * self.stride + x).write_volatile(v) }
        }
    }

    pub fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: u32) {
        if !self.back.is_empty() {
            self.dirty = true;
            let v = self.native(rgb);
            for yy in y..(y + h).min(self.h) {
                let row = yy * self.stride;
                for xx in x..(x + w).min(self.w) {
                    self.back[row + xx] = v;
                }
            }
            return;
        }
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                self.pixel(xx, yy, rgb);
            }
        }
    }

    /// A filled rectangle with rounded corners (radius in pixels).
    pub fn round_rect(&mut self, x: usize, y: usize, w: usize, h: usize, r: usize, rgb: u32) {
        let r = r.min(w / 2).min(h / 2);
        for row in 0..h {
            let from_edge = row.min(h - 1 - row);
            let inset = if from_edge >= r {
                0
            } else {
                // Width of the corner circle at this row, to half a pixel.
                let d = 2 * (r - from_edge) - 1;
                let sq = 4 * r * r - d * d;
                let mut root = 0;
                while (root + 1) * (root + 1) <= sq {
                    root += 1;
                }
                r - (root + 1) / 2
            };
            self.rect(x + inset, y + row, w.saturating_sub(2 * inset), 1, rgb);
        }
    }

    pub fn clear(&mut self) {
        self.rect(0, 0, self.w, self.h, self.bg);
        self.x = 0;
        self.y = 0;
    }

    fn glyph(&mut self, c: char, x: usize, y: usize, scale: usize, color: u32) {
        let Some(r) = get_raster(c, FontWeight::Regular, RasterHeight::Size16)
            .or_else(|| get_raster('?', FontWeight::Regular, RasterHeight::Size16))
        else {
            return;
        };
        for (gy, row) in r.rows().enumerate() {
            for (gx, &a) in row.iter().enumerate() {
                if a > 64 {
                    self.rect(x + gx * scale, y + gy * scale, scale, scale, color);
                }
            }
        }
    }

    /// Text centred horizontally, used by the boot screen.
    pub fn centered(&mut self, text: &str, y: usize, scale: usize, color: u32) {
        let width = text.chars().count() * CW * scale;
        let mut x = self.w.saturating_sub(width) / 2;
        for c in text.chars() {
            self.glyph(c, x, y, scale, color);
            x += CW * scale;
        }
    }

    /// Text at any position (used by the boot menu).
    pub fn text_at(&mut self, text: &str, x: usize, y: usize, scale: usize, color: u32) {
        let mut px = x;
        for c in text.chars() {
            self.glyph(c, px, y, scale, color);
            px += CW * scale;
        }
    }

    fn newline(&mut self) {
        self.x = 0;
        self.y += 1;
        let rows = (self.h - 2 * MARGIN) / (LINE * self.scale);
        if self.y >= rows {
            // Scroll by clearing: reading video memory back is very slow on real PCs.
            self.rect(0, 0, self.w, self.h, self.bg);
            self.y = 0;
        }
    }

    /// Draws or erases the text cursor (a block) at the current position.
    pub fn cursor(&mut self, on: bool) {
        let sc = self.scale;
        let cols = (self.w - 2 * MARGIN) / (CW * sc);
        if self.x >= cols {
            return;
        }
        let (px, py) = (MARGIN + self.x * CW * sc, MARGIN + self.y * LINE * sc);
        let color = if on { self.fg } else { self.bg };
        self.rect(px, py + 2 * sc, CW * sc, (LINE - 4) * sc, color);
    }

    pub fn put(&mut self, c: char) {
        let sc = self.scale;
        let cols = (self.w - 2 * MARGIN) / (CW * sc);
        match c {
            '\n' => self.newline(),
            '\r' => self.x = 0,
            '\x08' => {
                if self.x > 0 {
                    self.x -= 1;
                    let (px, py) = (MARGIN + self.x * CW * sc, MARGIN + self.y * LINE * sc);
                    self.rect(px, py, CW * sc, LINE * sc, self.bg);
                }
            }
            c => {
                if self.x >= cols {
                    self.newline();
                }
                let (px, py) = (MARGIN + self.x * CW * sc, MARGIN + self.y * LINE * sc);
                self.rect(px, py, CW * sc, LINE * sc, self.bg);
                self.glyph(c, px, py, sc, self.fg);
                self.x += 1;
            }
        }
    }
}
