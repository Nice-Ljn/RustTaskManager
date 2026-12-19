use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FILETIME, HWND, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::counters::{Counters, Samples};
use crate::io_trace::{Bytes, Trace};
use crate::model::{
    CpuTimes, CpuTopology, Device, DeviceKind, Group, Memory, MemoryModules, Pressure, Process,
    ProcessDetails, ProcessId, TransferCounters, percent,
};
use crate::panels::{Page, PanelData, history, preferences::Preferences, services, sessions};
use crate::process_disk::{self, ActivityHistory, ActivitySource, DiskQuery, ProcessShares};
use crate::process_network::NetworkQuery;
use crate::win::{QuerySystem, from_wide, owned, system_information_query, ticks};

pub const SNAPSHOT_READY: u32 = WM_APP + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Rate {
    Fast,
    #[default]
    Normal,
    Low,
    Paused,
}

impl Rate {
    pub const ALL: [Self; 4] = [Self::Fast, Self::Normal, Self::Low, Self::Paused];

    pub(crate) fn interval(self) -> Duration {
        Duration::from_millis(match self {
            Self::Fast => 500,
            Self::Normal | Self::Paused => 1000,
            Self::Low => 4000,
        })
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub disk_busy: Option<f64>,
    pub network_busy: Option<f64>,
    pub network_capacity_bps: Option<u64>,
    pub time: Option<Instant>,
    pub memory: Memory,
    pub pressure: Pressure,
    pub interval: Duration,
    pub processes: Vec<Process>,
    pub devices: Vec<Device>,
    pub logical_cpus: Vec<f64>,
    pub numa: Vec<(u32, f64)>,
    pub numa_kernel: Vec<(u32, f64)>,
    pub logical_kernel: Vec<Option<f64>>,
    pub cpu_name: Arc<str>,
    pub cpu_mhz: Option<u32>,
    pub cpu_base_mhz: Option<u32>,
    pub process_count: u32,
    pub thread_count: usize,
    pub handle_count: u32,
    pub logical_count: u32,
    pub cpu_topology: Option<CpuTopology>,
    pub firmware_post_ms: Option<u32>,
    pub startup_running: Vec<Option<bool>>,
    pub uptime: Duration,
    pub io_error: Option<i32>,
    pub disk_via_process_counters: bool,
    pub network_via_process_counters: bool,
    pub process_error: bool,
    pub panel: PanelData,
    pub local_history: Option<LocalHistory>,
}

#[derive(Default)]
pub struct LocalHistory {
    pub all: bool,
    pub revision: u64,
    pub data: Arc<history::Summary>,
}

#[derive(Default)]
struct Exchange {
    pending: Option<Snapshot>,
    spare: Option<Snapshot>,
}

#[derive(Default)]
struct Control {
    targets: Arc<[ProcessId]>,
    rate: Rate,
    page: Page,
    all_history: bool,
    full_account_name: bool,
    local_history: bool,
    clear_history: bool,
    local_history_revision: u64,
    refresh: bool,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    messages: Mutex<Exchange>,
    control: Mutex<Control>,
    wake: Condvar,
}

pub struct Sampler {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub fn start(window: HWND, page: Page, preferences: Preferences) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                page,
                rate: preferences.rate,
                all_history: preferences.all_history,
                local_history: preferences.local_history,
                full_account_name: preferences.full_account_name,
                refresh: true,
                ..Control::default()
            }),
            ..Shared::default()
        });
        let worker = shared.clone();
        let window = window as isize;
        let thread = thread::Builder::new()
            .name("task-manager-sampler".into())
            .stack_size(384 * 1024)
            .spawn(move || work(&worker, window as HWND))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        self.shared.messages.lock().unwrap().pending.take()
    }

    pub fn recycle(&self, snapshot: Snapshot) {
        self.shared.messages.lock().unwrap().spare = Some(snapshot);
    }

    pub fn change_rate(&self, rate: Rate) {
        let mut control = self.shared.control.lock().unwrap();
        control.rate = rate;
        control.refresh = rate != Rate::Paused;
        self.shared.wake.notify_one();
    }

    pub fn refresh(&self) {
        let mut control = self.shared.control.lock().unwrap();
        control.refresh = true;
        self.shared.wake.notify_one();
    }

    pub fn select_page(&self, page: Page) {
        self.select_targets(page, Vec::new());
    }

    pub fn select_targets(&self, page: Page, targets: Vec<ProcessId>) {
        let mut control = self.shared.control.lock().unwrap();
        if control.page != page || control.targets.as_ref() != targets {
            control.refresh |= !targets.is_empty() || !control.targets.is_empty();
            control.targets = targets.into();
            control.page = page;
            control.refresh |= page.uses_table();
            self.shared.wake.notify_one();
        }
    }

    pub fn set_history_scope(&self, all: bool) {
        let mut control = self.shared.control.lock().unwrap();
        control.all_history = all;
        control.refresh |= control.page == Page::History;
        self.shared.wake.notify_one();
    }

    pub fn set_full_account_name(&self, full: bool) {
        let mut control = self.shared.control.lock().unwrap();
        control.full_account_name = full;
        control.refresh |= control.page == Page::Users;
        self.shared.wake.notify_one();
    }

    pub fn clear_history(&self) {
        let mut control = self.shared.control.lock().unwrap();
        control.clear_history = true;
        control.local_history_revision = control.local_history_revision.wrapping_add(1);
        control.refresh = true;
        self.shared.wake.notify_one();
    }

    pub fn local_history_revision(&self) -> u64 {
        self.shared.control.lock().unwrap().local_history_revision
    }

    pub fn set_history_source(&self, local: bool) {
        let mut control = self.shared.control.lock().unwrap();
        control.local_history = local;
        control.refresh = true;
        self.shared.wake.notify_one();
    }

    pub fn stop(&self) {
        self.shared.control.lock().unwrap().stopped = true;
        self.shared.wake.notify_one();
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(shared: &Shared, window: HWND) {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _apartment = Apartment(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
    // Keep periodic counter work below the window's input and painting thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let mut collector = Collector::new();
    let mut snapshot = Snapshot::default();
    let mut due = Instant::now();
    loop {
        let mut control = shared.control.lock().unwrap();
        loop {
            if control.stopped {
                return;
            }
            if control.refresh || (control.rate != Rate::Paused && Instant::now() >= due) {
                break;
            }
            control = if control.rate == Rate::Paused {
                shared.wake.wait(control).unwrap()
            } else {
                let timeout = due.saturating_duration_since(Instant::now());
                shared.wake.wait_timeout(control, timeout).unwrap().0
            };
        }
        let rate = control.rate;
        let page = control.page;
        let targets = control.targets.clone();
        let all_history = control.all_history;
        collector.full_account_name = control.full_account_name;
        let local_history = control.local_history && (!window.is_null() || page == Page::History);
        let history_revision = control.local_history_revision;
        let clear_history = std::mem::take(&mut control.clear_history);
        control.refresh = false;
        drop(control);

        let history_handoff = collector.history.tick(Instant::now());
        if clear_history {
            collector.history.clear();
        }
        collector.collect(
            &mut snapshot,
            rate,
            page,
            &targets,
            all_history,
            clear_history || history_handoff,
        );
        if local_history {
            let local = snapshot
                .local_history
                .get_or_insert_with(LocalHistory::default);
            local.all = all_history;
            local.revision = history_revision;
            collector
                .history
                .summarize(Arc::make_mut(&mut local.data), all_history);
        } else {
            snapshot.local_history = None;
        }
        due = snapshot.time.unwrap_or_else(Instant::now) + snapshot.interval;
        // Limit work even if a counter provider took longer than the refresh interval.
        due = due.max(Instant::now() + Duration::from_millis(200));
        let mut exchange = shared.messages.lock().unwrap();
        let replaced = exchange.pending.replace(snapshot);
        if !window.is_null()
            && replaced.is_none()
            && unsafe { PostMessageW(window, SNAPSHOT_READY, 0, 0) } == 0
        {
            return;
        }
        snapshot = replaced
            .or_else(|| exchange.spare.take())
            .unwrap_or_default();
    }
}

struct Known {
    id: ProcessId,
    name: Arc<str>,
    cpu: Option<u64>,
    disk: Option<(TransferCounters, Instant)>,
    disk_shares: ProcessShares,
    network: Option<(TransferCounters, Instant)>,
    generation: u64,
    session: Option<u32>,
    history_key: Option<Arc<str>>,
    presentation: Option<Presentation>,
    windows_component: Option<bool>,
    detail_owner: Option<Option<Arc<str>>>,
    detail_info: Option<ProcessDetails>,
}

struct Presentation {
    window: isize,
    other_windows: Vec<isize>,
    shared_app_windows: bool,
    read: Instant,
    identity: Option<Arc<str>>,
    name: Option<Arc<str>>,
    publisher: Option<Arc<str>>,
    command: Option<Arc<str>>,
    image: Option<Arc<str>>,
    isolation: Option<crate::model::Isolation>,
}

struct Collector {
    host_names: services::HostNames,
    components: components::Classifier,
    counters: Counters,
    samples: Samples,
    trace: Result<Trace, i32>,
    disk_query: Option<DiskQuery>,
    network_query: Option<NetworkQuery>,
    bytes: Bytes,
    disk_weights: Vec<Option<u64>>,
    disk_activity: ActivityHistory,
    last_system: Option<CpuTimes>,
    last_time: Option<Instant>,
    generation: u64,
    known: HashMap<u32, Known>,
    windows: AppWindows,
    cpu_name: Arc<str>,
    powers: Vec<PROCESSOR_POWER_INFORMATION>,
    logical_count: u32,
    cpu_topology: Option<CpuTopology>,
    installed_memory: Option<u64>,
    memory_modules: Option<MemoryModules>,
    memory_query: Option<QuerySystem>,
    history: history::History,
    full_account_name: bool,
    own_session: Option<u32>,
    services: services::Catalog,
}

#[derive(Clone, Copy)]
struct ProcessSample<'a> {
    targets: &'a [ProcessId],
    shell_pid: u32,
    cpu_delta: Option<u64>,
    io_elapsed: Option<Duration>,
    disk_snapshot: bool,
    enterprise_protected: bool,
    network: Option<NetworkQuery>,
    page: Page,
    all_history: bool,
    track_history: bool,
}

impl Collector {
    fn new() -> Self {
        let logical_count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        Self {
            host_names: services::HostNames::default(),
            components: components::Classifier::new(),
            counters: Counters::open(),
            samples: Samples::default(),
            trace: Trace::start().map_err(|error| error.raw_os_error().unwrap_or(1)),
            disk_query: DiskQuery::load(),
            network_query: NetworkQuery::load(),
            bytes: Bytes::default(),
            disk_weights: Vec::new(),
            disk_activity: ActivityHistory::default(),
            last_system: None,
            last_time: None,
            generation: 0,
            known: HashMap::new(),
            windows: AppWindows::default(),
            cpu_name: cpu_name(),
            powers: vec![PROCESSOR_POWER_INFORMATION::default(); logical_count.min(1024) as usize],
            logical_count,
            cpu_topology: hardware::cpu_topology(),
            installed_memory: hardware::installed_memory(),
            memory_modules: hardware::memory_modules(),
            memory_query: system_information_query(),
            history: history::History::open(),
            full_account_name: false,
            own_session: session_id(std::process::id()),
            services: services::Catalog::default(),
        }
    }

    fn collect(
        &mut self,
        snapshot: &mut Snapshot,
        rate: Rate,
        page: Page,
        targets: &[ProcessId],
        all_history: bool,
        skip_history: bool,
    ) {
        let now = Instant::now();
        let elapsed = self
            .last_time
            .map(|previous| now.saturating_duration_since(previous));
        self.last_time = Some(now);
        snapshot.time = Some(now);
        snapshot.uptime = Duration::from_millis(unsafe { GetTickCount64() });
        snapshot.logical_count = self.logical_count;
        snapshot.cpu_topology = self.cpu_topology;
        snapshot.cpu_name = self.cpu_name.clone();
        (snapshot.cpu_mhz, snapshot.cpu_base_mhz) = cpu_speed(&mut self.powers);

        let mut performance = PERFORMANCE_INFORMATION::default();
        let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
        if unsafe { GetPerformanceInfo(&mut performance, size) } != 0 {
            let pages = |count: usize| (count as u64).saturating_mul(performance.PageSize as u64);
            let total = pages(performance.PhysicalTotal);
            snapshot.memory = Memory {
                total,
                compressed: self.memory_query.and_then(hardware::compressed_memory),
                available: pages(performance.PhysicalAvailable),
                committed: pages(performance.CommitTotal),
                commit_limit: pages(performance.CommitLimit),
                cache: pages(performance.SystemCache),
                paged_pool: pages(performance.KernelPaged),
                nonpaged_pool: pages(performance.KernelNonpaged),
                installed: self.installed_memory,
                modules: self.memory_modules,
                composition: self.memory_query.and_then(|query| {
                    hardware::memory_composition(query, total, performance.PageSize)
                }),
            };
            snapshot.process_count = performance.ProcessCount;
            snapshot.thread_count = performance.ThreadCount as usize;
            snapshot.handle_count = performance.HandleCount;
        }
        snapshot.pressure = snapshot.memory.pressure();
        snapshot.interval = rate.interval();
        self.generation = self.generation.wrapping_add(1);

        let system = system_times();
        let cpu_pair = system.zip(self.last_system);
        self.last_system = system;
        let total_cpu_delta = if self.logical_count <= 64 {
            cpu_pair.map(|(current, previous)| current.delta(previous))
        } else {
            elapsed.map(|span| {
                (span.as_secs_f64() * f64::from(self.logical_count) * 10_000_000.0) as u64
            })
        };

        snapshot.devices.clear();
        let mut cpu = Device::new(DeviceKind::Cpu, "cpu", "CPU");
        cpu.value = cpu_pair.and_then(|(current, previous)| current.utilization(previous));
        let mut memory = Device::new(DeviceKind::Memory, "memory", crate::i18n::text("内存"));
        memory.value = percent(snapshot.memory.used(), snapshot.memory.total);
        snapshot.devices.extend([cpu, memory]);
        self.counters
            .collect(&mut snapshot.devices, &mut self.samples, now);
        snapshot.network_busy = self.samples.network_busy;
        snapshot.network_capacity_bps = self.samples.network_capacity_bps;
        snapshot.numa.clone_from(&self.samples.numa);
        snapshot.numa_kernel.clone_from(&self.samples.numa_kernel);
        snapshot.logical_cpus.clear();
        snapshot
            .logical_cpus
            .extend(self.samples.logical_cpus.iter().map(|(_, value)| *value));
        snapshot.logical_kernel.clear();
        snapshot
            .logical_kernel
            .extend(self.samples.logical_cpus.iter().map(|(ordinal, _)| {
                self.samples
                    .logical_kernel
                    .binary_search_by_key(ordinal, |(ordinal, _)| *ordinal)
                    .ok()
                    .map(|index| self.samples.logical_kernel[index].1)
            }));
        if self.logical_count > 64 && !snapshot.logical_cpus.is_empty() {
            snapshot.devices[0].value = Some(
                snapshot.logical_cpus.iter().sum::<f64>() / snapshot.logical_cpus.len() as f64,
            );
        }

        let io_elapsed = match &self.trace {
            Ok(trace) if trace.sample(&mut self.bytes) => {
                snapshot.io_error = None;
                elapsed.filter(|span| !span.is_zero())
            }
            Ok(_) => {
                snapshot.io_error = Some(1);
                None
            }
            Err(error) => {
                snapshot.io_error = Some(*error);
                None
            }
        };
        let process_snapshot = self.disk_query.as_mut().is_some_and(DiskQuery::capture);
        snapshot.disk_via_process_counters = snapshot.io_error.is_some() && process_snapshot;
        let network_query = if snapshot.io_error.is_some() {
            self.network_query
        } else {
            None
        };
        snapshot.network_via_process_counters = network_query.is_some();
        let sample = ProcessSample {
            targets,
            shell_pid: crate::actions::desktop_shell_pid(),
            cpu_delta: total_cpu_delta,
            io_elapsed,
            disk_snapshot: process_snapshot,
            enterprise_protected: (page == Page::Details || !targets.is_empty())
                && enterprise::protection_enabled(),
            network: network_query,
            page,
            all_history,
            track_history: !skip_history && self.history.can_collect(),
        };
        let processes = self.processes(&mut snapshot.processes, sample);
        snapshot.process_error = processes.is_err();
        snapshot.disk_busy = processes.ok().flatten().or(self.samples.disk_busy);
        if page == Page::Details && !snapshot.process_error {
            let idle_percent = snapshot
                .devices
                .first()
                .and_then(|cpu| cpu.value)
                .map(|busy| (100.0 - busy).clamp(0.0, 100.0));
            snapshot.processes.push(Process {
                name: "System Idle Process".into(),
                display_name: Some(crate::i18n::text("系统空闲进程").into()),
                group: Group::System,
                cpu: idle_percent,
                details: ProcessDetails {
                    description: Some(crate::i18n::text("系统空闲进程").into()),
                    cycle_percent: self
                        .disk_query
                        .as_ref()
                        .and_then(|q| q.cycle_percent(ProcessId::default(), self.logical_count)),
                    cpu_utility: self.disk_query.as_ref().and_then(|q| {
                        q.utility(
                            ProcessId::default(),
                            self.samples.cpu_utility,
                            self.samples.interrupt_ticks,
                        )
                    }),
                    ..Default::default()
                },
                cpu_time: (self.logical_count <= 64)
                    .then(|| self.last_system.map(|t| t.idle))
                    .flatten(),
                thread_count: self.logical_count,
                session: Some(0),
                ..Default::default()
            });
        }
        self.collect_panel(snapshot, page);
    }

    fn collect_panel(&mut self, snapshot: &mut Snapshot, page: Page) {
        let result = match page {
            Page::Users => {
                if snapshot.process_error {
                    sessions::enumerate(&[], self.full_account_name).map(PanelData::Users)
                } else {
                    sessions::enumerate(&snapshot.processes, self.full_account_name)
                        .map(PanelData::Users)
                }
            }
            Page::Services => self.services.enumerate().map(PanelData::Services),
            _ => Ok(PanelData::None),
        };
        snapshot.panel = result.unwrap_or_else(|error| {
            PanelData::Unavailable(page, error.raw_os_error().unwrap_or(1))
        });
    }

    fn processes(
        &mut self,
        rows: &mut Vec<Process>,
        sample: ProcessSample<'_>,
    ) -> io::Result<Option<f64>> {
        self.host_names.refresh();
        let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
        let handle = snapshot.as_raw_handle();
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(handle, &mut entry) } == 0 {
            return Err(io::Error::last_os_error());
        }

        self.windows.begin();
        unsafe {
            EnumWindows(
                Some(app_window),
                (&mut self.windows as *mut AppWindows) as LPARAM,
            )
        };
        rows.clear();
        self.disk_weights.clear();
        loop {
            if entry.th32ProcessID != 0 {
                let (row, weight) = self.process(&entry, sample);
                rows.push(row);
                self.disk_weights.push(weight);
            }
            if unsafe { Process32NextW(handle, &mut entry) } == 0 {
                break;
            }
        }
        let source = if sample.disk_snapshot {
            Some(ActivitySource::ProcessCounters {
                system_extra: self.samples.system_disk_extra,
            })
        } else {
            sample.io_elapsed.map(|_| ActivitySource::Trace {
                all_bytes: self.bytes.total_disk_bytes,
            })
        };
        let activity =
            self.disk_activity
                .record(self.samples.disk_busy, &self.disk_weights, source);
        let power_scale = crate::model::power::Scale {
            processors: self.logical_count,
            uptime_ticks: self.memory_query.and_then(boot_elapsed_ticks),
        };
        for (row, &weight) in rows.iter_mut().zip(&self.disk_weights) {
            let known = self.known.get_mut(&row.id.pid).expect("enumerated process");
            row.disk_activity = activity
                .as_ref()
                .and_then(|sample| sample.percent(&mut known.disk_shares, row.id.pid, weight));
            row.power_scale = power_scale;
            (row.power, row.power_trend) = power_scale.calculate(row);
        }
        self.known
            .retain(|_, value| value.generation == self.generation);
        Ok(activity.map(|sample| sample.mean_busy))
    }

    fn process(
        &mut self,
        entry: &PROCESSENTRY32W,
        sample: ProcessSample<'_>,
    ) -> (Process, Option<u64>) {
        let pid = entry.th32ProcessID;
        let access =
            if sample.page == Page::Details || sample.targets.iter().any(|id| id.pid == pid) {
                PROCESS_QUERY_INFORMATION
            } else {
                PROCESS_QUERY_LIMITED_INFORMATION
            };
        let handle = owned(unsafe { OpenProcess(access, 0, pid) })
            .or_else(|_| owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }))
            .ok();
        let (started, ticks, efficient) = handle.as_ref().map_or((0, None, None), |handle| {
            let handle = handle.as_raw_handle();
            let mut start = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let (start, cpu) = if unsafe {
                GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user)
            } != 0
            {
                (
                    ticks(start),
                    Some(ticks(kernel).saturating_add(ticks(user))),
                )
            } else {
                (0, None)
            };
            let mut power = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ..Default::default()
            };
            let efficient = unsafe {
                GetProcessInformation(
                    handle,
                    ProcessPowerThrottling,
                    (&mut power as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
                    size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                )
            } != 0;
            (
                start,
                cpu,
                efficient
                    .then_some(power.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0),
            )
        });

        let id = if started == 0 {
            self.disk_query
                .as_ref()
                .and_then(|q| q.identity(pid))
                .unwrap_or(ProcessId { pid, started })
        } else {
            ProcessId { pid, started }
        };
        let ticks = self
            .disk_query
            .as_ref()
            .and_then(|q| q.cpu_ticks(id))
            .or(ticks);
        let started = id.started;
        let known = self.known.entry(pid).or_insert_with(|| identify(entry, id));
        if known.id != id {
            *known = identify(entry, id);
        }
        let disk_sample = self.disk_query.as_ref().and_then(|query| query.sample(id));
        let pair = std::mem::replace(&mut known.disk, disk_sample).zip(disk_sample);
        let disk = pair.and_then(|((before, then), (after, now))| {
            after.rate_since(before, now.saturating_duration_since(then))
        });
        let consecutive = started != 0
            && known.generation != 0
            && known.generation.wrapping_add(1) == self.generation;
        let weight = if !consecutive {
            None
        } else if sample.disk_snapshot {
            pair.and_then(|((before, then), (after, now))| {
                process_disk::activity_bytes(before, after, now.saturating_duration_since(then))
            })
        } else {
            sample
                .io_elapsed
                .map(|_| self.bytes.disk.get(&pid).copied().unwrap_or_default())
        };
        let network_sample = if started != 0 {
            sample
                .network
                .zip(handle.as_ref())
                .and_then(|(query, handle)| query.read(handle.as_raw_handle()))
                .map(|bytes| (bytes, Instant::now()))
        } else {
            None
        };
        let net_delta = network_sample
            .zip(known.network)
            .and_then(|((current, _), (previous, _))| current.delta_since(previous));
        let network = record_transfer_rate(&mut known.network, network_sample);
        let cpu_used = ticks
            .zip(known.cpu)
            .and_then(|(current, previous)| current.checked_sub(previous));
        let cpu = cpu_used
            .zip(sample.cpu_delta)
            .and_then(|(used, total)| percent(used, total));
        let traced_network = sample
            .io_elapsed
            .map(|_| self.bytes.network.get(&pid).copied().unwrap_or_default());
        let local = self.own_session.is_some() && known.session == self.own_session;
        if let Some(handle) = &handle {
            known.history_key.get_or_insert_with(|| {
                history::identity(handle.as_raw_handle()).unwrap_or_default()
            });
        }
        if sample.track_history && started != 0 && (local || sample.all_history) {
            // ETW entries are keyed by PID, so attribute them only after the process identity is stable.
            let traffic = net_delta.or_else(|| known.cpu.and(traced_network));
            let used = cpu_used.unwrap_or(0);
            if (used > 0 || traffic.is_some_and(|traffic| traffic.total() > 0))
                && let Some(handle) = &handle
            {
                let key = known.history_key.get_or_insert_with(|| {
                    history::identity(handle.as_raw_handle()).unwrap_or_default()
                });
                if !key.is_empty() {
                    self.history
                        .record(key.clone(), &known.name, local, used, traffic);
                }
            }
        }
        known.cpu = ticks;
        known.generation = self.generation;
        let window = self.windows.current.get(&pid).copied().unwrap_or_default();
        let mut windows = self.windows.titles.remove(&pid).unwrap_or_default();
        let mut other_windows: Vec<_> = windows
            .iter()
            .map(|(hwnd, _)| *hwnd)
            .filter(|&hwnd| hwnd != window)
            .collect();
        other_windows.sort_unstable();
        windows.retain(|(_, title)| !title.is_empty());
        let desktop_shell =
            pid != 0 && pid == sample.shell_pid && known.name.eq_ignore_ascii_case("explorer.exe");
        if known.presentation.as_ref().is_none_or(|p| {
            p.window != window
                || p.other_windows != other_windows
                || (window != 0 && p.read.elapsed() >= Duration::from_secs(60))
        }) {
            let (identity, shared_app_windows) = crate::win::app_window::identity(
                pid,
                std::iter::once(window).chain(other_windows.iter().copied()),
                known.history_key.as_ref(),
            );
            let image = handle
                .as_ref()
                .and_then(|h| details::image_path(h.as_raw_handle()));
            let publisher = image.as_deref().and_then(|path| {
                crate::win::version_string(std::path::Path::new(path), "CompanyName")
            });
            let command = handle
                .as_ref()
                .and_then(|h| details::command_line(h.as_raw_handle()));
            let name = identity
                .as_deref()
                .filter(|id| !id.contains(['\\', '/']))
                .and_then(crate::win::identity::app_name)
                .or_else(|| {
                    let path = image
                        .as_deref()
                        .filter(|p| std::path::Path::new(p).is_absolute())?;
                    crate::win::version_string(std::path::Path::new(path), "FileDescription")
                });
            known.presentation = Some(Presentation {
                window,
                other_windows,
                shared_app_windows,
                read: Instant::now(),
                identity,
                name,
                publisher,
                command,
                image,
                isolation: handle
                    .as_ref()
                    .and_then(|h| isolation::read(h.as_raw_handle())),
            });
        }
        let presentation = known.presentation.as_ref().unwrap();
        let group = if window != 0 {
            Group::App
        } else if desktop_shell
            || *known.windows_component.get_or_insert_with(|| {
                self.components.is_system_component(
                    entry,
                    known.session,
                    known.history_key.as_deref(),
                )
            })
        {
            Group::System
        } else {
            Group::Background
        };
        let rate = |bytes: &HashMap<u32, u64>| {
            sample.io_elapsed.map(|span| {
                (bytes.get(&pid).copied().unwrap_or_default() as f64 / span.as_secs_f64()) as u64
            })
        };
        let gpu = self.samples.gpu_utilization.get(&pid);
        let detailed = needs_details(sample.page, sample.targets, id);
        let working_sets = if matches!(sample.page, Page::Details | Page::Processes) {
            self.disk_query.as_ref().and_then(|q| q.working_sets(id))
        } else {
            None
        };
        let mut details = if detailed {
            handle
                .as_ref()
                .map(|handle| {
                    let handle = handle.as_raw_handle();
                    let owner = known
                        .detail_owner
                        .get_or_insert_with(|| details::owner(handle))
                        .clone();
                    let mut metrics = details::read(handle, owner);
                    if let Some((working, _)) = working_sets {
                        metrics.extended.working_set = Some(working);
                    }
                    let previous = known.detail_info.get_or_insert_with(|| {
                        let path = details::image_path(handle);
                        let description = path.as_deref().and_then(|path| {
                            crate::win::version_string(
                                std::path::Path::new(path),
                                "FileDescription",
                            )
                        });
                        let publisher = path.as_deref().and_then(|path| {
                            crate::win::version_string(std::path::Path::new(path), "CompanyName")
                        });
                        ProcessDetails {
                            path,
                            command: details::command_line(handle),
                            os_context: details::os_context(handle),
                            description,
                            publisher,
                            ..ProcessDetails::default()
                        }
                    });
                    let current = &mut metrics.extended;
                    current.dedicated_gpu = self.samples.gpu_memory[0].get(&pid).copied();
                    current.shared_gpu = self.samples.gpu_memory[1].get(&pid).copied();
                    current.os_context = previous.os_context;
                    current.path = previous.path.clone();
                    current.command = previous.command.clone();
                    current.description = previous.description.clone();
                    current.publisher = previous.publisher.clone();
                    current.working_set_delta =
                        details::working_set_delta(current.working_set, previous.working_set);
                    current.page_fault_delta = current
                        .page_faults
                        .zip(previous.page_faults)
                        .and_then(|(current, previous)| current.checked_sub(previous));
                    current.cycle_delta = current
                        .cycles
                        .zip(previous.cycles)
                        .and_then(|(current, previous)| current.checked_sub(previous));
                    *previous = current.clone();
                    metrics
                })
                .unwrap_or_default()
        } else {
            known.detail_info = None;
            known.detail_owner = None;
            details::Metrics::default()
        };
        if detailed {
            details.extended.enterprise = enterprise::context(pid, sample.enterprise_protected);
            details.extended.job_id = self.disk_query.as_ref().and_then(|q| q.job_id(id));
            details.extended.cycle_percent = self
                .disk_query
                .as_ref()
                .and_then(|q| q.cycle_percent(id, self.logical_count));
            details.extended.dedicated_npu = self.samples.npu_memory[0].get(&pid).copied();
            details.extended.shared_npu = self.samples.npu_memory[1].get(&pid).copied();
            details.extended.cpu_utility = self.disk_query.as_ref().and_then(|q| {
                q.utility(id, self.samples.cpu_utility, self.samples.interrupt_ticks)
            });
        }
        if let Some((working, private)) = working_sets {
            details.working_set = Some(working);
            details.extended.private_working_set = Some(private);
            details.extended.shared_working_set = working.checked_sub(private);
        }
        let suspended = self
            .disk_query
            .as_ref()
            .and_then(|query| query.suspended(id));
        let memory = if matches!(sample.page, Page::Details | Page::Processes)
            && suspended == Some(true)
            && handle
                .as_ref()
                .is_some_and(|h| details::immersive(h.as_raw_handle()))
        {
            Some(0)
        } else {
            working_sets
                .map(|(_, private)| private)
                .or_else(|| self.samples.private_working_sets.get(&pid).copied())
        };
        (
            Process {
                id,
                name: known.name.clone(),
                display_name: if group == Group::System
                    && known.name.eq_ignore_ascii_case("svchost.exe")
                {
                    self.host_names
                        .label(id, presentation.command.as_deref())
                        .or_else(|| presentation.name.clone())
                } else {
                    presentation.name.clone()
                },
                publisher: presentation.publisher.clone(),
                command: presentation.command.clone(),
                image: presentation.image.clone(),
                isolation: presentation.isolation,
                services: if group == Group::System
                    && known.name.eq_ignore_ascii_case("svchost.exe")
                {
                    self.host_names.members(id).cloned().unwrap_or_default()
                } else {
                    Arc::default()
                },
                npu: self
                    .samples
                    .npu_supported
                    .then(|| self.samples.npu_utilization.get(&pid).map_or(0.0, |v| v.0)),
                npu_engine: self.samples.npu_utilization.get(&pid).map(|v| v.1.clone()),
                power_scale: Default::default(),
                power: None,
                power_trend: None,
                desktop_shell,
                group,
                window,
                windows,
                shared_app_windows: presentation.shared_app_windows,
                cpu,
                efficient,
                suspended,
                hung: suspended != Some(true)
                    && window != 0
                    && unsafe { IsHungAppWindow(window as HWND) } != 0,
                memory,
                disk: rate(&self.bytes.disk).or(disk),
                disk_activity: None,
                network: traced_network
                    .zip(sample.io_elapsed)
                    .map(|(bytes, span)| (bytes.total() as f64 / span.as_secs_f64()) as u64)
                    .or(network),
                gpu: self
                    .samples
                    .gpu_supported
                    .then(|| gpu.map_or(0.0, |current| current.0)),
                gpu_engine: gpu.map(|current| current.1.clone()),
                session: known.session,
                parent_pid: entry.th32ParentProcessID,
                thread_count: entry.cntThreads,
                cpu_time: ticks,
                owner: details.owner,
                handles: details.handles,
                priority: details.priority,
                commit: details.commit,
                working_set: details.working_set,
                architecture: details.architecture,
                details: details.extended,
                application: presentation.identity.clone(),
            },
            weight,
        )
    }
}

fn needs_details(page: Page, targets: &[ProcessId], id: ProcessId) -> bool {
    page == Page::Details || (page == Page::Processes && targets.contains(&id))
}

#[cfg(test)]
#[path = "../../tests/task-manager/sampling_scope.rs"]
mod sampling_scope;

fn record_transfer_rate(
    previous: &mut Option<(TransferCounters, Instant)>,
    sample: Option<(TransferCounters, Instant)>,
) -> Option<u64> {
    let (before, then) = std::mem::replace(previous, sample)?;
    let (after, now) = sample?;
    after.rate_since(before, now.saturating_duration_since(then))
}

fn identify(entry: &PROCESSENTRY32W, id: ProcessId) -> Known {
    Known {
        id,
        name: from_wide(&entry.szExeFile).into(),
        cpu: None,
        disk: None,
        disk_shares: ProcessShares::default(),
        network: None,
        generation: 0,
        session: session_id(id.pid),
        history_key: None,
        presentation: None,
        windows_component: None,
        detail_owner: None,
        detail_info: None,
    }
}

fn session_id(pid: u32) -> Option<u32> {
    let mut session = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

fn system_times() -> Option<CpuTimes> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    (unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0).then(|| CpuTimes {
        total: ticks(kernel).saturating_add(ticks(user)),
        idle: ticks(idle),
    })
}

#[derive(Default)]
struct AppWindows {
    previous: HashMap<u32, isize>,
    current: HashMap<u32, isize>,
    titles: HashMap<u32, Vec<(isize, String)>>,
}

impl AppWindows {
    fn begin(&mut self) {
        std::mem::swap(&mut self.current, &mut self.previous);
        self.current.clear();
        self.titles.clear();
    }

    fn record(&mut self, pid: u32, window: isize) {
        // Z-order changes on focus. Keep the representative only if enumerated again.
        let representative = self.current.entry(pid).or_insert(window);
        if self.previous.get(&pid) == Some(&window) {
            *representative = window;
        }
    }
}

#[cfg(test)]
#[path = "../../tests/task-manager/app_windows.rs"]
mod app_window_tests;

unsafe extern "system" fn app_window(window: HWND, context: LPARAM) -> i32 {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut cloaked = 0u32;
    if unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    } >= 0
        && cloaked != 0
    {
        return 1;
    }
    if window == unsafe { GetShellWindow() }
        || unsafe { IsWindowVisible(window) } == 0
        || !unsafe { GetWindow(window, GW_OWNER) }.is_null()
        || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW != 0
        || unsafe { GetWindowTextLengthW(window) } == 0
    {
        return 1;
    }
    let pid = crate::win::app_window::owner(window);
    if pid == 0 {
        return 1;
    }
    let windows = unsafe { &mut *(context as *mut AppWindows) };
    windows.record(pid, window as isize);
    let entries = windows.titles.entry(pid).or_default();
    // Keep all HWNDs for app-ID resolution, including windows beyond the menu's title limit.
    let title = if entries.len() < 128 {
        let mut title = [0; 512];
        let len = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) };
        String::from_utf16_lossy(&title[..len.max(0) as usize])
    } else {
        String::new()
    };
    entries.push((window as isize, title));
    1
}

fn cpu_name() -> Arc<str> {
    use windows_sys::core::w;
    let mut name = [0u16; 128];
    let mut size = (name.len() * size_of::<u16>()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            null_mut(),
            name.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result == 0 {
        from_wide(&name).trim().into()
    } else {
        Arc::from("CPU")
    }
}

pub(crate) fn max_cpu_mhz() -> Option<u32> {
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.min(1024);
    cpu_speed(&mut vec![
        PROCESSOR_POWER_INFORMATION::default();
        count as usize
    ])
    .1
}

fn boot_elapsed_ticks(query: QuerySystem) -> Option<u64> {
    // SystemTimeOfDayInformation starts with BootTime and CurrentTime.
    let mut times = [0i64; 6];
    let mut returned = 0;
    let status = unsafe {
        query(
            3,
            times.as_mut_ptr().cast(),
            size_of_val(&times) as u32,
            &mut returned,
        )
    };
    (status >= 0 && returned >= 16)
        .then(|| times[1].checked_sub(times[0])?.try_into().ok())
        .flatten()
}

fn cpu_speed(powers: &mut [PROCESSOR_POWER_INFORMATION]) -> (Option<u32>, Option<u32>) {
    if powers.is_empty() {
        return (None, None);
    }
    let result = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            null(),
            0,
            powers.as_mut_ptr().cast(),
            std::mem::size_of_val(powers) as u32,
        )
    };
    if result != 0 {
        return (None, None);
    }
    let total = powers.iter().fold((0u64, 0u32), |(current, max), speed| {
        (current + u64::from(speed.CurrentMhz), max.max(speed.MaxMhz))
    });
    (Some((total.0 / powers.len() as u64) as u32), Some(total.1))
}
mod components;
mod details;
mod enterprise;
mod isolation;
pub(crate) use details::{command_line, package_name};
mod hardware;
