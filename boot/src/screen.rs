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
    pub fn open() -> Option<Screen> {
        let handle = boot::get_handle_for_protocol::<GraphicsOutput>().ok()?;
        let mut gop = boot::open_protocol_exclusive::<GraphicsOutput>(handle).ok()?;
        let info = gop.current_mode_info();
        let bgr = match info.pixel_format() {
            PixelFormat::Bgr => true,
            PixelFormat::Rgb => false,
            _ => return None,
        };
        let (w, h) = info.resolution();
        let fb = gop.frame_buffer().as_mut_ptr().cast::<u32>();
        Some(Screen { fb, w, h, stride: info.stride(), bgr, fg: 0xffffff, bg: 0, scale: 1, x: 0, y: 0 })
    }

    fn native(&self, rgb: u32) -> u32 {
        if self.bgr {
            rgb
        } else {
            (rgb & 0x00ff00) | (rgb >> 16 & 0xff) | (rgb & 0xff) << 16
        }
    }

    pub fn pixel(&mut self, x: usize, y: usize, rgb: u32) {
        if x < self.w && y < self.h {
            // SAFETY: bounds checked against the mode the framebuffer was opened with.
            unsafe { self.fb.add(y * self.stride + x).write_volatile(self.native(rgb)) }
        }
    }

    pub fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: u32) {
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
