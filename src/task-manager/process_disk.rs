use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::{NonNull, null};
use std::slice;
use std::time::Instant;

use windows_sys::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
};

use crate::model::{ProcessId, TransferCounters};
use crate::win::{QuerySystem, system_information_query};

#[cfg(test)]
#[path = "../../tests/task-manager/process_disk.rs"]
mod tests;

const SYSTEM_PROCESS_INFORMATION: i32 = 5;
const MIN_BUFFER_BYTES: usize = 64 * 1024;
const MAX_BUFFER_BYTES: usize = 8 * 1024 * 1024;
// The x64 client layout has a process header, standard thread records, and a
// process extension whose first five u64 fields are disk counters.
const PROCESS_HEADER_BYTES: usize = 0x100;
const THREAD_RECORD_BYTES: usize = 0x50;
const DISK_COUNTER_BYTES: usize = 5 * size_of::<u64>();

pub struct DiskQuery {
    query: QuerySystem,
    buffer: SnapshotReservation,
    buffer_bytes: usize,
    counters: HashMap<ProcessId, TransferCounters>,
    suspended: HashMap<ProcessId, bool>,
    sampled_at: Option<Instant>,
}

impl DiskQuery {
    pub fn load() -> Option<Self> {
        if !cfg!(target_arch = "x86_64") {
            return None;
        }
        Some(Self {
            query: system_information_query()?,
            buffer: SnapshotReservation::new()?,
            buffer_bytes: MIN_BUFFER_BYTES,
            counters: HashMap::new(),
            suspended: HashMap::new(),
            sampled_at: None,
        })
    }

    pub fn capture(&mut self) -> bool {
        self.sampled_at = None;
        self.counters.clear();
        self.suspended.clear();
        loop {
            let bytes = self.buffer_bytes;
            let Some(pages) = self.buffer.commit(bytes) else {
                return false;
            };
            let mut returned = 0;
            let status = unsafe {
                (self.query)(
                    SYSTEM_PROCESS_INFORMATION,
                    pages.address().cast(),
                    bytes as u32,
                    &mut returned,
                )
            };
            let required = returned as usize;
            if status >= 0 {
                if required > bytes {
                    return false;
                }
                // The initialized pages are held by the guard until parsing ends.
                let snapshot = unsafe { slice::from_raw_parts(pages.address(), required) };
                let parsed =
                    parse_snapshot(snapshot, &mut self.counters, &mut self.suspended).is_some();
                if !parsed {
                    self.suspended.clear();
                }
                drop(pages);
                self.buffer_bytes =
                    bytes.min((required + required / 4).clamp(MIN_BUFFER_BYTES, MAX_BUFFER_BYTES));
                let current_pid = std::process::id();
                let supported = parsed && self.counters.keys().any(|id| id.pid == current_pid);
                self.sampled_at = supported.then(Instant::now);
                return supported;
            }
            if status != STATUS_INFO_LENGTH_MISMATCH || required > MAX_BUFFER_BYTES {
                return false;
            }
            let next = required
                .max(bytes * 2)
                .clamp(MIN_BUFFER_BYTES, MAX_BUFFER_BYTES);
            if next <= bytes {
                return false;
            }
            self.buffer_bytes = next;
        }
    }

    pub fn sample(&self, id: ProcessId) -> Option<(TransferCounters, Instant)> {
        self.counters.get(&id).copied().zip(self.sampled_at)
    }

    pub fn suspended(&self, id: ProcessId) -> Option<bool> {
        self.suspended.get(&id).copied()
    }

    pub fn identity(&self, pid: u32) -> Option<ProcessId> {
        self.sampled_at?;
        self.counters
            .keys()
            .find(|id| id.pid == pid && id.started != 0)
            .copied()
    }
}

struct SnapshotReservation(NonNull<u8>);

impl SnapshotReservation {
    fn new() -> Option<Self> {
        // Reserving addresses does not commit the snapshot's memory.
        let address =
            unsafe { VirtualAlloc(null(), MAX_BUFFER_BYTES, MEM_RESERVE, PAGE_READWRITE) };
        NonNull::new(address.cast()).map(Self)
    }

    fn commit(&mut self, bytes: usize) -> Option<SnapshotPages<'_>> {
        if !(1..=MAX_BUFFER_BYTES).contains(&bytes) {
            return None;
        }
        let address =
            unsafe { VirtualAlloc(self.0.as_ptr().cast(), bytes, MEM_COMMIT, PAGE_READWRITE) };
        if address.is_null() {
            return None;
        }
        Some(SnapshotPages {
            reservation: self,
            bytes,
        })
    }
}

impl Drop for SnapshotReservation {
    fn drop(&mut self) {
        unsafe { VirtualFree(self.0.as_ptr().cast(), 0, MEM_RELEASE) };
    }
}

struct SnapshotPages<'a> {
    reservation: &'a mut SnapshotReservation,
    bytes: usize,
}

impl SnapshotPages<'_> {
    fn address(&self) -> *mut u8 {
        self.reservation.0.as_ptr()
    }
}

impl Drop for SnapshotPages<'_> {
    fn drop(&mut self) {
        unsafe { VirtualFree(self.address().cast(), self.bytes, MEM_DECOMMIT) };
    }
}

fn parse_snapshot(
    mut bytes: &[u8],
    counters: &mut HashMap<ProcessId, TransferCounters>,
    suspended: &mut HashMap<ProcessId, bool>,
) -> Option<()> {
    loop {
        let next = u32::from_le_bytes(read(bytes, 0)?) as usize;
        let entry = if next == 0 { bytes } else { bytes.get(..next)? };
        if entry.len() < PROCESS_HEADER_BYTES {
            return None;
        }
        if let Some((id, totals)) = disk_counters(entry) {
            counters.insert(id, totals);
        }
        if let Some(state) = thread_suspension(entry) {
            let pid = u64::from_le_bytes(read(entry, 0x50)?);
            let started = u64::from_le_bytes(read(entry, 0x20)?);
            if let Ok(pid) = u32::try_from(pid)
                && pid != 0
                && started != 0
            {
                suspended.insert(ProcessId { pid, started }, state);
            }
        }
        if next == 0 {
            return Some(());
        }
        bytes = &bytes[next..];
    }
}

fn thread_suspension(entry: &[u8]) -> Option<bool> {
    let count = u32::from_le_bytes(read(entry, 4)?) as usize;
    if count == 0 {
        return None;
    }
    let end = PROCESS_HEADER_BYTES.checked_add(count.checked_mul(THREAD_RECORD_BYTES)?)?;
    let threads = entry.get(PROCESS_HEADER_BYTES..end)?;
    let mut all_suspended = true;
    for thread in threads.chunks_exact(THREAD_RECORD_BYTES) {
        let state = u32::from_le_bytes(read(thread, 0x44)?);
        let reason = u32::from_le_bytes(read(thread, 0x48)?);
        if state > 9 {
            return None;
        }
        all_suspended &= state == 5 && matches!(reason, 5 | 12);
    }
    Some(all_suspended)
}

fn disk_counters(entry: &[u8]) -> Option<(ProcessId, TransferCounters)> {
    let tid_count = u32::from_le_bytes(read(entry, 4)?) as usize;
    let started = u64::from_le_bytes(read(entry, 0x20)?);
    let pid = u32::try_from(u64::from_le_bytes(read(entry, 0x50)?)).ok()?;
    let name_length = u16::from_le_bytes(read(entry, 0x38)?) as usize;
    let name_pointer = usize::try_from(u64::from_le_bytes(read(entry, 0x40)?)).ok()?;
    let name_offset = name_pointer.checked_sub(entry.as_ptr() as usize)?;
    let disk_offset =
        PROCESS_HEADER_BYTES.checked_add(tid_count.checked_mul(THREAD_RECORD_BYTES)?)?;
    // The image name must be inside this record and leave room for the disk
    // extension. Builds without the extension can place the name directly here.
    if pid == 0
        || started == 0
        || name_length == 0
        || !name_length.is_multiple_of(2)
        || name_offset.checked_add(name_length)? > entry.len()
        || disk_offset.checked_add(DISK_COUNTER_BYTES)? > name_offset
    {
        return None;
    }
    let totals = TransferCounters {
        bytes_in: u64::from_le_bytes(read(entry, disk_offset)?),
        bytes_out: u64::from_le_bytes(read(entry, disk_offset + 8)?),
    };
    Some((ProcessId { pid, started }, totals))
}

fn read<const SIZE: usize>(bytes: &[u8], offset: usize) -> Option<[u8; SIZE]> {
    bytes
        .get(offset..offset.checked_add(SIZE)?)?
        .try_into()
        .ok()
}
