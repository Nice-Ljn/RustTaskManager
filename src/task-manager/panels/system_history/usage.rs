use super::{Entry, Field, integer, invalid};
use crate::panels::history::SystemAppKind;
use std::{
    collections::HashMap,
    io,
    mem::{size_of, size_of_val},
    sync::Arc,
};
use windows_sys::Wdk::System::SystemServices::NtPowerInformation;
use windows_sys::Win32::System::{
    Power::{PROCESSOR_POWER_INFORMATION, ProcessorInformationEx},
    Threading::{GetActiveProcessorCount, GetActiveProcessorGroupCount},
};

/// The history monitor uses the largest MaxMhz across all processor groups.
pub(super) fn processor_mhz(fallback: Option<u32>) -> Option<u32> {
    let mut max_mhz = 0;
    let mut processors = [PROCESSOR_POWER_INFORMATION::default(); 64];
    for group in 0..unsafe { GetActiveProcessorGroupCount() } {
        let count = unsafe { GetActiveProcessorCount(group) } as usize;
        let Some(group_processors) = processors
            .get_mut(..count)
            .filter(|slice| !slice.is_empty())
        else {
            continue;
        };
        let result = unsafe {
            NtPowerInformation(
                ProcessorInformationEx,
                (&group as *const u16).cast(),
                size_of::<u16>() as u32,
                group_processors.as_mut_ptr().cast(),
                size_of_val(group_processors) as u32,
            )
        };
        if result == 0 {
            max_mhz = max_mhz.max(group_processors.iter().map(|p| p.MaxMhz).max().unwrap_or(0));
        }
    }
    if max_mhz > 0 {
        Some(max_mhz)
    } else {
        fallback
            .filter(|&n| n != 0)
            .or_else(crate::sampler::max_cpu_mhz)
    }
}

#[derive(Default)]
pub(super) struct Usage {
    pub name: Arc<str>,
    pub local: bool,
    pub kind: SystemAppKind,
    cycles: u64,
    sent: u64,
    received: u64,
    network_total: u64,
    traffic_by_cost: CostBytes,
    tile_bytes: u64,
}

#[derive(Default, Copy, Clone)]
pub(super) struct CostBytes {
    metered: u64,
    unmetered: u64,
}

impl CostBytes {
    fn add(&mut self, bytes: u64, metered: bool) {
        let value = if metered {
            &mut self.metered
        } else {
            &mut self.unmetered
        };
        *value = value.saturating_add(bytes);
    }
}

impl Usage {
    pub(super) fn new(name: &str) -> Self {
        Self {
            name: Arc::from(name),
            ..Self::default()
        }
    }

    pub(super) fn from_record(identity: &str, app_type: u32) -> Self {
        let name = match app_type {
            0 => identity.rsplit('\\').next().unwrap_or(identity),
            2 => identity.split('_').next().unwrap_or(identity),
            _ => identity,
        };
        // Task Manager keeps active Microsoft Edge entries visible in the packaged-app view.
        let (kind, name) = if app_type == 2 {
            (SystemAppKind::Packaged, name)
        } else if app_type == 0
            && name.eq_ignore_ascii_case("msedge.exe")
            && crate::win::identity::shell_identity(identity)
                .and_then(|path| {
                    crate::win::version_string(std::path::Path::new(&path), "FileDescription")
                })
                .is_some_and(|name| name.eq_ignore_ascii_case("Microsoft Edge"))
        {
            (SystemAppKind::Edge, "Microsoft Edge")
        } else {
            (SystemAppKind::Other, name)
        };
        Self {
            kind,
            ..Self::new(name)
        }
    }

    pub fn accumulate(
        &mut self,
        provider: u32,
        fields: &[Field],
        hosts: &mut [CostBytes; 2],
    ) -> io::Result<()> {
        match provider {
            0 => {
                let sent = integer(fields, 3, 1)?;
                let received = integer(fields, 4, 1)?;
                let metered = integer(fields, 2, 0)? & 1 != 0;
                let bytes = sent.saturating_add(received);
                self.network_total = self.network_total.saturating_add(bytes);
                self.sent = self.sent.saturating_add(sent);
                self.received = self.received.saturating_add(received);
                self.traffic_by_cost.add(bytes, metered);
            }
            1 => {
                let mut sum = 0u64;
                for field in fields.iter().filter(|f| f.id == 0 || f.id == 1) {
                    if field.kind != 1 {
                        return Err(invalid());
                    }
                    if let Some(total) = sum.checked_add(field.value) {
                        sum = total;
                    }
                }
                self.cycles = self.cycles.saturating_add(sum);
            }
            2 => {
                // Taskmgr attributes types 1–3 to Explorer and 0x80 to the service host.
                let host = match integer(fields, 0, 0)? {
                    1..=3 => 0,
                    0x80 => 1,
                    _ => return Ok(()),
                };
                let bytes = integer(fields, 1, 0)?;
                let metered = integer(fields, 2, 0)? == 1;
                self.network_total = self.network_total.saturating_add(bytes);
                hosts[host].add(bytes, metered);
                self.traffic_by_cost.add(bytes, metered);
                self.received = self.received.saturating_add(bytes);
                self.tile_bytes = self.tile_bytes.saturating_add(bytes);
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }

    pub fn merge(&mut self, other: Self) {
        self.local |= other.local;
        if self.kind == SystemAppKind::Other {
            self.kind = other.kind;
        }
        self.cycles = self.cycles.saturating_add(other.cycles);
        self.sent = self.sent.saturating_add(other.sent);
        self.network_total = self.network_total.saturating_add(other.network_total);
        self.received = self.received.saturating_add(other.received);
        self.traffic_by_cost.metered = self
            .traffic_by_cost
            .metered
            .saturating_add(other.traffic_by_cost.metered);
        self.traffic_by_cost.unmetered = self
            .traffic_by_cost
            .unmetered
            .saturating_add(other.traffic_by_cost.unmetered);
        self.tile_bytes = self.tile_bytes.saturating_add(other.tile_bytes);
    }

    pub fn finish(self, key: String, mhz: Option<u32>, notifications_available: bool) -> Entry {
        let frequency = mhz.filter(|&n| n != 0);
        // Convert the app's total cycles once. Taskmgr uses binary64 and truncates to 100 ns.
        let cpu = frequency
            .map(|n| (self.cycles as f64 / (f64::from(n) * 1_000_000.0) * 10_000_000.0) as u64);
        Entry {
            key: key.into(),
            name: self.name,
            local: self.local,
            cpu: cpu.unwrap_or(0),
            cpu_available: cpu.is_some(),
            sent: Some(self.sent),
            received: Some(self.received),
            metered: Some(self.traffic_by_cost.metered),
            unmetered: Some(self.traffic_by_cost.unmetered),
            tile_bytes: notifications_available.then_some(self.tile_bytes),
            system_network_total: Some(self.network_total),
            system_kind: Some(self.kind),
        }
    }
}

pub(super) fn deduct_notification_traffic(
    rows: &mut HashMap<String, Usage>,
    hosts: [CostBytes; 2],
) {
    let Some(windows) = crate::win::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Windows)
    else {
        return;
    };
    for (relative, cost) in [r"explorer.exe", r"System32\svchost.exe"]
        .into_iter()
        .zip(hosts)
    {
        let bytes = cost.metered.saturating_add(cost.unmetered);
        if bytes == 0 {
            continue;
        }
        let expected = windows.join(relative);
        let name = relative.rsplit('\\').next().unwrap();
        if let Some((_, host)) = rows.iter_mut().find(|(key, _)| {
            key.rsplit('\\')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
                && crate::win::identity::shell_identity(key)
                    .is_some_and(|s| s.eq_ignore_ascii_case(&expected.to_string_lossy()))
        }) {
            host.network_total = host.network_total.saturating_sub(bytes);
            host.received = host.received.saturating_sub(bytes);
            host.traffic_by_cost.metered =
                host.traffic_by_cost.metered.saturating_sub(cost.metered);
            host.traffic_by_cost.unmetered = host
                .traffic_by_cost
                .unmetered
                .saturating_sub(cost.unmetered);
        }
    }
}
