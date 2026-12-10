use std::mem::{offset_of, size_of};
use std::ptr::null_mut;

use windows_sys::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetPhysicallyInstalledSystemMemory, RelationAll,
    RelationCache as RELATION_CACHE, RelationProcessorCore as RELATION_PROCESSOR_CORE,
    RelationProcessorPackage as RELATION_PROCESSOR_PACKAGE,
};
use windows_sys::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

use crate::model::{CpuTopology, MemoryComposition};
use crate::win::QuerySystem;
pub(super) use smbios::memory_modules;

const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;

#[repr(C)]
#[derive(Default)]
struct MemoryLists {
    zeroed: usize,
    free: usize,
    modified: usize,
    modified_no_write: usize,
    bad: usize,
    standby_by_priority: [usize; 8],
    repurposed_by_priority: [usize; 8],
    modified_pagefile: usize,
}

pub(super) fn memory_composition(
    query: QuerySystem,
    total: u64,
    page_size: usize,
) -> Option<MemoryComposition> {
    let mut lists = MemoryLists::default();
    let mut returned = 0;
    let status = unsafe {
        query(
            SYSTEM_MEMORY_LIST_INFORMATION,
            (&mut lists as *mut MemoryLists).cast(),
            size_of::<MemoryLists>() as u32,
            &mut returned,
        )
    };
    if status < 0
        || (returned as usize) < offset_of!(MemoryLists, repurposed_by_priority)
        || page_size == 0
    {
        return None;
    }
    let bytes = |pages: usize| (pages as u64).checked_mul(page_size as u64);
    let standby = lists
        .standby_by_priority
        .into_iter()
        .try_fold(0_usize, usize::checked_add)?;
    MemoryComposition::new(
        total,
        bytes(lists.modified.checked_add(lists.modified_no_write)?)?,
        bytes(standby)?,
        bytes(lists.free.checked_add(lists.zeroed)?)?,
    )
}

pub(super) fn installed_memory() -> Option<u64> {
    let mut kib = 0;
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut kib) } == 0 {
        return None;
    }
    kib.checked_mul(1024)
}

pub(super) fn cpu_topology() -> Option<CpuTopology> {
    let mut bytes = 0;
    unsafe { GetLogicalProcessorInformationEx(RelationAll, null_mut(), &mut bytes) };
    let mut records = vec![0_usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if bytes == 0
        || unsafe {
            GetLogicalProcessorInformationEx(RelationAll, records.as_mut_ptr().cast(), &mut bytes)
        } == 0
        || bytes as usize > records.len() * size_of::<usize>()
    {
        return None;
    }
    // The API returns variable-length records headed by Relationship and Size.
    let mut data =
        unsafe { std::slice::from_raw_parts(records.as_ptr().cast::<u8>(), bytes as usize) };
    let mut topology = CpuTopology {
        virtualization: virtualization_enabled(),
        ..CpuTopology::default()
    };
    while !data.is_empty() {
        let relationship = i32::from_ne_bytes(data.get(..4)?.try_into().ok()?);
        let size = u32::from_ne_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        if size < 8 {
            return None;
        }
        match relationship {
            RELATION_PROCESSOR_PACKAGE => topology.sockets += 1,
            RELATION_PROCESSOR_CORE => topology.cores += 1,
            RELATION_CACHE if size >= 16 => {
                let level = *data.get(8)?;
                let bytes = u32::from_ne_bytes(data.get(12..16)?.try_into().ok()?);
                if let Some(cache) = level
                    .checked_sub(1)
                    .and_then(|level| topology.caches.get_mut(usize::from(level)))
                {
                    *cache = Some(cache.unwrap_or(0).saturating_add(u64::from(bytes)));
                }
            }
            _ => {}
        }
        data = data.get(size..)?;
    }
    (topology.sockets > 0 && topology.cores > 0).then_some(topology)
}

fn virtualization_enabled() -> bool {
    // A running hypervisor can mask the firmware feature flag from the root partition.
    #[cfg(target_arch = "x86_64")]
    let hypervisor = std::arch::x86_64::__cpuid(1).ecx & (1 << 31) != 0;
    #[cfg(target_arch = "x86")]
    let hypervisor = std::arch::x86::__cpuid(1).ecx & (1 << 31) != 0;
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let hypervisor = false;
    hypervisor || unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) } != 0
}
mod smbios;

// Read the compression store's resident working set. TotalCompressedSize also
// includes nonresident data and is not the amount occupying physical RAM.
pub(super) fn compressed_memory(query: QuerySystem) -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct Compression {
        version: u32,
        pid: u32,
        resident: u32,
        original: usize,
        compressed: usize,
        unique: usize,
    }
    #[repr(C)]
    struct Store {
        version: u32,
        class: u32,
        data: *mut Compression,
        length: u32,
    }
    let mut compression = Compression {
        version: 3,
        ..Default::default()
    };
    let mut store = Store {
        version: 1,
        class: 22,
        data: &mut compression,
        length: size_of::<Compression>() as u32,
    };
    let status = unsafe {
        query(
            109,
            (&mut store as *mut Store).cast(),
            size_of::<Store>() as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return None;
    }
    // Use the full-width working set if the system permits a process query.
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if let Ok(handle) = crate::win::owned(unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, compression.pid)
    }) {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        if unsafe {
            GetProcessMemoryInfo(
                handle.as_raw_handle(),
                &mut counters,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        } != 0
        {
            return Some(counters.WorkingSetSize as u64);
        }
    }
    Some(u64::from(compression.resident))
}

#[cfg(test)]
#[path = "../../../tests/task-manager/compression.rs"]
mod compression_tests;
