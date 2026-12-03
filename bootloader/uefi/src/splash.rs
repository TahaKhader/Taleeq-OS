//! Framebuffer boot splash shown after the wizard choice.
//!
//! The splash is intentionally self-contained: it uses the same GOP buffer the
//! kernel receives, paints the Taleeq OS identity in the centre, animates a
//! spinner/progress bar while the loader works, and keeps the required
//! bottom-right `Taleeq OS / HUR Kernel v1.0 (x86_64)` watermark visible.

use taleeq_locale::Locale;

use crate::framebuffer::{Color, Screen};
use crate::uefi::BootServices;

const LOGO_RGBA: &[u8] = include_bytes!("../../../assets/art/taleeq_logo.bin");
const TITLE_EN: &[u8] = include_bytes!("../../../assets/strings/title_en.bin");
const TITLE_AR: &[u8] = include_bytes!("../../../assets/strings/title_ar.bin");
const INIT_EN: &[u8] = include_bytes!("../../../assets/strings/init_en.bin");
const INIT_AR: &[u8] = include_bytes!("../../../assets/strings/init_ar.bin");
const LOADING_EN: &[u8] = include_bytes!("../../../assets/strings/loading_en.bin");
const LOADING_AR: &[u8] = include_bytes!("../../../assets/strings/loading_ar.bin");
const STARTING_EN: &[u8] = include_bytes!("../../../assets/strings/starting_en.bin");
const STARTING_AR: &[u8] = include_bytes!("../../../assets/strings/starting_ar.bin");

const BG: Color = Color::rgb(11, 29, 42);
const PANEL: Color = Color::rgb(17, 43, 58);
const EDGE: Color = Color::rgb(39, 84, 96);
const GOLD: Color = Color::rgb(212, 175, 55);
const TEAL: Color = Color::rgb(0, 128, 96);
const TEXT: Color = Color::rgb(245, 245, 245);
const MUTED: Color = Color::rgb(148, 172, 184);

/// Twelve points on a circle, used for the spinner.
const SPINNER: [(i32, i32); 12] = [
    (0, -22),
    (11, -19),
    (19, -11),
    (22, 0),
    (19, 11),
    (11, 19),
    (0, 22),
    (-11, 19),
    (-19, 11),
    (-22, 0),
    (-19, -11),
    (-11, -19),
];

pub struct Splash<'a> {
    screen: &'a Screen,
    locale: Locale,
    arabic: bool,
    progress: u32,
    phase: u32,
}

impl<'a> Splash<'a> {
    pub fn new(screen: &'a Screen, language: u32) -> Self {
        let arabic = language == taleeq_boot_protocol::LANGUAGE_ARABIC;
        let locale = if arabic {
            Locale::arabic()
        } else {
            Locale::english()
        };
        Self {
            screen,
            locale,
            arabic,
            progress: 0,
            phase: 0,
        }
    }

    /// Advances the splash by one stage and animates a few frames.
    ///
    /// `key` is the localization key for the status line.
    pub unsafe fn stage(&mut self, boot_services: &BootServices, progress: u32, key: &'static str) {
        self.progress = core::cmp::min(progress, 100);
        for _ in 0..6 {
            self.phase = (self.phase + 1) % SPINNER.len() as u32;
            self.draw(key);
            if let Some(stall) = boot_services.stall {
                let _ = stall(38_000);
            }
        }
    }

    /// Draws the final frame with a full bar.
    pub unsafe fn complete(&mut self, boot_services: &BootServices, key: &'static str) {
        self.progress = 100;
        for _ in 0..4 {
            self.phase = (self.phase + 1) % SPINNER.len() as u32;
            self.draw(key);
            if let Some(stall) = boot_services.stall {
                let _ = stall(45_000);
            }
        }
    }

    fn draw(&self, key: &'static str) {
        let screen = self.screen;
        let width = screen.width();
        let height = screen.height();

        screen.gradient_v(Color::rgb(8, 22, 34), Color::rgb(13, 38, 52));
        screen.rect(0, 0, width, 4, GOLD);
        screen.rect(0, 4, width, 2, TEAL);

        let top_y = height * 16 / 100;
        screen.draw_rgba_centered(top_y, LOGO_RGBA, Color::rgb(10, 28, 42));

        let title = if self.arabic { TITLE_AR } else { TITLE_EN };
        screen.sprite_centered(top_y + 112, title, GOLD);

        screen.text_centered(
            top_y + 178,
            self.locale.get("brand.kernel_version"),
            1,
            TEXT,
        );

        let status = if self.arabic {
            match key {
                "splash.initializing" => INIT_AR,
                "splash.starting" => STARTING_AR,
                _ => LOADING_AR,
            }
        } else {
            match key {
                "splash.initializing" => INIT_EN,
                "splash.starting" => STARTING_EN,
                _ => LOADING_EN,
            }
        };
        screen.sprite_centered(top_y + 216, status, MUTED);

        self.draw_spinner(width / 2, top_y + 278);
        self.draw_progress(width, top_y + 328);

        let percent = self.progress;
        let mut label = PercentBuffer::new();
        label.set(percent);
        screen.text_centered(top_y + 348, label.as_str(), 1, MUTED);

        // Required bottom-right watermark.
        screen.text_right(width.saturating_sub(24), height.saturating_sub(66), "Taleeq OS", 2, GOLD);
        screen.text_right(
            width.saturating_sub(24),
            height.saturating_sub(32),
            self.locale.get("brand.kernel_version"),
            1,
            TEXT,
        );
        screen.text(
            24,
            height.saturating_sub(24),
            "Taleeq Boot Protocol v2  -  UEFI x86_64",
            MUTED,
        );
    }

    fn draw_spinner(&self, cx: u32, cy: u32) {
        for (index, (dx, dy)) in SPINNER.iter().enumerate() {
            let active = index as u32 == self.phase;
            let color = if active { GOLD } else { EDGE };
            let size = if active { 5 } else { 3 };
            let x = (cx as i32 + dx) as u32;
            let y = (cy as i32 + dy) as u32;
            self.screen.rect(x, y, size, size, color);
        }
    }

    fn draw_progress(&self, screen_width: u32, y: u32) {
        let bar_width = core::cmp::min(440, screen_width.saturating_sub(120));
        let x = (screen_width.saturating_sub(bar_width)) / 2;
        self.screen.rect(x, y, bar_width, 10, PANEL);
        self.screen.rect(x, y, bar_width, 1, EDGE);
        let filled = bar_width * self.progress / 100;
        self.screen.rect(x, y, filled, 10, TEAL);
        if filled > 2 {
            self.screen.rect(x + filled - 2, y, 2, 10, GOLD);
        }
    }
}

/// Small stack-only formatter for the percentage label.
struct PercentBuffer {
    bytes: [u8; 8],
    len: usize,
}

impl PercentBuffer {
    fn new() -> Self {
        Self {
            bytes: [0; 8],
            len: 0,
        }
    }

    fn set(&mut self, value: u32) {
        let mut digits = [0u8; 3];
        let mut count = 0;
        let mut value = core::cmp::min(value, 100);
        if value == 0 {
            digits[0] = b'0';
            count = 1;
        } else {
            while value > 0 {
                digits[count] = b'0' + (value % 10) as u8;
                value /= 10;
                count += 1;
            }
        }
        let mut index = 0;
        while count > 0 {
            count -= 1;
            self.bytes[index] = digits[count];
            index += 1;
        }
        self.bytes[index] = b'%';
        self.len = index + 1;
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}
