//! Taleeq Boot Protocol (TBP).
//!
//! This is the ABI shared by every Taleeq bootloader and the Taleeq kernel.
//! All structures are `repr(C)` and contain only fixed-width integers so the
//! layout is identical across UEFI, BIOS, x86_64 and i686 builds.

#![no_std]

/// Magic value at the start of every valid `BootInfo`.
pub const BOOT_INFO_MAGIC: u64 = u64::from_le_bytes(*b"TLQBOOT1");
/// Current Taleeq Boot Protocol structure version.
pub const BOOT_INFO_VERSION: u32 = 2;

/// Human-readable operating system name.
pub const OS_NAME: &str = "Taleeq OS";
/// Human-readable kernel name.
pub const KERNEL_NAME: &str = "HUR Kernel";
/// Kernel semantic version.
pub const KERNEL_VERSION: &str = "1.0.0";
/// The exact string shown in boot splash watermarks and `uname`.
pub const KERNEL_VERSION_STRING: &str = "HUR Kernel v1.0 (x86_64)";
/// Boot protocol name shown by loaders and `dmesg`.
pub const BOOT_PROTOCOL_NAME: &str = "Taleeq Boot Protocol v2";

pub const ARCH_X86_64: u32 = 1;
pub const ARCH_X86_32: u32 = 2;

pub const FIRMWARE_UEFI: u32 = 1;
pub const FIRMWARE_BIOS: u32 = 2;

pub const BOOT_MODE_LIVE: u32 = 1;
pub const BOOT_MODE_INSTALL: u32 = 2;
pub const BOOT_MODE_SAFE_DEBUG: u32 = 3;

pub const LANGUAGE_ENGLISH: u32 = 1;
pub const LANGUAGE_ARABIC: u32 = 2;

pub const PIXEL_FORMAT_RGBA: u32 = 1;
pub const PIXEL_FORMAT_BGRA: u32 = 2;
pub const PIXEL_FORMAT_BITMASK: u32 = 3;

pub const MEMORY_TYPE_RESERVED: u32 = 0;
pub const MEMORY_TYPE_USABLE: u32 = 1;
pub const MEMORY_TYPE_LOADER_RECLAIMABLE: u32 = 2;
pub const MEMORY_TYPE_KERNEL: u32 = 3;
pub const MEMORY_TYPE_FRAMEBUFFER: u32 = 4;
pub const MEMORY_TYPE_ACPI_RECLAIM: u32 = 5;
pub const MEMORY_TYPE_ACPI_NVS: u32 = 6;
pub const MEMORY_TYPE_BOOT_SERVICE_DATA: u32 = 7;
pub const MEMORY_TYPE_BAD: u32 = 8;

/// Linear frame buffer description handed to the kernel.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FrameBufferInfo {
    /// Physical address of pixel 0,0.
    pub address: u64,
    /// Size of the linear frame buffer in bytes.
    pub size: u64,
    /// Visible width in pixels.
    pub width: u32,
    /// Visible height in pixels.
    pub height: u32,
    /// Bytes per scanline.
    pub pitch: u32,
    /// One of the `PIXEL_FORMAT_*` constants.
    pub pixel_format: u32,
    /// Bits per pixel. Taleeq currently requires 32.
    pub bpp: u16,
    pub _reserved: u16,
}

/// A single normalized memory-map entry.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MemoryMapEntry {
    /// Physical base address.
    pub base: u64,
    /// Region length in bytes.
    pub length: u64,
    /// One of the `MEMORY_TYPE_*` constants.
    pub memory_type: u32,
    pub _reserved: u32,
    /// Firmware-specific attribute bits, if available.
    pub attributes: u64,
}

/// A pointer to an array of `MemoryMapEntry` values owned by the kernel.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MemoryMap {
    pub entries: u64,
    pub entry_count: u64,
    pub entry_size: u32,
    pub descriptor_version: u32,
}

/// The single structure every Taleeq bootloader passes to the kernel.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BootInfo {
    pub magic: u64,
    pub version: u32,
    pub header_size: u32,
    pub architecture: u32,
    pub firmware: u32,
    pub boot_mode: u32,
    pub language: u32,
    pub rsdp_address: u64,
    pub framebuffer: FrameBufferInfo,
    pub memory_map: MemoryMap,
    /// First byte occupied by the loaded kernel image.
    pub kernel_physical_start: u64,
    /// First byte after the loaded kernel image.
    pub kernel_physical_end: u64,
    /// Physical address of the kernel entry point.
    pub kernel_entry: u64,
    /// Initial stack pointer for the bootstrap CPU.
    pub kernel_stack_top: u64,
    /// Reserved for a future higher-half direct map.
    pub physical_memory_offset: u64,
    pub _reserved: [u32; 4],
}

impl BootInfo {
    /// Returns true when the header magic, version and size are usable.
    pub fn is_valid(&self) -> bool {
        self.magic == BOOT_INFO_MAGIC
            && self.version == BOOT_INFO_VERSION
            && self.header_size as usize >= core::mem::size_of::<Self>()
    }
}

/// Returns the size of `BootInfo` as an ABI-level assertion point.
pub const fn boot_info_size() -> usize {
    core::mem::size_of::<BootInfo>()
}
