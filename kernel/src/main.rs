#![no_std]
#![no_main]

mod arch;
mod desktop;
mod framebuffer;
mod hyperv;
mod input;
mod io;
mod login;
mod memory;
mod serial;

use core::panic::PanicInfo;

use taleeq_boot_protocol::{
    BootInfo, BOOT_INFO_MAGIC, BOOT_MODE_INSTALL, BOOT_MODE_LIVE, BOOT_MODE_SAFE_DEBUG,
    KERNEL_VERSION_STRING, OS_NAME,
};

/// HUR Kernel (`x86_64`) entry point.
///
/// The custom Taleeq bootloader sets `RSP` to `boot_info.kernel_stack_top` and
/// passes `BootInfo*` in `RDI` according to the System V x86_64 C ABI.
#[no_mangle]
pub unsafe extern "C" fn _start(boot_info: *const BootInfo) -> ! {
    serial::init();
    serial::log_line("==================================================");
    serial::log_fmt(format_args!("{} booting {}", OS_NAME, KERNEL_VERSION_STRING));
    serial::log_line("100% from scratch bare-metal Rust + x86_64 Assembly");

    if boot_info.is_null() {
        serial::log_line("FATAL: null BootInfo pointer");
        hang();
    }
    let info = &*boot_info;
    if info.magic != BOOT_INFO_MAGIC || info.framebuffer.address == 0 {
        serial::log_line("FATAL: invalid BootInfo magic or missing framebuffer");
        hang();
    }

    let locale = if info.language == taleeq_boot_protocol::LANGUAGE_ARABIC {
        taleeq_locale::Locale::arabic()
    } else {
        taleeq_locale::Locale::english()
    };
    serial::log_fmt(format_args!(
        "i18n: active locale = {} ({}, {})",
        locale.code(),
        locale.meta("name").unwrap_or("English"),
        locale.direction().as_str()
    ));

    // 1. CPU & Interrupt infrastructure (GDT, IDT, PIC 8259, 100 Hz PIT)
    arch::init();
    serial::log_line("arch: GDT, IDT, PIC 8259, PIT (100 Hz) initialized");

    // 2. Physical Memory Manager & double-buffered framebuffer
    let mut pmm = memory::Pmm::init(info);
    let stats_initial = pmm.stats();
    serial::log_fmt(format_args!(
        "pmm: {} regions, {} MiB usable RAM",
        stats_initial.regions,
        stats_initial.usable_bytes / (1024 * 1024)
    ));

    let fb_pages = (info.framebuffer.size + 4095) / 4096;
    let backbuffer = pmm.alloc_pages(fb_pages);
    if backbuffer.is_some() {
        serial::log_fmt(format_args!(
            "gfx: linear framebuffer {}x{}x32 (double-buffered)",
            info.framebuffer.width, info.framebuffer.height
        ));
    } else {
        serial::log_fmt(format_args!(
            "gfx: linear framebuffer {}x{}x32 (direct VRAM)",
            info.framebuffer.width, info.framebuffer.height
        ));
    }
    let fb = framebuffer::FrameBuffer::new(info.framebuffer, backbuffer);

    // 3. Input Controllers (Hyper-V VMBus + PS/2 Keyboard & Mouse)
    let mut input_ctl = input::InputController::init(&mut pmm, fb.width(), fb.height());
    serial::log_line("input: keyboard & mouse controllers ready");

    // Enable hardware interrupts (PIT timer ticks)
    io::enable_interrupts();
    serial::log_line("hur: interrupts enabled, kernel subsystems online");

    let mode_label = match info.boot_mode {
        BOOT_MODE_LIVE => "Live & Desktop Mode",
        BOOT_MODE_INSTALL => "Installer Mode",
        BOOT_MODE_SAFE_DEBUG => "Safe Graphics / Verbose Mode",
        _ => "Default Mode",
    };
    serial::log_fmt(format_args!("boot: mode = {}", mode_label));

    // Safe Graphics / Verbose Mode displays live HUR Kernel dmesg before continuing
    if info.boot_mode == BOOT_MODE_SAFE_DEBUG {
        show_verbose_console(&fb, &mut input_ctl);
    }

    // 4. Taleeq Display Manager (Graphical Login Screen)
    let session = login::run(&fb, &mut input_ctl, info.language);
    let username = core::str::from_utf8(&session.username[..session.username_len]).unwrap_or("user");

    // 5. Taleeq Desktop Environment
    desktop::run(
        &fb,
        &mut input_ctl,
        pmm.stats(),
        username,
        session.language,
        info.boot_mode == BOOT_MODE_INSTALL,
    )
}

fn show_verbose_console(fb: &framebuffer::FrameBuffer, input: &mut input::InputController) {
    let bg = framebuffer::Color::rgb(8, 16, 24);
    let gold = framebuffer::Color::rgb(212, 175, 55);
    let green = framebuffer::Color::rgb(132, 232, 176);
    let muted = framebuffer::Color::rgb(156, 176, 190);

    fb.clear(bg);
    fb.rect(0, 0, fb.width(), 4, gold);
    fb.text(24, 20, "Taleeq OS - HUR Kernel v1.0 (x86_64) [Verbose / dmesg]", gold);

    let total = serial::dmesg_len();
    for i in 0..total {
        fb.text(24, 54 + i as u32 * 20, serial::dmesg_get(i), green);
    }
    fb.text(
        24,
        fb.height().saturating_sub(48),
        "Press ENTER to continue to Taleeq Display Manager, or ESC to reboot...",
        muted,
    );
    fb.draw_watermark(10, gold, muted);
    fb.present();

    loop {
        let (key, _) = input.poll();
        if let Some(ev) = key {
            match ev {
                input::KeyEvent::Enter => return,
                input::KeyEvent::Escape => io::reboot(),
                _ => {}
            }
        }
        io::idle_wait();
    }
}

fn hang() -> ! {
    io::disable_interrupts();
    loop {
        io::idle_wait();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    serial::log_fmt(format_args!("KERNEL PANIC: {}", info));
    hang()
}
