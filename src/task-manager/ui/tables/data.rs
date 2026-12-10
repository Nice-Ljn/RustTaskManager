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
    Npu,
    NpuEngine,
    Received,
    Sent,
    NetworkTotal,
    Publisher,
    StartupImpact,
    StartupCpu,
    StartupDisk,
    DisabledAt,
    RunningNow,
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
    PackageName,
    ShadowStack,
    TotalGpuMemory,
    TileBytes,
    CpuUtility,
    OsContext,
    DedicatedNpu,
    SharedNpu,
}

impl Field {
    pub(super) fn title(self) -> &'static str {
        use Field::*;
        match self {
            Name => crate::i18n::text("名称"),
            Pid => "PID",
            Status => crate::i18n::text("状态"),
            Cpu => "CPU",
            CpuTime => crate::i18n::text("CPU 时间"),
            CpuUtility => crate::i18n::text("CPU 实用工具"),
            OsContext => crate::i18n::text("操作系统上下文"),
            DedicatedNpu => crate::i18n::text("专用 NPU 内存"),
            SharedNpu => crate::i18n::text("共享 NPU 内存"),
            PrivateMemory => crate::i18n::text("内存（专用）"),
            WorkingSet => crate::i18n::text("工作集"),
            Commit => crate::i18n::text("提交大小"),
            Disk => crate::i18n::text("磁盘"),
            Network | NetworkTotal => crate::i18n::text("网络"),
            Gpu => "GPU",
            GpuEngine => crate::i18n::text("GPU 引擎"),
            Npu => "NPU",
            NpuEngine => crate::i18n::text("NPU 引擎"),
            Received => crate::i18n::text("接收"),
            Sent => crate::i18n::text("发送"),
            Publisher => crate::i18n::text("发布者"),
            StartupImpact => crate::i18n::text("启动影响"),
            StartupCpu => crate::i18n::text("启动时的 CPU"),
            StartupDisk => crate::i18n::text("启动时的磁盘 I/O"),
            DisabledAt => crate::i18n::text("禁用时间"),
            RunningNow => crate::i18n::text("立即运行"),
            Metered => crate::i18n::text("计量网络"),
            Unmetered => crate::i18n::text("非计量网络"),
            TileBytes => crate::i18n::text("磁贴更新"),
            Source => crate::i18n::text("来源"),
            Command => crate::i18n::text("命令行 / 路径"),
            Session => crate::i18n::text("会话"),
            Client => crate::i18n::text("客户端名称"),
            SessionId => crate::i18n::text("会话 ID"),
            Owner => crate::i18n::text("用户名"),
            Priority => crate::i18n::text("优先级"),
            Threads => crate::i18n::text("线程"),
            Handles => crate::i18n::text("句柄"),
            ParentPid => crate::i18n::text("父进程 PID"),
            Architecture => crate::i18n::text("体系结构"),
            Description => crate::i18n::text("描述"),
            ImagePath => crate::i18n::text("映像路径名称"),
            PeakWorkingSet => crate::i18n::text("峰值工作集"),
            PagedPool => crate::i18n::text("分页池"),
            NonpagedPool => crate::i18n::text("非分页池"),
            PageFaults => crate::i18n::text("页面错误"),
            PageFaultDelta => crate::i18n::text("页面错误增量"),
            Cycles => crate::i18n::text("CPU 周期"),
            CycleDelta => crate::i18n::text("CPU 周期增量"),
            IoReads => crate::i18n::text("I/O 读取次数"),
            IoWrites => crate::i18n::text("I/O 写入次数"),
            IoOther => crate::i18n::text("I/O 其他次数"),
            IoReadBytes => crate::i18n::text("I/O 读取字节"),
            IoWriteBytes => crate::i18n::text("I/O 写入字节"),
            IoOtherBytes => crate::i18n::text("I/O 其他字节"),
            GdiObjects => crate::i18n::text("GDI 对象"),
            UserObjects => crate::i18n::text("USER 对象"),
            Elevated => crate::i18n::text("已提升"),
            Virtualization => crate::i18n::text("UAC 虚拟化"),
            ServiceGroup => crate::i18n::text("组"),
            Protection => crate::i18n::text("进程保护"),
            DpiAwareness => crate::i18n::text("DPI 感知"),
            DedicatedGpu => crate::i18n::text("专用 GPU 内存"),
            SharedGpu => crate::i18n::text("共享 GPU 内存"),
            WorkingSetDelta => crate::i18n::text("工作集增量"),
            PrivateWorkingSet => crate::i18n::text("专用工作集"),
            SharedWorkingSet => crate::i18n::text("可共享工作集"),
            SharedCommit => crate::i18n::text("共享提交"),
            Dep => crate::i18n::text("数据执行保护"),
            InJob => crate::i18n::text("作业对象"),
            PackageName => crate::i18n::text("包全名"),
            ShadowStack => crate::i18n::text("硬件强制堆栈保护"),
            TotalGpuMemory => crate::i18n::text("GPU 内存"),
        }
    }

    pub(super) fn width(self) -> i32 {
        use Field::*;
        match self {
            Name => 196,
            Description | Command | ImagePath | PackageName => 292,
            ShadowStack => 150,
            DisabledAt => 160,
            Publisher | Owner | OsContext | DedicatedNpu | SharedNpu => 174,
            Status | Source | Client | GpuEngine | NpuEngine => 126,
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
                | Npu
                | Received
                | Sent
                | NetworkTotal
                | Metered
                | Unmetered
                | TileBytes
                | StartupCpu
                | StartupDisk
                | DisabledAt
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
                | CpuUtility
                | DedicatedNpu
                | SharedNpu
                | TotalGpuMemory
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
            TileBytes,
        ],
        Page::Startup => &[
            Name,
            Publisher,
            Status,
            StartupImpact,
            StartupDisk,
            StartupCpu,
            Source,
            Command,
            DisabledAt,
            RunningNow,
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
    Field::PackageName,
    Field::ShadowStack,
    Field::TotalGpuMemory,
    Field::Npu,
    Field::NpuEngine,
    Field::CpuUtility,
    Field::OsContext,
    Field::DedicatedNpu,
    Field::SharedNpu,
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
                    Record::History(table.entries.get(index)?, table.mode)
                }
                PanelData::Startup(table) if page == Page::Startup => Record::Startup(
                    table.get(index)?,
                    snapshot.startup_running.get(index).copied().flatten(),
                ),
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
    History(&'a history::Entry, history::Mode),
    Startup(&'a startup::Entry, Option<bool>),
    User(&'a sessions::User),
    Process(&'a Process, bool),
    Service(&'a services::Service),
}

impl<'a> Record<'a> {
    pub(super) fn name(&self) -> &str {
        match self {
            Self::History(row, _) => &row.name,
            Self::Startup(row, _) => &row.name,
            Self::User(row) => &row.name,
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
            Self::History(row, _) => contains(&row.key),
            Self::Startup(row, _) => {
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
        use Value::{Bytes, CpuTicks, HistoryBytes, HistoryTime, Integer, Text};
        match (self, field) {
            (Self::History(row, _), Name) => Text(&row.name),
            (Self::History(row, mode), CpuTime) => {
                let format = if mode == history::Mode::System {
                    HistoryTime
                } else {
                    CpuTicks
                };
                optional(row.cpu_available.then_some(row.cpu), format)
            }
            (Self::History(row, mode), column) => {
                let bytes = match column {
                    Metered => row.metered,
                    Unmetered => row.unmetered,
                    TileBytes => row.tile_bytes,
                    NetworkTotal => row.network(),
                    Received => row.received,
                    Sent => row.sent,
                    _ => None,
                };
                optional(
                    bytes,
                    if mode == history::Mode::System {
                        HistoryBytes
                    } else {
                        Bytes
                    },
                )
            }
            (Self::Startup(_, value), RunningNow) => optional(value, |v| {
                Text(if v {
                    crate::i18n::text("是")
                } else {
                    crate::i18n::text("否")
                })
            }),
            (Self::Startup(row, _), Name) => Text(&row.name),
            (Self::Startup(row, _), Publisher) => optional(row.publisher.as_deref(), Text),
            (Self::Startup(row, _), Status) => Text(row.status.title()),
            (Self::Startup(row, _), StartupImpact) => Value::Impact(row.impact_level()),
            (Self::Startup(row, _), StartupCpu) => {
                Value::StartupCpu(row.impact.unwrap_or_default().cpu_us)
            }
            (Self::Startup(row, _), StartupDisk) => {
                Value::StartupDisk(row.impact.unwrap_or_default().disk_bytes)
            }
            (Self::Startup(row, _), Source) => Text(row.source()),
            (Self::Startup(row, _), DisabledAt) => optional(row.disabled_at, Value::FileTime),
            (Self::Startup(row, _), Command) => Text(&row.command),

            (Self::User(row), Name) => Text(&row.name),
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
            (Self::Process(row, _), Status) if row.hung => Text(crate::i18n::text("未响应")),
            (Self::Process(row, _), Status) if row.suspended == Some(true) => {
                Text(crate::i18n::text("已挂起"))
            }
            (Self::Process(row, _), Status) if row.efficient == Some(true) => {
                Text(crate::i18n::text("效率模式"))
            }
            (Self::Process(row, false), Status) if row.id.pid == 0 || row.id.started != 0 => {
                Text(crate::i18n::text("正在运行"))
            }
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
                Text(if v {
                    crate::i18n::text("已启用")
                } else {
                    crate::i18n::text("已禁用")
                })
            }),
            (Self::Process(row, _), InJob) => optional(row.details.in_job, |v| {
                Text(if v {
                    crate::i18n::text("是")
                } else {
                    crate::i18n::text("否")
                })
            }),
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
            (Self::Process(row, _), Npu) => optional(row.npu, Value::Percent),
            (Self::Process(row, _), NpuEngine) => optional(row.npu_engine.as_deref(), Text),
            (Self::Process(row, _), Gpu) => optional(row.gpu, Value::Percent),
            (Self::Process(row, _), GpuEngine) => optional(row.gpu_engine.as_deref(), Text),

            (Self::Process(row, _), Command) => optional(row.details.command.as_deref(), Text),
            (Self::Process(row, _), Protection) => optional(row.details.protection, Text),
            (Self::Process(row, _), ShadowStack) => optional(row.details.shadow_stack, |v| {
                Text(if v {
                    crate::i18n::text("已启用")
                } else {
                    crate::i18n::text("已禁用")
                })
            }),
            (Self::Process(row, _), PackageName) => optional(row.details.package.as_deref(), Text),
            (Self::Process(row, _), TotalGpuMemory) => optional(
                row.details
                    .dedicated_gpu
                    .zip(row.details.shared_gpu)
                    .and_then(|(a, b)| a.checked_add(b)),
                Bytes,
            ),
            (Self::Process(row, _), DpiAwareness) => optional(row.details.dpi_awareness, Text),
            (Self::Process(row, _), CpuUtility) => {
                optional(row.details.cpu_utility, Value::Percent)
            }
            (Self::Process(row, _), OsContext) => optional(row.details.os_context, Text),
            (Self::Process(row, _), DedicatedNpu) => optional(row.details.dedicated_npu, Bytes),
            (Self::Process(row, _), SharedNpu) => optional(row.details.shared_npu, Bytes),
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
                Text(if value {
                    crate::i18n::text("是")
                } else {
                    crate::i18n::text("否")
                })
            }),
            (Self::Process(row, _), Virtualization) => {
                optional(row.details.virtualization, |value| {
                    Text(if value {
                        crate::i18n::text("已启用")
                    } else {
                        crate::i18n::text("已禁用")
                    })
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
            Self::History(row, _) => Target::History(row.key.clone(), row.local()),
            Self::Startup(row, _) => Target::Startup(row.clone()),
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
            (Self::History(key, local), Record::History(row, _)) => {
                *key == row.key && *local == row.local()
            }
            (Self::Startup(before), Record::Startup(after, _)) => before.same_item(after),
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
    HistoryTime(u64),
    HistoryBytes(u64),
    StartupCpu(u64),
    StartupDisk(u64),
    Impact(Option<u8>),
    FileTime(u64),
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
            (Impact(None), Impact(None)) => return Ordering::Equal,
            (Impact(None), Impact(_)) => return Ordering::Greater,
            (Impact(_), Impact(None)) => return Ordering::Less,
            (Impact(Some(a)), Impact(Some(b))) => a.cmp(&b),
            (Missing, Missing) => return Ordering::Equal,
            (Missing, _) => return Ordering::Greater,
            (_, Missing) => return Ordering::Less,
            (Text(left), Text(right)) => text_order(left, right),
            (Integer(left), Integer(right))
            | (CpuTicks(left), CpuTicks(right))
            | (HistoryTime(left), HistoryTime(right))
            | (HistoryBytes(left), HistoryBytes(right))
            | (StartupCpu(left), StartupCpu(right))
            | (StartupDisk(left), StartupDisk(right))
            | (FileTime(left), FileTime(right))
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
            Self::Impact(level) => out.write_str(startup::impact::level_title(level)),
            Self::StartupCpu(0) => out.write_str(crate::i18n::text("0 毫秒")),
            Self::StartupCpu(us) => crate::local_write!(
                out,
                "{} 毫秒",
                "{} 毫秒",
                "{} ms",
                startup_number((us as f64 / 1000.0).max(1.0), 0)
            ),
            Self::StartupDisk(0) => out.write_str("0 MB"),
            Self::StartupDisk(bytes) => write!(
                out,
                "{} MB",
                startup_number((bytes as f64 / 1_048_576.0).max(0.1), 1)
            ),
            Self::FileTime(ticks) => {
                out.write_str(&super::local_filetime(ticks).unwrap_or_else(|| "—".into()))
            }
            Self::HistoryTime(ticks) => {
                let seconds = if ticks == 0 {
                    0
                } else {
                    (ticks / 10_000_000).max(1)
                };
                write!(
                    out,
                    "{}:{:02}:{:02}",
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                )
            }
            Self::HistoryBytes(0) => out.write_str("0 MB"),
            Self::HistoryBytes(bytes) => {
                write!(out, "{:.1} MB", (bytes as f64 / 1_048_576.0).max(0.1))
            }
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

// Task Manager formats to one decimal first, then applies the user's Windows
// number format with zero fractional digits for CPU or one for positive disk I/O.
fn startup_number(value: f64, digits: u32) -> String {
    use std::ptr::null;
    use windows_sys::Win32::Globalization::{
        GetLocaleInfoEx, GetNumberFormatEx, LOCALE_SDECIMAL, LOCALE_SGROUPING, LOCALE_STHOUSAND,
        NUMBERFMTW,
    };
    let locale_info = |field| {
        let mut buf = [0u16; 16];
        unsafe { GetLocaleInfoEx(null(), field, buf.as_mut_ptr(), buf.len() as i32) };
        buf
    };
    let mut decimal = locale_info(LOCALE_SDECIMAL);
    let mut thousands = locale_info(LOCALE_STHOUSAND);
    let grouping = crate::win::from_wide(&locale_info(LOCALE_SGROUPING));
    let format = NUMBERFMTW {
        NumDigits: digits,
        LeadingZero: 1,
        Grouping: grouping
            .split(';')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        lpDecimalSep: decimal.as_mut_ptr(),
        lpThousandSep: thousands.as_mut_ptr(),
        NegativeOrder: 1,
    };
    let input = crate::win::wide(&format!("{value:.1}"));
    let mut output = [0; 96];
    let len = unsafe {
        GetNumberFormatEx(
            null(),
            0,
            input.as_ptr(),
            &format,
            output.as_mut_ptr(),
            output.len() as i32,
        )
    };
    if len > 0 {
        crate::win::from_wide(&output)
    } else {
        format!("{value:.prec$}", prec = digits as usize)
    }
}
