use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod applications;
pub use applications::Applications;

#[cfg(test)]
#[path = "../../tests/task-manager/model.rs"]
mod tests;

const MIB: u64 = 1024 * 1024;
pub const HISTORY_LENGTH: usize = 64;
pub const HISTORY_SPAN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ProcessId {
    pub pid: u32,
    pub started: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TransferCounters {
    pub bytes_in: u64,
    pub bytes_out: u64,
}

impl TransferCounters {
    pub fn delta_since(self, previous: Self) -> Option<Self> {
        Some(Self {
            bytes_in: self.bytes_in.checked_sub(previous.bytes_in)?,
            bytes_out: self.bytes_out.checked_sub(previous.bytes_out)?,
        })
    }

    pub fn total(self) -> u64 {
        self.bytes_in.saturating_add(self.bytes_out)
    }

    pub fn rate_since(self, previous: Self, elapsed: Duration) -> Option<u64> {
        if elapsed.is_zero() {
            return None;
        }
        let bytes = self.delta_since(previous)?.total();
        Some((bytes as f64 / elapsed.as_secs_f64()) as u64)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    App,
    #[default]
    Background,
    System,
}

impl Group {
    pub const ALL: [Self; 3] = [Self::App, Self::Background, Self::System];

    pub fn title(self) -> &'static str {
        match self {
            Self::App => "应用",
            Self::Background => "后台进程",
            Self::System => "Windows 进程",
        }
    }
}

#[derive(Clone, Default)]
pub struct Process {
    pub id: ProcessId,
    pub name: Arc<str>,
    pub display_name: Option<Arc<str>>,
    pub publisher: Option<Arc<str>>,
    pub desktop_shell: bool,
    pub group: Group,
    pub window: isize,
    pub hung: bool,
    pub efficient: Option<bool>,
    pub suspended: Option<bool>,
    pub cpu: Option<f64>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
    pub network: Option<u64>,
    pub gpu: Option<f64>,
    pub gpu_engine: Option<Arc<str>>,
    pub session: Option<u32>,
    pub parent_pid: u32,
    pub thread_count: u32,
    pub cpu_time: Option<u64>,
    pub owner: Option<Arc<str>>,
    pub priority: Option<u32>,
    pub handles: Option<u32>,
    pub commit: Option<u64>,
    pub working_set: Option<u64>,
    pub architecture: Option<&'static str>,
    pub details: ProcessDetails,
    pub application: Option<Arc<str>>,
}

impl Process {
    pub fn label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }
}

/// Additional process properties collected on the Details page.
#[derive(Clone, Default)]
pub struct ProcessDetails {
    pub command: Option<Arc<str>>,
    pub path: Option<Arc<str>>,
    pub description: Option<Arc<str>>,
    pub publisher: Option<Arc<str>>,
    pub peak_working_set: Option<u64>,
    pub working_set: Option<u64>,
    pub working_set_delta: Option<i64>,
    pub private_working_set: Option<u64>,
    pub shared_working_set: Option<u64>,
    pub shared_commit: Option<u64>,
    pub dep: Option<bool>,
    pub in_job: Option<bool>,
    pub paged_pool: Option<u64>,
    pub nonpaged_pool: Option<u64>,
    pub page_faults: Option<u64>,
    pub page_fault_delta: Option<u64>,
    pub cycles: Option<u64>,
    pub cycle_delta: Option<u64>,
    pub io: Option<ProcessIo>,
    pub gdi_objects: Option<u32>,
    pub user_objects: Option<u32>,
    pub elevated: Option<bool>,
    pub virtualization: Option<bool>,
    pub protection: Option<&'static str>,
    pub dpi_awareness: Option<&'static str>,
    pub dedicated_gpu: Option<u64>,
    pub shared_gpu: Option<u64>,
}

#[derive(Clone, Copy, Default)]
pub struct ProcessIo {
    pub reads: u64,
    pub writes: u64,
    pub other: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub other_bytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Pid,
    Status,
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Engine,
}

impl Column {
    pub const ALL: [Self; 9] = [
        Self::Name,
        Self::Pid,
        Self::Status,
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Gpu,
        Self::Engine,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "名称",
            Self::Pid => "PID",
            Self::Status => "状态",
            Self::Cpu => "CPU",
            Self::Memory => "内存",
            Self::Disk => "磁盘",
            Self::Network => "网络",
            Self::Gpu => "GPU",
            Self::Engine => "GPU 引擎",
        }
    }

    pub fn width(self) -> i32 {
        match self {
            Self::Name => 232,
            Self::Pid => 64,
            Self::Cpu => 75,
            Self::Gpu => 83,
            Self::Status => 84,
            Self::Memory | Self::Disk | Self::Network => 102,
            Self::Engine => 128,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Name,
            descending: false,
        }
    }
}

impl Sort {
    pub fn click(&mut self, column: Column) {
        if self.column == column {
            self.descending = !self.descending;
        } else {
            self.column = column;
            self.descending = !matches!(column, Column::Name | Column::Pid | Column::Engine);
        }
    }

    pub fn compare(self, left: &Process, right: &Process) -> Ordering {
        let ordering = match self.column {
            Column::Name => left
                .label()
                .bytes()
                .map(|byte| byte.to_ascii_lowercase())
                .cmp(right.label().bytes().map(|byte| byte.to_ascii_lowercase())),
            Column::Pid => left.id.pid.cmp(&right.id.pid),
            Column::Status => (left.hung, left.efficient).cmp(&(right.hung, right.efficient)),
            Column::Cpu => return self.metric(left.cpu, right.cpu, left.id, right.id),
            Column::Memory => return self.metric(left.memory, right.memory, left.id, right.id),
            Column::Disk => return self.metric(left.disk, right.disk, left.id, right.id),
            Column::Network => return self.metric(left.network, right.network, left.id, right.id),
            Column::Gpu => return self.metric(left.gpu, right.gpu, left.id, right.id),
            Column::Engine => {
                return self.metric(
                    left.gpu_engine.as_deref(),
                    right.gpu_engine.as_deref(),
                    left.id,
                    right.id,
                );
            }
        };
        self.direction(ordering)
            .then(left.id.pid.cmp(&right.id.pid))
    }

    fn direction(self, ordering: Ordering) -> Ordering {
        if self.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }

    fn metric<T: PartialOrd>(
        self,
        left: Option<T>,
        right: Option<T>,
        left_id: ProcessId,
        right_id: ProcessId,
    ) -> Ordering {
        match (left, right) {
            (Some(left), Some(right)) => {
                self.direction(left.partial_cmp(&right).unwrap_or(Ordering::Equal))
            }
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (None, None) => Ordering::Equal,
        }
        .then(left_id.pid.cmp(&right_id.pid))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Group(Group, usize),
    Process(usize),
    Application(usize),
    Child(usize),
}

#[cfg(test)]
pub fn rebuild_rows(
    rows: &mut Vec<Row>,
    processes: &[Process],
    sort: Sort,
    search: &str,
    grouped: bool,
    collapsed: &[bool; 3],
) {
    rows.clear();
    let pid = search.parse::<u32>().ok();
    let matches = |process: &Process| {
        pid == Some(process.id.pid)
            || search.is_empty()
            || process
                .name
                .as_bytes()
                .windows(search.len())
                .any(|part| part.eq_ignore_ascii_case(search.as_bytes()))
    };
    for (index, process) in processes.iter().enumerate() {
        if matches(process) {
            rows.push(Row::Process(index));
        }
    }
    rows.sort_unstable_by(|left, right| {
        let (Row::Process(left), Row::Process(right)) = (*left, *right) else {
            unreachable!("headers are inserted after sorting");
        };
        let (left, right) = (&processes[left], &processes[right]);
        if grouped {
            left.group
                .cmp(&right.group)
                .then_with(|| sort.compare(left, right))
        } else {
            sort.compare(left, right)
        }
    });
    if !grouped {
        return;
    }

    let mut start = 0;
    for group in Group::ALL {
        let count = rows[start..]
            .iter()
            .take_while(
                |row| matches!(row, Row::Process(index) if processes[*index].group == group),
            )
            .count();
        if count == 0 {
            continue;
        }
        rows.insert(start, Row::Group(group, count));
        start += 1;
        if collapsed[group as usize] && search.is_empty() {
            rows.drain(start..start + count);
        } else {
            start += count;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pressure {
    #[default]
    Normal,
    High,
    Critical,
}

#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub cache: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub installed: Option<u64>,
    pub composition: Option<MemoryComposition>,
    pub modules: Option<MemoryModules>,
}

impl Memory {
    pub fn used(self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn hardware_reserved(self) -> Option<u64> {
        self.installed?.checked_sub(self.total)
    }

    pub fn pressure(self) -> Pressure {
        let commit_available = self.commit_limit.saturating_sub(self.committed);
        let commit_critical =
            self.commit_limit != 0 && commit_available <= (self.commit_limit / 30).max(384 * MIB);
        let commit_high =
            self.commit_limit != 0 && commit_available <= (self.commit_limit / 10).max(768 * MIB);
        let physical_critical =
            self.total != 0 && self.available <= (self.total / 50).max(128 * MIB);
        let physical_high = self.total != 0 && self.available <= (self.total / 12).max(384 * MIB);
        if commit_critical || physical_critical {
            Pressure::Critical
        } else if commit_high || physical_high {
            Pressure::High
        } else {
            Pressure::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryModules {
    pub speed: Option<u32>,
    pub slots: Option<(u32, u32)>,
    pub form_factor: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryComposition {
    pub in_use: u64,
    pub modified: u64,
    pub standby: u64,
    pub free: u64,
}

impl MemoryComposition {
    pub fn new(total: u64, modified: u64, standby: u64, free: u64) -> Option<Self> {
        let in_use = total
            .checked_sub(modified)?
            .checked_sub(standby)?
            .checked_sub(free)?;
        (total > 0).then_some(Self {
            in_use,
            modified,
            standby,
            free,
        })
    }

    pub fn bytes(self) -> [u64; 4] {
        [self.in_use, self.modified, self.standby, self.free]
    }
}

#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

pub fn percent(numerator: u64, denominator: u64) -> Option<f64> {
    (denominator != 0).then(|| (numerator as f64 / denominator as f64 * 100.0).min(100.0))
}

impl CpuTimes {
    pub fn delta(self, previous: Self) -> u64 {
        self.total.saturating_sub(previous.total)
    }

    pub fn utilization(self, previous: Self) -> Option<f64> {
        let total = self.delta(previous);
        let idle = self.idle.saturating_sub(previous.idle);
        percent(total.saturating_sub(idle), total)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    Npu,
}

pub struct DiskInfo {
    pub model: Option<Arc<str>>,
    pub media_type: Option<Arc<str>>,
    pub capacity: Option<u64>,
    pub formatted: Option<u64>,
    pub system: Option<bool>,
    pub pagefile: Option<bool>,
}

pub struct NetworkInfo {
    pub link_type: &'static str,
    pub name: Arc<str>,
    pub description: Arc<str>,
    pub receive_link: Option<u64>,
    pub transmit_link: Option<u64>,
    pub ipv4: Arc<str>,
    pub ipv6: Arc<str>,
    pub physical_address: Arc<str>,
}

#[derive(Clone, Copy, Default)]
pub struct CpuTopology {
    pub sockets: u32,
    pub cores: u32,
    pub caches: [Option<u64>; 3],
    pub virtualization: bool,
}

#[derive(Clone, Default)]
pub struct AcceleratorInfo {
    pub driver_date: Option<Arc<str>>,
    pub feature_level: Option<Arc<str>>,
    pub location: Option<Arc<str>>,
    pub driver_version: Option<Arc<str>>,
    pub driver_model: Option<Arc<str>>,
    pub dedicated_capacity: Option<u64>,
    pub shared_capacity: Option<u64>,
}

#[derive(Clone)]
pub struct Device {
    pub kind: DeviceKind,
    pub id: Arc<str>,
    pub title: Arc<str>,
    pub value: Option<f64>,
    pub incoming: Option<f64>,
    pub outgoing: Option<f64>,
    pub dedicated: Option<u64>,
    pub shared: Option<u64>,
    pub temperature: Option<f64>,
    pub disk: Option<Arc<DiskInfo>>,
    pub response_ms: Option<f64>,
    pub network: Option<Arc<NetworkInfo>>,
    pub engines: Vec<(Arc<str>, f64)>,
    pub accelerator: Option<Arc<AcceleratorInfo>>,
}

impl Device {
    pub fn new(kind: DeviceKind, id: impl Into<Arc<str>>, title: impl Into<Arc<str>>) -> Self {
        Self {
            kind,
            id: id.into(),
            title: title.into(),
            value: None,
            incoming: None,
            outgoing: None,
            dedicated: None,
            shared: None,
            temperature: None,
            disk: None,
            response_ms: None,
            network: None,
            engines: Vec::new(),
            accelerator: None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Point {
    pub time: Instant,
    pub value: f64,
}

pub struct History {
    points: [Option<Point>; HISTORY_LENGTH],
    next: usize,
    bucket: Option<Instant>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            points: [None; HISTORY_LENGTH],
            next: 0,
            bucket: None,
        }
    }
}

impl History {
    pub fn push(&mut self, time: Instant, value: f64) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        let point = Some(Point { time, value });
        if self
            .bucket
            .is_some_and(|bucket| time.saturating_duration_since(bucket) < Duration::from_secs(1))
        {
            let last = (self.next + self.points.len() - 1) % self.points.len();
            self.points[last] = point;
            return;
        }
        self.bucket = Some(time);
        self.points[self.next] = point;
        self.next = (self.next + 1) % self.points.len();
    }

    pub fn recent(&self, now: Instant) -> impl Iterator<Item = Point> + '_ {
        self.points[self.next..]
            .iter()
            .chain(&self.points[..self.next])
            .filter_map(|point| *point)
            .filter(move |point| now.saturating_duration_since(point.time) <= HISTORY_SPAN)
    }
}
