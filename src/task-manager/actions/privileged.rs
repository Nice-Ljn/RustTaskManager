//! Retry only explicit process/service actions after access denied and consent.
//! Requests contain validated identifiers, never commands or executable paths.
use crate::{
    model::ProcessId,
    panels::{
        preferences::KernelDumpOptions,
        services::{self, Change},
    },
    win::wide,
};
use std::{ffi::OsString, io, os::windows::io::AsRawHandle};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND},
    System::Threading::{GetCurrentProcess, PROCESS_DUP_HANDLE},
    UI::WindowsAndMessaging::*,
};

const PREFIX: &str = "--privileged-action=";

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    End(Vec<ProcessId>),
    Dump(ProcessId, usize),
    KernelDump(
        super::dump::KernelDump,
        KernelDumpOptions,
        usize,
        Option<usize>,
    ),
    Affinity(ProcessId, u16, usize),
    Priority(ProcessId, u32),
    Virtualization(ProcessId, bool),
    Service(String, u8),
    MachineStartup(u8, String, u64, bool),
    TaskManagerEntry(bool),
}

fn invalid() -> io::Error {
    io::Error::from_raw_os_error(87)
}

fn output_handle(text: &str) -> io::Result<usize> {
    text.parse::<usize>()
        .ok()
        .filter(|n| (1..=isize::MAX as usize).contains(n))
        .ok_or_else(invalid)
}

impl Action {
    fn writes_dump(&self) -> bool {
        matches!(self, Self::Dump(..) | Self::KernelDump(..))
    }

    pub fn service(name: &str, change: Change) -> Self {
        Self::Service(
            name.into(),
            match change {
                Change::Start => 1,
                Change::Stop => 2,
                Change::Restart => 3,
                Change::Pause => 4,
                Change::Resume => 5,
            },
        )
    }
    fn execute(&self, caller: HANDLE) -> io::Result<()> {
        match self {
            Self::TaskManagerEntry(enabled) => super::replacement::change(*enabled),
            Self::End(ids) => super::end_tree(ids),
            Self::Dump(id, output) => super::dump::write_once(*id, caller, *output),
            Self::KernelDump(mode, options, output, cancel) => {
                mode.capture(*options, caller, *output, *cancel)
            }
            Self::Affinity(id, group, mask) => {
                super::affinity::apply_affinity_action(*id, *group, *mask)
            }
            Self::Priority(id, value) => super::change_priority(*id, *value),
            Self::Virtualization(id, value) => super::set_virtualization(*id, *value),
            Self::Service(name, kind) => services::change(
                name,
                match kind {
                    1 => Change::Start,
                    2 => Change::Stop,
                    3 => Change::Restart,
                    4 => Change::Pause,
                    5 => Change::Resume,
                    _ => return Err(invalid()),
                },
            ),
            Self::MachineStartup(kind, name, stamp, enabled) => {
                crate::panels::startup::change_machine(*kind, name, *stamp, *enabled)
            }
        }
    }
    fn encode(&self) -> String {
        let identity = |id: &ProcessId| format!("{},{}", id.pid, id.started);
        match self {
            Self::TaskManagerEntry(enabled) => format!("task-manager-entry:{}", u8::from(*enabled)),
            Self::End(ids) => format!(
                "end:{}",
                ids.iter().map(identity).collect::<Vec<_>>().join(";")
            ),
            Self::Dump(id, output) => format!("dump-file:{}:{output}", identity(id)),
            Self::KernelDump(mode, options, output, cancel) => format!(
                "kernel-dump:{}:{output}:{}{}",
                match mode {
                    super::dump::KernelDump::Full => "full",
                    super::dump::KernelDump::Stacks => "stacks",
                },
                options.bits(),
                cancel.map(|event| format!(":{event}")).unwrap_or_default()
            ),
            Self::Affinity(id, group, mask) => {
                format!("affinity:{}:{}:{}:{}", id.pid, id.started, group, mask)
            }
            Self::Priority(id, value) => format!("priority:{}:{value}", identity(id)),
            Self::Virtualization(id, value) => {
                format!("virtual:{}:{}", identity(id), u8::from(*value))
            }
            Self::Service(name, kind) => format!(
                "service:{kind}:{}",
                name.as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            ),
            Self::MachineStartup(kind, name, stamp, enabled) => format!(
                "startup:{kind}:{}:{stamp}:{}",
                name.as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                u8::from(*enabled)
            ),
        }
    }
    fn decode(text: &str) -> io::Result<Self> {
        if text.len() > 16384 {
            return Err(invalid());
        }
        let (kind, rest) = text.split_once(':').ok_or_else(invalid)?;
        let identity = |text: &str| -> io::Result<ProcessId> {
            let (pid, started) = text.split_once(',').ok_or_else(invalid)?;
            let id = ProcessId {
                pid: pid.parse().map_err(|_| invalid())?,
                started: started.parse().map_err(|_| invalid())?,
            };
            if id.pid == 0 || id.started == 0 {
                Err(invalid())
            } else {
                Ok(id)
            }
        };
        match kind {
            "task-manager-entry" => match rest {
                "0" => Ok(Self::TaskManagerEntry(false)),
                "1" => Ok(Self::TaskManagerEntry(true)),
                _ => Err(invalid()),
            },
            "end" => {
                let ids = rest
                    .split(';')
                    .map(identity)
                    .collect::<io::Result<Vec<_>>>()?;
                if ids.is_empty() || ids.len() > 512 {
                    return Err(invalid());
                }
                Ok(Self::End(ids))
            }
            "kernel-dump" => {
                let (mode, handle) = rest.split_once(':').ok_or_else(invalid)?;
                let mode = match mode {
                    "full" => super::dump::KernelDump::Full,
                    "stacks" => super::dump::KernelDump::Stacks,
                    _ => return Err(invalid()),
                };
                let mut fields = handle.split(':');
                let handle = fields.next().ok_or_else(invalid)?;
                let bits = fields.next();
                let cancel = fields.next().map(output_handle).transpose()?;
                if fields.next().is_some() {
                    return Err(invalid());
                }
                let (handle, options) = match bits.map(|bits| (handle, bits)) {
                    Some((handle, bits)) => (
                        handle,
                        bits.parse::<u8>()
                            .ok()
                            .and_then(KernelDumpOptions::from_bits)
                            .ok_or_else(invalid)?,
                    ),
                    None => (handle, KernelDumpOptions::default()),
                };
                Ok(Self::KernelDump(
                    mode,
                    options,
                    output_handle(handle)?,
                    cancel,
                ))
            }
            "dump-file" => {
                let (id, output) = rest.split_once(':').ok_or_else(invalid)?;
                Ok(Self::Dump(identity(id)?, output_handle(output)?))
            }
            "affinity" => {
                let mut parts = rest.split(':');
                let pid: u32 = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                let started: u64 = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                let group: u16 = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                let mask: usize = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                if parts.next().is_some() || pid == 0 || started == 0 || mask == 0 {
                    return Err(invalid());
                }
                Ok(Self::Affinity(ProcessId { pid, started }, group, mask))
            }
            "priority" | "virtual" => {
                let (id, value) = rest.split_once(':').ok_or_else(invalid)?;
                let id = identity(id)?;
                let value: u32 = value.parse().map_err(|_| invalid())?;
                if kind == "priority" && super::PRIORITIES.iter().any(|(v, _)| *v == value) {
                    Ok(Self::Priority(id, value))
                } else if kind == "virtual" && value <= 1 {
                    Ok(Self::Virtualization(id, value != 0))
                } else {
                    Err(invalid())
                }
            }
            "service" => {
                let (kind, hex) = rest.split_once(':').ok_or_else(invalid)?;
                let kind: u8 = kind.parse().map_err(|_| invalid())?;
                if !(1..=5).contains(&kind)
                    || !hex.len().is_multiple_of(2)
                    || hex.len() > 2048
                    || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(invalid());
                }
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
                    .collect::<io::Result<Vec<_>>>()?;
                let name = String::from_utf8(bytes).map_err(|_| invalid())?;
                if name.is_empty()
                    || name.encode_utf16().count() > 256
                    || name.contains(['\\', '/'])
                    || name.chars().any(char::is_control)
                {
                    return Err(invalid());
                }
                Ok(Self::Service(name, kind))
            }
            "startup" => {
                let mut parts = rest.split(':');
                let kind: u8 = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                let hex = parts.next().ok_or_else(invalid)?;
                let stamp: u64 = parts
                    .next()
                    .ok_or_else(invalid)?
                    .parse()
                    .map_err(|_| invalid())?;
                let enabled = match parts.next().ok_or_else(invalid)? {
                    "0" => false,
                    "1" => true,
                    _ => return Err(invalid()),
                };
                if parts.next().is_some()
                    || !(1..=3).contains(&kind)
                    || hex.is_empty()
                    || hex.len() > 1024
                    || !hex.len().is_multiple_of(2)
                    || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(invalid());
                }
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid()))
                    .collect::<io::Result<Vec<_>>>()?;
                let name = String::from_utf8(bytes).map_err(|_| invalid())?;
                if name.contains(['\\', '/']) || name.chars().any(char::is_control) {
                    return Err(invalid());
                }
                Ok(Self::MachineStartup(kind, name, stamp, enabled))
            }
            _ => Err(invalid()),
        }
    }
    pub fn run(&self, owner: HWND) -> io::Result<bool> {
        let encoded = self.encode();
        Self::decode(&encoded)?;
        self.run_with(super::elevation::is_elevated, || {
            self.request(owner, &encoded)
        })
    }
    pub(super) fn run_with(
        &self,
        elevated: impl FnOnce() -> io::Result<bool>,
        retry: impl FnOnce() -> io::Result<bool>,
    ) -> io::Result<bool> {
        match self.execute(unsafe { GetCurrentProcess() }) {
            Ok(()) => Ok(true),
            Err(e) if e.raw_os_error() == Some(5) && !elevated()? => retry(),
            Err(e) => Err(e),
        }
    }
    fn request(&self, owner: HWND, encoded: &str) -> io::Result<bool> {
        let description = match self {
            Self::TaskManagerEntry(enabled) => crate::local_format!(
                "{}系统任务管理器入口（同时影响 Ctrl+Shift+Esc 和安全界面中的任务管理器，适用于本机所有用户）",
                "{}系統工作管理員入口（同時影響 Ctrl+Shift+Esc 和安全界面中的工作管理員，適用于本機所有使用者）",
                "{} the system Task Manager entry for all users, including Ctrl+Shift+Esc and the Windows security screen",
                if *enabled {
                    crate::i18n::text("接管")
                } else {
                    crate::i18n::text("恢复")
                }
            ),
            Self::End(ids) => crate::local_format!(
                "结束选中的 {} 个进程",
                "結束選中的 {} 個處理程序",
                "End {} selected processes",
                ids.len()
            ),
            Self::KernelDump(mode, ..) => {
                crate::local_format!(
                    "为 System 创建实时内核转储（{}）",
                    "為 System 創建實時核心傾印（{}）",
                    "Create a live kernel dump for System ({})",
                    mode.filename()
                )
            }
            Self::Dump(id, _) => crate::local_format!(
                "创建进程 {} 的内存转储",
                "創建處理程序 {} 的記憶體傾印",
                "Create a memory dump of process {}",
                id.pid
            ),
            Self::Affinity(id, _, _) => crate::local_format!(
                "修改进程 {} 的处理器关联性",
                "修改處理程序 {} 的處理器關聯性",
                "Change processor affinity for process {}",
                id.pid
            ),
            Self::Priority(id, _) => crate::local_format!(
                "修改进程 {} 的优先级",
                "修改處理程序 {} 的優先順序",
                "Change priority for process {}",
                id.pid
            ),
            Self::Virtualization(id, _) => crate::local_format!(
                "修改进程 {} 的 UAC 虚拟化设置",
                "修改處理程序 {} 的 UAC 虛擬化設定",
                "Change UAC virtualization for process {}",
                id.pid
            ),
            Self::Service(name, _) => crate::local_format!(
                "控制服务 {name}",
                "控制服務 {name}",
                "Control service {name}"
            ),
            Self::MachineStartup(_, name, _, _) => crate::local_format!(
                "修改启动项 {name}",
                "修改啟動項 {name}",
                "Modify startup entry {name}"
            ),
        };
        let prompt = wide(&crate::local_format!(
            "{description}需要管理员权限。是否仅授权本次操作？",
            "{description}需要系統管理員權限。是否僅授權本次操作？",
            "{description} requires administrator permission. Authorize this operation?"
        ));
        if unsafe {
            MessageBoxW(
                owner,
                prompt.as_ptr(),
                wide(crate::i18n::text("任务管理器")).as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            )
        } != IDYES
        {
            return Ok(false);
        }
        super::diagnostics::exchange_action(owner, self.writes_dump(), |id| {
            format!("{PREFIX}{id}:{encoded}")
        })
        .map(|reply| reply.is_some())
    }
}

pub fn helper_mode(args: &[OsString]) -> Option<i32> {
    let text = args.first()?.to_str()?.strip_prefix(PREFIX)?;
    Some(if args.len() == 1 && helper(text).is_ok() {
        0
    } else {
        1
    })
}
fn helper(text: &str) -> io::Result<()> {
    let (id, action) = text.split_once(':').ok_or_else(invalid)?;
    let action = Action::decode(action)?;
    let dump = action.writes_dump();
    let (mut pipe, parent) =
        super::diagnostics::connect_with_access(id, if dump { PROCESS_DUP_HANDLE } else { 0 })?;
    let result = if matches!(
        action,
        Action::Service(..)
            | Action::TaskManagerEntry(_)
            | Action::MachineStartup(..)
            | Action::Dump(..)
            | Action::KernelDump(..)
    ) {
        Ok(())
    } else {
        enable_debug()
    }
    .and_then(|()| action.execute(parent.as_raw_handle()));
    super::diagnostics::send_response(&mut pipe, result.map(|()| String::new()))
}

fn enable_debug() -> io::Result<()> {
    set_debug(false)
}

pub(super) fn enable_thread_debug() -> io::Result<()> {
    set_debug(true)
}

fn set_debug(thread: bool) -> io::Result<()> {
    use std::{
        mem::size_of,
        os::windows::io::AsRawHandle,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{GetLastError, LUID, SetLastError},
        Security::*,
        System::Threading::{
            GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
        },
    };
    let mut token = null_mut();
    if unsafe {
        let access = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
        if thread {
            OpenThreadToken(GetCurrentThread(), access, 1, &mut token)
        } else {
            OpenProcessToken(GetCurrentProcess(), access, &mut token)
        }
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let token = crate::win::owned(token)?;
    let mut luid = LUID::default();
    if unsafe { LookupPrivilegeValueW(null(), wide("SeDebugPrivilege").as_ptr(), &mut luid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    unsafe { SetLastError(0) };
    if unsafe {
        AdjustTokenPrivileges(
            token.as_raw_handle(),
            0,
            &privileges,
            size_of::<TOKEN_PRIVILEGES>() as u32,
            null_mut(),
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let error = unsafe { GetLastError() };
    if error == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(error as i32))
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/privileged.rs"]
mod tests;
