use core::ffi::c_void;

use crate::uefi::{BootServices, Status, EFI_ALLOCATE_ANY_PAGES, EFI_LOADER_DATA, EFI_SUCCESS};

const PT_LOAD: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const EM_X86_64: u16 = 62;
const PAGE_SIZE: u64 = 4096;

pub struct LoadedKernel {
    pub entry: u64,
    pub virtual_base: u64,
    pub physical_start: u64,
    pub physical_end: u64,
    pub page_count: u64,
}

pub unsafe fn load(boot_services: &BootServices, image: &[u8]) -> Option<LoadedKernel> {
    if image.len() < 64 || &image[..4] != b"\x7fELF" || image[4] != 2 || image[5] != 1 {
        return None;
    }
    if read_u16(image, 18)? != EM_X86_64 {
        return None;
    }

    let file_entry = read_u64(image, 24)?;
    let program_offset = read_u64(image, 32)? as usize;
    let program_entry_size = read_u16(image, 54)? as usize;
    let program_count = read_u16(image, 56)? as usize;
    if program_entry_size < 56 {
        return None;
    }

    let mut virt_start = u64::MAX;
    let mut virt_end = 0u64;

    // Pass 1: validate every PT_LOAD segment and compute the bounding virtual range.
    for index in 0..program_count {
        let offset = program_offset.checked_add(index.checked_mul(program_entry_size)?)?;
        if offset.checked_add(56)? > image.len() {
            return None;
        }
        if read_u32(image, offset)? != PT_LOAD {
            continue;
        }
        let file_offset = read_u64(image, offset + 8)? as usize;
        let virtual_addr = read_u64(image, offset + 16)?;
        let file_size = read_u64(image, offset + 32)? as usize;
        let memory_size = read_u64(image, offset + 40)? as usize;
        if file_size > memory_size || file_offset.checked_add(file_size)? > image.len() {
            return None;
        }
        if memory_size == 0 {
            continue;
        }

        virt_start = core::cmp::min(virt_start, virtual_addr);
        virt_end = core::cmp::max(virt_end, virtual_addr.saturating_add(memory_size as u64));
    }

    if virt_start == u64::MAX || virt_end <= virt_start {
        return None;
    }

    // Allocate physical pages anywhere UEFI has free RAM (works on Hyper-V, QEMU, real PCs).
    let virtual_base = align_down(virt_start);
    let virtual_end_aligned = align_up(virt_end);
    let page_count = (virtual_end_aligned - virtual_base) / PAGE_SIZE;
    let total_bytes = page_count * PAGE_SIZE;
    let mut physical_start = 0u64;
    let status: Status = (boot_services.allocate_pages.unwrap())(
        EFI_ALLOCATE_ANY_PAGES,
        EFI_LOADER_DATA,
        page_count as usize,
        &mut physical_start,
    );
    if status != EFI_SUCCESS || physical_start == 0 {
        return None;
    }
    core::ptr::write_bytes(physical_start as *mut u8, 0, total_bytes as usize);

    // Pass 2: copy each PT_LOAD segment into the allocated physical backing memory.
    for index in 0..program_count {
        let offset = program_offset.checked_add(index.checked_mul(program_entry_size)?)?;
        if read_u32(image, offset)? != PT_LOAD {
            continue;
        }
        let file_offset = read_u64(image, offset + 8)? as usize;
        let virtual_addr = read_u64(image, offset + 16)?;
        let file_size = read_u64(image, offset + 32)? as usize;
        if file_size != 0 {
            let rel = virtual_addr - virtual_base;
            let destination = (physical_start + rel) as *mut u8;
            core::ptr::copy_nonoverlapping(image.as_ptr().add(file_offset), destination, file_size);
        }
    }

    let entry = find_symbol(image, b"taleeq_kernel_entry").unwrap_or(file_entry);
    Some(LoadedKernel {
        entry,
        virtual_base,
        physical_start,
        physical_end: physical_start + total_bytes,
        page_count,
    })
}

unsafe fn find_symbol(image: &[u8], wanted: &[u8]) -> Option<u64> {
    let section_offset = read_u64(image, 40)? as usize;
    let section_entry_size = read_u16(image, 58)? as usize;
    let section_count = read_u16(image, 60)? as usize;
    if section_entry_size < 64 {
        return None;
    }

    for index in 0..section_count {
        let offset = section_offset.checked_add(index.checked_mul(section_entry_size)?)?;
        if offset.checked_add(64)? > image.len() {
            return None;
        }
        if read_u32(image, offset + 4)? != SHT_SYMTAB {
            continue;
        }
        let string_section_index = read_u32(image, offset + 40)? as usize;
        let string_section_offset =
            section_offset.checked_add(string_section_index.checked_mul(section_entry_size)?)?;
        let string_table_offset = read_u64(image, string_section_offset + 24)? as usize;
        let string_table_size = read_u64(image, string_section_offset + 32)? as usize;
        let string_table =
            image.get(string_table_offset..string_table_offset.checked_add(string_table_size)?)?;

        let symbols_offset = read_u64(image, offset + 24)? as usize;
        let symbols_size = read_u64(image, offset + 32)? as usize;
        let symbol_entry_size = read_u64(image, offset + 56)? as usize;
        if symbol_entry_size < 24 {
            continue;
        }
        let symbol_count = symbols_size / symbol_entry_size;

        for symbol_index in 0..symbol_count {
            let symbol_offset =
                symbols_offset.checked_add(symbol_index.checked_mul(symbol_entry_size)?)?;
            if symbol_offset.checked_add(24)? > image.len() {
                return None;
            }
            let name_offset = read_u32(image, symbol_offset)? as usize;
            let name = string_table.get(name_offset..)?;
            let end = name.iter().position(|byte| *byte == 0)?;
            if &name[..end] == wanted {
                return read_u64(image, symbol_offset + 8);
            }
        }
    }
    None
}

fn align_down(value: u64) -> u64 {
    value & !(PAGE_SIZE - 1)
}

fn align_up(value: u64) -> u64 {
    (value + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_u64(data: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        data.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

#[allow(dead_code)]
fn _assert_pointer_size(_: *mut c_void) {}
