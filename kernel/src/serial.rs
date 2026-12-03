//! COM1 UART serial console and in-memory HUR Kernel `dmesg` ring buffer.

use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::io::{inb, outb};

const COM1: u16 = 0x3F8;
const DMESG_LINES: usize = 64;
const DMESG_LINE_LEN: usize = 96;

static SERIAL_READY: AtomicBool = AtomicBool::new(false);
static DMESG_COUNT: AtomicUsize = AtomicUsize::new(0);
static mut DMESG_BUF: [[u8; DMESG_LINE_LEN]; DMESG_LINES] = [[0; DMESG_LINE_LEN]; DMESG_LINES];
static mut DMESG_LENS: [usize; DMESG_LINES] = [0; DMESG_LINES];

/// Initializes COM1 at 115200 8N1 for early HUR Kernel diagnostics.
pub fn init() {
    unsafe {
        outb(COM1 + 1, 0x00); // Disable interrupts
        outb(COM1 + 3, 0x80); // Enable DLAB
        outb(COM1 + 0, 0x01); // 115200 baud divisor low
        outb(COM1 + 1, 0x00); // divisor high
        outb(COM1 + 3, 0x03); // 8 bits, no parity, one stop bit
        outb(COM1 + 2, 0xC7); // Enable FIFO, clear, 14-byte threshold
        outb(COM1 + 4, 0x0B); // IRQs enabled, RTS/DSR set
    }
    SERIAL_READY.store(true, Ordering::Release);
}

fn write_byte(byte: u8) {
    if !SERIAL_READY.load(Ordering::Acquire) {
        return;
    }
    unsafe {
        for _ in 0..10_000 {
            if inb(COM1 + 5) & 0x20 != 0 {
                break;
            }
        }
        outb(COM1, byte);
    }
}

pub fn write_str(s: &str) {
    for byte in s.bytes() {
        if byte == b'\n' {
            write_byte(b'\r');
        }
        write_byte(byte);
    }
}

/// Appends a single log line to the HUR Kernel `dmesg` ring buffer and mirrors it to COM1.
pub fn log_line(line: &str) {
    let idx = DMESG_COUNT.fetch_add(1, Ordering::AcqRel) % DMESG_LINES;
    let bytes = line.as_bytes();
    let len = core::cmp::min(bytes.len(), DMESG_LINE_LEN);
    unsafe {
        DMESG_BUF[idx][..len].copy_from_slice(&bytes[..len]);
        DMESG_LENS[idx] = len;
    }
    write_str("[HUR] ");
    write_str(line);
    write_str("\n");
}

/// Logs a formatted line into `dmesg` and COM1.
pub fn log_fmt(args: fmt::Arguments<'_>) {
    let mut scratch = StackLine::new();
    let _ = scratch.write_fmt(args);
    log_line(scratch.as_str());
}

/// Returns the total number of logged `dmesg` lines (capped at `DMESG_LINES`).
pub fn dmesg_len() -> usize {
    core::cmp::min(DMESG_COUNT.load(Ordering::Acquire), DMESG_LINES)
}

/// Returns the `i`-th stored `dmesg` line (oldest to newest).
pub fn dmesg_get(index: usize) -> &'static str {
    let total = DMESG_COUNT.load(Ordering::Acquire);
    let stored = core::cmp::min(total, DMESG_LINES);
    if index >= stored {
        return "";
    }
    let start = if total > DMESG_LINES {
        total % DMESG_LINES
    } else {
        0
    };
    let slot = (start + index) % DMESG_LINES;
    unsafe {
        let len = DMESG_LENS[slot];
        core::str::from_utf8(&DMESG_BUF[slot][..len]).unwrap_or("")
    }
}

/// Tiny stack-backed `core::fmt::Write` buffer for formatting without a heap.
pub struct StackLine {
    buf: [u8; DMESG_LINE_LEN],
    len: usize,
}

impl StackLine {
    pub const fn new() -> Self {
        Self {
            buf: [0; DMESG_LINE_LEN],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl Write for StackLine {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let remain = self.buf.len().saturating_sub(self.len);
        let take = core::cmp::min(remain, s.len());
        self.buf[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}
