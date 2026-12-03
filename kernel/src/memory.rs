//! Physical Memory Manager (PMM) and memory statistics for HUR Kernel.

use taleeq_boot_protocol::{
    BootInfo, MemoryMapEntry, MEMORY_TYPE_FRAMEBUFFER, MEMORY_TYPE_KERNEL,
    MEMORY_TYPE_LOADER_RECLAIMABLE, MEMORY_TYPE_USABLE,
};

const PAGE_SIZE: u64 = 4096;

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct MemoryStats {
    pub total_bytes: u64,
    pub usable_bytes: u64,
    pub kernel_bytes: u64,
    pub framebuffer_bytes: u64,
    pub regions: u64,
    pub allocated_pages: u64,
}

pub struct Pmm {
    next_free: u64,
    limit: u64,
    stats: MemoryStats,
}

impl Pmm {
    /// Scans the normalized `BootInfo` memory map and selects the largest usable
    /// region above 4 MiB as the initial physical frame pool.
    pub fn init(info: &BootInfo) -> Self {
        let mut total_bytes = 0u64;
        let mut usable_bytes = 0u64;
        let mut kernel_bytes = info
            .kernel_physical_end
            .saturating_sub(info.kernel_physical_start);
        let mut framebuffer_bytes = info.framebuffer.size;
        let mut best_base = 0u64;
        let mut best_len = 0u64;

        let count = info.memory_map.entry_count as usize;
        if info.memory_map.entries != 0 && count > 0 {
            let entries = unsafe {
                core::slice::from_raw_parts(
                    info.memory_map.entries as *const MemoryMapEntry,
                    count,
                )
            };
            for entry in entries {
                total_bytes = total_bytes.saturating_add(entry.length);
                match entry.memory_type {
                    MEMORY_TYPE_USABLE | MEMORY_TYPE_LOADER_RECLAIMABLE => {
                        usable_bytes = usable_bytes.saturating_add(entry.length);
                        // Prefer a large region safely above the 4 MiB mark
                        let candidate_base = core::cmp::max(entry.base, 0x0040_0000);
                        let end = entry.base.saturating_add(entry.length);
                        if end > candidate_base {
                            let avail = end - candidate_base;
                            if avail > best_len {
                                best_base = (candidate_base + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
                                best_len = end.saturating_sub(best_base);
                            }
                        }
                    }
                    MEMORY_TYPE_KERNEL => {
                        if kernel_bytes == 0 {
                            kernel_bytes = kernel_bytes.saturating_add(entry.length);
                        }
                    }
                    MEMORY_TYPE_FRAMEBUFFER => {
                        if framebuffer_bytes == 0 {
                            framebuffer_bytes = framebuffer_bytes.saturating_add(entry.length);
                        }
                    }
                    _ => {}
                }
            }
        }

        Self {
            next_free: best_base,
            limit: best_base.saturating_add(best_len),
            stats: MemoryStats {
                total_bytes,
                usable_bytes,
                kernel_bytes,
                framebuffer_bytes,
                regions: count as u64,
                allocated_pages: 0,
            },
        }
    }

    /// Allocates `pages` contiguous 4 KiB physical frames.
    pub fn alloc_pages(&mut self, pages: u64) -> Option<u64> {
        let bytes = pages.checked_mul(PAGE_SIZE)?;
        let addr = self.next_free;
        let next = addr.checked_add(bytes)?;
        if addr == 0 || next > self.limit {
            return None;
        }
        self.next_free = next;
        self.stats.allocated_pages = self.stats.allocated_pages.saturating_add(pages);
        Some(addr)
    }

    pub fn stats(&self) -> MemoryStats {
        self.stats
    }
}
