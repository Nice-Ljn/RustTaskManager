mod accelerators;
mod disks;
mod interfaces;

use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::slice;
use std::sync::Arc;
use std::time::Instant;

use windows_sys::Win32::System::Performance::*;

use crate::model::{Device, DeviceKind, TransferCounters};
use crate::win::{from_wide, wide};

#[cfg(test)]
#[path = "../../tests/task-manager/counters.rs"]
mod tests;

const MAX_COUNTER_BYTES: usize = 512 * 1024;
const MAX_DEVICES: usize = 64;
const PDH_FMT_NOCAP100: u32 = 0x8000;

#[derive(Default)]
pub struct Samples {
    pub disk_busy: Option<f64>,
    pub system_disk_extra: u64,
    pub network_busy: Option<f64>,
    pub network_capacity_bps: Option<u64>,
    pub private_working_sets: HashMap<u32, u64>,
    pub gpu_utilization: HashMap<u32, (f64, Arc<str>)>,
    pub gpu_memory: [HashMap<u32, u64>; 2],
    pub npu_memory: [HashMap<u32, u64>; 2],
    pub cpu_utility: Option<f64>,
    pub interrupt_ticks: Option<u64>,
    pub gpu_supported: bool,
    pub npu_supported: bool,
    pub npu_utilization: HashMap<u32, (f64, Arc<str>)>,
    pub logical_cpus: Vec<(u32, f64)>,
    pub numa: Vec<(u32, f64)>,
    pub numa_kernel: Vec<(u32, f64)>,
    pub logical_kernel: Vec<(u32, f64)>,
}

pub struct Counters {
    query: PDH_HQUERY,
    scratch: Vec<usize>,
    storage: [PDH_HCOUNTER; 4],
    filesystem: [PDH_HCOUNTER; 2],
    last_filesystem: Option<TransferCounters>,
    disks: disks::Disks,
    interfaces: interfaces::Interfaces,
    accelerators: accelerators::Accelerators,
    private_working_set: PDH_HCOUNTER,
    cpu_usage: PDH_HCOUNTER,
    cpu_utility: PDH_HCOUNTER,
    interrupt_time: PDH_HCOUNTER,
    dpc_time: PDH_HCOUNTER,
    previous_interrupt: Option<(u64, u64, u64)>,
    cpu_kernel: PDH_HCOUNTER,
}

impl Counters {
    pub fn open() -> Self {
        let mut query = null_mut();
        unsafe { PdhOpenQueryW(null(), 0, &mut query) };
        let add = |path: &str| {
            let mut counter = null_mut();
            if !query.is_null() {
                unsafe { PdhAddEnglishCounterW(query, wide(path).as_ptr(), 0, &mut counter) };
            }
            counter
        };
        Self {
            query,
            scratch: vec![0; 2048],
            storage: [
                add(r"\PhysicalDisk(*)\% Idle Time"),
                add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
                add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
                add(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer"),
            ],
            filesystem: [
                add(r"\FileSystem Disk Activity(default)\FileSystem Bytes Read"),
                add(r"\FileSystem Disk Activity(default)\FileSystem Bytes Written"),
            ],
            last_filesystem: None,
            disks: disks::Disks::default(),
            interfaces: interfaces::Interfaces::default(),
            accelerators: accelerators::Accelerators::new(
                add(r"\GPU Engine(*)\Utilization Percentage"),
                [
                    add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
                    add(r"\GPU Adapter Memory(*)\Shared Usage"),
                ],
                [
                    add(r"\GPU Process Memory(*)\Dedicated Usage"),
                    add(r"\GPU Process Memory(*)\Shared Usage"),
                ],
            ),
            private_working_set: add(r"\Process V2(*)\Working Set - Private"),
            cpu_utility: add(r"\Processor Information(_Total)\% Processor Utility"),
            interrupt_time: add(r"\Processor Information(_Total)\% Interrupt Time"),
            dpc_time: add(r"\Processor Information(_Total)\% DPC Time"),
            previous_interrupt: None,
            cpu_usage: add(r"\Processor Information(*)\% Processor Time"),
            cpu_kernel: add(r"\Processor Information(*)\% Privileged Time"),
        }
    }

    pub fn collect(&mut self, devices: &mut Vec<Device>, samples: &mut Samples, now: Instant) {
        samples.private_working_sets.clear();
        samples.gpu_utilization.clear();
        samples.npu_utilization.clear();
        samples.npu_supported = false;
        samples
            .gpu_memory
            .iter_mut()
            .chain(&mut samples.npu_memory)
            .for_each(HashMap::clear);
        samples.cpu_utility = None;
        samples.interrupt_ticks = None;
        samples.numa.clear();
        samples.numa_kernel.clear();
        samples.logical_cpus.clear();
        samples.logical_kernel.clear();
        samples.gpu_supported = false;
        samples.disk_busy = None;
        samples.system_disk_extra = 0;
        self.accelerators
            .refresh(MAX_DEVICES.saturating_sub(devices.len()));
        let device_limit = MAX_DEVICES - self.accelerators.count();
        if self.query.is_null() || unsafe { PdhCollectQueryData(self.query) } != 0 {
            self.last_filesystem = None;
            self.previous_interrupt = None;
            (samples.network_busy, samples.network_capacity_bps) =
                self.interfaces.collect(devices, device_limit, now);
            self.accelerators.append_devices(devices);
            return;
        }

        let mut value = PDH_FMT_COUNTERVALUE::default();
        if !self.cpu_utility.is_null()
            && unsafe {
                PdhGetFormattedCounterValue(
                    self.cpu_utility,
                    PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
                    null_mut(),
                    &mut value,
                )
            } == 0
            && matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
        {
            let utility = unsafe { value.Anonymous.doubleValue };
            samples.cpu_utility = (utility.is_finite() && utility >= 0.0).then_some(utility);
        }
        let interrupt = raw_value(self.interrupt_time).and_then(|raw| {
            Some((
                raw_count(self.dpc_time)?,
                u64::try_from(raw.FirstValue).ok()?,
                u64::try_from(raw.SecondValue).ok()?,
            ))
        });
        samples.interrupt_ticks = interrupt
            .zip(self.previous_interrupt)
            .and_then(|(current, previous)| interrupt_delta(current, previous));
        self.previous_interrupt = interrupt;
        visit(
            self.private_working_set,
            &mut self.scratch,
            |name, value| {
                let end = name.iter().rposition(|code| *code == b':' as u16);
                if let Some(pid) = end.and_then(|end| decimal_pid(&name[end + 1..])) {
                    samples.private_working_sets.insert(pid, value as u64);
                }
            },
        );
        for (counter, values, nodes) in [
            (self.cpu_usage, &mut samples.logical_cpus, &mut samples.numa),
            (
                self.cpu_kernel,
                &mut samples.logical_kernel,
                &mut samples.numa_kernel,
            ),
        ] {
            visit(counter, &mut self.scratch, |name, value| {
                let mut ascii = [0; 32];
                if let Some(node) = ascii_name(name, &mut ascii)
                    .and_then(|n| n.strip_suffix(",_Total"))
                    .and_then(|n| n.parse::<u32>().ok())
                {
                    nodes.push((node, value.clamp(0.0, 100.0)));
                    return;
                }
                let ordinal = (|| {
                    let (group, cpu) = ascii_name(name, &mut ascii)?.split_once(',')?;
                    Some(
                        u32::from(group.parse::<u16>().ok()?) * 64
                            + u32::from(cpu.parse::<u16>().ok()?),
                    )
                })();
                if let Some(ordinal) = ordinal
                    && values.len() < 1024
                {
                    values.push((ordinal, value.min(100.0)));
                }
            });
            values.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        }

        let mut disk_count = 0;
        let mut busy_sum = 0.0;
        let mut physical_rates = [None; 2];
        for (index, counter) in self.storage.into_iter().enumerate() {
            visit(counter, &mut self.scratch, |name, value| {
                let name = from_wide(name);
                if name == "_Total" {
                    if matches!(index, 1 | 2) {
                        physical_rates[index - 1] = Some(value);
                    }
                } else {
                    if index == 0 {
                        busy_sum += (100.0 - value).clamp(0.0, 100.0);
                        disk_count += 1;
                    }
                    let title = disks::title(&name);
                    if let Some(device) =
                        device(devices, DeviceKind::Disk, &name, title.into(), device_limit)
                    {
                        match index {
                            0 => device.value = Some((100.0 - value).clamp(0.0, 100.0)),
                            1 => device.incoming = Some(value),
                            2 => device.outgoing = Some(value),
                            _ => device.response_ms = Some(value * 1000.0),
                        }
                    }
                }
            });
        }
        samples.disk_busy = (disk_count > 0).then(|| busy_sum / f64::from(disk_count));
        let current = raw_count(self.filesystem[0])
            .zip(raw_count(self.filesystem[1]))
            .map(|(bytes_in, bytes_out)| TransferCounters {
                bytes_in,
                bytes_out,
            });
        let previous = std::mem::replace(&mut self.last_filesystem, current);
        let filesystem_bytes = current
            .zip(previous)
            .and_then(|(after, before)| after.delta_since(before))
            .map(TransferCounters::total);
        samples.system_disk_extra = system_disk_extra(physical_rates, filesystem_bytes);
        self.disks.attach_info(devices, now);
        (samples.network_busy, samples.network_capacity_bps) =
            self.interfaces.collect(devices, device_limit, now);

        let accelerator_devices = self.accelerators.append_devices(devices);
        if !accelerator_devices.is_empty() {
            self.accelerators
                .collect(accelerator_devices, samples, &mut self.scratch);
        }
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        if !self.query.is_null() {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

fn system_disk_extra(physical_rates: [Option<f64>; 2], filesystem_bytes: Option<u64>) -> u64 {
    let [Some(read), Some(written)] = physical_rates else {
        return 0;
    };
    // The native System row receives the positive difference between physical
    // bytes/sec and filesystem bytes this cycle. Its filesystem accumulator
    // starts at zero if Windows supplies no "default" instance.
    ((read + written) as u64).saturating_sub(filesystem_bytes.unwrap_or_default())
}

// TaskManagerDataLayer's CalculateTotalDpcIsrTimeTicks bounds the interrupt
// contribution by the sampling interval when the provider's counters overrun it.
fn interrupt_delta(current: (u64, u64, u64), previous: (u64, u64, u64)) -> Option<u64> {
    let elapsed = current.2.checked_sub(previous.2)?;
    let dpc = current.0.checked_sub(previous.0)?;
    let interrupt = current.1.checked_sub(previous.1)?;
    Some(if dpc.saturating_add(interrupt) > elapsed {
        elapsed
    } else {
        interrupt
    })
}

fn raw_value(counter: PDH_HCOUNTER) -> Option<PDH_RAW_COUNTER> {
    let mut raw = PDH_RAW_COUNTER::default();
    if counter.is_null() || unsafe { PdhGetRawCounterValue(counter, null_mut(), &mut raw) } != 0 {
        return None;
    }
    matches!(raw.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA).then_some(raw)
}

fn raw_count(counter: PDH_HCOUNTER) -> Option<u64> {
    u64::try_from(raw_value(counter)?.FirstValue).ok()
}

fn visit(counter: PDH_HCOUNTER, buffer: &mut Vec<usize>, mut item: impl FnMut(&[u16], f64)) {
    if counter.is_null() {
        return;
    }
    let mut result;
    let mut count = 0;
    let address = loop {
        let address = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut bytes = (buffer.len() * size_of::<usize>()) as u32;
        result = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
                &mut bytes,
                &mut count,
                address,
            )
        };
        if result != PDH_MORE_DATA {
            break address;
        }
        let needed = bytes as usize;
        if needed > MAX_COUNTER_BYTES || needed <= buffer.len() * size_of::<usize>() {
            return;
        }
        buffer.resize(needed.next_power_of_two().div_ceil(size_of::<usize>()), 0);
    };
    if result != 0
        || count as usize
            > buffer.len() * size_of::<usize>() / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
    {
        return;
    }
    let start = buffer.as_ptr() as usize;
    let end = start + buffer.len() * size_of::<usize>();
    // PDH writes aligned items and UTF-16 names into the supplied buffer.
    for value in unsafe { slice::from_raw_parts(address, count as usize) } {
        if !matches!(
            value.FmtValue.CStatus,
            PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
        ) {
            continue;
        }
        let pointer = value.szName as usize;
        if pointer < start || pointer >= end || !pointer.is_multiple_of(size_of::<u16>()) {
            continue;
        }
        let capacity = ((end - pointer) / size_of::<u16>()).min(512);
        let wide = unsafe { slice::from_raw_parts(value.szName, capacity) };
        let Some(length) = wide.iter().position(|unit| *unit == 0) else {
            continue;
        };
        let number = unsafe { value.FmtValue.Anonymous.doubleValue };
        if number.is_finite() && number >= 0.0 {
            item(&wide[..length], number);
        }
    }
}

fn device<'a>(
    devices: &'a mut Vec<Device>,
    kind: DeviceKind,
    id: &str,
    title: Arc<str>,
    limit: usize,
) -> Option<&'a mut Device> {
    if let Some(index) = devices
        .iter()
        .position(|item| item.kind == kind && &*item.id == id)
    {
        return devices.get_mut(index);
    }
    if devices.len() >= limit {
        return None;
    }
    devices.push(Device::new(kind, id, title));
    devices.last_mut()
}

fn ascii_name<'a>(input: &[u16], storage: &'a mut [u8]) -> Option<&'a str> {
    let result = storage.get_mut(..input.len())?;
    for (byte, unit) in result.iter_mut().zip(input) {
        *byte = u8::try_from(*unit).ok()?;
    }
    std::str::from_utf8(result).ok()
}

fn decimal_pid(name: &[u16]) -> Option<u32> {
    let mut digits = [0; 10];
    ascii_name(name, &mut digits)?.parse().ok()
}
