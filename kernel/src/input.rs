//! PS/2 Keyboard & Mouse driver (8042 controller) for HUR Kernel.

use crate::hyperv::HypervInput;
use crate::io::{inb, outb};
use crate::memory::Pmm;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Char(u8),
    Backspace,
    Enter,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    ToggleLanguage,
    Super,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct MouseState {
    pub x: i32,
    pub y: i32,
    pub left: bool,
    pub right: bool,
    pub left_clicked: bool,
    pub right_clicked: bool,
    pub moved: bool,
}

pub struct InputController {
    ps2_present: bool,
    hyperv: Option<HypervInput>,
    shift: bool,
    alt: bool,
    extended: bool,
    mouse_cycle: u8,
    mouse_packet: [u8; 3],
    mouse_x: i32,
    mouse_y: i32,
    prev_left: bool,
    prev_right: bool,
    max_x: i32,
    max_y: i32,
}

impl InputController {
    pub fn init(pmm: &mut Pmm, screen_w: u32, screen_h: u32) -> Self {
        let hyperv = HypervInput::init(pmm, screen_w, screen_h);
        let ps2_present = unsafe { inb(0x64) } != 0xFF;

        if ps2_present {
            unsafe {
                // Enable auxiliary PS/2 mouse device on 8042
                wait_write();
                outb(0x64, 0xA8);
                // Read controller config byte
                wait_write();
                outb(0x64, 0x20);
                wait_read();
                let mut status = inb(0x60);
                // Disable mouse/kbd IRQs (we poll cleanly), enable clocks
                status &= !0x03;
                status &= !0x20;
                wait_write();
                outb(0x64, 0x60);
                wait_write();
                outb(0x60, status);
                // Mouse: set defaults (0xF6)
                mouse_write(0xF6);
                let _ = mouse_read();
                // Mouse: enable data reporting (0xF4)
                mouse_write(0xF4);
                let _ = mouse_read();
            }
        }
        Self {
            ps2_present,
            hyperv,
            shift: false,
            alt: false,
            extended: false,
            mouse_cycle: 0,
            mouse_packet: [0; 3],
            mouse_x: (screen_w / 2) as i32,
            mouse_y: (screen_h / 2) as i32,
            prev_left: false,
            prev_right: false,
            max_x: screen_w.saturating_sub(1) as i32,
            max_y: screen_h.saturating_sub(1) as i32,
        }
    }

    pub fn mouse(&self) -> MouseState {
        MouseState {
            x: self.mouse_x,
            y: self.mouse_y,
            left: self.prev_left,
            right: self.prev_right,
            left_clicked: false,
            right_clicked: false,
            moved: false,
        }
    }

    /// Drains pending 8042 keyboard & mouse bytes and returns the latest key/mouse delta.
    pub fn poll(&mut self) -> (Option<KeyEvent>, MouseState) {
        let mut key_out = None;
        let mut moved = false;
        let mut left_now = self.prev_left;
        let mut right_now = self.prev_right;

        // 1. Poll Hyper-V VMBus Synthetic Keyboard & Mouse if running on Hyper-V
        if let Some(hv) = self.hyperv.as_mut() {
            if let Some(ev) = hv.poll() {
                key_out = Some(ev);
            }
            if hv.mouse_moved {
                self.mouse_x = hv.mouse_x;
                self.mouse_y = hv.mouse_y;
                moved = true;
            }
            left_now = hv.mouse_left;
            right_now = hv.mouse_right;
        }

        // 2. Poll PS/2 8042 controller when present (QEMU / VirtualBox / VMware / PC)
        if self.ps2_present {
            for _ in 0..32 {
                let status = unsafe { inb(0x64) };
                if status == 0xFF || status & 0x01 == 0 {
                    break;
                }
                let data = unsafe { inb(0x60) };
                if status & 0x20 != 0 {
                    if self.mouse_cycle == 0 && (data & 0x08) == 0 {
                        continue;
                    }
                    self.mouse_packet[self.mouse_cycle as usize] = data;
                    self.mouse_cycle += 1;
                    if self.mouse_cycle == 3 {
                        self.mouse_cycle = 0;
                        let flags = self.mouse_packet[0];
                        let dx = self.mouse_packet[1] as i8 as i32;
                        let dy = -(self.mouse_packet[2] as i8 as i32);
                        if dx != 0 || dy != 0 {
                            self.mouse_x = (self.mouse_x + dx).clamp(0, self.max_x);
                            self.mouse_y = (self.mouse_y + dy).clamp(0, self.max_y);
                            moved = true;
                        }
                        left_now = (flags & 0x01) != 0;
                        right_now = (flags & 0x02) != 0;
                    }
                } else if key_out.is_none() {
                    key_out = self.decode_scancode(data);
                }
            }
        }

        let left_clicked = left_now && !self.prev_left;
        let right_clicked = right_now && !self.prev_right;
        self.prev_left = left_now;
        self.prev_right = right_now;

        (
            key_out,
            MouseState {
                x: self.mouse_x,
                y: self.mouse_y,
                left: left_now,
                right: right_now,
                left_clicked,
                right_clicked,
                moved,
            },
        )
    }

    fn decode_scancode(&mut self, code: u8) -> Option<KeyEvent> {
        if code == 0xE0 {
            self.extended = true;
            return None;
        }
        let ext = self.extended;
        self.extended = false;

        if ext {
            return match code {
                0x48 => Some(KeyEvent::Up),
                0x50 => Some(KeyEvent::Down),
                0x4B => Some(KeyEvent::Left),
                0x4D => Some(KeyEvent::Right),
                0x5B | 0x5C => Some(KeyEvent::Super),
                _ => None,
            };
        }

        match code {
            0x2A | 0x36 => {
                self.shift = true;
                if self.alt {
                    return Some(KeyEvent::ToggleLanguage);
                }
                return None;
            }
            0xAA | 0xB6 => {
                self.shift = false;
                return None;
            }
            0x38 => {
                self.alt = true;
                if self.shift {
                    return Some(KeyEvent::ToggleLanguage);
                }
                return None;
            }
            0xB8 => {
                self.alt = false;
                return None;
            }
            0x01 => return Some(KeyEvent::Escape),
            0x0E => return Some(KeyEvent::Backspace),
            0x0F => return Some(KeyEvent::Tab),
            0x1C => return Some(KeyEvent::Enter),
            0x3F => return Some(KeyEvent::ToggleLanguage), // F5
            _ => {}
        }

        if code & 0x80 != 0 {
            return None;
        }

        let ch = scancode_to_ascii(code, self.shift)?;
        Some(KeyEvent::Char(ch))
    }
}

pub(crate) fn scancode_to_ascii(code: u8, shift: bool) -> Option<u8> {
    let (normal, shifted) = match code {
        0x02 => (b'1', b'!'),
        0x03 => (b'2', b'@'),
        0x04 => (b'3', b'#'),
        0x05 => (b'4', b'$'),
        0x06 => (b'5', b'%'),
        0x07 => (b'6', b'^'),
        0x08 => (b'7', b'&'),
        0x09 => (b'8', b'*'),
        0x0A => (b'9', b'('),
        0x0B => (b'0', b')'),
        0x0C => (b'-', b'_'),
        0x0D => (b'=', b'+'),
        0x10 => (b'q', b'Q'),
        0x11 => (b'w', b'W'),
        0x12 => (b'e', b'E'),
        0x13 => (b'r', b'R'),
        0x14 => (b't', b'T'),
        0x15 => (b'y', b'Y'),
        0x16 => (b'u', b'U'),
        0x17 => (b'i', b'I'),
        0x18 => (b'o', b'O'),
        0x19 => (b'p', b'P'),
        0x1A => (b'[', b'{'),
        0x1B => (b']', b'}'),
        0x1E => (b'a', b'A'),
        0x1F => (b's', b'S'),
        0x20 => (b'd', b'D'),
        0x21 => (b'f', b'F'),
        0x22 => (b'g', b'G'),
        0x23 => (b'h', b'H'),
        0x24 => (b'j', b'J'),
        0x25 => (b'k', b'K'),
        0x26 => (b'l', b'L'),
        0x27 => (b';', b':'),
        0x28 => (b'\'', b'"'),
        0x29 => (b'`', b'~'),
        0x2B => (b'\\', b'|'),
        0x2C => (b'z', b'Z'),
        0x2D => (b'x', b'X'),
        0x2E => (b'c', b'C'),
        0x2F => (b'v', b'V'),
        0x30 => (b'b', b'B'),
        0x31 => (b'n', b'N'),
        0x32 => (b'm', b'M'),
        0x33 => (b',', b'<'),
        0x34 => (b'.', b'>'),
        0x35 => (b'/', b'?'),
        0x39 => (b' ', b' '),
        _ => return None,
    };
    Some(if shift { shifted } else { normal })
}

unsafe fn wait_write() {
    for _ in 0..100_000 {
        if inb(0x64) & 0x02 == 0 {
            return;
        }
    }
}

unsafe fn wait_read() {
    for _ in 0..100_000 {
        if inb(0x64) & 0x01 != 0 {
            return;
        }
    }
}

unsafe fn mouse_write(data: u8) {
    wait_write();
    outb(0x64, 0xD4);
    wait_write();
    outb(0x60, data);
}

unsafe fn mouse_read() -> u8 {
    wait_read();
    inb(0x60)
}
