//! Taleeq Display Manager (`taleeq-dm`) — Graphical Login Screen & Authentication.

use taleeq_boot_protocol::{LANGUAGE_ARABIC, LANGUAGE_ENGLISH};

use crate::framebuffer::{Color, FrameBuffer};
use crate::input::{InputController, KeyEvent};
use crate::io;
use crate::serial;

const LOGO_RGBA: &[u8] = include_bytes!("../../assets/art/taleeq_logo.bin");
const TITLE_EN: &[u8] = include_bytes!("../../assets/strings/title_en.bin");
const TITLE_AR: &[u8] = include_bytes!("../../assets/strings/title_ar.bin");

const BG: Color = Color::rgb(10, 24, 36);
const CARD: Color = Color::rgb(18, 42, 58);
const CARD_BORDER: Color = Color::rgb(46, 94, 110);
const INPUT_BG: Color = Color::rgb(11, 28, 40);
const INPUT_ACTIVE: Color = Color::rgb(212, 175, 55);
const GOLD: Color = Color::rgb(212, 175, 55);
const TEAL: Color = Color::rgb(0, 128, 96);
const TEXT: Color = Color::rgb(242, 246, 248);
const MUTED: Color = Color::rgb(148, 172, 184);
const ERR: Color = Color::rgb(235, 95, 95);

pub struct LoginResult {
    pub username: [u8; 24],
    pub username_len: usize,
    pub language: u32,
}

/// Runs the graphical Taleeq Display Manager until a user authenticates.
pub fn run(fb: &FrameBuffer, input: &mut InputController, initial_language: u32) -> LoginResult {
    let mut language = initial_language;
    let mut username = [0u8; 24];
    let mut u_len = 4usize;
    username[..4].copy_from_slice(b"user");

    let mut password = [0u8; 24];
    let mut p_len = 6usize;
    password[..6].copy_from_slice(b"taleeq");

    let mut active_field = 1usize; // 0 = username, 1 = password
    let mut show_password = false;
    let mut error_msg: Option<&'static str> = None;
    let mut dirty = true;

    loop {
        if dirty {
            let m = input.mouse();
            draw_login(
                fb,
                language,
                &username[..u_len],
                &password[..p_len],
                active_field,
                show_password,
                error_msg,
                m.x,
                m.y,
            );
            fb.present();
            dirty = false;
        }

        let (key, mouse) = input.poll();
        if mouse.moved || mouse.left_clicked {
            dirty = true;
        }

        let card_w = 420u32;
        let card_h = 310u32;
        let card_x = fb.width().saturating_sub(card_w) / 2;
        let card_y = fb.height().saturating_sub(card_h) / 2 + 20;

        if mouse.left_clicked {
            let mx = mouse.x as u32;
            let my = mouse.y as u32;
            // Top-right language button
            if mx >= fb.width().saturating_sub(190) && mx <= fb.width().saturating_sub(96) && my >= 18 && my <= 46 {
                language = toggle_lang(language);
                error_msg = None;
            }
            // Top-right reboot button
            if mx >= fb.width().saturating_sub(88) && mx <= fb.width().saturating_sub(16) && my >= 18 && my <= 46 {
                serial::log_line("taleeq-dm: user requested reboot");
                io::reboot();
            }
            // Username input box
            if inside(mx, my, card_x + 32, card_y + 82, card_w - 64, 34) {
                active_field = 0;
            }
            // Password input box
            if inside(mx, my, card_x + 32, card_y + 150, card_w - 116, 34) {
                active_field = 1;
            }
            // Show/hide password toggle
            if inside(mx, my, card_x + card_w - 78, card_y + 150, 46, 34) {
                show_password = !show_password;
            }
            // Sign-in button
            if inside(mx, my, card_x + 32, card_y + 216, card_w - 64, 40) {
                if verify(&username[..u_len], &password[..p_len]) {
                    serial::log_line("taleeq-dm: authentication succeeded");
                    return LoginResult {
                        username,
                        username_len: u_len,
                        language,
                    };
                } else {
                    error_msg = Some("Invalid credentials (default: user / taleeq)");
                }
            }
        }

        if let Some(ev) = key {
            dirty = true;
            error_msg = None;
            match ev {
                KeyEvent::Tab | KeyEvent::Down | KeyEvent::Up => {
                    active_field = 1 - active_field;
                }
                KeyEvent::ToggleLanguage => {
                    language = toggle_lang(language);
                }
                KeyEvent::Backspace => {
                    if active_field == 0 {
                        u_len = u_len.saturating_sub(1);
                    } else {
                        p_len = p_len.saturating_sub(1);
                    }
                }
                KeyEvent::Enter => {
                    if verify(&username[..u_len], &password[..p_len]) {
                        serial::log_line("taleeq-dm: authentication succeeded");
                        return LoginResult {
                            username,
                            username_len: u_len,
                            language,
                        };
                    } else {
                        error_msg = Some("Invalid credentials (default: user / taleeq)");
                    }
                }
                KeyEvent::Char(ch) => {
                    if active_field == 0 && u_len < username.len() {
                        username[u_len] = ch;
                        u_len += 1;
                    } else if active_field == 1 && p_len < password.len() {
                        password[p_len] = ch;
                        p_len += 1;
                    }
                }
                _ => {}
            }
        }

        io::idle_wait();
    }
}

fn toggle_lang(lang: u32) -> u32 {
    if lang == LANGUAGE_ENGLISH {
        LANGUAGE_ARABIC
    } else {
        LANGUAGE_ENGLISH
    }
}

/// Verifies against Taleeq OS built-in salted shadow credentials (`user`/`taleeq` or `root`/`hur`).
fn verify(user: &[u8], pass: &[u8]) -> bool {
    const SALT: u64 = 0x5441_4C45_4551_4855; // "TALEEQHU"
    let hash = salted_hash(SALT, pass);
    let user_hash = salted_hash(SALT, b"taleeq");
    let root_hash = salted_hash(SALT, b"hur");
    (user == b"user" && hash == user_hash) || (user == b"root" && hash == root_hash)
}

const fn salted_hash(salt: u64, input: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ salt;
    let mut i = 0;
    while i < input.len() {
        h ^= input[i] as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
        i += 1;
    }
    h
}

fn inside(mx: u32, my: u32, x: u32, y: u32, w: u32, h: u32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}

#[allow(clippy::too_many_arguments)]
fn draw_login(
    fb: &FrameBuffer,
    language: u32,
    user: &[u8],
    pass: &[u8],
    active_field: usize,
    show_password: bool,
    error_msg: Option<&str>,
    mx: i32,
    my: i32,
) {
    fb.draw_wallpaper(true);
    fb.rect(0, 0, fb.width(), 4, GOLD);
    fb.rect(0, 4, fb.width(), 2, TEAL);

    // Top bar controls: Language Switcher + Reboot
    let lang_x = fb.width().saturating_sub(190);
    fb.rect(lang_x, 18, 94, 28, CARD);
    fb.rect_outline(lang_x, 18, 94, 28, CARD_BORDER);
    let lang_label = if language == LANGUAGE_ARABIC {
        "Lang: AR"
    } else {
        "Lang: EN"
    };
    fb.text(lang_x + 12, 25, lang_label, TEXT);

    let reb_x = fb.width().saturating_sub(88);
    fb.rect(reb_x, 18, 72, 28, Color::rgb(96, 36, 40));
    fb.rect_outline(reb_x, 18, 72, 28, Color::rgb(160, 72, 72));
    fb.text(reb_x + 12, 25, "Reboot", TEXT);

    // Centered Emblem + Brand Sprite
    let top_y = fb.height() / 16;
    fb.draw_rgba_centered(top_y, LOGO_RGBA, BG);
    let title = if language == LANGUAGE_ARABIC {
        TITLE_AR
    } else {
        TITLE_EN
    };
    fb.draw_sprite_centered(top_y + 104, title, GOLD);

    // Login Card
    let card_w = 420u32;
    let card_h = 310u32;
    let card_x = fb.width().saturating_sub(card_w) / 2;
    let card_y = fb.height().saturating_sub(card_h) / 2 + 20;

    fb.rect(card_x + 6, card_y + 6, card_w, card_h, Color::rgb(5, 12, 18));
    fb.rect(card_x, card_y, card_w, card_h, CARD);
    fb.rect_outline(card_x, card_y, card_w, card_h, CARD_BORDER);
    fb.rect(card_x, card_y, card_w, 3, GOLD);

    let heading = if language == LANGUAGE_ARABIC {
        "Taleeq Display Manager (AR / RTL)"
    } else {
        "Sign in to Taleeq OS"
    };
    fb.text(card_x + 32, card_y + 24, heading, TEXT);

    // Username
    fb.text(card_x + 32, card_y + 62, "Username", MUTED);
    fb.rect(card_x + 32, card_y + 82, card_w - 64, 34, INPUT_BG);
    fb.rect_outline(
        card_x + 32,
        card_y + 82,
        card_w - 64,
        34,
        if active_field == 0 {
            INPUT_ACTIVE
        } else {
            CARD_BORDER
        },
    );
    let user_str = core::str::from_utf8(user).unwrap_or("");
    fb.text(card_x + 42, card_y + 92, user_str, TEXT);

    // Password
    fb.text(card_x + 32, card_y + 130, "Password", MUTED);
    fb.rect(card_x + 32, card_y + 150, card_w - 116, 34, INPUT_BG);
    fb.rect_outline(
        card_x + 32,
        card_y + 150,
        card_w - 116,
        34,
        if active_field == 1 {
            INPUT_ACTIVE
        } else {
            CARD_BORDER
        },
    );

    if show_password {
        let pass_str = core::str::from_utf8(pass).unwrap_or("");
        fb.text(card_x + 42, card_y + 160, pass_str, TEXT);
    } else {
        let dots = [b'*'; 24];
        let count = core::cmp::min(pass.len(), dots.len());
        let masked = core::str::from_utf8(&dots[..count]).unwrap_or("");
        fb.text(card_x + 42, card_y + 160, masked, GOLD);
    }

    // Show/Hide button
    let eye_x = card_x + card_w - 78;
    fb.rect(eye_x, card_y + 150, 46, 34, INPUT_BG);
    fb.rect_outline(eye_x, card_y + 150, 46, 34, CARD_BORDER);
    fb.text(
        eye_x + 8,
        card_y + 160,
        if show_password { "Hide" } else { "Show" },
        MUTED,
    );

    // Sign in button
    fb.rect(card_x + 32, card_y + 216, card_w - 64, 40, TEAL);
    fb.rect_outline(card_x + 32, card_y + 216, card_w - 64, 40, GOLD);
    fb.text_centered(card_y + 229, "Sign In (Enter)", 1, TEXT);

    if let Some(err) = error_msg {
        fb.text(card_x + 32, card_y + 272, err, ERR);
    } else {
        fb.text(
            card_x + 32,
            card_y + 272,
            "Default: user / taleeq   |   F5: Switch Language",
            MUTED,
        );
    }

    fb.draw_watermark(10, GOLD, MUTED);
    fb.draw_cursor(mx, my);
}
