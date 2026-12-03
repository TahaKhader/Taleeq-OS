#![no_std]
#![no_main]

mod elf;
mod framebuffer;
mod splash;
mod uefi;
mod wizard;

use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

use taleeq_boot_protocol::{
    BootInfo, FrameBufferInfo, MemoryMapEntry, ARCH_X86_64, BOOT_INFO_MAGIC, BOOT_INFO_VERSION,
    BOOT_MODE_INSTALL, BOOT_MODE_LIVE, BOOT_MODE_SAFE_DEBUG, FIRMWARE_UEFI, MEMORY_TYPE_ACPI_NVS,
    MEMORY_TYPE_ACPI_RECLAIM, MEMORY_TYPE_BAD, MEMORY_TYPE_BOOT_SERVICE_DATA,
    MEMORY_TYPE_FRAMEBUFFER, MEMORY_TYPE_KERNEL, MEMORY_TYPE_LOADER_RECLAIMABLE,
    MEMORY_TYPE_RESERVED, MEMORY_TYPE_USABLE, PIXEL_FORMAT_BGRA, PIXEL_FORMAT_RGBA,
};

use crate::framebuffer::Screen;
use crate::uefi::{
    BootServices, File, GraphicsOutput, Guid, Handle, MemoryDescriptor, SimpleFileSystem,
    SimpleTextOutput, Status, SystemTable, EFI_ACPI_20_TABLE_GUID, EFI_ALLOCATE_ANY_PAGES,
    EFI_BUFFER_TOO_SMALL, EFI_FILE_MODE_READ, EFI_LOADER_DATA, EFI_SUCCESS,
    GRAPHICS_OUTPUT_PROTOCOL_GUID, SIMPLE_FILE_SYSTEM_PROTOCOL_GUID,
};

const EFI_FILE_INFO_ID: Guid = Guid {
    data1: 0x0957_6e92,
    data2: 0x6d3f,
    data3: 0x11d2,
    data4: [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b],
};

const PAGE_SIZE: usize = 4096;
const KERNEL_STACK_PAGES: usize = 16;
/// FAT uses `KERNEL.ELF`; ISO9660 media may expose the versioned `;1` name.
const KERNEL_PATHS: [&[u8]; 2] = [b"\\EFI\\TALEEQ\\KERNEL.ELF", b"\\EFI\\TALEEQ\\KERNEL.ELF;1"];

/// UEFI application entry point.
///
/// # Safety
///
/// Called by UEFI firmware with a valid image handle and system table. This
/// function must only be entered from the UEFI loader, not from the Taleeq
/// kernel or from arbitrary code.
#[no_mangle]
pub unsafe extern "efiapi" fn efi_main(
    image_handle: Handle,
    system_table: *mut SystemTable,
) -> Status {
    if system_table.is_null() {
        return 1;
    }
    run(image_handle, &*system_table)
}

unsafe fn run(image_handle: Handle, table: &SystemTable) -> Status {
    if table.boot_services.is_null() {
        return 1;
    }
    let boot_services = &*table.boot_services;

    let graphics =
        match locate_protocol::<GraphicsOutput>(boot_services, &GRAPHICS_OUTPUT_PROTOCOL_GUID) {
            Some(graphics) => &*graphics,
            None => return fatal(table, "Taleeq: GOP graphics protocol was not found."),
        };
    if graphics.mode.is_null() {
        return fatal(table, "Taleeq: GOP has no active mode.");
    }
    let mode = &*graphics.mode;
    if mode.info.is_null() {
        return fatal(table, "Taleeq: GOP mode information is missing.");
    }
    let mode_info = &*mode.info;

    let pixel_format = match mode_info.pixel_format {
        0 => PIXEL_FORMAT_RGBA,
        1 => PIXEL_FORMAT_BGRA,
        _ => {
            return fatal(
                table,
                "Taleeq: unsupported GOP pixel format (need RGBA/BGRA).",
            )
        }
    };
    let framebuffer = FrameBufferInfo {
        address: mode.framebuffer_base,
        size: mode.framebuffer_size as u64,
        width: mode_info.horizontal_resolution,
        height: mode_info.vertical_resolution,
        pitch: mode_info.pixels_per_scan_line.saturating_mul(4),
        pixel_format,
        bpp: 32,
        _reserved: 0,
    };
    let screen = match Screen::new(framebuffer) {
        Some(screen) => screen,
        None => {
            return fatal(
                table,
                "Taleeq: framebuffer is not a usable 32-bit linear buffer.",
            )
        }
    };

    let wizard_result = wizard::run(&screen, table, boot_services);
    let boot_mode = match wizard_result.choice {
        wizard::BootChoice::Live => BOOT_MODE_LIVE,
        wizard::BootChoice::Install => BOOT_MODE_INSTALL,
        wizard::BootChoice::SafeDebug => BOOT_MODE_SAFE_DEBUG,
    };

    let mut boot_splash = splash::Splash::new(&screen, wizard_result.language);
    boot_splash.stage(boot_services, 25, "splash.initializing");

    let kernel_image = match read_kernel(boot_services) {
        Some(image) => image,
        None => return fatal(table, "Taleeq: cannot read \\EFI\\TALEEQ\\KERNEL.ELF."),
    };
    boot_splash.stage(boot_services, 65, "splash.loading_kernel");

    let kernel = match elf::load(boot_services, kernel_image.as_slice()) {
        Some(kernel) => kernel,
        None => {
            return fatal(
                table,
                "Taleeq: KERNEL.ELF is not a valid x86_64 HUR Kernel image.",
            )
        }
    };
    boot_splash.complete(boot_services, "splash.starting");

    if install_paging(boot_services, &kernel).is_none() {
        return fatal(table, "Taleeq: could not install page tables.");
    }

    // SysV x86_64 expects RSP % 16 == 8 on function entry (as if a return
    // address had just been pushed). The extra 8 bytes also give the kernel a
    // harmless fake return slot.
    let stack = match allocate_pages(boot_services, KERNEL_STACK_PAGES) {
        Some(stack) => stack + (KERNEL_STACK_PAGES as u64 * PAGE_SIZE as u64) - 8,
        None => return fatal(table, "Taleeq: could not allocate the kernel stack."),
    };

    let (map_size_hint, descriptor_size) = match memory_map_size(boot_services) {
        Some(values) => values,
        None => return fatal(table, "Taleeq: GetMemoryMap failed."),
    };
    let descriptor_slack = descriptor_size.saturating_mul(32);
    let map_buffer = match Buffer::new(
        boot_services,
        map_size_hint.saturating_add(descriptor_slack),
    ) {
        Some(buffer) => buffer,
        None => return fatal(table, "Taleeq: out of memory for the UEFI memory map."),
    };
    let entry_capacity = map_size_hint / descriptor_size + 64;
    let entry_bytes = entry_capacity.saturating_mul(size_of::<MemoryMapEntry>());
    let entry_buffer = match Buffer::new(boot_services, entry_bytes) {
        Some(buffer) => buffer,
        None => return fatal(table, "Taleeq: out of memory for the Taleeq memory map."),
    };
    let boot_info_buffer = match Buffer::new(boot_services, size_of::<BootInfo>()) {
        Some(buffer) => buffer,
        None => return fatal(table, "Taleeq: out of memory for BootInfo."),
    };

    let boot_info = boot_info_buffer.ptr as *mut BootInfo;
    let rsdp_address = find_rsdp(table);
    let mut entry_count: u64;

    for _attempt in 0..3 {
        let mut actual_size = map_buffer.capacity;
        let mut key = 0usize;
        let mut descriptor_size_now = 0usize;
        let mut version_now = 0u32;
        let status = (boot_services.get_memory_map.unwrap())(
            &mut actual_size,
            map_buffer.ptr,
            &mut key,
            &mut descriptor_size_now,
            &mut version_now,
        );
        if status != EFI_SUCCESS || descriptor_size_now < size_of::<MemoryDescriptor>() {
            return fatal(table, "Taleeq: GetMemoryMap returned an unusable buffer.");
        }

        entry_count = normalize_memory_map(
            &map_buffer,
            actual_size,
            descriptor_size_now,
            entry_buffer.ptr as *mut MemoryMapEntry,
            entry_capacity,
            &kernel,
            framebuffer,
        );

        ptr::write(
            boot_info,
            BootInfo {
                magic: BOOT_INFO_MAGIC,
                version: BOOT_INFO_VERSION,
                header_size: size_of::<BootInfo>() as u32,
                architecture: ARCH_X86_64,
                firmware: FIRMWARE_UEFI,
                boot_mode,
                language: wizard_result.language,
                rsdp_address,
                framebuffer,
                memory_map: taleeq_boot_protocol::MemoryMap {
                    entries: entry_buffer.ptr as u64,
                    entry_count,
                    entry_size: size_of::<MemoryMapEntry>() as u32,
                    descriptor_version: version_now,
                },
                kernel_physical_start: kernel.physical_start,
                kernel_physical_end: kernel.physical_end,
                kernel_entry: kernel.entry,
                kernel_stack_top: stack,
                physical_memory_offset: 0,
                _reserved: [0; 4],
            },
        );

        let status = (boot_services.exit_boot_services.unwrap())(image_handle, key);
        if status == EFI_SUCCESS {
            break;
        }
        if _attempt == 2 {
            return fatal(
                table,
                "Taleeq: ExitBootServices failed with a stale memory map.",
            );
        }
    }

    jump_to_kernel(kernel.entry, boot_info as u64, stack)
}

unsafe fn locate_protocol<T>(boot_services: &BootServices, guid: &Guid) -> Option<*mut T> {
    let locate = boot_services.locate_protocol?;
    let mut interface: *mut c_void = ptr::null_mut();
    if locate(guid, ptr::null_mut(), &mut interface) == EFI_SUCCESS && !interface.is_null() {
        Some(interface as *mut T)
    } else {
        None
    }
}

unsafe fn read_kernel(boot_services: &BootServices) -> Option<Buffer> {
    let filesystem =
        locate_protocol::<SimpleFileSystem>(boot_services, &SIMPLE_FILE_SYSTEM_PROTOCOL_GUID)?;
    let filesystem = &*filesystem;
    let mut root: *mut File = ptr::null_mut();
    if (filesystem.open_volume?)(filesystem as *const _ as *mut _, &mut root) != EFI_SUCCESS
        || root.is_null()
    {
        return None;
    }

    let mut path = [0u16; 48];
    let mut file: *mut File = ptr::null_mut();
    for candidate in KERNEL_PATHS {
        for (index, byte) in candidate.iter().enumerate() {
            path[index] = *byte as u16;
        }
        path[candidate.len()] = 0;
        if (root.as_ref()?.open?)(root, &mut file, path.as_ptr(), EFI_FILE_MODE_READ, 0)
            == EFI_SUCCESS
            && !file.is_null()
        {
            break;
        }
        file = ptr::null_mut();
    }
    if file.is_null() {
        return None;
    }

    let mut info = [0u8; 512];
    let mut info_size = info.len();
    let get_info = file.as_ref()?.get_info?;
    if get_info(file, &EFI_FILE_INFO_ID, &mut info_size, info.as_mut_ptr()) != EFI_SUCCESS {
        return None;
    }
    let file_size = u64::from_le_bytes(info.get(8..16)?.try_into().ok()?);
    if file_size == 0 || file_size > 64 * 1024 * 1024 {
        return None;
    }

    let mut buffer = Buffer::new(boot_services, file_size as usize + PAGE_SIZE)?;
    let mut read_size = buffer.capacity;
    if (file.as_ref()?.read?)(file, &mut read_size, buffer.ptr) != EFI_SUCCESS || read_size == 0 {
        return None;
    }
    buffer.length = read_size;
    let _ = (file.as_ref()?.close?)(file);

    Some(buffer)
}

unsafe fn memory_map_size(boot_services: &BootServices) -> Option<(usize, usize)> {
    let mut size = 0usize;
    let mut key = 0usize;
    let mut descriptor_size = 0usize;
    let mut version = 0u32;
    let status = (boot_services.get_memory_map?)(
        &mut size,
        ptr::null_mut(),
        &mut key,
        &mut descriptor_size,
        &mut version,
    );
    if status != EFI_BUFFER_TOO_SMALL || descriptor_size == 0 {
        return None;
    }
    Some((size, descriptor_size))
}

unsafe fn allocate_pages(boot_services: &BootServices, pages: usize) -> Option<u64> {
    let mut address = 0u64;
    let status = (boot_services.allocate_pages?)(
        EFI_ALLOCATE_ANY_PAGES,
        EFI_LOADER_DATA,
        pages,
        &mut address,
    );
    if status == EFI_SUCCESS {
        Some(address)
    } else {
        None
    }
}

unsafe fn install_paging(boot_services: &BootServices, kernel: &elf::LoadedKernel) -> Option<u64> {
    // 1. Identity-map 0..512 GiB via 2 MiB pages (PML4[0] -> PDPT -> 512 PDs).
    // 2. Map higher-half HUR Kernel at kernel.virtual_base (0xFFFFFFFF80000000)
    //    using 4 KiB pages pointing to kernel.physical_start (allocated with ANY_PAGES).
    let pt_count = ((kernel.page_count as usize) + 511) / 512;
    let total_pages = 1 + 1 + 512 + 2 + pt_count;
    let base = allocate_pages(boot_services, total_pages)?;
    ptr::write_bytes(base as *mut u8, 0, total_pages * PAGE_SIZE);

    let pml4 = base as *mut u64;
    let pdpt = (base + PAGE_SIZE as u64) as *mut u64;
    pml4.write_volatile((pdpt as u64) | 0x3);

    for pd_index in 0..512u64 {
        let pd = (base + (2 + pd_index) * PAGE_SIZE as u64) as *mut u64;
        pdpt.add(pd_index as usize)
            .write_volatile((pd as u64) | 0x3);
        for entry in 0..512u64 {
            let address = (pd_index << 30) | (entry << 21);
            pd.add(entry as usize).write_volatile(address | 0x83);
        }
    }

    // Higher-half kernel tables: PML4[511] -> k_pdpt[510] -> k_pd[0..pt_count] -> k_pt[0..512]
    let k_pdpt = (base + 514 * PAGE_SIZE as u64) as *mut u64;
    let k_pd = (base + 515 * PAGE_SIZE as u64) as *mut u64;
    let pml4_idx = ((kernel.virtual_base >> 39) & 0x1FF) as usize;
    let pdpt_idx = ((kernel.virtual_base >> 30) & 0x1FF) as usize;
    let pd_start = ((kernel.virtual_base >> 21) & 0x1FF) as usize;

    pml4.add(pml4_idx).write_volatile((k_pdpt as u64) | 0x3);
    k_pdpt.add(pdpt_idx).write_volatile((k_pd as u64) | 0x3);

    for pt_i in 0..pt_count {
        let k_pt = (base + (516 + pt_i as u64) * PAGE_SIZE as u64) as *mut u64;
        k_pd.add(pd_start + pt_i).write_volatile((k_pt as u64) | 0x3);
        for p in 0..512usize {
            let global_page = (pt_i * 512 + p) as u64;
            if global_page >= kernel.page_count {
                break;
            }
            let phys = kernel.physical_start + global_page * PAGE_SIZE as u64;
            k_pt.add(p).write_volatile(phys | 0x3);
        }
    }

    core::arch::asm!(
        "mov cr3, {base}",
        base = in(reg) base,
        options(nostack, preserves_flags)
    );
    Some(base)
}

unsafe fn normalize_memory_map(
    raw: &Buffer,
    actual_size: usize,
    descriptor_size: usize,
    entries: *mut MemoryMapEntry,
    capacity: usize,
    kernel: &elf::LoadedKernel,
    framebuffer: FrameBufferInfo,
) -> u64 {
    let count = core::cmp::min(actual_size / descriptor_size, capacity);
    for index in 0..count {
        let descriptor = &*(raw.ptr.add(index * descriptor_size) as *const MemoryDescriptor);
        let length = descriptor.number_of_pages.saturating_mul(PAGE_SIZE as u64);
        let mut memory_type = match descriptor.memory_type {
            1 | 2 => MEMORY_TYPE_LOADER_RECLAIMABLE,
            3 | 4 => MEMORY_TYPE_BOOT_SERVICE_DATA,
            5 | 6 => MEMORY_TYPE_RESERVED,
            7 => MEMORY_TYPE_USABLE,
            8 => MEMORY_TYPE_BAD,
            9 => MEMORY_TYPE_ACPI_RECLAIM,
            10 => MEMORY_TYPE_ACPI_NVS,
            _ => MEMORY_TYPE_RESERVED,
        };
        if descriptor.physical_start < kernel.physical_end
            && descriptor.physical_start.saturating_add(length) > kernel.physical_start
        {
            memory_type = MEMORY_TYPE_KERNEL;
        }
        if descriptor.physical_start < framebuffer.address.saturating_add(framebuffer.size)
            && descriptor.physical_start.saturating_add(length) > framebuffer.address
        {
            memory_type = MEMORY_TYPE_FRAMEBUFFER;
        }
        entries.add(index).write(MemoryMapEntry {
            base: descriptor.physical_start,
            length,
            memory_type,
            _reserved: 0,
            attributes: descriptor.attribute,
        });
    }

    let final_count = if (count as usize) < capacity {
        entries.add(count).write(MemoryMapEntry {
            base: framebuffer.address,
            length: framebuffer.size,
            memory_type: MEMORY_TYPE_FRAMEBUFFER,
            _reserved: 0,
            attributes: 0,
        });
        count + 1
    } else {
        count
    };
    final_count as u64
}

unsafe fn find_rsdp(table: &SystemTable) -> u64 {
    if table.configuration_table.is_null() {
        return 0;
    }
    for index in 0..table.number_of_table_entries {
        let entry = &*table.configuration_table.add(index);
        if entry.vendor_guid == EFI_ACPI_20_TABLE_GUID {
            return entry.vendor_table as u64;
        }
    }
    0
}

unsafe fn jump_to_kernel(entry: u64, boot_info: u64, stack: u64) -> ! {
    core::arch::asm!(
        "cli",
        "mov rsp, {stack}",
        "xor rbp, rbp",
        "mov rdi, {boot_info}",
        "jmp {entry}",
        stack = in(reg) stack,
        boot_info = in(reg) boot_info,
        entry = in(reg) entry,
        options(noreturn)
    );
}

unsafe fn fatal(table: &SystemTable, message: &str) -> Status {
    if !table.con_out.is_null() {
        let output = &*table.con_out;
        if let Some(write) = output.output_string {
            let mut buffer = [0u16; 160];
            let mut length = 0;
            for byte in message.bytes().take(buffer.len() - 2) {
                buffer[length] = byte as u16;
                length += 1;
            }
            buffer[length] = b'\r' as u16;
            buffer[length + 1] = b'\n' as u16;
            buffer[length + 2] = 0;
            let _ = write(output as *const _ as *mut SimpleTextOutput, buffer.as_ptr());
        }
    }
    1
}

struct Buffer {
    ptr: *mut u8,
    capacity: usize,
    length: usize,
}

impl Buffer {
    unsafe fn new(boot_services: &BootServices, capacity: usize) -> Option<Self> {
        let capacity = core::cmp::max(capacity, 1);
        let mut ptr = ptr::null_mut();
        let status = (boot_services.allocate_pool?)(EFI_LOADER_DATA, capacity, &mut ptr);
        if status != EFI_SUCCESS || ptr.is_null() {
            return None;
        }
        Some(Self {
            ptr,
            capacity,
            length: 0,
        })
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr, self.length) }
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
