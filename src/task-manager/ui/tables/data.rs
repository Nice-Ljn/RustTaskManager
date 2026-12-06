use std::cmp::Ordering;
use std::fmt;

use crate::model::Process;
use crate::panels::{Page, PanelData, history, services, sessions, startup};
use crate::sampler::Snapshot;

use super::super::processes::{Network, Percent, Size, Transfer};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Field {
    Name,
    Pid,
    Status,
    Cpu,
    CpuTime,
    PrivateMemory,
    WorkingSet,
    Commit,
    Disk,
    Network,
    Gpu,
    GpuEngine,
    Received,
    Sent,
    NetworkTotal,
    Publisher,
    StartupImpact,
    StartupCpu,
    StartupDisk,
    Metered,
    Unmetered,
    Source,
    Command,
    Session,
    Client,
    SessionId,
    Owner,
    Priority,
    Threads,
    Handles,
    ParentPid,
    Architecture,
    Description,
    ImagePath,
    PeakWorkingSet,
    PagedPool,
    NonpagedPool,
    PageFaults,
    PageFaultDelta,
    Cycles,
    CycleDelta,
    IoReads,
    IoWrites,
    IoOther,
    IoReadBytes,
    IoWriteBytes,
    IoOtherBytes,
    GdiObjects,
    UserObjects,
    Elevated,
    Virtualization,
    ServiceGroup,
    Protection,
    DpiAwareness,
    DedicatedGpu,
    SharedGpu,
    WorkingSetDelta,
    PrivateWorkingSet,
    SharedWorkingSet,
    SharedCommit,
    Dep,
    InJob,
}

impl Field {
    pub(super) fn title(self) -> &'static str {
        use Field::*;
        match self {
            Name => "名称",
            Pid => "PID",
            Status => "状态",
            Cpu => "CPU",
            CpuTime => "CPU 时间",
            PrivateMemory => "内存（专用）",
            WorkingSet => "工作集",
            Commit => "提交大小",
            Disk => "磁盘",
            Network | NetworkTotal => "网络",
            Gpu => "GPU",
            GpuEngine => "GPU 引擎",
            Received => "接收",
            Sent => "发送",
            Publisher => "发布者",
            StartupImpact => "启动影响",
            StartupCpu => "启动 CPU 时间",
            StartupDisk => "启动磁盘 I/O",
            Metered => "计量网络",
            Unmetered => "非计量网络",
            Source => "来源",
            Command => "命令行 / 路径",
            Session => "会话",
            Client => "客户端名称",
            SessionId => "会话 ID",
            Owner => "用户名",
            Priority => "优先级",
            Threads => "线程",
            Handles => "句柄",
            ParentPid => "父进程 PID",
            Architecture => "体系结构",
            Description => "描述",
            ImagePath => "映像路径名称",
            PeakWorkingSet => "峰值工作集",
            PagedPool => "分页池",
            NonpagedPool => "非分页池",
            PageFaults => "页面错误",
            PageFaultDelta => "页面错误增量",
            Cycles => "CPU 周期",
            CycleDelta => "CPU 周期增量",
            IoReads => "I/O 读取次数",
            IoWrites => "I/O 写入次数",
            IoOther => "I/O 其他次数",
            IoReadBytes => "I/O 读取字节",
            IoWriteBytes => "I/O 写入字节",
            IoOtherBytes => "I/O 其他字节",
            GdiObjects => "GDI 对象",
            UserObjects => "USER 对象",
            Elevated => "已提升",
            Virtualization => "UAC 虚拟化",
            ServiceGroup => "组",
            Protection => "进程保护",
            DpiAwareness => "DPI 感知",
            DedicatedGpu => "专用 GPU 内存",
            SharedGpu => "共享 GPU 内存",
            WorkingSetDelta => "工作集增量",
            PrivateWorkingSet => "专用工作集",
            SharedWorkingSet => "可共享工作集",
            SharedCommit => "共享提交",
            Dep => "数据执行保护",
            InJob => "作业对象",
        }
    }

    pub(super) fn width(self) -> i32 {
        use Field::*;
        match self {
            Name => 196,
            Description | Command | ImagePath => 292,
            Publisher | Owner => 174,
            Status | Source | Client | GpuEngine => 126,
            Session | PrivateMemory | WorkingSet | Commit | CpuTime | Architecture | StartupCpu
            | StartupDisk | WorkingSetDelta | PrivateWorkingSet | SharedWorkingSet
            | SharedCommit | Dep => 112,
            _ => 90,
        }
    }

    pub(super) fn numeric(self) -> bool {
        use Field::*;
        matches!(
            self,
            Pid | Cpu
                | CpuTime
                | PrivateMemory
                | WorkingSet
                | Commit
                | Disk
                | Network
                | Gpu
                | Received
                | Sent
                | NetworkTotal
                | Metered
                | Unmetered
                | StartupCpu
                | StartupDisk
                | SessionId
                | Threads
                | Handles
                | ParentPid
                | PeakWorkingSet
                | PagedPool
                | NonpagedPool
                | PageFaults
                | PageFaultDelta
                | Cycles
                | CycleDelta
                | IoReads
                | IoWrites
                | IoOther
                | IoReadBytes
                | IoWriteBytes
                | IoOtherBytes
                | GdiObjects
                | UserObjects
                | DedicatedGpu
                | SharedGpu
                | WorkingSetDelta
                | PrivateWorkingSet
                | SharedWorkingSet
                | SharedCommit
        )
    }
}

pub(super) fn columns(page: Page) -> &'static [Field] {
    use Field::*;
    match page {
        Page::History => &[
            Name,
            CpuTime,
            NetworkTotal,
            Metered,
            Unmetered,
            Received,
            Sent,
        ],
        Page::Startup => &[
            Name,
            Publisher,
            Status,
            StartupImpact,
            StartupCpu,
            StartupDisk,
            Source,
            Command,
        ],
        Page::Users => &[
            Name,
            Status,
            Cpu,
            PrivateMemory,
            Disk,
            Network,
            Session,
            SessionId,
            Client,
        ],
        Page::Details => &[Name, Pid, Status, Owner, Cpu, PrivateMemory, Architecture],
        Page::Services => &[Name, Pid, Description, Status, ServiceGroup],
        _ => &[],
    }
}

pub(super) const EXTRA_DETAILS: &[Field] = &[
    Field::CpuTime,
    Field::WorkingSet,
    Field::Commit,
    Field::Priority,
    Field::Threads,
    Field::Handles,
    Field::ParentPid,
    Field::SessionId,
    Field::Disk,
    Field::Network,
    Field::Gpu,
    Field::GpuEngine,
    Field::Command,
    Field::Description,
    Field::Publisher,
    Field::ImagePath,
    Field::PeakWorkingSet,
    Field::PagedPool,
    Field::NonpagedPool,
    Field::PageFaults,
    Field::PageFaultDelta,
    Field::Cycles,
    Field::CycleDelta,
    Field::IoReads,
    Field::IoWrites,
    Field::IoOther,
    Field::IoReadBytes,
    Field::IoWriteBytes,
    Field::IoOtherBytes,
    Field::GdiObjects,
    Field::UserObjects,
    Field::Elevated,
    Field::Virtualization,
    Field::Protection,
    Field::DpiAwareness,
    Field::DedicatedGpu,
    Field::SharedGpu,
    Field::WorkingSetDelta,
    Field::PrivateWorkingSet,
    Field::SharedWorkingSet,
    Field::SharedCommit,
    Field::Dep,
    Field::InJob,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Row {
    Item(usize),
    UserProcess(usize),
}

impl Row {
    pub(super) fn record(self, page: Page, snapshot: &Snapshot) -> Option<Record<'_>> {
        let row = match self {
            Self::UserProcess(index) if page == Page::Users => {
                Record::Process(snapshot.processes.get(index)?, true)
            }
            Self::UserProcess(_) => return None,
            Self::Item(index) => match &snapshot.panel {
                _ if page == Page::Details => {
                    Record::Process(snapshot.processes.get(index)?, false)
                }
                PanelData::History(table) if page == Page::History => {
                    Record::History(table.entries.get(index)?)
                }
                PanelData::Startup(table) if page == Page::Startup => {
                    Record::Startup(table.get(index)?)
                }
                PanelData::Users(table) if page == Page::Users => Record::User(table.get(index)?),
                PanelData::Services(table) if page == Page::Services => {
                    Record::Service(table.get(index)?)
                }
                _ => return None,
            },
        };
        Some(row)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Record<'a> {
    History(&'a history::Entry),
    Startup(&'a startup::Entry),
    User(&'a sessions::User),
    Process(&'a Process, bool),
    Service(&'a services::Service),
}

impl<'a> Record<'a> {
    pub(super) fn name(&self) -> &str {
        match self {
            Self::History(row) => &row.name,
            Self::Startup(row) => &row.name,
            Self::User(row) => &row.account,
            Self::Process(row, _) => &row.name,
            Self::Service(row) => &row.name,
        }
    }

    pub(super) fn ordinal(&self) -> (u32, u64) {
        match self {
            Self::Process(row, _) => (row.id.pid, row.id.started),
            Self::User(row) => (row.id, 0),
            Self::Service(row) => (row.pid, 0),
            _ => (0, 0),
        }
    }

    pub(super) fn matches(&self, query: &str, pid: Option<u32>) -> bool {
        if query.is_empty() {
            return true;
        }
        let contains = |text: &str| {
            text.as_bytes()
                .windows(query.len())
                .any(|part| part.eq_ignore_ascii_case(query.as_bytes()))
        };
        if contains(self.name()) {
            return true;
        }
        match self {
            Self::History(row) => contains(&row.key),
            Self::Startup(row) => {
                contains(&row.command)
                    || row.publisher.as_deref().is_some_and(contains)
                    || contains(row.status.title())
            }
            Self::User(row) => {
                Some(row.id) == pid || contains(&row.session) || contains(&row.client)
            }
            Self::Process(row, _) => {
                Some(row.id.pid) == pid
                    || row.owner.as_deref().is_some_and(contains)
                    || row.details.command.as_deref().is_some_and(contains)
                    || row.details.path.as_deref().is_some_and(contains)
                    || row.details.description.as_deref().is_some_and(contains)
                    || row.details.publisher.as_deref().is_some_and(contains)
            }
            Self::Service(row) => {
                (row.pid != 0 && Some(row.pid) == pid)
                    || contains(&row.description)
                    || contains(row.status())
                    || row.group.as_deref().is_some_and(contains)
            }
        }
    }

    pub(super) fn value(self, field: Field) -> Value<'a> {
        use Field::*;
        use Value::{Bytes, CpuTicks, Integer, Text};
        match (self, field) {
            (Self::History(row), Name) => Text(&row.name),
            (Self::History(row), CpuTime) => {
                optional(row.cpu_available.then_some(row.cpu), CpuTicks)
            }
            (Self::History(row), Metered) => optional(row.metered, Bytes),
            (Self::History(row), Unmetered) => optional(row.unmetered, Bytes),
            (Self::History(row), NetworkTotal) => optional(row.network(), Bytes),
            (Self::History(row), Received) => optional(row.received, Bytes),
            (Self::History(row), Sent) => optional(row.sent, Bytes),

            (Self::Startup(row), Name) => Text(&row.name),
            (Self::Startup(row), Publisher) => optional(row.publisher.as_deref(), Text),
            (Self::Startup(row), Status) => Text(row.status.title()),
            (Self::Startup(row), StartupImpact) => Text(row.impact_title()),
            (Self::Startup(row), StartupCpu) => {
                optional(row.impact.map(|u| u.cpu_us.saturating_mul(10)), CpuTicks)
            }
            (Self::Startup(row), StartupDisk) => optional(row.impact.map(|u| u.disk_bytes), Bytes),
            (Self::Startup(row), Source) => Text(row.source()),
            (Self::Startup(row), Command) => Text(&row.command),

            (Self::User(row), Name) => Text(&row.account),
            (Self::User(row), Status) => Text(row.status),
            (Self::User(row), Cpu) => optional(row.cpu, Value::Percent),
            (Self::User(row), PrivateMemory) => optional(row.memory, Bytes),
            (Self::User(row), Disk) => optional(row.disk, Value::Transfer),
            (Self::User(row), Network) => optional(row.network, Value::Network),
            (Self::User(row), Session) => nonempty(&row.session),
            (Self::User(row), SessionId) => Integer(row.id.into()),
            (Self::User(row), Client) => nonempty(&row.client),

            (Self::Process(row, _), Name) => Text(&row.name),
            (Self::Process(row, _), Pid) => Integer(row.id.pid.into()),
            (Self::Process(row, _), Status) if row.hung => Text("未响应"),
            (Self::Process(row, _), Status) if row.suspended == Some(true) => Text("已挂起"),
            (Self::Process(row, _), Status) if row.efficient == Some(true) => Text("效率模式"),
            (Self::Process(row, false), Status) if row.id.started != 0 => Text("正在运行"),
            (Self::Process(row, _), Owner) => optional(row.owner.as_deref(), Text),
            (Self::Process(row, _), Cpu) => optional(row.cpu, Value::Percent),
            (Self::Process(row, _), CpuTime) => optional(row.cpu_time, CpuTicks),
            (Self::Process(row, _), PrivateMemory) => optional(row.memory, Bytes),
            (Self::Process(row, _), WorkingSet) => optional(row.working_set, Bytes),
            (Self::Process(row, _), WorkingSetDelta) => {
                optional(row.details.working_set_delta, Value::SignedBytes)
            }
            (Self::Process(row, _), PrivateWorkingSet) => {
                optional(row.details.private_working_set, Bytes)
            }
            (Self::Process(row, _), SharedWorkingSet) => {
                optional(row.details.shared_working_set, Bytes)
            }
            (Self::Process(row, _), SharedCommit) => optional(row.details.shared_commit, Bytes),
            (Self::Process(row, _), Dep) => optional(row.details.dep, |v| {
                Text(if v { "已启用" } else { "已禁用" })
            }),
            (Self::Process(row, _), InJob) => {
                optional(row.details.in_job, |v| Text(if v { "是" } else { "否" }))
            }
            (Self::Process(row, _), Commit) => optional(row.commit, Bytes),
            (Self::Process(row, _), Priority) => {
                optional(row.priority.and_then(crate::actions::priority_name), Text)
            }
            (Self::Process(row, _), Threads) => Integer(row.thread_count.into()),
            (Self::Process(row, _), Handles) => optional(row.handles.map(u64::from), Integer),
            (Self::Process(row, _), ParentPid) => Integer(row.parent_pid.into()),
            (Self::Process(row, _), SessionId) => optional(row.session.map(u64::from), Integer),
            (Self::Process(row, _), Architecture) => optional(row.architecture, Text),
            (Self::Process(row, _), Disk) => optional(row.disk, Value::Transfer),
            (Self::Process(row, _), Network) => optional(row.network, Value::Network),
            (Self::Process(row, _), Gpu) => optional(row.gpu, Value::Percent),
            (Self::Process(row, _), GpuEngine) => optional(row.gpu_engine.as_deref(), Text),

            (Self::Process(row, _), Command) => optional(row.details.command.as_deref(), Text),
            (Self::Process(row, _), Protection) => optional(row.details.protection, Text),
            (Self::Process(row, _), DpiAwareness) => optional(row.details.dpi_awareness, Text),
            (Self::Process(row, _), DedicatedGpu) => optional(row.details.dedicated_gpu, Bytes),
            (Self::Process(row, _), SharedGpu) => optional(row.details.shared_gpu, Bytes),
            (Self::Process(row, _), Description) => {
                optional(row.details.description.as_deref(), Text)
            }
            (Self::Process(row, _), Publisher) => optional(row.details.publisher.as_deref(), Text),
            (Self::Process(row, _), ImagePath) => optional(row.details.path.as_deref(), Text),
            (Self::Process(row, _), PeakWorkingSet) => {
                optional(row.details.peak_working_set, Bytes)
            }
            (Self::Process(row, _), PagedPool) => optional(row.details.paged_pool, Bytes),
            (Self::Process(row, _), NonpagedPool) => optional(row.details.nonpaged_pool, Bytes),
            (Self::Process(row, _), PageFaults) => optional(row.details.page_faults, Integer),
            (Self::Process(row, _), PageFaultDelta) => {
                optional(row.details.page_fault_delta, Integer)
            }
            (Self::Process(row, _), Cycles) => optional(row.details.cycles, Integer),
            (Self::Process(row, _), CycleDelta) => optional(row.details.cycle_delta, Integer),
            (Self::Process(row, _), IoReads) => {
                optional(row.details.io.map(|io| io.reads), Integer)
            }
            (Self::Process(row, _), IoWrites) => {
                optional(row.details.io.map(|io| io.writes), Integer)
            }
            (Self::Process(row, _), IoOther) => {
                optional(row.details.io.map(|io| io.other), Integer)
            }
            (Self::Process(row, _), IoReadBytes) => {
                optional(row.details.io.map(|io| io.read_bytes), Bytes)
            }
            (Self::Process(row, _), IoWriteBytes) => {
                optional(row.details.io.map(|io| io.write_bytes), Bytes)
            }
            (Self::Process(row, _), IoOtherBytes) => {
                optional(row.details.io.map(|io| io.other_bytes), Bytes)
            }
            (Self::Process(row, _), GdiObjects) => {
                optional(row.details.gdi_objects.map(u64::from), Integer)
            }
            (Self::Process(row, _), UserObjects) => {
                optional(row.details.user_objects.map(u64::from), Integer)
            }
            (Self::Process(row, _), Elevated) => optional(row.details.elevated, |value| {
                Text(if value { "是" } else { "否" })
            }),
            (Self::Process(row, _), Virtualization) => {
                optional(row.details.virtualization, |value| {
                    Text(if value { "已启用" } else { "已禁用" })
                })
            }

            (Self::Service(row), Name) => Text(&row.name),
            (Self::Service(row), Pid) if row.pid != 0 => Integer(row.pid.into()),
            (Self::Service(row), Description) => Text(&row.description),
            (Self::Service(row), Status) => Text(row.status()),
            (Self::Service(row), ServiceGroup) => optional(row.group.as_deref(), Text),
            _ => Value::Missing,
        }
    }

    pub(super) fn target(self) -> Target {
        match self {
            Self::History(row) => Target::History(row.key.clone(), row.local()),
            Self::Startup(row) => Target::Startup(row.clone()),
            Self::User(row) => Target::User(row.clone()),
            Self::Process(row, _) => Target::Process(Box::new(row.clone())),
            Self::Service(row) => Target::Service(row.clone()),
        }
    }
}

#[derive(Clone)]
pub(in crate::ui) enum Target {
    History(std::sync::Arc<str>, bool),
    Startup(startup::Entry),
    User(sessions::User),
    Process(Box<Process>),
    Service(services::Service),
}

impl Target {
    pub(super) fn matches(&self, record: Record<'_>) -> bool {
        match (self, record) {
            (Self::History(key, local), Record::History(row)) => {
                *key == row.key && *local == row.local()
            }
            (Self::Startup(before), Record::Startup(after)) => before.same_item(after),
            (Self::User(before), Record::User(after)) => before.same_session(after),
            (Self::Process(before), Record::Process(after, _)) => before.id == after.id,
            (Self::Service(before), Record::Service(after)) => {
                before.name.eq_ignore_ascii_case(&after.name)
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Value<'a> {
    Text(&'a str),
    Integer(u64),
    CpuTicks(u64),
    Bytes(u64),
    SignedBytes(i64),
    Transfer(u64),
    Network(u64),
    Percent(f64),
    Missing,
}

impl Value<'_> {
    pub(super) fn order(self, other: Self, descending: bool) -> Ordering {
        use Value::*;
        let result = match (self, other) {
            (Missing, Missing) => return Ordering::Equal,
            (Missing, _) => return Ordering::Greater,
            (_, Missing) => return Ordering::Less,
            (Text(left), Text(right)) => text_order(left, right),
            (Integer(left), Integer(right))
            | (CpuTicks(left), CpuTicks(right))
            | (Bytes(left), Bytes(right))
            | (Transfer(left), Transfer(right))
            | (Network(left), Network(right)) => left.cmp(&right),
            (Percent(left), Percent(right)) => left.total_cmp(&right),
            (SignedBytes(left), SignedBytes(right)) => left.cmp(&right),
            _ => Ordering::Equal,
        };
        if descending { result.reverse() } else { result }
    }
}

fn optional<'a, T>(value: Option<T>, wrap: impl FnOnce(T) -> Value<'a>) -> Value<'a> {
    value.map_or(Value::Missing, wrap)
}

fn nonempty(value: &str) -> Value<'_> {
    if value.is_empty() {
        Value::Missing
    } else {
        Value::Text(value)
    }
}

pub(super) fn text_order(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
}

impl fmt::Display for Value<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Text(text) => out.write_str(text),
            Self::Integer(value) => write!(out, "{value}"),
            Self::CpuTicks(value) => {
                let seconds = value / 10_000_000;
                write!(
                    out,
                    "{}:{:02}:{:02}.{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60,
                    value / 100_000 % 100
                )
            }
            Self::Bytes(value) => Size(value as f64).fmt(out),
            Self::SignedBytes(value) => {
                if value < 0 {
                    out.write_str("-")?;
                }
                Size(value.unsigned_abs() as f64).fmt(out)
            }
            Self::Transfer(value) => Transfer(value as f64).fmt(out),
            Self::Network(value) => Network(value as f64).fmt(out),
            Self::Percent(value) => Percent(value).fmt(out),
            Self::Missing => out.write_str("—"),
        }
    }
}
