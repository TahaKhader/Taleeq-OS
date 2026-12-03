use taleeq_boot_protocol::{FrameBufferInfo, PIXEL_FORMAT_BGRA, PIXEL_FORMAT_RGBA};

pub const LATIN_FONT: &[u8] = include_bytes!("../../../assets/fonts/latin_8x14.bin");

#[derive(Clone, Copy)]
pub struct Color(u32);

impl Color {
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(((red as u32) << 16) | ((green as u32) << 8) | blue as u32)
    }
}

pub struct Screen {
    address: u64,
    width: u32,
    height: u32,
    pitch: u32,
    rgba: bool,
}

impl Screen {
    pub fn new(info: FrameBufferInfo) -> Option<Self> {
        if info.bpp != 32
            || !matches!(info.pixel_format, PIXEL_FORMAT_BGRA | PIXEL_FORMAT_RGBA)
            || info.address == 0
        {
            return None;
        }
        Some(Self {
            address: info.address,
            width: info.width,
            height: info.height,
            pitch: info.pitch,
            rgba: info.pixel_format == PIXEL_FORMAT_RGBA,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    #[allow(dead_code)]
    pub fn height(&self) -> u32 {
        self.height
    }

    fn encode(&self, color: Color) -> u32 {
        let red = (color.0 >> 16) & 0xff;
        let green = (color.0 >> 8) & 0xff;
        let blue = color.0 & 0xff;
        if self.rgba {
            // UEFI PixelRedGreenBlueReserved8BitPerColor: bytes R,G,B,X.
            (0xffu32 << 24) | (blue << 16) | (green << 8) | red
        } else {
            // UEFI PixelBlueGreenRedReserved8BitPerColor: bytes B,G,R,X.
            (0xffu32 << 24) | (red << 16) | (green << 8) | blue
        }
    }

    unsafe fn pixel_ptr(&self, x: u32, y: u32) -> *mut u32 {
        (self.address as *mut u8).add(y as usize * self.pitch as usize + x as usize * 4) as *mut u32
    }

    pub fn put_pixel(&self, x: u32, y: u32, color: Color) {
        if x >= self.width || y >= self.height {
            return;
        }
        unsafe { core::ptr::write_volatile(self.pixel_ptr(x, y), self.encode(color)) };
    }

    pub fn rect(&self, x: u32, y: u32, width: u32, height: u32, color: Color) {
        for row in y..core::cmp::min(y.saturating_add(height), self.height) {
            for column in x..core::cmp::min(x.saturating_add(width), self.width) {
                self.put_pixel(column, row, color);
            }
        }
    }

    pub fn fill(&self, color: Color) {
        self.rect(0, 0, self.width, self.height, color);
    }

    pub fn gradient_v(&self, top: Color, bottom: Color) {
        let tr = ((top.0 >> 16) & 0xff) as i32;
        let tg = ((top.0 >> 8) & 0xff) as i32;
        let tb = (top.0 & 0xff) as i32;
        let br = ((bottom.0 >> 16) & 0xff) as i32;
        let bg = ((bottom.0 >> 8) & 0xff) as i32;
        let bb = (bottom.0 & 0xff) as i32;
        let h = self.height.max(1) as i32;
        for row in 0..self.height {
            let y = row as i32;
            let r = (tr + (br - tr) * y / h) as u8;
            let g = (tg + (bg - tg) * y / h) as u8;
            let b = (tb + (bb - tb) * y / h) as u8;
            self.rect(0, row, self.width, 1, Color::rgb(r, g, b));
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

    pub fn text(&self, x: u32, y: u32, text: &str, color: Color) {
        for (index, byte) in text.bytes().enumerate() {
            let glyph = byte.wrapping_sub(0x20) as usize;
            if glyph >= 95 || LATIN_FONT.len() < (glyph + 1) * 14 {
                continue;
            }
            for row in 0..14u32 {
                let bits = LATIN_FONT[glyph * 14 + row as usize];
                for bit in 0..8u32 {
                    if bits & (0x80 >> bit) != 0 {
                        self.put_pixel(x + index as u32 * 8 + bit, y + row, color);
                    }
                }
            }
        }
    }

    /// Draws the built-in 8x14 font at an integer scale.
    pub fn text_scaled(&self, x: u32, y: u32, text: &str, scale: u32, color: Color) {
        let scale = scale.max(1);
        for (index, byte) in text.bytes().enumerate() {
            let glyph = byte.wrapping_sub(0x20) as usize;
            if glyph >= 95 || LATIN_FONT.len() < (glyph + 1) * 14 {
                continue;
            }
            for row in 0..14u32 {
                let bits = LATIN_FONT[glyph * 14 + row as usize];
                for bit in 0..8u32 {
                    if bits & (0x80 >> bit) != 0 {
                        let px = x + index as u32 * 8 * scale + bit * scale;
                        let py = y + row * scale;
                        self.rect(px, py, scale, scale, color);
                    }
                }
            }
        }
    }

    pub fn text_width(text: &str) -> u32 {
        text.len() as u32 * 8
    }

    pub fn text_centered(&self, y: u32, text: &str, scale: u32, color: Color) {
        let width = Self::text_width(text) * scale.max(1);
        self.text_scaled(self.width.saturating_sub(width) / 2, y, text, scale, color);
    }

    pub fn text_right(&self, right: u32, y: u32, text: &str, scale: u32, color: Color) {
        let width = Self::text_width(text) * scale.max(1);
        self.text_scaled(right.saturating_sub(width), y, text, scale, color);
    }

    pub fn sprite_centered(&self, y: u32, sprite: &[u8], color: Color) {
        let width = Self::sprite_width(sprite);
        self.sprite(self.width.saturating_sub(width) / 2, y, sprite, color);
    }

    pub fn sprite_width(sprite: &[u8]) -> u32 {
        if sprite.len() < 19 || &sprite[..7] != b"TLQSFT1" {
            0
        } else {
            u32::from_le_bytes(sprite[7..11].try_into().unwrap())
        }
    }

    pub fn sprite(&self, x: u32, y: u32, sprite: &[u8], color: Color) {
        if sprite.len() < 19 || &sprite[..7] != b"TLQSFT1" {
            return;
        }
        let width = u32::from_le_bytes(sprite[7..11].try_into().unwrap());
        let height = u32::from_le_bytes(sprite[11..15].try_into().unwrap());
        let stride = u32::from_le_bytes(sprite[15..19].try_into().unwrap()) as usize;
        let end = 19usize.saturating_add(stride.saturating_mul(height as usize));
        if end > sprite.len() {
            return;
        }
        for row in 0..height {
            for column in 0..width {
                let index = 19usize + stride * row as usize + column as usize / 8;
                let bit = 7 - (column % 8);
                if sprite[index] & (1 << bit) != 0 {
                    self.put_pixel(x.saturating_add(column), y.saturating_add(row), color);
                }
            }
        }
    }

    pub fn sprite_right(&self, right: u32, y: u32, sprite: &[u8], color: Color) {
        let width = Self::sprite_width(sprite);
        self.sprite(right.saturating_sub(width), y, sprite, color);
    }
}
