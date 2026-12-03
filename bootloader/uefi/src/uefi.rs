//! Minimal UEFI ABI definitions written from the UEFI specification.
//! No `uefi` crate is used: Taleeq owns its loader stack.

use core::ffi::c_void;

pub type Status = usize;
pub type Handle = *mut c_void;
pub type Event = *mut c_void;

pub const EFI_SUCCESS: Status = 0;

pub const fn error(code: usize) -> Status {
    code | (1usize << (usize::BITS - 1))
}

pub const EFI_BUFFER_TOO_SMALL: Status = error(5);
pub const EFI_NOT_READY: Status = error(6);
#[allow(dead_code)]
pub const EFI_OUT_OF_RESOURCES: Status = error(9);
#[allow(dead_code)]
pub const EFI_NOT_FOUND: Status = error(14);

pub const EFI_ALLOCATE_ANY_PAGES: u32 = 0;
pub const EFI_ALLOCATE_ADDRESS: u32 = 2;
pub const EFI_LOADER_DATA: u32 = 2;
pub const EFI_FILE_MODE_READ: u64 = 1;

pub const SCAN_UP: u16 = 1;
pub const SCAN_DOWN: u16 = 2;
pub const SCAN_F5: u16 = 0x0F;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const GRAPHICS_OUTPUT_PROTOCOL_GUID: Guid = Guid {
    data1: 0x9042_a9de,
    data2: 0x23dc,
    data3: 0x4a38,
    data4: [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a],
};

pub const SIMPLE_FILE_SYSTEM_PROTOCOL_GUID: Guid = Guid {
    data1: 0x964e_5b22,
    data2: 0x6459,
    data3: 0x11d2,
    data4: [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b],
};

pub const EFI_ACPI_20_TABLE_GUID: Guid = Guid {
    data1: 0x8868_e871,
    data2: 0xe4f1,
    data3: 0x11d3,
    data4: [0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81],
};

#[repr(C)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct InputKey {
    pub scan_code: u16,
    pub unicode_char: u16,
}

#[repr(C)]
pub struct SimpleTextInput {
    pub reset: *const c_void,
    pub read_key_stroke:
        Option<unsafe extern "efiapi" fn(this: *mut SimpleTextInput, key: *mut InputKey) -> Status>,
    pub wait_for_key: Event,
}

#[repr(C)]
pub struct SimpleTextOutput {
    pub reset: *const c_void,
    pub output_string: Option<
        unsafe extern "efiapi" fn(this: *mut SimpleTextOutput, string: *const u16) -> Status,
    >,
    pub test_string: *const c_void,
    pub query_mode: *const c_void,
    pub set_mode: *const c_void,
    pub set_attribute: *const c_void,
    pub clear_screen: *const c_void,
    pub set_cursor_position: *const c_void,
    pub enable_cursor: *const c_void,
    pub mode: *const c_void,
}

#[repr(C)]
pub struct ConfigurationTable {
    pub vendor_guid: Guid,
    pub vendor_table: *mut c_void,
}

/// Full UEFI boot-services table layout through `CreateEventEx`.
#[repr(C)]
pub struct BootServices {
    pub header: TableHeader,
    pub raise_tpl: *const c_void,
    pub restore_tpl: *const c_void,
    pub allocate_pages: Option<
        unsafe extern "efiapi" fn(
            allocate_type: u32,
            memory_type: u32,
            pages: usize,
            memory: *mut u64,
        ) -> Status,
    >,
    pub free_pages: *const c_void,
    pub get_memory_map: Option<
        unsafe extern "efiapi" fn(
            map_size: *mut usize,
            map: *mut u8,
            map_key: *mut usize,
            descriptor_size: *mut usize,
            descriptor_version: *mut u32,
        ) -> Status,
    >,
    pub allocate_pool: Option<
        unsafe extern "efiapi" fn(pool_type: u32, size: usize, buffer: *mut *mut u8) -> Status,
    >,
    pub free_pool: Option<unsafe extern "efiapi" fn(buffer: *mut u8) -> Status>,
    pub create_event: *const c_void,
    pub set_timer: *const c_void,
    pub wait_for_event: Option<
        unsafe extern "efiapi" fn(
            number_of_events: usize,
            events: *mut Event,
            index: *mut usize,
        ) -> Status,
    >,
    pub signal_event: *const c_void,
    pub close_event: *const c_void,
    pub check_event: *const c_void,
    pub install_protocol_interface: *const c_void,
    pub reinstall_protocol_interface: *const c_void,
    pub uninstall_protocol_interface: *const c_void,
    pub handle_protocol: *const c_void,
    pub reserved: *const c_void,
    pub register_protocol_notify: *const c_void,
    pub locate_handle: *const c_void,
    pub locate_device_path: *const c_void,
    pub install_configuration_table: *const c_void,
    pub load_image: *const c_void,
    pub start_image: *const c_void,
    pub exit: *const c_void,
    pub unload_image: *const c_void,
    pub exit_boot_services:
        Option<unsafe extern "efiapi" fn(image_handle: Handle, map_key: usize) -> Status>,
    pub get_next_monotonic_count: *const c_void,
    pub stall: Option<unsafe extern "efiapi" fn(microseconds: usize) -> Status>,
    pub set_watchdog_timer: *const c_void,
    pub connect_controller: *const c_void,
    pub disconnect_controller: *const c_void,
    pub open_protocol: *const c_void,
    pub close_protocol: *const c_void,
    pub open_protocol_information: *const c_void,
    pub protocols_per_handle: *const c_void,
    pub locate_handle_buffer: *const c_void,
    pub locate_protocol: Option<
        unsafe extern "efiapi" fn(
            guid: *const Guid,
            registration: *mut c_void,
            interface: *mut *mut c_void,
        ) -> Status,
    >,
    pub install_multiple_protocol_interfaces: *const c_void,
    pub uninstall_multiple_protocol_interfaces: *const c_void,
    pub calculate_crc32: *const c_void,
    pub copy_mem: *const c_void,
    pub set_mem: *const c_void,
    pub create_event_ex: *const c_void,
}

#[repr(C)]
pub struct SystemTable {
    pub header: TableHeader,
    pub firmware_vendor: *mut u16,
    pub firmware_revision: u32,
    pub console_in_handle: Handle,
    pub con_in: *mut SimpleTextInput,
    pub console_out_handle: Handle,
    pub con_out: *mut SimpleTextOutput,
    pub standard_error_handle: Handle,
    pub std_err: *mut SimpleTextOutput,
    pub runtime_services: *mut c_void,
    pub boot_services: *mut BootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *mut ConfigurationTable,
}

#[repr(C)]
pub struct PixelBitmask {
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct GraphicsOutputModeInfo {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    pub pixel_format: u32,
    pub pixel_information: PixelBitmask,
    pub pixels_per_scan_line: u32,
}

#[repr(C)]
pub struct GraphicsOutputMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *const GraphicsOutputModeInfo,
    pub size_of_info: usize,
    pub framebuffer_base: u64,
    pub framebuffer_size: usize,
}

#[repr(C)]
pub struct GraphicsOutput {
    pub query_mode: *const c_void,
    pub set_mode: *const c_void,
    pub blt: *const c_void,
    pub mode: *const GraphicsOutputMode,
}

#[repr(C)]
pub struct SimpleFileSystem {
    pub revision: u64,
    pub open_volume: Option<
        unsafe extern "efiapi" fn(this: *mut SimpleFileSystem, root: *mut *mut File) -> Status,
    >,
}

#[repr(C)]
pub struct File {
    pub revision: u64,
    pub open: Option<
        unsafe extern "efiapi" fn(
            this: *mut File,
            new_handle: *mut *mut File,
            file_name: *const u16,
            open_mode: u64,
            attributes: u64,
        ) -> Status,
    >,
    pub close: Option<unsafe extern "efiapi" fn(this: *mut File) -> Status>,
    pub delete: *const c_void,
    pub read: Option<
        unsafe extern "efiapi" fn(
            this: *mut File,
            buffer_size: *mut usize,
            buffer: *mut u8,
        ) -> Status,
    >,
    pub write: *const c_void,
    pub get_position: *const c_void,
    pub set_position: Option<unsafe extern "efiapi" fn(this: *mut File, position: u64) -> Status>,
    pub get_info: Option<
        unsafe extern "efiapi" fn(
            this: *mut File,
            information_type: *const Guid,
            buffer_size: *mut usize,
            buffer: *mut u8,
        ) -> Status,
    >,
    pub set_info: *const c_void,
    pub flush: *const c_void,
    pub open_ex: *const c_void,
    pub read_ex: *const c_void,
    pub write_ex: *const c_void,
    pub flush_ex: *const c_void,
}

#[repr(C)]
pub struct MemoryDescriptor {
    pub memory_type: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}
