use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::{NonNull, null};
use std::slice;
use std::time::{Duration, Instant};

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

// Windows 11 averages the last six byte shares and busy readings separately.
pub const ACTIVITY_SAMPLES: usize = 6;
pub type ProcessShares = [f64; ACTIVITY_SAMPLES];

#[derive(Clone, Copy)]
pub enum ActivitySource {
    ProcessCounters { system_extra: u64 },
    Trace { all_bytes: u128 },
}

#[derive(Default)]
pub struct ActivityHistory {
    busy: [f64; ACTIVITY_SAMPLES],
    next: usize,
    count: usize,
    tracing: bool,
}

pub struct ActivitySample {
    slot: usize,
    count: usize,
    pub mean_busy: f64,
    total: u128,
    system_extra: u64,
}

impl ActivityHistory {
    pub fn record(
        &mut self,
        busy: Option<f64>,
        weights: &[Option<u64>],
        source: Option<ActivitySource>,
    ) -> Option<ActivitySample> {
        let valid = busy.filter(|v| (0.0..=100.0).contains(v)).zip(source);
        let Some((busy, source)) = valid.filter(|_| weights.iter().any(Option::is_some)) else {
            *self = Self::default();
            return None;
        };
        let tracing = matches!(source, ActivitySource::Trace { .. });
        if self.tracing != tracing {
            *self = Self {
                tracing,
                ..Self::default()
            };
        }
        let tracked: u128 = weights.iter().flatten().map(|&w| u128::from(w)).sum();
        let (total, system_extra) = match source {
            ActivitySource::ProcessCounters { system_extra } => {
                (tracked + u128::from(system_extra), system_extra)
            }
            // The event stream also contains requests whose issuing PID is unavailable.
            ActivitySource::Trace { all_bytes } => (all_bytes.max(tracked), 0),
        };
        let slot = self.next;
        self.next = (slot + 1) % ACTIVITY_SAMPLES;
        self.count = (self.count + 1).min(ACTIVITY_SAMPLES);
        self.busy[slot] = busy;
        Some(ActivitySample {
            slot,
            count: self.count,
            mean_busy: self.busy[..self.count].iter().sum::<f64>() / self.count as f64,
            total,
            system_extra,
        })
    }
}

impl ActivitySample {
    pub fn percent(&self, shares: &mut ProcessShares, pid: u32, bytes: Option<u64>) -> Option<f64> {
        let Some(bytes) = bytes else {
            shares.fill(0.0);
            return None;
        };
        let extra = if pid == 4 { self.system_extra } else { 0 };
        shares[self.slot] = if self.total == 0 {
            0.0
        } else {
            (u128::from(bytes) + u128::from(extra)) as f64 / self.total as f64
        };
        let mean_share = shares[..self.count].iter().sum::<f64>() / self.count as f64;
        Some((mean_share * self.mean_busy).clamp(0.0, 100.0))
    }
}

// The native process accounting cycle converts byte deltas using elapsed time
// rounded to whole seconds, with a minimum divisor of one at high refresh rates.
pub fn activity_bytes(
    previous: TransferCounters,
    current: TransferCounters,
    elapsed: Duration,
) -> Option<u64> {
    let delta = current.delta_since(previous)?.total();
    let seconds = elapsed
        .as_secs()
        .saturating_add(u64::from(elapsed.subsec_millis() >= 500))
        .max(1);
    (!elapsed.is_zero()).then(|| {
        if previous.total() == 0 {
            0
        } else {
            delta / seconds
        }
    })
}

struct ProcessCounters {
    disk: TransferCounters,
    job_id: Option<u32>,
    working_set: u64,
    private_working_set: Option<u64>,
}

#[derive(Clone, Copy, Default)]
struct CpuAccounting {
    ticks: u64,
    cycles: u64,
}

fn cycle_timestamp() -> Option<u64> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationThread, ThreadCycleTime};
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    // ThreadCycleTime returns the thread's cycles followed by the machine time stamp counter.
    let mut counters = [0u64; 2];
    let result = unsafe {
        NtQueryInformationThread(
            GetCurrentThread(),
            ThreadCycleTime,
            counters.as_mut_ptr().cast(),
            size_of_val(&counters) as u32,
            std::ptr::null_mut(),
        )
    };
    (result >= 0 && counters[1] != 0).then_some(counters[1])
}

pub struct DiskQuery {
    query: QuerySystem,
    buffer: SnapshotReservation,
    buffer_bytes: usize,
    cpu_times: HashMap<ProcessId, CpuAccounting>,
    previous_cpu_times: HashMap<ProcessId, CpuAccounting>,
    cycle_start: Option<u64>,
    cycle_span: Option<u64>,
    busy_time: u128,
    counters: HashMap<ProcessId, ProcessCounters>,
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
            cpu_times: HashMap::new(),
            previous_cpu_times: HashMap::new(),
            cycle_start: None,
            cycle_span: None,
            busy_time: 0,
            suspended: HashMap::new(),
            sampled_at: None,
        })
    }

    pub fn capture(&mut self) -> bool {
        self.sampled_at = None;
        let last_start = self.cycle_start.take();
        self.cycle_span = None;
        std::mem::swap(&mut self.previous_cpu_times, &mut self.cpu_times);
        self.cpu_times.clear();
        self.busy_time = 0;
        self.counters.clear();
        self.suspended.clear();
        loop {
            let bytes = self.buffer_bytes;
            let Some(pages) = self.buffer.commit(bytes) else {
                return false;
            };
            let mut returned = 0;
            let start = cycle_timestamp();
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
                let end = cycle_timestamp();
                // The initialized pages are held by the guard until parsing ends.
                let snapshot = unsafe { slice::from_raw_parts(pages.address(), required) };
                let parsed = parse_snapshot(
                    snapshot,
                    &mut self.counters,
                    &mut self.suspended,
                    &mut self.cpu_times,
                )
                .is_some();
                if !parsed {
                    self.suspended.clear();
                    self.cpu_times.clear();
                } else {
                    self.cycle_start = start;
                    self.cycle_span = last_start
                        .zip(end)
                        .and_then(|(a, b)| b.checked_sub(a))
                        .filter(|n| *n != 0);
                }
                if parsed && !self.previous_cpu_times.is_empty() {
                    self.busy_time = self
                        .cpu_times
                        .iter()
                        .filter(|(id, _)| id.pid != 0)
                        .filter_map(|(id, value)| {
                            cpu_time_delta(
                                value.ticks,
                                self.previous_cpu_times.get(id).map(|p| p.ticks),
                            )
                        })
                        .map(u128::from)
                        .sum();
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
        self.counters.get(&id).map(|p| p.disk).zip(self.sampled_at)
    }

    /// Windows weights the machine's processor utility by each process's share
    /// of non-idle kernel and user time, including interrupt work in the total.
    pub fn utility(
        &self,
        id: ProcessId,
        total: Option<f64>,
        interrupt: Option<u64>,
    ) -> Option<f64> {
        let delta = cpu_time_delta(
            self.cpu_times.get(&id)?.ticks,
            self.previous_cpu_times.get(&id).map(|p| p.ticks),
        )?;
        let denominator = self.busy_time + u128::from(interrupt?);
        let total = total?;
        Some(if denominator == 0 {
            0.0
        } else {
            total * delta as f64 / denominator as f64
        })
    }

    pub fn cycle_percent(&self, id: ProcessId, processors: u32) -> Option<f64> {
        let span = self.cycle_span?;
        let current = self.cpu_times.get(&id)?.cycles;
        let previous = self.previous_cpu_times.get(&id)?.cycles;
        (processors != 0).then(|| {
            current.saturating_sub(previous) as f64 / span as f64 / f64::from(processors) * 100.0
        })
    }

    pub fn working_sets(&self, id: ProcessId) -> Option<(u64, u64)> {
        self.sampled_at?;
        let counters = self.counters.get(&id)?;
        Some((counters.working_set, counters.private_working_set?))
    }

    pub fn job_id(&self, id: ProcessId) -> Option<u32> {
        self.sampled_at?;
        self.counters.get(&id)?.job_id
    }

    pub fn cpu_ticks(&self, id: ProcessId) -> Option<u64> {
        self.cpu_times.get(&id).map(|p| p.ticks)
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

fn cpu_time_delta(ticks: u64, previous: Option<u64>) -> Option<u64> {
    ticks.checked_sub(previous.filter(|&value| value != 0)?)
}

fn parse_snapshot(
    mut bytes: &[u8],
    counters: &mut HashMap<ProcessId, ProcessCounters>,
    suspended: &mut HashMap<ProcessId, bool>,
    cpu_times: &mut HashMap<ProcessId, CpuAccounting>,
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
        let pid = u64::from_le_bytes(read(entry, 0x50)?);
        let started = u64::from_le_bytes(read(entry, 0x20)?);
        if let Ok(pid) = u32::try_from(pid)
            && (pid == 0 || started != 0)
        {
            let id = ProcessId { pid, started };
            // KernelTime and UserTime are in 100 ns units. CycleTime at 0x18
            // is a different measure, especially on heterogeneous processors.
            let user = u64::from_le_bytes(read(entry, 0x28)?);
            let kernel = u64::from_le_bytes(read(entry, 0x30)?);
            cpu_times.insert(
                if pid == 0 { ProcessId::default() } else { id },
                CpuAccounting {
                    ticks: user.checked_add(kernel)?,
                    cycles: u64::from_le_bytes(read(entry, 0x18)?),
                },
            );
            if let Some(state) = thread_suspension(entry) {
                suspended.insert(id, state);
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

fn disk_counters(entry: &[u8]) -> Option<(ProcessId, ProcessCounters)> {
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
    let extension = entry.get(disk_offset..name_offset)?;
    let job_id = read(extension, 0x160).map(u32::from_le_bytes);
    Some((
        ProcessId { pid, started },
        ProcessCounters {
            disk: totals,
            job_id,
            working_set: u64::from_le_bytes(read(entry, 0x90)?),
            private_working_set: u64::try_from(i64::from_le_bytes(read(entry, 8)?)).ok(),
        },
    ))
}

fn read<const SIZE: usize>(bytes: &[u8], offset: usize) -> Option<[u8; SIZE]> {
    bytes
        .get(offset..offset.checked_add(SIZE)?)?
        .try_into()
        .ok()
}
