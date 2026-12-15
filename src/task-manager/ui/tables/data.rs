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
    Isolation,
    PowerThrottling,
    ExtendedControlFlowGuard,
    Platform,
    EnterpriseContext,
    JobId,
}

impl Field {
    pub(super) fn title(self, page: Page) -> &'static str {
        use Field::*;
        if page == Page::Details {
            let label = match self {
                PackageName => "程序包名称",
                Cycles => "周期",
                WorkingSet => "工作集(内存)",
                PeakWorkingSet => "峰值工作集(内存)",
                WorkingSetDelta => "工作集增量(内存)",
                PrivateMemory => "内存(活动的专用工作集)",
                PrivateWorkingSet => "内存(专用工作集)",
                SharedWorkingSet => "内存(共享工作集)",
                PagedPool => "分页缓冲池",
                NonpagedPool => "非分页缓冲池",
                Priority => "基本优先级",
                UserObjects => "用户对象",
                IoReads => "I/O 读取",
                IoWrites => "I/O 写入",
                IoOther => "I/O 其他",
                ImagePath => "路径名称",
                Elevated => "特权",
                ShadowStack => "硬件强制实施的堆栈保护",
                Command => "命令行",
                _ => "",
            };
            if !label.is_empty() {
                return crate::i18n::text(label);
            }
        }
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
            Isolation => crate::i18n::text("隔离"),
            PowerThrottling => crate::i18n::text("电源节流"),
            ExtendedControlFlowGuard => crate::i18n::text("扩展控制流保护"),
            Platform => crate::i18n::text("平台"),
            EnterpriseContext => crate::i18n::text("企业上下文"),
            JobId => crate::i18n::text("作业对象 ID"),
            InJob => crate::i18n::text("作业对象"),
            PackageName => crate::i18n::text("包全名"),
            ShadowStack => crate::i18n::text("硬件强制堆栈保护"),
            TotalGpuMemory => crate::i18n::text("GPU 内存"),
        }
    }

    pub(super) fn details_order(self) -> usize {
        WINDOWS_DETAILS
            .iter()
            .position(|(field, _)| *field == self)
            .unwrap_or(usize::MAX)
    }

    pub(super) fn width(self, page: Page) -> i32 {
        if page == Page::Details
            && let Some((_, width)) = WINDOWS_DETAILS.get(self.details_order())
        {
            return *width;
        }
        use Field::*;
        match self {
            Name => 196,
            Description | Command | ImagePath | PackageName => 292,
            ShadowStack | ExtendedControlFlowGuard | EnterpriseContext => 150,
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
            Pid | JobId
                | Cpu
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
            Gpu,
            GpuEngine,
            Npu,
            NpuEngine,
        ],
        Page::Details => &[Name, Pid, Status, Owner, Cpu, PrivateMemory, Architecture],
        Page::Services => &[Name, Pid, Description, Status, ServiceGroup],
        _ => &[],
    }
}

// WdcDefaultSettings_Isolation_WithNpu stores the default order and widths in DIP.
// Persisted Rust visibility bits remain independent of these positions.
pub(super) const WINDOWS_DETAILS: &[(Field, i32)] = &[
    (Field::Name, 100),
    (Field::PackageName, 100),
    (Field::Pid, 50),
    (Field::Status, 80),
    (Field::Owner, 80),
    (Field::SessionId, 50),
    (Field::JobId, 50),
    (Field::Cpu, 40),
    (Field::CpuUtility, 40),
    (Field::CpuTime, 80),
    (Field::Cycles, 60),
    (Field::WorkingSet, 80),
    (Field::PeakWorkingSet, 80),
    (Field::WorkingSetDelta, 50),
    (Field::PrivateMemory, 80),
    (Field::PrivateWorkingSet, 80),
    (Field::SharedWorkingSet, 80),
    (Field::Commit, 80),
    (Field::PagedPool, 80),
    (Field::NonpagedPool, 80),
    (Field::PageFaults, 80),
    (Field::PageFaultDelta, 40),
    (Field::Priority, 80),
    (Field::Handles, 35),
    (Field::Threads, 35),
    (Field::UserObjects, 35),
    (Field::GdiObjects, 35),
    (Field::IoReads, 80),
    (Field::IoWrites, 80),
    (Field::IoOther, 80),
    (Field::IoReadBytes, 50),
    (Field::IoWriteBytes, 50),
    (Field::IoOtherBytes, 50),
    (Field::ImagePath, 120),
    (Field::Command, 120),
    (Field::OsContext, 80),
    (Field::Platform, 60),
    (Field::Architecture, 80),
    (Field::Elevated, 80),
    (Field::Virtualization, 120),
    (Field::Description, 50),
    (Field::Dep, 120),
    (Field::EnterpriseContext, 120),
    (Field::DpiAwareness, 50),
    (Field::PowerThrottling, 80),
    (Field::Gpu, 80),
    (Field::GpuEngine, 80),
    (Field::DedicatedGpu, 60),
    (Field::SharedGpu, 80),
    (Field::ShadowStack, 200),
    (Field::ExtendedControlFlowGuard, 200),
    (Field::Isolation, 200),
    (Field::Npu, 80),
    (Field::NpuEngine, 80),
    (Field::DedicatedNpu, 60),
    (Field::SharedNpu, 80),
];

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
    Field::Isolation,
    Field::PowerThrottling,
    Field::ExtendedControlFlowGuard,
    Field::Platform,
    Field::EnterpriseContext,
    Field::JobId,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Row {
    Item(usize),
    UserProcess(usize),
    StartupProcess(usize, usize),
}

impl Row {
    pub(super) fn record(self, page: Page, snapshot: &Snapshot) -> Option<Record<'_>> {
        let row = match self {
            Self::UserProcess(index) if page == Page::Users => {
                Record::Process(snapshot.processes.get(index)?, true)
            }
            Self::UserProcess(_) => return None,
            Self::StartupProcess(parent, child) => {
                let PanelData::Startup(entries) = &snapshot.panel else {
                    return None;
                };
                let entry = entries.get(parent)?;
                if page != Page::Startup {
                    return None;
                }
                Record::StartupProcess(entry, entry.children.get(child)?, snapshot)
            }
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
    StartupProcess(
        &'a startup::Entry,
        &'a startup::impact::BootProcess,
        &'a Snapshot,
    ),
    User(&'a sessions::User),
    Process(&'a Process, bool),
    Service(&'a services::Service),
}

impl<'a> Record<'a> {
    pub(super) fn name(&self) -> &str {
        match self {
            Self::History(row, _) => &row.name,
            Self::Startup(row, _) => &row.name,
            Self::StartupProcess(_, child, _) => &child.image.name,
            Self::User(row) => &row.name,
            Self::Process(row, _) => &row.name,
            Self::Service(row) => &row.name,
        }
    }

    pub(super) fn ordinal(&self) -> (u32, u64) {
        match self {
            Self::Process(row, _) => (row.id.pid, row.id.started),
            Self::StartupProcess(_, child, _) => (child.id.pid, child.id.started),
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
            Self::StartupProcess(_, child, _) => {
                Some(child.id.pid) == pid
                    || contains(&child.command)
                    || child.image.publisher.as_deref().is_some_and(contains)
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
            (Self::Startup(_, value), RunningNow) => yes_no(value),
            (Self::StartupProcess(_, child, snapshot), RunningNow) => yes_no(
                snapshot
                    .time
                    .filter(|_| !snapshot.process_error)
                    .and_then(|_| child.running(&snapshot.processes)),
            ),
            (Self::StartupProcess(_, child, _), Name) => Text(&child.image.name),
            (Self::StartupProcess(_, child, _), Publisher) => {
                optional(child.image.publisher.as_deref(), Text)
            }
            (Self::StartupProcess(_, child, _), StartupImpact) => {
                Value::Impact(Some(child.usage.level()))
            }
            (Self::StartupProcess(_, child, _), StartupCpu) => {
                Value::StartupCpu(child.usage.cpu_us)
            }
            (Self::StartupProcess(_, child, _), StartupDisk) => {
                Value::StartupDisk(child.usage.disk_bytes)
            }
            (Self::StartupProcess(_, child, _), Command) => Text(&child.command),
            (Self::StartupProcess(..), Status | Source | DisabledAt) => Text(""),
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
            (Self::User(row), Gpu) => optional(row.gpu.percent, Value::Percent),
            (Self::User(row), GpuEngine) => optional(row.gpu.engine.as_deref(), Text),
            (Self::User(row), Npu) => optional(row.npu.percent, Value::Percent),
            (Self::User(row), NpuEngine) => optional(row.npu.engine.as_deref(), Text),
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
            (Self::Process(row, _), Isolation) => {
                Text(row.isolation.map_or("", |isolation| isolation.label()))
            }
            (Self::Process(row, _), PowerThrottling) => optional(row.efficient, |on| {
                Text(crate::i18n::text(if on {
                    "已启用"
                } else {
                    "已禁用"
                }))
            }),
            (Self::Process(row, _), Platform) => optional(
                row.architecture.and_then(|arch| match arch {
                    "x86" | "ARM32" => Some(crate::i18n::text("32 位")),
                    "x64" | "ARM64" => Some(crate::i18n::text("64 位")),
                    _ => None,
                }),
                Text,
            ),
            (Self::Process(row, _), JobId) => optional(row.details.job_id.map(u64::from), Integer),
            (Self::Process(row, _), ExtendedControlFlowGuard) => optional(row.details.xfg, Text),
            (Self::Process(row, _), EnterpriseContext) => {
                optional(row.details.enterprise.as_deref(), Text)
            }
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
            (Self::Process(row, _), ShadowStack) => optional(row.details.shadow_stack, Text),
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
            (Self::Process(row, _), Cycles) => optional(row.details.cycle_percent, Value::Percent),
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

    pub(super) fn target(self, snapshot: &Snapshot) -> Target {
        match self {
            Self::History(row, _) => Target::History(row.clone()),
            Self::Startup(row, _) => Target::Startup(row.clone()),
            Self::StartupProcess(parent, child, _) => {
                Target::StartupProcess(parent.id(), child.clone())
            }
            Self::User(row) => Target::User(row.clone()),
            Self::Process(row, _) => Target::Process(Box::new(row.clone())),
            Self::Service(row) => Target::Service(
                row.clone(),
                snapshot
                    .processes
                    .iter()
                    .find(|p| row.pid != 0 && p.id.pid == row.pid)
                    .map(|p| p.id),
            ),
        }
    }
}

#[derive(Clone)]
pub(in crate::ui) enum Target {
    History(history::Entry),
    Startup(startup::Entry),
    StartupProcess(startup::ItemId, startup::impact::BootProcess),
    User(sessions::User),
    Process(Box<Process>),
    Service(services::Service, Option<crate::model::ProcessId>),
}

impl Target {
    pub(super) fn matches(&self, record: Record<'_>) -> bool {
        match (self, record) {
            (Self::History(before), Record::History(row, _)) => {
                before.key == row.key && before.local() == row.local()
            }
            (Self::Startup(before), Record::Startup(after, _)) => before.same_item(after),
            (Self::StartupProcess(key, before), Record::StartupProcess(parent, after, _)) => {
                *key == parent.id() && before.id == after.id
            }
            (Self::User(before), Record::User(after)) => before.same_session(after),
            (Self::Process(before), Record::Process(after, _)) => before.id == after.id,
            (Self::Service(before, _), Record::Service(after)) => {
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

fn yes_no(value: Option<bool>) -> Value<'static> {
    optional(value, |v| {
        Value::Text(crate::i18n::text(if v { "是" } else { "否" }))
    })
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
