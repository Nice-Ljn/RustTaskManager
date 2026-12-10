mod dxcore;
mod telemetry;
#[cfg(test)]
#[path = "../../../tests/task-manager/accelerators.rs"]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Performance::PDH_HCOUNTER;

use super::{MAX_DEVICES, Samples, ascii_name, visit};
use crate::model::{AcceleratorInfo, Device, DeviceKind};
use dxcore::{AdapterInfo, Inventory};

const MAX_ENGINES: usize = MAX_DEVICES * 64;
const RETRY_INTERVAL: Duration = Duration::from_secs(30);

type AdapterId = (u32, u32, u32);

struct Accelerator {
    telemetry: Option<telemetry::Adapter>,
    physical: u32,
    kind: DeviceKind,
    number: usize,
    id: Arc<str>,
    title: Arc<str>,
    details: Arc<AcceleratorInfo>,
}

pub(super) struct Accelerators {
    inventory: Option<Inventory>,
    retry_at: Option<Instant>,
    adapters: Vec<Accelerator>,
    indices: HashMap<AdapterId, usize>,
    engines: HashMap<(usize, u16), (Arc<str>, f64)>,
    engine_counter: PDH_HCOUNTER,
    memory_counters: [PDH_HCOUNTER; 2],
    process_memory_counters: [PDH_HCOUNTER; 2],
}

impl Accelerators {
    pub(super) fn new(
        engine_counter: PDH_HCOUNTER,
        memory_counters: [PDH_HCOUNTER; 2],
        process_memory_counters: [PDH_HCOUNTER; 2],
    ) -> Self {
        Self {
            inventory: None,
            retry_at: None,
            adapters: Vec::new(),
            indices: HashMap::new(),
            engines: HashMap::new(),
            engine_counter,
            memory_counters,
            process_memory_counters,
        }
    }

    pub(super) fn refresh(&mut self, limit: usize) {
        if self.inventory.as_ref().is_some_and(|list| !list.is_stale()) {
            return;
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|retry| now < retry) {
            return;
        }
        if let Some(inventory) = Inventory::open() {
            self.set_inventory(inventory.adapters().collect(), limit);
            self.inventory = Some(inventory);
            self.retry_at = None;
        } else {
            self.retry_at = Some(now + RETRY_INTERVAL);
        }
    }

    fn set_inventory(&mut self, mut adapters: Vec<AdapterInfo>, limit: usize) {
        adapters.retain(|adapter| adapter.is_hardware);
        // A LUID identifies one logical adapter. A linked adapter can contain
        // several physical devices, each with its own PDH physical index.
        adapters.sort_unstable_by_key(|adapter| (adapter.luid, adapter.kind != DeviceKind::Npu));
        adapters.dedup_by_key(|adapter| adapter.luid);
        self.adapters.clear();
        self.indices.clear();
        for (kind, prefix) in [(DeviceKind::Gpu, "GPU"), (DeviceKind::Npu, "NPU")] {
            let mut number = 0;
            for adapter in adapters.iter().filter(|adapter| adapter.kind == kind) {
                let (high, low) = adapter.luid;
                let feature_level = (kind == DeviceKind::Gpu)
                    .then(|| telemetry::feature_level(high, low))
                    .flatten();
                for physical in 0..adapter.physical_count {
                    if self.adapters.len() == limit {
                        return;
                    }
                    let title = if let Some(name) = &adapter.name {
                        format!("{prefix} {number} · {name}")
                    } else {
                        format!("{prefix} {number}")
                    };
                    self.indices
                        .insert((high, low, physical), self.adapters.len());
                    self.adapters.push(Accelerator {
                        physical,
                        telemetry: telemetry::Adapter::open(high, low),
                        kind,
                        number,
                        id: Arc::from(format!("luid_0x{high:08x}_0x{low:08x}_phys_{physical}")),
                        title: Arc::from(title),
                        details: {
                            let mut details = (*adapter.details).clone();
                            details.feature_level = feature_level.clone();
                            if let Some(telemetry) = telemetry::Adapter::open(high, low) {
                                details.driver_date = telemetry.driver_date(physical);
                                if adapter.physical_count == 1 {
                                    details.location = telemetry.location();
                                }
                            }
                            Arc::new(details)
                        },
                    });
                    number += 1;
                }
            }
        }
    }

    pub(super) fn count(&self) -> usize {
        self.adapters.len()
    }

    pub(super) fn append_devices<'a>(&self, devices: &'a mut Vec<Device>) -> &'a mut [Device] {
        let start = devices.len();
        devices.extend(self.adapters.iter().map(|adapter| {
            let mut device = Device::new(adapter.kind, adapter.id.clone(), adapter.title.clone());
            device.accelerator = Some(adapter.details.clone());
            device
        }));
        &mut devices[start..]
    }

    pub(super) fn collect(
        &mut self,
        devices: &mut [Device],
        samples: &mut Samples,
        scratch: &mut Vec<usize>,
    ) {
        self.engines.clear();
        for (device, adapter) in devices.iter_mut().zip(&self.adapters) {
            device.temperature = adapter
                .telemetry
                .as_ref()
                .and_then(|t| t.temperature(adapter.physical));
        }
        for (index, counter) in self.process_memory_counters.into_iter().enumerate() {
            visit(counter, scratch, |name, value| {
                let mut ascii = [0; 256];
                if let Some(name) = ascii_name(name, &mut ascii) {
                    self.process_memory_sample(samples, index, name, value);
                }
            });
        }
        for (index, counter) in self.memory_counters.into_iter().enumerate() {
            visit(counter, scratch, |name, value| {
                let mut ascii = [0; 256];
                if let Some(name) = ascii_name(name, &mut ascii) {
                    self.memory_sample(devices, index, name, value);
                }
            });
        }
        visit(self.engine_counter, scratch, |name, value| {
            let mut ascii = [0; 256];
            if let Some(name) = ascii_name(name, &mut ascii) {
                self.engine_sample(devices, samples, name, value);
            }
        });
        self.finish_engines(devices);
    }

    fn memory_sample(&self, devices: &mut [Device], field: usize, name: &str, value: f64) {
        let Some(index) = adapter_id(name).and_then(|id| self.indices.get(&id).copied()) else {
            return;
        };
        let device = &mut devices[index];
        if field == 0 {
            device.dedicated = Some(value as u64);
        } else {
            device.shared = Some(value as u64);
        }
    }

    fn process_memory_sample(&self, samples: &mut Samples, field: usize, name: &str, value: f64) {
        let Some((pid, adapter)) = name
            .strip_prefix("pid_")
            .and_then(|name| name.split_once('_'))
        else {
            return;
        };
        let Some(pid) = pid.parse::<u32>().ok() else {
            return;
        };
        let Some(index) = adapter_id(adapter).and_then(|id| self.indices.get(&id).copied()) else {
            return;
        };
        let memory = match self.adapters[index].kind {
            DeviceKind::Gpu => &mut samples.gpu_memory,
            DeviceKind::Npu => &mut samples.npu_memory,
            _ => return,
        };
        let bytes = memory[field].entry(pid).or_default();
        *bytes = bytes.saturating_add(value as u64);
    }

    fn engine_sample(
        &mut self,
        devices: &mut [Device],
        samples: &mut Samples,
        name: &str,
        value: f64,
    ) {
        let Some((pid, id, engine, label)) = engine_instance(name) else {
            return;
        };
        let Some(&index) = self.indices.get(&id) else {
            return;
        };
        let adapter = &self.adapters[index];
        samples.gpu_supported |= adapter.kind == DeviceKind::Gpu;
        samples.npu_supported |= adapter.kind == DeviceKind::Npu;
        let key = (index, engine);
        if self.engines.len() >= MAX_ENGINES && !self.engines.contains_key(&key) {
            return;
        }
        let entry = self.engines.entry(key).or_insert_with(|| {
            let name = if label.is_empty() {
                crate::local_format!("引擎 {engine}", "引擎 {engine}", "Engine {engine}").into()
            } else {
                Arc::from(label)
            };
            (name, 0.0)
        });
        entry.1 = (entry.1 + value).min(100.0);
        let device = &mut devices[index];
        device.value = Some(device.value.unwrap_or_default().max(entry.1));
        let (prefix, utilization) = if adapter.kind == DeviceKind::Npu {
            ("NPU", &mut samples.npu_utilization)
        } else {
            ("GPU", &mut samples.gpu_utilization)
        };
        if value > 0.0 && utilization.get(&pid).is_none_or(|entry| entry.0 < value) {
            utilization.insert(
                pid,
                (
                    value.min(100.0),
                    format!("{prefix} {} - {}", adapter.number, entry.0).into(),
                ),
            );
        }
    }

    fn finish_engines(&self, devices: &mut [Device]) {
        for (&(index, engine), (name, value)) in &self.engines {
            devices[index]
                .engines
                .push((format!("{name} [{engine}]").into(), *value));
        }
        for device in devices {
            device.engines.sort_unstable_by(|left, right| {
                right.1.total_cmp(&left.1).then(left.0.cmp(&right.0))
            });
        }
    }
}

fn adapter_id(adapter: &str) -> Option<AdapterId> {
    let (luid, physical) = adapter.strip_prefix("luid_")?.split_once("_phys_")?;
    let (high, low) = luid.split_once('_')?;
    Some((
        u32::from_str_radix(high.strip_prefix("0x")?, 16).ok()?,
        u32::from_str_radix(low.strip_prefix("0x")?, 16).ok()?,
        physical.parse().ok()?,
    ))
}

fn engine_instance(instance: &str) -> Option<(u32, AdapterId, u16, &str)> {
    let (pid, rest) = instance.strip_prefix("pid_")?.split_once('_')?;
    let (adapter, rest) = rest.split_once("_eng_")?;
    let (engine, label) = rest.split_once("_engtype_")?;
    Some((
        pid.parse().ok()?,
        adapter_id(adapter)?,
        engine.parse().ok()?,
        label,
    ))
}
