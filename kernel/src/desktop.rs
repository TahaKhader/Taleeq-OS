//! Taleeq Desktop Environment (`taleeq-wm`) + Built-in Native Application Suite.
//!
//! Includes:
//! - Draggable, closable windows with Dark/Light theme and LTR/RTL layout mirroring
//! - Taskbar with Taleeq Start Menu, Workspace Pager (4 workspaces), Live Clock & Language Switcher
//! - `taleeq-terminal` (interactive shell: uname, dmesg, mem, ls, lang, theme, help, clear, reboot)
//! - `taleeq-monitor`  (live HUR Kernel CPU/RAM/uptime monitor)
//! - `taleeq-files`    (virtual filesystem explorer)
//! - `taleeq-settings` (Control Center: Theme, Language, About Taleeq OS & HUR Kernel)
//! - `taleeq-installer`(Live-to-Disk OS Installer wizard)

use core::fmt::Write;

use taleeq_boot_protocol::{
    KERNEL_NAME, KERNEL_VERSION_STRING, LANGUAGE_ARABIC, LANGUAGE_ENGLISH, OS_NAME,
};

use crate::arch;
use crate::framebuffer::{Color, FrameBuffer};
use crate::input::{InputController, KeyEvent};
use crate::io;
use crate::memory::MemoryStats;
use crate::serial::{self, StackLine};

const TASKBAR_H: u32 = 40;
const TITLEBAR_H: u32 = 28;
const MAX_TERM_LINES: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppId {
    Terminal = 0,
    Monitor = 1,
    Files = 2,
    Settings = 3,
    Installer = 4,
}

#[derive(Clone, Copy)]
struct Window {
    id: AppId,
    title: &'static str,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    open: bool,
    workspace: u8,
}

struct Theme {
    desktop_bg: Color,
    accent_gold: Color,
    accent_teal: Color,
    taskbar_bg: Color,
    win_bg: Color,
    win_title: Color,
    win_border: Color,
    text: Color,
    muted: Color,
}

impl Theme {
    const fn dark() -> Self {
        Self {
            desktop_bg: Color::rgb(12, 28, 42),
            accent_gold: Color::rgb(212, 175, 55),
            accent_teal: Color::rgb(0, 128, 96),
            taskbar_bg: Color::rgb(9, 20, 30),
            win_bg: Color::rgb(18, 36, 50),
            win_title: Color::rgb(24, 52, 70),
            win_border: Color::rgb(48, 96, 114),
            text: Color::rgb(240, 245, 248),
            muted: Color::rgb(148, 172, 184),
        }
    }

    const fn light() -> Self {
        Self {
            desktop_bg: Color::rgb(224, 234, 242),
            accent_gold: Color::rgb(180, 136, 24),
            accent_teal: Color::rgb(0, 116, 86),
            taskbar_bg: Color::rgb(242, 246, 250),
            win_bg: Color::rgb(250, 252, 254),
            win_title: Color::rgb(214, 228, 238),
            win_border: Color::rgb(156, 178, 194),
            text: Color::rgb(20, 32, 44),
            muted: Color::rgb(82, 102, 118),
        }
    }
}

struct TerminalState {
    lines: [[u8; 72]; MAX_TERM_LINES],
    lens: [usize; MAX_TERM_LINES],
    count: usize,
    input: [u8; 64],
    input_len: usize,
}

impl TerminalState {
    fn new() -> Self {
        let mut t = Self {
            lines: [[0; 72]; MAX_TERM_LINES],
            lens: [0; MAX_TERM_LINES],
            count: 0,
            input: [0; 64],
            input_len: 0,
        };
        t.push("Taleeq Shell (taleeq-sh) on HUR Kernel v1.0 (x86_64)");
        t.push("Type 'help' for commands: uname, dmesg, mem, ls, lang, theme, reboot");
        t
    }

    fn push(&mut self, s: &str) {
        if self.count == MAX_TERM_LINES {
            for i in 1..MAX_TERM_LINES {
                self.lines[i - 1] = self.lines[i];
                self.lens[i - 1] = self.lens[i];
            }
            self.count -= 1;
        }
        let idx = self.count;
        let bytes = s.as_bytes();
        let len = core::cmp::min(bytes.len(), 72);
        self.lines[idx][..len].copy_from_slice(&bytes[..len]);
        self.lens[idx] = len;
        self.count += 1;
    }

    fn clear(&mut self) {
        self.count = 0;
    }
}

pub fn run(
    fb: &FrameBuffer,
    input: &mut InputController,
    mem: MemoryStats,
    username: &str,
    initial_language: u32,
    open_installer: bool,
) -> ! {
    let mut language = initial_language;
    let mut dark_mode = true;
    let mut menu_open = false;
    let mut active_ws = 0u8;
    let mut focused = if open_installer { 4usize } else { 0usize };
    let mut dragging: Option<(usize, i32, i32)> = None;
    let mut installer_step = 0u8;
    let mut term = TerminalState::new();

    let mut windows = [
        Window {
            id: AppId::Terminal,
            title: "taleeq-terminal",
            x: 160,
            y: 64,
            w: 580,
            h: 320,
            open: !open_installer,
            workspace: 0,
        },
        Window {
            id: AppId::Monitor,
            title: "taleeq-monitor (HUR Kernel)",
            x: 220,
            y: 110,
            w: 440,
            h: 260,
            open: false,
            workspace: 0,
        },
        Window {
            id: AppId::Files,
            title: "taleeq-files",
            x: 190,
            y: 90,
            w: 460,
            h: 280,
            open: false,
            workspace: 0,
        },
        Window {
            id: AppId::Settings,
            title: "taleeq-settings",
            x: 250,
            y: 80,
            w: 480,
            h: 290,
            open: false,
            workspace: 0,
        },
        Window {
            id: AppId::Installer,
            title: "Install Taleeq OS",
            x: 180,
            y: 70,
            w: 520,
            h: 320,
            open: open_installer,
            workspace: 0,
        },
    ];

    let mut last_sec = arch::uptime_seconds();
    let mut dirty = true;

    loop {
        let sec = arch::uptime_seconds();
        if sec != last_sec {
            last_sec = sec;
            dirty = true;
        }

        if dirty {
            let theme = if dark_mode {
                Theme::dark()
            } else {
                Theme::light()
            };
            let m = input.mouse();
            draw_desktop(
                fb,
                &theme,
                language,
                active_ws,
                menu_open,
                &windows,
                focused,
                &term,
                mem,
                username,
                installer_step,
                m.x,
                m.y,
            );
            fb.present();
            dirty = false;
        }

        let (key, mouse) = input.poll();
        if mouse.moved || mouse.left_clicked || mouse.right_clicked {
            dirty = true;
        }

        // Handle active window drag
        if let Some((idx, off_x, off_y)) = dragging {
            if mouse.left {
                windows[idx].x = (mouse.x - off_x).clamp(0, (fb.width() as i32 - 80).max(0));
                windows[idx].y = (mouse.y - off_y)
                    .clamp(0, (fb.height() as i32 - TASKBAR_H as i32 - 32).max(0));
                dirty = true;
            } else {
                dragging = None;
            }
        }

        if mouse.left_clicked {
            let mx = mouse.x as u32;
            let my = mouse.y as u32;
            let bar_y = fb.height().saturating_sub(TASKBAR_H);
            let rtl = language == LANGUAGE_ARABIC;

            // 1. Taskbar clicks
            if my >= bar_y {
                let menu_btn_x = if rtl {
                    fb.width().saturating_sub(116)
                } else {
                    8
                };
                if mx >= menu_btn_x && mx < menu_btn_x + 108 {
                    menu_open = !menu_open;
                } else {
                    menu_open = false;
                    // Language toggle pill
                    let lang_x = if rtl {
                        12
                    } else {
                        fb.width().saturating_sub(176)
                    };
                    if mx >= lang_x && mx < lang_x + 68 {
                        language = toggle_lang(language);
                    }
                    // Workspace buttons (4 small buttons)
                    let ws_x = if rtl {
                        fb.width().saturating_sub(248)
                    } else {
                        128
                    };
                    for ws in 0..4u8 {
                        let bx = ws_x + ws as u32 * 28;
                        if mx >= bx && mx < bx + 24 {
                            active_ws = ws;
                        }
                    }
                }
            } else if menu_open {
                // 2. Start Menu item clicks
                let menu_w = 240u32;
                let menu_h = 236u32;
                let menu_x = if rtl {
                    fb.width().saturating_sub(menu_w + 8)
                } else {
                    8
                };
                let menu_y = bar_y.saturating_sub(menu_h + 4);
                if mx >= menu_x && mx < menu_x + menu_w && my >= menu_y && my < menu_y + menu_h {
                    let rel_y = my.saturating_sub(menu_y + 34);
                    let row = (rel_y / 32) as usize;
                    if row < 5 {
                        windows[row].open = true;
                        windows[row].workspace = active_ws;
                        focused = row;
                        menu_open = false;
                    } else if row == 5 {
                        io::reboot();
                    }
                } else {
                    menu_open = false;
                }
            } else {
                // 3. Check windows (focused first, then others)
                let mut handled = false;
                let order = [focused, 0, 1, 2, 3, 4];
                for &idx in &order {
                    let w = windows[idx];
                    if !w.open || w.workspace != active_ws {
                        continue;
                    }
                    let wx = w.x.max(0) as u32;
                    let wy = w.y.max(0) as u32;
                    if mx >= wx && mx < wx + w.w && my >= wy && my < wy + w.h {
                        focused = idx;
                        handled = true;
                        // Close button [X]
                        let close_x = wx + w.w.saturating_sub(26);
                        if my < wy + TITLEBAR_H && mx >= close_x {
                            windows[idx].open = false;
                        } else if my < wy + TITLEBAR_H {
                            dragging = Some((idx, mouse.x - w.x, mouse.y - w.y));
                        } else if idx == 3 {
                            // Settings clicks
                            if my >= wy + 70 && my < wy + 102 {
                                dark_mode = !dark_mode;
                            } else if my >= wy + 114 && my < wy + 146 {
                                language = toggle_lang(language);
                            }
                        } else if idx == 4 {
                            // Installer Next button
                            if my >= wy + w.h.saturating_sub(54) {
                                installer_step = (installer_step + 1) % 4;
                            }
                        }
                        break;
                    }
                }

                // 4. Desktop icons if no window caught click
                if !handled {
                    let icon_x = if rtl {
                        fb.width().saturating_sub(96)
                    } else {
                        20
                    };
                    for i in 0..5usize {
                        let iy = 24 + i as u32 * 76;
                        if mx >= icon_x && mx < icon_x + 76 && my >= iy && my < iy + 64 {
                            windows[i].open = true;
                            windows[i].workspace = active_ws;
                            focused = i;
                            break;
                        }
                    }
                }
            }
        }

        if let Some(ev) = key {
            dirty = true;
            match ev {
                KeyEvent::Super => menu_open = !menu_open,
                KeyEvent::ToggleLanguage => language = toggle_lang(language),
                KeyEvent::Escape => menu_open = false,
                _ if windows[0].open && windows[0].workspace == active_ws && focused == 0 => {
                    handle_terminal_key(
                        ev,
                        &mut term,
                        mem,
                        username,
                        &mut language,
                        &mut dark_mode,
                    );
                }
                _ => {}
            }
        }

        io::idle_wait();
    }
}

fn handle_terminal_key(
    ev: KeyEvent,
    term: &mut TerminalState,
    mem: MemoryStats,
    username: &str,
    language: &mut u32,
    dark_mode: &mut bool,
) {
    match ev {
        KeyEvent::Backspace => {
            term.input_len = term.input_len.saturating_sub(1);
        }
        KeyEvent::Char(ch) => {
            if term.input_len < term.input.len() {
                term.input[term.input_len] = ch;
                term.input_len += 1;
            }
        }
        KeyEvent::Enter => {
            let mut cmd_buf = [0u8; 64];
            let len = term.input_len;
            cmd_buf[..len].copy_from_slice(&term.input[..len]);
            term.input_len = 0;

            let cmd = core::str::from_utf8(&cmd_buf[..len]).unwrap_or("").trim();
            let mut echo = StackLine::new();
            let _ = write!(echo, "{username}@taleeq:~$ {cmd}");
            term.push(echo.as_str());

            match cmd {
                "" => {}
                "help" => {
                    term.push("Commands: uname, dmesg, mem, ls, whoami, lang, theme, clear, reboot");
                }
                "uname" => term.push(KERNEL_NAME),
                "uname -a" => {
                    let mut line = StackLine::new();
                    let _ = write!(line, "{OS_NAME} - {KERNEL_VERSION_STRING} SMP");
                    term.push(line.as_str());
                }
                "whoami" => term.push(username),
                "ls" => {
                    term.push("bin/  dev/  etc/  home/  proc/  usr/share/taleeq/locales/");
                }
                "mem" => {
                    let mut line = StackLine::new();
                    let _ = write!(
                        line,
                        "Usable: {} MiB | Kernel: {} KiB | Alloc pages: {}",
                        mem.usable_bytes / (1024 * 1024),
                        mem.kernel_bytes / 1024,
                        mem.allocated_pages
                    );
                    term.push(line.as_str());
                }
                "dmesg" => {
                    let total = serial::dmesg_len();
                    let start = total.saturating_sub(6);
                    for i in start..total {
                        term.push(serial::dmesg_get(i));
                    }
                }
                "lang" => {
                    *language = toggle_lang(*language);
                    term.push(if *language == LANGUAGE_ARABIC {
                        "Language switched to Arabic (RTL layout)"
                    } else {
                        "Language switched to English (LTR layout)"
                    });
                }
                "theme" => {
                    *dark_mode = !*dark_mode;
                    term.push(if *dark_mode {
                        "Theme: Dark Mode"
                    } else {
                        "Theme: Light Mode"
                    });
                }
                "clear" => term.clear(),
                "reboot" => io::reboot(),
                _ => term.push("Unknown command. Type 'help'."),
            }
        }
        _ => {}
    }
}

fn toggle_lang(lang: u32) -> u32 {
    if lang == LANGUAGE_ENGLISH {
        LANGUAGE_ARABIC
    } else {
        LANGUAGE_ENGLISH
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_desktop(
    fb: &FrameBuffer,
    theme: &Theme,
    language: u32,
    active_ws: u8,
    menu_open: bool,
    windows: &[Window; 5],
    focused: usize,
    term: &TerminalState,
    mem: MemoryStats,
    username: &str,
    installer_step: u8,
    mx: i32,
    my: i32,
) {
    let rtl = language == LANGUAGE_ARABIC;
    let bar_y = fb.height().saturating_sub(TASKBAR_H);

    // Desktop silk-wave gradient wallpaper
    fb.draw_wallpaper(theme.desktop_bg.0 == Theme::dark().desktop_bg.0);
    fb.rect(0, 0, fb.width(), 3, theme.accent_gold);

    // Desktop icons with crisp glyphs
    let icon_labels = ["Terminal", "Monitor", "Files", "Settings", "Install"];
    let icon_glyphs = [">_", "CPU", "DIR", "CFG", "INS"];
    let icon_colors = [
        Color::rgb(18, 88, 76),
        Color::rgb(34, 78, 132),
        Color::rgb(154, 118, 32),
        Color::rgb(74, 66, 118),
        Color::rgb(132, 54, 48),
    ];
    let icon_x = if rtl {
        fb.width().saturating_sub(96)
    } else {
        20
    };
    for i in 0..5 {
        let iy = 24 + i as u32 * 76;
        fb.rect(icon_x + 16, iy + 2, 44, 40, Color::rgb(6, 14, 22));
        fb.rect(icon_x + 14, iy, 44, 40, icon_colors[i]);
        fb.rect_outline(icon_x + 14, iy, 44, 40, theme.accent_gold);
        fb.text(icon_x + 22, iy + 13, icon_glyphs[i], Color::rgb(245, 248, 250));
        fb.text(icon_x + 6, iy + 46, icon_labels[i], theme.text);
    }

    // Bottom-right OS/Kernel watermark above taskbar
    fb.draw_watermark(TASKBAR_H + 8, theme.accent_gold, theme.muted);

    // Draw open windows (non-focused first, then focused on top)
    for (idx, w) in windows.iter().enumerate() {
        if w.open && w.workspace == active_ws && idx != focused {
            draw_window(fb, theme, w, false, term, mem, username, language, installer_step);
        }
    }
    if windows[focused].open && windows[focused].workspace == active_ws {
        draw_window(
            fb,
            theme,
            &windows[focused],
            true,
            term,
            mem,
            username,
            language,
            installer_step,
        );
    }

    // Taskbar
    fb.rect(0, bar_y, fb.width(), TASKBAR_H, theme.taskbar_bg);
    fb.rect(0, bar_y, fb.width(), 1, theme.win_border);

    // Taleeq Start Menu Button
    let menu_btn_x = if rtl {
        fb.width().saturating_sub(116)
    } else {
        8
    };
    fb.rect(menu_btn_x, bar_y + 6, 108, 28, theme.accent_teal);
    fb.rect_outline(menu_btn_x, bar_y + 6, 108, 28, theme.accent_gold);
    fb.text(menu_btn_x + 14, bar_y + 13, "Taleeq OS", Color::rgb(250, 250, 250));

    // Workspace pager (1..4)
    let ws_x = if rtl {
        fb.width().saturating_sub(248)
    } else {
        128
    };
    for ws in 0..4u8 {
        let bx = ws_x + ws as u32 * 28;
        let bg = if ws == active_ws {
            theme.accent_gold
        } else {
            theme.win_bg
        };
        let fg = if ws == active_ws {
            Color::rgb(12, 20, 28)
        } else {
            theme.muted
        };
        fb.rect(bx, bar_y + 8, 24, 24, bg);
        let label = match ws {
            0 => "1",
            1 => "2",
            2 => "3",
            _ => "4",
        };
        fb.text(bx + 8, bar_y + 13, label, fg);
    }

    // System Tray: Language pill + Uptime clock
    let lang_x = if rtl {
        12
    } else {
        fb.width().saturating_sub(176)
    };
    fb.rect(lang_x, bar_y + 8, 68, 24, theme.win_bg);
    fb.rect_outline(lang_x, bar_y + 8, 68, 24, theme.win_border);
    fb.text(
        lang_x + 12,
        bar_y + 13,
        if rtl { "AR RTL" } else { "EN LTR" },
        theme.accent_gold,
    );

    let secs = arch::uptime_seconds();
    let mins = secs / 60;
    let rem = secs % 60;
    let mut clock = StackLine::new();
    let _ = write!(clock, "Up {:02}:{:02}", mins, rem);
    let clock_x = if rtl {
        92
    } else {
        fb.width().saturating_sub(94)
    };
    fb.text(clock_x, bar_y + 13, clock.as_str(), theme.text);

    // Start Menu Popup
    if menu_open {
        let menu_w = 240u32;
        let menu_h = 236u32;
        let menu_x = if rtl {
            fb.width().saturating_sub(menu_w + 8)
        } else {
            8
        };
        let menu_y = bar_y.saturating_sub(menu_h + 4);
        fb.rect(menu_x, menu_y, menu_w, menu_h, theme.win_bg);
        fb.rect_outline(menu_x, menu_y, menu_w, menu_h, theme.accent_gold);
        fb.rect(menu_x, menu_y, menu_w, 28, theme.win_title);
        fb.text(menu_x + 12, menu_y + 7, "Taleeq Applications", theme.accent_gold);

        let entries = [
            "Terminal (taleeq-sh)",
            "System Monitor (HUR)",
            "File Manager",
            "Settings & Language",
            "Install Taleeq OS",
            "Reboot System",
        ];
        for (i, label) in entries.iter().enumerate() {
            let ey = menu_y + 34 + i as u32 * 32;
            let color = if i == 5 {
                Color::rgb(235, 108, 108)
            } else {
                theme.text
            };
            fb.text(menu_x + 14, ey + 8, label, color);
        }
    }

    fb.draw_cursor(mx, my);
}

#[allow(clippy::too_many_arguments)]
fn draw_window(
    fb: &FrameBuffer,
    theme: &Theme,
    w: &Window,
    is_focused: bool,
    term: &TerminalState,
    mem: MemoryStats,
    username: &str,
    language: u32,
    installer_step: u8,
) {
    let wx = w.x.max(0) as u32;
    let wy = w.y.max(0) as u32;

    // Shadow & frame
    fb.rect(wx + 5, wy + 5, w.w, w.h, Color::rgb(4, 10, 16));
    fb.rect(wx, wy, w.w, w.h, theme.win_bg);
    fb.rect_outline(
        wx,
        wy,
        w.w,
        w.h,
        if is_focused {
            theme.accent_gold
        } else {
            theme.win_border
        },
    );

    // Title bar
    fb.rect(wx + 1, wy + 1, w.w.saturating_sub(2), TITLEBAR_H, theme.win_title);
    fb.text(wx + 12, wy + 7, w.title, theme.text);

    // Close button [X]
    let close_x = wx + w.w.saturating_sub(24);
    fb.rect(close_x, wy + 5, 18, 18, Color::rgb(176, 56, 56));
    fb.text(close_x + 5, wy + 7, "X", Color::rgb(255, 255, 255));

    let cx = wx + 14;
    let cy = wy + TITLEBAR_H + 12;

    match w.id {
        AppId::Terminal => {
            fb.rect(
                wx + 6,
                wy + TITLEBAR_H + 4,
                w.w.saturating_sub(12),
                w.h.saturating_sub(TITLEBAR_H + 10),
                Color::rgb(9, 18, 26),
            );
            for i in 0..term.count {
                let line = core::str::from_utf8(&term.lines[i][..term.lens[i]]).unwrap_or("");
                fb.text(cx, cy + i as u32 * 18, line, Color::rgb(190, 236, 212));
            }
            let prompt_y = cy + term.count as u32 * 18;
            let mut prompt = StackLine::new();
            let input_str = core::str::from_utf8(&term.input[..term.input_len]).unwrap_or("");
            let _ = write!(prompt, "{username}@taleeq:~$ {input_str}_");
            fb.text(cx, prompt_y, prompt.as_str(), theme.accent_gold);
        }
        AppId::Monitor => {
            fb.text(cx, cy, KERNEL_VERSION_STRING, theme.accent_gold);
            let mut l1 = StackLine::new();
            let _ = write!(l1, "Uptime: {} sec ({} ticks)", arch::uptime_seconds(), arch::ticks());
            fb.text(cx, cy + 28, l1.as_str(), theme.text);

            let usable_mb = mem.usable_bytes / (1024 * 1024);
            let used_mb = (mem.kernel_bytes + mem.allocated_pages * 4096) / (1024 * 1024);
            let mut l2 = StackLine::new();
            let _ = write!(
                l2,
                "RAM Usable: {} MiB | Allocated: {} MiB ({} pages)",
                usable_mb, used_mb, mem.allocated_pages
            );
            fb.text(cx, cy + 54, l2.as_str(), theme.text);

            // Visual RAM bar
            fb.rect(cx, cy + 82, 360, 16, Color::rgb(12, 24, 34));
            let fill = if usable_mb > 0 {
                ((used_mb.max(1) * 360) / usable_mb).min(360) as u32
            } else {
                24
            };
            fb.rect(cx, cy + 82, fill.max(18), 16, theme.accent_teal);
            fb.rect_outline(cx, cy + 82, 360, 16, theme.win_border);

            fb.text(cx, cy + 118, "Active Subsystems:", theme.muted);
            fb.text(cx, cy + 140, "  [OK] HUR Kernel x86_64 (GDT/IDT/PIC/PIT)", theme.text);
            fb.text(cx, cy + 160, "  [OK] taleeq-wm Compositor (Double-Buffered)", theme.text);
            fb.text(cx, cy + 180, "  [OK] taleeq-dm Auth + Universal Locale Engine", theme.text);
        }
        AppId::Files => {
            fb.text(cx, cy, "Location: / (Taleeq VFS Root)", theme.accent_gold);
            let items = [
                "[DIR]  /boot/EFI/TALEEQ/KERNEL.ELF (HUR Kernel)",
                "[DIR]  /dev  (fb0, kbd0, mouse0, ttyS0)",
                "[DIR]  /etc  (passwd, group, shadow)",
                "[DIR]  /home/user",
                "[DIR]  /proc (cpuinfo, meminfo, version)",
                "[DIR]  /usr/share/taleeq/locales (en.lang, ar.lang)",
                "[DIR]  /usr/share/taleeq/keymaps",
            ];
            for (i, item) in items.iter().enumerate() {
                fb.text(cx, cy + 28 + i as u32 * 24, item, theme.text);
            }
        }
        AppId::Settings => {
            fb.text(cx, cy, "Taleeq OS Control Center", theme.accent_gold);
            fb.rect(cx, cy + 30, 320, 32, theme.accent_teal);
            fb.text(cx + 12, cy + 39, "Click: Toggle Dark / Light Theme", Color::rgb(250, 250, 250));

            fb.rect(cx, cy + 74, 320, 32, theme.win_title);
            fb.rect_outline(cx, cy + 74, 320, 32, theme.accent_gold);
            fb.text(
                cx + 12,
                cy + 83,
                if language == LANGUAGE_ARABIC {
                    "Click: Language = Arabic (RTL)"
                } else {
                    "Click: Language = English (LTR)"
                },
                theme.text,
            );

            fb.text(cx, cy + 128, "About System:", theme.muted);
            fb.text(cx, cy + 150, "  OS: Taleeq OS (100% From Scratch)", theme.text);
            fb.text(cx, cy + 170, "  Kernel: HUR Kernel v1.0 (x86_64)", theme.text);
            fb.text(cx, cy + 190, "  Locales: Pluggable /usr/share/taleeq/locales/*.lang", theme.text);
        }
        AppId::Installer => {
            fb.text(cx, cy, "Taleeq OS Live-to-Disk Installer", theme.accent_gold);
            let steps = [
                "Step 1/4: Welcome & Language Selection (Arabic / English)",
                "Step 2/4: Target Disk Detection (AHCI / NVMe / VirtIO-Blk)",
                "Step 3/4: GPT + FAT32 EFI Partition & HUR Kernel Copy",
                "Step 4/4: Ready! Click Next to restart wizard preview.",
            ];
            for (i, s) in steps.iter().enumerate() {
                let c = if i as u8 == installer_step {
                    theme.accent_gold
                } else {
                    theme.muted
                };
                fb.text(cx, cy + 34 + i as u32 * 30, s, c);
            }
            let btn_y = wy + w.h.saturating_sub(50);
            fb.rect(cx, btn_y, 160, 32, theme.accent_teal);
            fb.rect_outline(cx, btn_y, 160, 32, theme.accent_gold);
            fb.text(cx + 36, btn_y + 9, "Next Step >", Color::rgb(250, 250, 250));
        }
    }
}
