//! Bare-metal Hyper-V SynIC & VMBus driver (Synthetic Keyboard + Synthetic Mouse)
//! for running Taleeq OS / HUR Kernel interactively inside Hyper-V Generation 2 VMs.

use core::arch::asm;
use core::ptr;

use crate::input::KeyEvent;
use crate::memory::Pmm;
use crate::serial;

// Hyper-V MSRs (TLFS)
const HV_X64_MSR_GUEST_OS_ID: u32 = 0x4000_0000;
const HV_X64_MSR_HYPERCALL: u32 = 0x4000_0001;
const HV_X64_MSR_TIME_REF_COUNT: u32 = 0x4000_0020;
const HV_X64_MSR_SCONTROL: u32 = 0x4000_0080;
const HV_X64_MSR_SIEFP: u32 = 0x4000_0082;
const HV_X64_MSR_SIMP: u32 = 0x4000_0083;
const HV_X64_MSR_EOM: u32 = 0x4000_0084;
const HV_X64_MSR_SINT2: u32 = 0x4000_0092;

// Hypercall codes
const HVCALL_POST_MESSAGE: u64 = 0x005C;
const HVCALL_SIGNAL_EVENT: u64 = 0x005D;
const HV_FAST_CALL_FLAG: u64 = 1 << 16;

// VMBus constants
const VMBUS_SINT: usize = 2;
const VMBUS_VERSION_WIN8_1: u32 = 0x0003_0000;
const VMBUS_MESSAGE_CONNECTION_ID: u32 = 1;
const HVMSG_VMBUS: u32 = 1;

const CHANNELMSG_OFFERCHANNEL: u32 = 1;
const CHANNELMSG_ALLOFFERS_DELIVERED: u32 = 2;
const CHANNELMSG_OPENCHANNEL: u32 = 5;
const CHANNELMSG_OPENCHANNEL_RESULT: u32 = 6;
const CHANNELMSG_GPADL_HEADER: u32 = 8;
const CHANNELMSG_GPADL_CREATED: u32 = 10;
const CHANNELMSG_REQUESTOFFERS: u32 = 13;
const CHANNELMSG_INITIATE_CONTACT: u32 = 14;
const CHANNELMSG_VERSION_RESPONSE: u32 = 15;

const VM_PKT_DATA_INBAND: u16 = 6;

// Little-endian Microsoft GUIDs
// Keyboard: {f912ad6d-2b17-48ea-bd65-f927a61c7684}
const GUID_KBD: [u8; 16] = [
    0x6d, 0xad, 0x12, 0xf9, 0x17, 0x2b, 0xea, 0x48, 0xbd, 0x65, 0xf9, 0x27, 0xa6, 0x1c, 0x76,
    0x84,
];
// Mouse/HID: {cfa8b69e-5b4a-4cc0-b98b-8ba1a1f3f95a}
const GUID_MOUSE: [u8; 16] = [
    0x9e, 0xb6, 0xa8, 0xcf, 0x4a, 0x5b, 0xc0, 0x4c, 0xb9, 0x8b, 0x8b, 0xa1, 0xa1, 0xf3, 0xf9,
    0x5a,
];

const RING_DATA_PAGES: usize = 3; // 12 KiB data + 1 header page = 4 pages per direction
const RING_DIR_PAGES: usize = 1 + RING_DATA_PAGES;
const RING_DATA_SIZE: usize = RING_DATA_PAGES * 4096;

static mut HYPERV_ACTIVE: bool = false;

/// Detects whether HUR Kernel is running under Microsoft Hyper-V (`CPUID 0x40000000`).
pub fn is_hyperv() -> bool {
    let (_, ebx, ecx, edx) = cpuid(0x4000_0000);
    ebx == 0x7263_694D && ecx == 0x666F_736F && edx == 0x7648_2074
}

pub fn active() -> bool {
    unsafe { HYPERV_ACTIVE }
}

/// Reads Hyper-V's 100ns reference counter MSR and converts to 100 Hz ticks.
pub fn ticks_100hz() -> u64 {
    unsafe { rdmsr(HV_X64_MSR_TIME_REF_COUNT) / 100_000 }
}

#[derive(Clone, Copy)]
struct VmbusChannel {
    relid: u32,
    conn_id: u32,
    gpadl: u32,
    tx_ring: u64, // 4 pages (page 0 header, pages 1..3 data)
    rx_ring: u64, // 4 pages (page 0 header, pages 1..3 data)
    open: bool,
}

impl VmbusChannel {
    const fn empty() -> Self {
        Self {
            relid: 0,
            conn_id: 0,
            gpadl: 0,
            tx_ring: 0,
            rx_ring: 0,
            open: false,
        }
    }
}

pub struct HypervInput {
    hypercall_page: u64,
    simp_page: u64,
    post_buf: u64,
    kbd: VmbusChannel,
    mouse: VmbusChannel,
    shift: bool,
    alt: bool,
    screen_w: u32,
    screen_h: u32,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub mouse_left: bool,
    pub mouse_right: bool,
    pub mouse_moved: bool,
}

impl HypervInput {
    /// Initializes Hyper-V SynIC, negotiates VMBus, and opens Synthetic Keyboard & Mouse channels.
    pub fn init(pmm: &mut Pmm, screen_w: u32, screen_h: u32) -> Option<Self> {
        if !is_hyperv() {
            return None;
        }
        serial::log_line("hyperv: Microsoft Hyper-V detected, initializing SynIC + VMBus");

        // Allocate 4 KiB-aligned pages for Hypercall, SIMP, SIEFP, IntPage, Monitor1, Monitor2, PostBuf
        let hypercall_page = pmm.alloc_pages(1)?;
        let simp_page = pmm.alloc_pages(1)?;
        let siefp_page = pmm.alloc_pages(1)?;
        let int_page = pmm.alloc_pages(1)?;
        let mon1_page = pmm.alloc_pages(1)?;
        let mon2_page = pmm.alloc_pages(1)?;
        let post_buf = pmm.alloc_pages(1)?;

        unsafe {
            ptr::write_bytes(simp_page as *mut u8, 0, 4096);
            ptr::write_bytes(siefp_page as *mut u8, 0, 4096);
            ptr::write_bytes(int_page as *mut u8, 0, 4096);
            ptr::write_bytes(mon1_page as *mut u8, 0, 4096);
            ptr::write_bytes(mon2_page as *mut u8, 0, 4096);
            ptr::write_bytes(post_buf as *mut u8, 0, 4096);

            // 1. Register Guest OS ID (Open-source OS type, Taleeq HUR Kernel v1.0)
            wrmsr(HV_X64_MSR_GUEST_OS_ID, (1u64 << 63) | (0x0100u64 << 16) | 1);
            // 2. Enable Hypercall page
            wrmsr(HV_X64_MSR_HYPERCALL, hypercall_page | 1);
            // 3. Configure SynIC SIMP, SIEFP, SINT2 (AutoEOI, vector 0x32), SCONTROL
            wrmsr(HV_X64_MSR_SIMP, simp_page | 1);
            wrmsr(HV_X64_MSR_SIEFP, siefp_page | 1);
            wrmsr(HV_X64_MSR_SINT2, (1u64 << 17) | 0x32);
            wrmsr(HV_X64_MSR_SCONTROL, 1);

            HYPERV_ACTIVE = true;
        }

        let mut hv = Self {
            hypercall_page,
            simp_page,
            post_buf,
            kbd: VmbusChannel::empty(),
            mouse: VmbusChannel::empty(),
            shift: false,
            alt: false,
            screen_w,
            screen_h,
            mouse_x: (screen_w / 2) as i32,
            mouse_y: (screen_h / 2) as i32,
            mouse_left: false,
            mouse_right: false,
            mouse_moved: false,
        };

        // 4. VMBus Initiate Contact (v3.0 Win8.1+)
        let mut contact = [0u8; 40];
        write_u32(&mut contact, 0, CHANNELMSG_INITIATE_CONTACT);
        write_u32(&mut contact, 8, VMBUS_VERSION_WIN8_1);
        write_u32(&mut contact, 12, 0); // target_vcpu = 0
        write_u64(&mut contact, 16, int_page);
        write_u64(&mut contact, 24, mon1_page);
        write_u64(&mut contact, 32, mon2_page);

        if !hv.post_vmbus(&contact) {
            serial::log_line("hyperv: VMBus INITIATE_CONTACT post failed");
            return Some(hv);
        }

        let mut negotiated = false;
        for _ in 0..200_000 {
            if let Some(msg) = hv.poll_synic_msg() {
                if read_u32(&msg, 0) == CHANNELMSG_VERSION_RESPONSE && msg[8] != 0 {
                    negotiated = true;
                    break;
                }
            }
            core::hint::spin_loop();
        }
        if !negotiated {
            serial::log_line("hyperv: VMBus version negotiation timed out");
            return Some(hv);
        }
        serial::log_line("hyperv: VMBus v3.0 negotiated");

        // 5. Request channel offers and find Synthetic Keyboard & Mouse
        let mut req = [0u8; 8];
        write_u32(&mut req, 0, CHANNELMSG_REQUESTOFFERS);
        let _ = hv.post_vmbus(&req);

        for _ in 0..400_000 {
            if let Some(msg) = hv.poll_synic_msg() {
                let msg_type = read_u32(&msg, 0);
                if msg_type == CHANNELMSG_OFFERCHANNEL {
                    let guid = &msg[8..24];
                    let relid = read_u32(&msg, 184);
                    let conn_id = read_u32(&msg, 192);
                    if guid == GUID_KBD {
                        hv.kbd.relid = relid;
                        hv.kbd.conn_id = conn_id;
                        serial::log_fmt(format_args!("hyperv: found Synthetic Keyboard relid={}", relid));
                    } else if guid == GUID_MOUSE {
                        hv.mouse.relid = relid;
                        hv.mouse.conn_id = conn_id;
                        serial::log_fmt(format_args!("hyperv: found Synthetic Mouse relid={}", relid));
                    }
                } else if msg_type == CHANNELMSG_ALLOFFERS_DELIVERED {
                    break;
                }
            }
            core::hint::spin_loop();
        }

        // 6. Open Synthetic Keyboard channel + send protocol request
        if hv.kbd.relid != 0 {
            if hv.open_channel(pmm, true, 0x101) {
                let mut kbd_req = [0u8; 8];
                write_u32(&mut kbd_req, 0, 1); // SYNTH_KBD_PROTOCOL_REQUEST
                write_u32(&mut kbd_req, 4, 0x0001_0000); // v1.0
                hv.send_packet(true, &kbd_req, 1);
                serial::log_line("hyperv: Synthetic Keyboard channel opened");
            }
        }

        // 7. Open Synthetic Mouse channel + send HID protocol request
        if hv.mouse.relid != 0 {
            if hv.open_channel(pmm, false, 0x102) {
                let mut hid_req = [0u8; 20];
                write_u32(&mut hid_req, 0, 1); // PIPE_TYPE_DATA
                write_u32(&mut hid_req, 4, 12); // pipe payload size
                write_u32(&mut hid_req, 8, 0); // SYNTH_HID_PROTOCOL_REQUEST
                write_u32(&mut hid_req, 12, 4); // body size
                write_u32(&mut hid_req, 16, 0x0002_0000); // v2.0
                hv.send_packet(false, &hid_req, 2);
                serial::log_line("hyperv: Synthetic Mouse channel opened");
            }
        }

        Some(hv)
    }

    fn open_channel(&mut self, pmm: &mut Pmm, is_kbd: bool, gpadl_id: u32) -> bool {
        let total_pages = RING_DIR_PAGES * 2; // 4 TX + 4 RX = 8 pages
        let Some(ring_base) = pmm.alloc_pages(total_pages as u64) else {
            return false;
        };
        unsafe {
            ptr::write_bytes(ring_base as *mut u8, 0, total_pages * 4096);
        }
        let tx_ring = ring_base;
        let rx_ring = ring_base + (RING_DIR_PAGES as u64) * 4096;

        let relid = if is_kbd {
            self.kbd.relid
        } else {
            self.mouse.relid
        };

        // GPADL_HEADER: header(8) + child_relid(4) + gpadl(4) + range_buflen(2) + rangecount(2)
        // + gpa_range { byte_count(4), byte_offset(4), pfn_array[8](64) } = 92 bytes
        let mut gpadl = [0u8; 92];
        write_u32(&mut gpadl, 0, CHANNELMSG_GPADL_HEADER);
        write_u32(&mut gpadl, 8, relid);
        write_u32(&mut gpadl, 12, gpadl_id);
        write_u16(&mut gpadl, 16, (8 + total_pages * 8) as u16);
        write_u16(&mut gpadl, 18, 1);
        write_u32(&mut gpadl, 20, (total_pages * 4096) as u32);
        write_u32(&mut gpadl, 24, 0);
        for i in 0..total_pages {
            write_u64(&mut gpadl, 28 + i * 8, (ring_base / 4096) + i as u64);
        }
        if !self.post_vmbus(&gpadl) {
            return false;
        }

        let mut created = false;
        for _ in 0..200_000 {
            if let Some(msg) = self.poll_synic_msg() {
                if read_u32(&msg, 0) == CHANNELMSG_GPADL_CREATED && read_u32(&msg, 12) == gpadl_id {
                    created = read_u32(&msg, 16) == 0;
                    break;
                }
            }
            core::hint::spin_loop();
        }
        if !created {
            return false;
        }

        // OPENCHANNEL
        let mut open = [0u8; 148];
        write_u32(&mut open, 0, CHANNELMSG_OPENCHANNEL);
        write_u32(&mut open, 8, relid);
        write_u32(&mut open, 12, gpadl_id); // openid
        write_u32(&mut open, 16, gpadl_id); // gpadl handle
        write_u32(&mut open, 20, 0); // target_vp
        write_u32(&mut open, 24, RING_DIR_PAGES as u32); // downstream (RX) page offset = 4
        if !self.post_vmbus(&open) {
            return false;
        }

        let mut opened = false;
        for _ in 0..200_000 {
            if let Some(msg) = self.poll_synic_msg() {
                if read_u32(&msg, 0) == CHANNELMSG_OPENCHANNEL_RESULT
                    && read_u32(&msg, 8) == relid
                {
                    opened = read_u32(&msg, 16) == 0;
                    break;
                }
            }
            core::hint::spin_loop();
        }
        if opened {
            let ch = if is_kbd {
                &mut self.kbd
            } else {
                &mut self.mouse
            };
            ch.gpadl = gpadl_id;
            ch.tx_ring = tx_ring;
            ch.rx_ring = rx_ring;
            ch.open = true;
        }
        opened
    }

    fn post_vmbus(&self, payload: &[u8]) -> bool {
        let len = core::cmp::min(payload.len(), 240);
        unsafe {
            let buf = self.post_buf as *mut u8;
            ptr::write_bytes(buf, 0, 256);
            ptr::write_volatile(buf as *mut u32, VMBUS_MESSAGE_CONNECTION_ID);
            ptr::write_volatile(buf.add(4) as *mut u32, 0);
            ptr::write_volatile(buf.add(8) as *mut u32, HVMSG_VMBUS);
            ptr::write_volatile(buf.add(12) as *mut u32, len as u32);
            ptr::copy_nonoverlapping(payload.as_ptr(), buf.add(16), len);
        }
        for _ in 0..10_000 {
            let status = unsafe { hypercall(self.hypercall_page, HVCALL_POST_MESSAGE, self.post_buf, 0) };
            if (status & 0xFFFF) == 0 {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    fn poll_synic_msg(&self) -> Option<[u8; 240]> {
        let slot = (self.simp_page + (VMBUS_SINT as u64) * 256) as *mut u8;
        let msg_type = unsafe { ptr::read_volatile(slot as *const u32) };
        if msg_type == 0 {
            return None;
        }
        let mut out = [0u8; 240];
        unsafe {
            ptr::copy_nonoverlapping(slot.add(16), out.as_mut_ptr(), 240);
            ptr::write_volatile(slot as *mut u32, 0);
            wrmsr(HV_X64_MSR_EOM, 0);
        }
        Some(out)
    }

    fn send_packet(&self, is_kbd: bool, payload: &[u8], trans_id: u64) {
        let ch = if is_kbd { self.kbd } else { self.mouse };
        if !ch.open {
            return;
        }
        let aligned_len = (16 + payload.len() + 7) & !7;
        let total_len = aligned_len + 8; // +8 for prev_index trailer
        let hdr = ch.tx_ring as *mut u32;
        let data = (ch.tx_ring + 4096) as *mut u8;

        let mut wi = unsafe { ptr::read_volatile(hdr) } as usize;
        let prev_wi = wi as u64;

        let mut desc = [0u8; 16];
        write_u16(&mut desc, 0, VM_PKT_DATA_INBAND);
        write_u16(&mut desc, 2, 2); // 16 / 8
        write_u16(&mut desc, 4, (aligned_len / 8) as u16);
        write_u16(&mut desc, 6, 0);
        write_u64(&mut desc, 8, trans_id);

        ring_write(data, &mut wi, &desc);
        ring_write(data, &mut wi, payload);
        let pad = aligned_len - (16 + payload.len());
        if pad > 0 {
            let zeros = [0u8; 8];
            ring_write(data, &mut wi, &zeros[..pad]);
        }
        ring_write(data, &mut wi, &prev_wi.to_le_bytes());

        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        unsafe {
            ptr::write_volatile(hdr, wi as u32);
            let _ = hypercall(
                self.hypercall_page,
                HVCALL_SIGNAL_EVENT | HV_FAST_CALL_FLAG,
                ch.conn_id as u64,
                0,
            );
        }
        let _ = total_len;
    }

    fn read_packet(ch: VmbusChannel, out: &mut [u8; 256]) -> Option<usize> {
        if !ch.open {
            return None;
        }
        let hdr = ch.rx_ring as *mut u32;
        let data = (ch.rx_ring + 4096) as *const u8;
        let wi = unsafe { ptr::read_volatile(hdr) } as usize;
        let mut ri = unsafe { ptr::read_volatile(hdr.add(1)) } as usize;
        if ri == wi {
            return None;
        }

        let mut desc = [0u8; 16];
        ring_read(data, &mut ri, &mut desc);
        let offset_bytes = (read_u16(&desc, 2) as usize) * 8;
        let len_bytes = (read_u16(&desc, 4) as usize) * 8;
        if len_bytes < 16 || offset_bytes > len_bytes {
            unsafe { ptr::write_volatile(hdr.add(1), wi as u32) };
            return None;
        }

        // Skip any extra descriptor bytes beyond 16
        if offset_bytes > 16 {
            let mut skip = [0u8; 64];
            let mut rem = offset_bytes - 16;
            while rem > 0 {
                let chunk = core::cmp::min(rem, skip.len());
                ring_read(data, &mut ri, &mut skip[..chunk]);
                rem -= chunk;
            }
        }

        let payload_len = len_bytes - offset_bytes;
        let copy_len = core::cmp::min(payload_len, out.len());
        ring_read(data, &mut ri, &mut out[..copy_len]);
        // Skip remainder + 8-byte trailer
        let mut skip_rem = (payload_len - copy_len) + 8;
        let mut trash = [0u8; 64];
        while skip_rem > 0 {
            let chunk = core::cmp::min(skip_rem, trash.len());
            ring_read(data, &mut ri, &mut trash[..chunk]);
            skip_rem -= chunk;
        }

        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        unsafe { ptr::write_volatile(hdr.add(1), ri as u32) };
        Some(copy_len)
    }

    /// Polls both Hyper-V Synthetic Keyboard and Synthetic Mouse ring buffers.
    pub fn poll(&mut self) -> Option<KeyEvent> {
        self.mouse_moved = false;
        let mut pkt = [0u8; 256];

        // 1. Drain mouse packets
        for _ in 0..8 {
            let Some(len) = Self::read_packet(self.mouse, &mut pkt) else {
                break;
            };
            if len >= 16 && read_u32(&pkt, 0) == 1 {
                let hid_type = read_u32(&pkt, 8);
                if hid_type == 2 {
                    // SYNTH_HID_INITIAL_DEVICE_INFO -> send ACK (type 3)
                    let mut ack = [0u8; 20];
                    write_u32(&mut ack, 0, 1);
                    write_u32(&mut ack, 4, 12);
                    write_u32(&mut ack, 8, 3);
                    write_u32(&mut ack, 12, 4);
                    write_u32(&mut ack, 16, 0);
                    self.send_packet(false, &ack, 3);
                } else if hid_type == 4 && len >= 21 {
                    // SYNTH_HID_INPUT_REPORT: buttons(1), abs_x(u16), abs_y(u16)
                    let buttons = pkt[16];
                    let raw_x = read_u16(&pkt, 17) as u32;
                    let raw_y = read_u16(&pkt, 19) as u32;
                    let nx = ((raw_x * self.screen_w) / 32768) as i32;
                    let ny = ((raw_y * self.screen_h) / 32768) as i32;
                    if nx != self.mouse_x || ny != self.mouse_y {
                        self.mouse_x = nx.clamp(0, self.screen_w.saturating_sub(1) as i32);
                        self.mouse_y = ny.clamp(0, self.screen_h.saturating_sub(1) as i32);
                        self.mouse_moved = true;
                    }
                    self.mouse_left = (buttons & 0x01) != 0;
                    self.mouse_right = (buttons & 0x02) != 0;
                }
            }
        }

        // 2. Poll keyboard packet
        for _ in 0..8 {
            let Some(len) = Self::read_packet(self.kbd, &mut pkt) else {
                break;
            };
            if len >= 12 && read_u32(&pkt, 0) == 3 {
                // SYNTH_KBD_EVENT
                let make_code = read_u16(&pkt, 4) as u8;
                let info = read_u32(&pkt, 8);
                let is_break = (info & 0x02) != 0;
                let is_e0 = (info & 0x04) != 0;

                if let Some(ev) = self.translate_key(make_code, is_break, is_e0) {
                    return Some(ev);
                }
            }
        }
        None
    }

    fn translate_key(&mut self, code: u8, is_break: bool, is_e0: bool) -> Option<KeyEvent> {
        if is_e0 {
            if is_break {
                return None;
            }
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
                self.shift = !is_break;
                if !is_break && self.alt {
                    return Some(KeyEvent::ToggleLanguage);
                }
                return None;
            }
            0x38 => {
                self.alt = !is_break;
                if !is_break && self.shift {
                    return Some(KeyEvent::ToggleLanguage);
                }
                return None;
            }
            _ => {}
        }

        if is_break {
            return None;
        }

        match code {
            0x01 => Some(KeyEvent::Escape),
            0x0E => Some(KeyEvent::Backspace),
            0x0F => Some(KeyEvent::Tab),
            0x1C => Some(KeyEvent::Enter),
            0x3F => Some(KeyEvent::ToggleLanguage),
            _ => crate::input::scancode_to_ascii(code, self.shift).map(KeyEvent::Char),
        }
    }
}

fn ring_write(buf: *mut u8, wi: &mut usize, src: &[u8]) {
    for &b in src {
        unsafe { ptr::write_volatile(buf.add(*wi), b) };
        *wi = (*wi + 1) % RING_DATA_SIZE;
    }
}

fn ring_read(buf: *const u8, ri: &mut usize, dst: &mut [u8]) {
    for b in dst.iter_mut() {
        *b = unsafe { ptr::read_volatile(buf.add(*ri)) };
        *ri = (*ri + 1) % RING_DATA_SIZE;
    }
}

unsafe fn hypercall(page: u64, control: u64, input_pa: u64, output_pa: u64) -> u64 {
    let result: u64;
    asm!(
        "call {page}",
        page = in(reg) page,
        in("rcx") control,
        in("rdx") input_pa,
        in("r8") output_pa,
        lateout("rax") result,
        clobber_abi("sysv64"),
    );
    result
}

fn cpuid(leaf: u32) -> (u32, u32, u32, u32) {
    let eax: u32;
    let ebx: u32;
    let ecx: u32;
    let edx: u32;
    unsafe {
        asm!(
            "push rbx",
            "cpuid",
            "mov {ebx_out:e}, ebx",
            "pop rbx",
            inout("eax") leaf => eax,
            ebx_out = out(reg) ebx,
            out("ecx") ecx,
            out("edx") edx,
            options(nomem, preserves_flags)
        );
    }
    (eax, ebx, ecx, edx)
}

unsafe fn wrmsr(msr: u32, value: u64) {
    let low = value as u32;
    let high = (value >> 32) as u32;
    asm!(
        "wrmsr",
        in("ecx") msr,
        in("eax") low,
        in("edx") high,
        options(nomem, nostack, preserves_flags)
    );
}

unsafe fn rdmsr(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    asm!(
        "rdmsr",
        in("ecx") msr,
        out("eax") low,
        out("edx") high,
        options(nomem, nostack, preserves_flags)
    );
    ((high as u64) << 32) | (low as u64)
}

fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn write_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn write_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn write_u64(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_le_bytes());
}
