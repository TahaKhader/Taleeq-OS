//! x86_64 architecture setup for HUR Kernel: GDT, IDT, PIC 8259, and PIT 100 Hz timer.

use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};

use crate::io::{io_wait, outb};

static TICKS: AtomicU64 = AtomicU64::new(0);

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

#[repr(C, align(16))]
struct Gdt([u64; 3]);

// Null, 64-bit Kernel Code (0x08), Kernel Data (0x10)
static GDT: Gdt = Gdt([
    0x0000_0000_0000_0000,
    0x00AF_9A00_0000_FFFF,
    0x00CF_9200_0000_FFFF,
]);

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl IdtEntry {
    const fn missing() -> Self {
        Self {
            offset_low: 0,
            selector: 0,
            ist: 0,
            type_attr: 0,
            offset_mid: 0,
            offset_high: 0,
            zero: 0,
        }
    }

    fn set_handler(&mut self, handler: u64) {
        self.offset_low = (handler & 0xFFFF) as u16;
        self.selector = 0x08;
        self.ist = 0;
        self.type_attr = 0x8E; // Present, Ring 0, Interrupt Gate
        self.offset_mid = ((handler >> 16) & 0xFFFF) as u16;
        self.offset_high = ((handler >> 32) & 0xFFFF_FFFF) as u32;
        self.zero = 0;
    }
}

#[repr(C, align(16))]
struct Idt([IdtEntry; 256]);

static mut IDT: Idt = Idt([IdtEntry::missing(); 256]);

global_asm!(
    ".global hur_isr_timer",
    "hur_isr_timer:",
    "push rax",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "call hur_timer_tick",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "iretq",
    ".global hur_isr_spurious",
    "hur_isr_spurious:",
    "push rax",
    "mov al, 0x20",
    "out 0x20, al",
    "pop rax",
    "iretq",
    ".global hur_isr_noop",
    "hur_isr_noop:",
    "iretq",
    ".global hur_isr_exception",
    "hur_isr_exception:",
    "cli",
    "2: hlt",
    "jmp 2b",
);

extern "C" {
    fn hur_isr_timer();
    fn hur_isr_spurious();
    fn hur_isr_noop();
    fn hur_isr_exception();
}

#[no_mangle]
extern "C" fn hur_timer_tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    unsafe {
        // EOI to Master PIC
        outb(0x20, 0x20);
    }
}

/// Initializes GDT, IDT, PIC (remapped to vectors 32..47), and 100 Hz PIT timer.
pub fn init() {
    unsafe {
        load_gdt();
        init_idt();
        init_pic();
        init_pit(100);
    }
}

unsafe fn load_gdt() {
    let gdtr = DescriptorTablePointer {
        limit: (core::mem::size_of::<Gdt>() - 1) as u16,
        base: &GDT as *const Gdt as u64,
    };
    asm!(
        "lgdt [{gdtr}]",
        "push 0x08",
        "lea rax, [rip + 2f]",
        "push rax",
        "retfq",
        "2:",
        "mov ax, 0x10",
        "mov ds, ax",
        "mov es, ax",
        "mov fs, ax",
        "mov gs, ax",
        "mov ss, ax",
        gdtr = in(reg) &gdtr,
        out("rax") _,
    );
}

unsafe fn init_idt() {
    let exc = hur_isr_exception as *const () as u64;
    let spur = hur_isr_spurious as *const () as u64;
    let timer = hur_isr_timer as *const () as u64;

    for i in 0..32 {
        IDT.0[i].set_handler(exc);
    }
    for i in 32..48 {
        IDT.0[i].set_handler(spur);
    }
    // IRQ0 -> Vector 32 (PIT timer)
    IDT.0[32].set_handler(timer);
    // Vector 0x32 (50) -> Hyper-V SynIC SINT2 (AutoEOI)
    IDT.0[0x32].set_handler(hur_isr_noop as *const () as u64);

    let idtr = DescriptorTablePointer {
        limit: (core::mem::size_of::<Idt>() - 1) as u16,
        base: core::ptr::addr_of!(IDT) as u64,
    };
    asm!("lidt [{idtr}]", idtr = in(reg) &idtr, options(nostack, preserves_flags));
}

unsafe fn init_pic() {
    // ICW1: initialize + ICW4 needed
    outb(0x20, 0x11);
    io_wait();
    outb(0xA0, 0x11);
    io_wait();
    // ICW2: vector offsets 32 and 40
    outb(0x21, 0x20);
    io_wait();
    outb(0xA1, 0x28);
    io_wait();
    // ICW3: cascade wiring
    outb(0x21, 0x04);
    io_wait();
    outb(0xA1, 0x02);
    io_wait();
    // ICW4: 8086 mode
    outb(0x21, 0x01);
    io_wait();
    outb(0xA1, 0x01);
    io_wait();
    // Unmask only IRQ0 (timer). Keyboard/mouse are polled cleanly from 8042.
    outb(0x21, 0xFE);
    outb(0xA1, 0xFF);
}

unsafe fn init_pit(hz: u32) {
    let divisor = (1_193_182u32 / hz.max(1)) as u16;
    outb(0x43, 0x36); // Channel 0, lobyte/hibyte, rate generator
    outb(0x40, (divisor & 0xFF) as u8);
    outb(0x40, (divisor >> 8) as u8);
}

/// Returns ticks elapsed since HUR Kernel started (100 ticks = 1 second).
pub fn ticks() -> u64 {
    if crate::hyperv::active() {
        crate::hyperv::ticks_100hz()
    } else {
        TICKS.load(Ordering::Relaxed)
    }
}

/// Returns whole seconds elapsed since boot.
pub fn uptime_seconds() -> u64 {
    ticks() / 100
}
