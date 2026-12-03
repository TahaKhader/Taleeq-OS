//! Low-level x86_64 port I/O and CPU helpers for HUR Kernel.

use core::arch::asm;

#[inline]
pub unsafe fn outb(port: u16, value: u8) {
    asm!(
        "out dx, al",
        in("dx") port,
        in("al") value,
        options(nomem, nostack, preserves_flags)
    );
}

#[inline]
pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!(
        "in al, dx",
        out("al") value,
        in("dx") port,
        options(nomem, nostack, preserves_flags)
    );
    value
}

#[inline]
pub unsafe fn io_wait() {
    outb(0x80, 0);
}

#[inline]
pub fn disable_interrupts() {
    unsafe {
        asm!("cli", options(nomem, nostack, preserves_flags));
    }
}

#[inline]
pub fn enable_interrupts() {
    unsafe {
        asm!("sti", options(nomem, nostack, preserves_flags));
    }
}

#[inline]
pub fn halt() {
    unsafe {
        asm!("hlt", options(nomem, nostack, preserves_flags));
    }
}

/// Waits briefly in event loops: uses `hlt` when PIT IRQ0 is active, or `pause` on Hyper-V Gen 2.
#[inline]
pub fn idle_wait() {
    if crate::hyperv::active() {
        for _ in 0..256 {
            core::hint::spin_loop();
        }
    } else {
        halt();
    }
}

/// Triggers a clean ACPI/QEMU/PS2 reboot.
pub fn reboot() -> ! {
    disable_interrupts();
    unsafe {
        // 8042 keyboard controller CPU reset pulse
        for _ in 0..10_000 {
            if inb(0x64) & 0x02 == 0 {
                break;
            }
        }
        outb(0x64, 0xFE);
    }
    loop {
        halt();
    }
}
