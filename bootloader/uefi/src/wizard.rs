use taleeq_boot_protocol::{LANGUAGE_ARABIC, LANGUAGE_ENGLISH};

use crate::framebuffer::{Color, Screen};
use crate::uefi::{
    BootServices, InputKey, SimpleTextInput, Status, SystemTable, EFI_NOT_READY, EFI_SUCCESS,
    SCAN_DOWN, SCAN_F5, SCAN_UP,
};

const TITLE_EN: &[u8] = include_bytes!("../../../assets/strings/title_en.bin");
const TITLE_AR: &[u8] = include_bytes!("../../../assets/strings/title_ar.bin");
const SUBTITLE_EN: &[u8] = include_bytes!("../../../assets/strings/subtitle_en.bin");
const SUBTITLE_AR: &[u8] = include_bytes!("../../../assets/strings/subtitle_ar.bin");
const LIVE_EN: &[u8] = include_bytes!("../../../assets/strings/live_en.bin");
const LIVE_AR: &[u8] = include_bytes!("../../../assets/strings/live_ar.bin");
const INSTALL_EN: &[u8] = include_bytes!("../../../assets/strings/install_en.bin");
const INSTALL_AR: &[u8] = include_bytes!("../../../assets/strings/install_ar.bin");
const DEBUG_EN: &[u8] = include_bytes!("../../../assets/strings/debug_en.bin");
const DEBUG_AR: &[u8] = include_bytes!("../../../assets/strings/debug_ar.bin");
const HINT_EN: &[u8] = include_bytes!("../../../assets/strings/hint_en.bin");
const HINT_AR: &[u8] = include_bytes!("../../../assets/strings/hint_ar.bin");
const READY_EN: &[u8] = include_bytes!("../../../assets/strings/ready_en.bin");
const READY_AR: &[u8] = include_bytes!("../../../assets/strings/ready_ar.bin");

const BG: Color = Color::rgb(11, 29, 42);
const PANEL: Color = Color::rgb(17, 43, 58);
const PANEL_EDGE: Color = Color::rgb(39, 84, 96);
const GOLD: Color = Color::rgb(212, 175, 55);
const TEAL: Color = Color::rgb(0, 128, 96);
const TEXT: Color = Color::rgb(240, 240, 240);
const MUTED: Color = Color::rgb(148, 172, 184);
const SELECTED: Color = Color::rgb(0, 105, 82);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BootChoice {
    Live,
    Install,
    SafeDebug,
}

pub struct WizardResult {
    pub choice: BootChoice,
    pub language: u32,
}

pub unsafe fn run(
    screen: &Screen,
    table: &SystemTable,
    boot_services: &BootServices,
) -> WizardResult {
    let mut selected = 0usize;
    let mut language = LANGUAGE_ENGLISH;

    loop {
        draw(screen, language, selected);

        let key = read_key(table, boot_services);
        match key.scan_code {
            SCAN_UP => selected = selected.saturating_sub(1),
            SCAN_DOWN => selected = core::cmp::min(selected + 1, 2),
            SCAN_F5 => {
                language = if language == LANGUAGE_ENGLISH {
                    LANGUAGE_ARABIC
                } else {
                    LANGUAGE_ENGLISH
                }
            }
            _ => {
                if key.unicode_char == b'l' as u16 || key.unicode_char == b'L' as u16 {
                    language = if language == LANGUAGE_ENGLISH {
                        LANGUAGE_ARABIC
                    } else {
                        LANGUAGE_ENGLISH
                    };
                } else if key.unicode_char == 13 {
                    let choice = match selected {
                        0 => BootChoice::Live,
                        1 => BootChoice::Install,
                        _ => BootChoice::SafeDebug,
                    };
                    draw_ready(screen, language);
                    if let Some(stall) = boot_services.stall {
                        stall(650_000);
                    }
                    return WizardResult { choice, language };
                }
            }
        }
    }
}

fn draw(screen: &Screen, language: u32, selected: usize) {
    screen.fill(BG);
    screen.rect(0, 0, screen.width(), 6, GOLD);
    screen.rect(0, 6, screen.width(), 3, TEAL);

    let panel_x = 64u32;
    let panel_y = 62u32;
    let panel_w = screen.width().saturating_sub(128);
    let panel_h = screen.height().saturating_sub(124);
    screen.rect(panel_x, panel_y, panel_w, panel_h, PANEL);
    screen.rect(panel_x, panel_y, panel_w, 2, PANEL_EDGE);
    screen.rect(
        panel_x,
        panel_y + panel_h.saturating_sub(2),
        panel_w,
        2,
        PANEL_EDGE,
    );
    screen.rect(panel_x, panel_y, 2, panel_h, PANEL_EDGE);
    screen.rect(
        panel_x + panel_w.saturating_sub(2),
        panel_y,
        2,
        panel_h,
        PANEL_EDGE,
    );

    let arabic = language == LANGUAGE_ARABIC;
    let right = screen.width().saturating_sub(panel_x + 44);
    let left = panel_x + 44;

    if arabic {
        screen.sprite_right(right, panel_y + 28, TITLE_AR, GOLD);
        screen.sprite_right(right, panel_y + 82, SUBTITLE_AR, MUTED);
    } else {
        screen.sprite(left, panel_y + 24, TITLE_EN, GOLD);
        screen.sprite(left, panel_y + 74, SUBTITLE_EN, MUTED);
    }

    let items = if arabic {
        [LIVE_AR, INSTALL_AR, DEBUG_AR]
    } else {
        [LIVE_EN, INSTALL_EN, DEBUG_EN]
    };
    let item_y = panel_y + 140;
    for (index, sprite) in items.iter().enumerate() {
        let y = item_y + index as u32 * 66;
        if index == selected {
            screen.rect(
                panel_x + 18,
                y.saturating_sub(12),
                panel_w.saturating_sub(36),
                54,
                SELECTED,
            );
            screen.rect(panel_x + 18, y.saturating_sub(12), 5, 54, GOLD);
        }
        if arabic {
            screen.sprite_right(screen.width().saturating_sub(panel_x + 48), y, sprite, TEXT);
        } else {
            screen.sprite(panel_x + 48, y, sprite, TEXT);
        }
    }

    let hint = if arabic { HINT_AR } else { HINT_EN };
    if arabic {
        screen.sprite_right(right, panel_y + panel_h.saturating_sub(48), hint, MUTED);
    } else {
        screen.sprite(left, panel_y + panel_h.saturating_sub(48), hint, MUTED);
    }

    screen.text(
        panel_x + 16,
        panel_y + panel_h.saturating_sub(22),
        taleeq_boot_protocol::BOOT_PROTOCOL_NAME,
        Color::rgb(84, 120, 132),
    );
    screen.text_right(
        screen.width().saturating_sub(24),
        screen.height().saturating_sub(50),
        taleeq_boot_protocol::OS_NAME,
        1,
        GOLD,
    );
    screen.text_right(
        screen.width().saturating_sub(24),
        screen.height().saturating_sub(30),
        taleeq_boot_protocol::KERNEL_VERSION_STRING,
        1,
        MUTED,
    );
}

fn draw_ready(screen: &Screen, language: u32) {
    screen.fill(BG);
    screen.rect(0, 0, screen.width(), 6, GOLD);
    screen.rect(0, 6, screen.width(), 3, TEAL);
    let sprite = if language == LANGUAGE_ARABIC {
        READY_AR
    } else {
        READY_EN
    };
    if language == LANGUAGE_ARABIC {
        screen.sprite_right(
            screen.width().saturating_sub(80),
            screen.height() / 2 - 16,
            sprite,
            TEXT,
        );
    } else {
        screen.sprite(80, screen.height() / 2 - 16, sprite, TEXT);
    }
}

unsafe fn read_key(table: &SystemTable, boot_services: &BootServices) -> InputKey {
    let con_in: *mut SimpleTextInput = table.con_in;
    let read_key_stroke = (*con_in).read_key_stroke.unwrap();
    let wait_for_event = boot_services.wait_for_event.unwrap();

    let mut event = (*con_in).wait_for_key;
    loop {
        let mut index = 0usize;
        let status: Status = wait_for_event(1, &mut event, &mut index);
        if status != EFI_SUCCESS && status != EFI_NOT_READY {
            continue;
        }
        let mut key = InputKey {
            scan_code: 0,
            unicode_char: 0,
        };
        if read_key_stroke(con_in, &mut key) == EFI_SUCCESS {
            return key;
        }
    }
}
