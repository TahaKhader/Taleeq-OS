//! Double-buffered linear framebuffer 2D graphics engine for HUR Kernel & Taleeq Desktop.

use core::ptr;

use taleeq_boot_protocol::{FrameBufferInfo, KERNEL_VERSION_STRING, OS_NAME, PIXEL_FORMAT_RGBA};

pub const LATIN_FONT: &[u8] = include_bytes!("../../assets/fonts/latin_8x14.bin");

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(((red as u32) << 16) | ((green as u32) << 8) | blue as u32)
    }

    #[inline]
    fn encode(self, rgba: bool) -> u32 {
        let red = (self.0 >> 16) & 0xff;
        let green = (self.0 >> 8) & 0xff;
        let blue = self.0 & 0xff;
        if rgba {
            (0xffu32 << 24) | (blue << 16) | (green << 8) | red
        } else {
            (0xffu32 << 24) | (red << 16) | (green << 8) | blue
        }
    }
}

pub struct FrameBuffer {
    vram: u64,
    backbuffer: u64,
    size: usize,
    width: u32,
    height: u32,
    pitch: u32,
    rgba: bool,
}

impl FrameBuffer {
    pub fn new(info: FrameBufferInfo, backbuffer: Option<u64>) -> Self {
        let stride_bytes = info.pitch as usize;
        let total = stride_bytes.saturating_mul(info.height as usize);
        Self {
            vram: info.address,
            backbuffer: backbuffer.unwrap_or(0),
            size: core::cmp::min(total, info.size as usize),
            width: info.width,
            height: info.height,
            pitch: info.pitch,
            rgba: info.pixel_format == PIXEL_FORMAT_RGBA,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    fn target_base(&self) -> u64 {
        if self.backbuffer != 0 {
            self.backbuffer
        } else {
            self.vram
        }
    }

    #[inline]
    unsafe fn pixel_ptr(&self, x: u32, y: u32) -> *mut u32 {
        (self.target_base() as *mut u8).add(y as usize * self.pitch as usize + x as usize * 4)
            as *mut u32
    }

    #[inline]
    pub fn put_pixel(&self, x: u32, y: u32, color: Color) {
        if x >= self.width || y >= self.height {
            return;
        }
        let encoded = color.encode(self.rgba);
        unsafe {
            if self.backbuffer != 0 {
                *self.pixel_ptr(x, y) = encoded;
            } else {
                ptr::write_volatile(self.pixel_ptr(x, y), encoded);
            }
        }
    }

    /// Copies the off-screen backbuffer into VRAM in a single pass.
    pub fn present(&self) {
        if self.backbuffer == 0 || self.size == 0 {
            return;
        }
        unsafe {
            let count = self.size / 4;
            ptr::copy_nonoverlapping(
                self.backbuffer as *const u32,
                self.vram as *mut u32,
                count,
            );
        }
    }

    pub fn clear(&self, color: Color) {
        self.rect(0, 0, self.width, self.height, color);
    }

    /// Renders a sleek modern Taleeq OS silk-wave gradient wallpaper directly to the backbuffer.
    pub fn draw_wallpaper(&self, dark_mode: bool) {
        let h = self.height.max(1) as i32;
        let w = self.width.max(1) as i32;
        for row in 0..self.height {
            let y = row as i32;
            let (r, g, b) = if dark_mode {
                // Deep midnight navy -> rich emerald teal with subtle golden horizon glow
                let r = 8 + (y * 10) / h;
                let g = 20 + (y * 32) / h;
                let b = 34 + (y * 28) / h;
                (r as u8, g as u8, b as u8)
            } else {
                // Soft sky-slate -> warm pearl light mode
                let r = 216 + (y * 22) / h;
                let g = 228 + (y * 16) / h;
                let b = 238 + (y * 10) / h;
                (r as u8, g as u8, b as u8)
            };
            self.rect(0, row, self.width, 1, Color::rgb(r, g, b));
        }
        // Subtle geometric silk ribbon accent bands
        let band_y = (h * 62) / 100;
        let band_color = if dark_mode {
            Color::rgb(16, 62, 64)
        } else {
            Color::rgb(196, 218, 224)
        };
        let gold_line = if dark_mode {
            Color::rgb(138, 114, 42)
        } else {
            Color::rgb(200, 168, 72)
        };
        for x in 0..w {
            let wave = ((x * 3) / 16) % 80;
            let offset = if wave < 40 { wave } else { 80 - wave } - 20;
            let py = (band_y + offset).clamp(0, h - 1) as u32;
            self.rect(x as u32, py, 1, 28, band_color);
            self.put_pixel(x as u32, py, gold_line);
        }
    }

    /// Alpha-blends a `TLQRGBA1` full-color RGBA asset centered horizontally at `y`.
    pub fn draw_rgba_centered(&self, y: u32, data: &[u8], bg: Color) {
        if data.len() < 16 || &data[..8] != b"TLQRGBA1" {
            return;
        }
        let w = u32::from_le_bytes(data[8..12].try_into().unwrap());
        let h = u32::from_le_bytes(data[12..16].try_into().unwrap());
        let x0 = self.width.saturating_sub(w) / 2;
        let bgr = ((bg.0 >> 16) & 0xff) as u32;
        let bgg = ((bg.0 >> 8) & 0xff) as u32;
        let bgb = (bg.0 & 0xff) as u32;
        let pixels = &data[16..];
        for row in 0..h {
            for col in 0..w {
                let idx = ((row * w + col) * 4) as usize;
                if idx + 4 > pixels.len() {
                    return;
                }
                let a = pixels[idx + 3] as u32;
                if a == 0 {
                    continue;
                }
                let r = (pixels[idx] as u32 * a + bgr * (255 - a)) / 255;
                let g = (pixels[idx + 1] as u32 * a + bgg * (255 - a)) / 255;
                let b = (pixels[idx + 2] as u32 * a + bgb * (255 - a)) / 255;
                self.put_pixel(x0 + col, y + row, Color::rgb(r as u8, g as u8, b as u8));
            }
        }
    }

    pub fn rect(&self, x: u32, y: u32, width: u32, height: u32, color: Color) {
        let encoded = color.encode(self.rgba);
        let y_end = core::cmp::min(y.saturating_add(height), self.height);
        let x_end = core::cmp::min(x.saturating_add(width), self.width);
        if x >= x_end || y >= y_end {
            return;
        }
        for row in y..y_end {
            unsafe {
                let mut p = self.pixel_ptr(x, row);
                for _ in x..x_end {
                    if self.backbuffer != 0 {
                        *p = encoded;
                    } else {
                        ptr::write_volatile(p, encoded);
                    }
                    p = p.add(1);
                }
            }
        }
    }

    pub fn rect_outline(&self, x: u32, y: u32, width: u32, height: u32, color: Color) {
        if width == 0 || height == 0 {
            return;
        }
        self.rect(x, y, width, 1, color);
        self.rect(x, y + height.saturating_sub(1), width, 1, color);
        self.rect(x, y, 1, height, color);
        self.rect(x + width.saturating_sub(1), y, 1, height, color);
    }

    pub fn text(&self, x: u32, y: u32, text: &str, color: Color) {
        self.text_scaled(x, y, text, 1, color);
    }

    pub fn text_scaled(&self, x: u32, y: u32, text: &str, scale: u32, color: Color) {
        let scale = scale.max(1);
        for (index, byte) in text.bytes().enumerate() {
            let glyph = byte.wrapping_sub(0x20) as usize;
            if glyph >= 95 || LATIN_FONT.len() < (glyph + 1) * 14 {
                continue;
            }
            let start = glyph * 14;
            for row in 0..14u32 {
                let bits = LATIN_FONT[start + row as usize];
                for bit in 0..8u32 {
                    if bits & (0x80 >> bit) != 0 {
                        let px = x.saturating_add(index as u32 * 8 * scale + bit * scale);
                        let py = y.saturating_add(row * scale);
                        if scale == 1 {
                            self.put_pixel(px, py, color);
                        } else {
                            self.rect(px, py, scale, scale, color);
                        }
                    }
                }
            }
        }
    }

    pub fn text_right(&self, right: u32, y: u32, text: &str, scale: u32, color: Color) {
        let width = text.len() as u32 * 8 * scale.max(1);
        self.text_scaled(right.saturating_sub(width), y, text, scale, color);
    }

    pub fn text_centered(&self, y: u32, text: &str, scale: u32, color: Color) {
        let width = text.len() as u32 * 8 * scale.max(1);
        self.text_scaled(
            self.width.saturating_sub(width) / 2,
            y,
            text,
            scale,
            color,
        );
    }

    pub fn draw_sprite(&self, x: u32, y: u32, sprite: Sprite, color: Color) {
        for row in 0..sprite.height {
            for column in 0..sprite.width {
                let byte = sprite.stride * row as usize + column as usize / 8;
                let bit = 7 - (column % 8);
                if sprite
                    .pixels
                    .get(byte)
                    .is_some_and(|value| value & (1 << bit) != 0)
                {
                    self.put_pixel(x.saturating_add(column), y.saturating_add(row), color);
                }
            }
        }
    }

    pub fn draw_sprite_centered(&self, y: u32, data: &[u8], color: Color) {
        if let Some(sprite) = Sprite::parse(data) {
            let x = self.width.saturating_sub(sprite.width) / 2;
            self.draw_sprite(x, y, sprite, color);
        }
    }

    /// Renders the required bottom-right Taleeq OS / HUR Kernel watermark.
    pub fn draw_watermark(&self, bottom_offset: u32, gold: Color, muted: Color) {
        let right = self.width.saturating_sub(20);
        let y_kernel = self.height.saturating_sub(bottom_offset + 20);
        let y_os = y_kernel.saturating_sub(22);
        self.text_right(right, y_os, OS_NAME, 1, gold);
        self.text_right(right, y_kernel, KERNEL_VERSION_STRING, 1, muted);
    }

    /// Renders a crisp 12x16 arrow mouse pointer.
    pub fn draw_cursor(&self, x: i32, y: i32) {
        const CURSOR: [&str; 14] = [
            "X           ",
            "XX          ",
            "X.X         ",
            "X..X        ",
            "X...X       ",
            "X....X      ",
            "X.....X     ",
            "X......X    ",
            "X.......X   ",
            "X.....XXXX  ",
            "X..X..X     ",
            "X.X X..X    ",
            "XX   X..X   ",
            "     XXXX   ",
        ];
        for (row, line) in CURSOR.iter().enumerate() {
            for (col, ch) in line.bytes().enumerate() {
                let px = x + col as i32;
                let py = y + row as i32;
                if px < 0 || py < 0 {
                    continue;
                }
                match ch {
                    b'X' => self.put_pixel(px as u32, py as u32, Color::rgb(12, 18, 26)),
                    b'.' => self.put_pixel(px as u32, py as u32, Color::rgb(250, 250, 250)),
                    _ => {}
                }
            }
        }
    }
}

pub struct Sprite<'a> {
    pub width: u32,
    pub height: u32,
    stride: usize,
    pixels: &'a [u8],
}

impl<'a> Sprite<'a> {
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < 19 || &data[..7] != b"TLQSFT1" {
            return None;
        }
        let width = u32::from_le_bytes(data[7..11].try_into().ok()?);
        let height = u32::from_le_bytes(data[11..15].try_into().ok()?);
        let stride = u32::from_le_bytes(data[15..19].try_into().ok()?) as usize;
        let end = 19usize.checked_add(stride.checked_mul(height as usize)?)?;
        if width == 0 || height == 0 || end > data.len() {
            return None;
        }
        Some(Self {
            width,
            height,
            stride,
            pixels: &data[19..end],
        })
    }
}
