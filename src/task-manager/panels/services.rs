use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::ptr::null;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
use windows_sys::Win32::System::Services::*;

use crate::win::{owned_wide, wide};

#[derive(Clone)]
pub struct Service {
    pub name: Arc<str>,
    pub description: Arc<str>,
    pub pid: u32,
    pub state: u32,
    pub controls: u32,
    pub group: Option<Arc<str>>,
}

#[derive(Default)]
pub struct Catalog {
    groups: HashMap<Arc<str>, Option<Arc<str>>>,
    refreshed: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostedService {
    pub name: Arc<str>,
    pub display: Arc<str>,
    pub can_stop: bool,
}

#[derive(Default)]
pub struct HostNames {
    entries: HashMap<u32, Arc<[HostedService]>>,
    refreshed: Option<Instant>,
    captured: u64,
}

impl HostNames {
    pub fn refresh(&mut self) {
        if self
            .refreshed
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.refreshed = Some(Instant::now());
        self.entries.clear();
        let mut time = windows_sys::Win32::Foundation::FILETIME::default();
        unsafe {
            windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut time)
        };
        self.captured = crate::win::ticks(time);
        if let Ok(entries) = enumerate() {
            let mut hosts = HashMap::<u32, Vec<HostedService>>::new();
            for entry in entries.into_iter().filter(|e| e.pid != 0) {
                hosts.entry(entry.pid).or_default().push(HostedService {
                    name: entry.name,
                    display: entry.description,
                    can_stop: entry.controls & SERVICE_ACCEPT_STOP != 0,
                });
            }
            self.entries
                .extend(hosts.into_iter().map(|(pid, mut services)| {
                    services.sort_by(|a, b| {
                        a.display.cmp(&b.display).then_with(|| a.name.cmp(&b.name))
                    });
                    (pid, services.into())
                }));
        }
    }

    pub fn members(&self, id: crate::model::ProcessId) -> Option<&Arc<[HostedService]>> {
        if id.started == 0 || id.started > self.captured {
            return None;
        }
        self.entries.get(&id.pid)
    }

    pub fn label(&self, id: crate::model::ProcessId, command: Option<&str>) -> Option<Arc<str>> {
        let names = self.members(id)?;
        let first = &names.first()?.display;
        Some(
            if names.len() == 1 {
                crate::local_format!(
                    "服务主机: {first}",
                    "服務主機: {first}",
                    "Service Host: {first}"
                )
            } else {
                let group = command
                    .and_then(host_group)
                    .unwrap_or_else(|| first.clone());
                crate::local_format!(
                    "服务主机: {group} ({})",
                    "服務主機: {group} ({})",
                    "Service Host: {group} ({})",
                    names.len()
                )
            }
            .into(),
        )
    }
}

impl Catalog {
    pub fn enumerate(&mut self) -> io::Result<Vec<Service>> {
        let mut entries = enumerate()?;
        let now = Instant::now();
        if self
            .refreshed
            .is_none_or(|before| now.duration_since(before) >= Duration::from_secs(10))
        {
            self.groups.clear();
            self.refreshed = Some(now);
        }
        let manager = Handle::open(SC_MANAGER_CONNECT)?;
        for entry in &mut entries {
            entry.group = self
                .groups
                .entry(entry.name.clone())
                .or_insert_with(|| service_group(&manager, &entry.name))
                .clone();
        }
        Ok(entries)
    }
}

fn service_group(manager: &Handle, name: &str) -> Option<Arc<str>> {
    let service = Handle::from_raw(unsafe {
        OpenServiceW(manager.0, wide(name).as_ptr(), SERVICE_QUERY_CONFIG)
    })
    .ok()?;
    let mut needed = 0;
    unsafe { QueryServiceConfigW(service.0, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 || needed > 64 * 1024 {
        return None;
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    if unsafe { QueryServiceConfigW(service.0, buffer.as_mut_ptr().cast(), needed, &mut needed) }
        == 0
    {
        return None;
    }
    let config = unsafe { &*buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() };
    host_group(&unsafe { owned_wide(config.lpBinaryPathName) })
}

fn host_group(command: &str) -> Option<Arc<str>> {
    let mut count = 0;
    let args = unsafe {
        windows_sys::Win32::UI::Shell::CommandLineToArgvW(wide(command).as_ptr(), &mut count)
    };
    if args.is_null() {
        return None;
    }
    let arguments: Vec<_> = unsafe { std::slice::from_raw_parts(args, count as usize) }
        .iter()
        .map(|&arg| unsafe { owned_wide(arg) })
        .collect();
    unsafe { windows_sys::Win32::Foundation::LocalFree(args.cast()) };
    let executable = arguments.first()?.rsplit(['\\', '/']).next()?;
    if !executable.eq_ignore_ascii_case("svchost.exe") {
        return None;
    }
    arguments.windows(2).find_map(|pair| {
        (pair[0].eq_ignore_ascii_case("-k") && !pair[1].is_empty())
            .then(|| Arc::from(pair[1].as_str()))
    })
}

impl Service {
    pub fn status(&self) -> &'static str {
        match self.state {
            SERVICE_STOPPED => crate::i18n::text("已停止"),
            SERVICE_START_PENDING => crate::i18n::text("正在启动"),
            SERVICE_STOP_PENDING => crate::i18n::text("正在停止"),
            SERVICE_RUNNING => crate::i18n::text("正在运行"),
            SERVICE_CONTINUE_PENDING => crate::i18n::text("正在继续"),
            SERVICE_PAUSE_PENDING => crate::i18n::text("正在暂停"),
            SERVICE_PAUSED => crate::i18n::text("已暂停"),
            _ => crate::i18n::text("未知"),
        }
    }
}

struct Handle(SC_HANDLE);

impl Handle {
    fn open(access: u32) -> io::Result<Self> {
        Self::from_raw(unsafe { OpenSCManagerW(null(), null(), access) })
    }

    fn from_raw(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub fn enumerate() -> io::Result<Vec<Service>> {
    let manager = Handle::open(SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut scratch = vec![0_usize; 64 * 1024 / size_of::<usize>()];
    let mut resume = 0;
    let mut entries = Vec::new();
    loop {
        let previous = resume;
        let mut needed = 0;
        let mut count = 0;
        let bytes = scratch.len() * size_of::<usize>();
        let success = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                scratch.as_mut_ptr().cast(),
                bytes as u32,
                &mut needed,
                &mut count,
                &mut resume,
                null(),
            )
        };
        if success == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
                return Err(error);
            }
            if count == 0 {
                let size = (needed as usize).min(256 * 1024);
                if size <= bytes {
                    return Err(error);
                }
                scratch.resize(size.div_ceil(size_of::<usize>()), 0);
                resume = previous;
                continue;
            }
            if resume == previous {
                return Err(error);
            }
        }
        if count as usize > bytes / size_of::<ENUM_SERVICE_STATUS_PROCESSW>() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::i18n::text("无效的服务枚举数据"),
            ));
        }
        // The SCM fills this aligned buffer with records and their strings.
        let rows = unsafe {
            std::slice::from_raw_parts(
                scratch.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        entries.extend(rows.iter().map(|row| Service {
            name: unsafe { owned_wide(row.lpServiceName) }.into(),
            description: unsafe { owned_wide(row.lpDisplayName) }.into(),
            pid: row.ServiceStatusProcess.dwProcessId,
            state: row.ServiceStatusProcess.dwCurrentState,
            controls: row.ServiceStatusProcess.dwControlsAccepted,
            group: None,
        }));
        if success != 0 {
            return Ok(entries);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/services.rs"]
mod tests;

#[derive(Clone, Copy)]
pub enum Change {
    Start,
    Stop,
    Restart,
    Pause,
    Resume,
}

pub fn change(name: &str, change: Change) -> io::Result<()> {
    let manager = Handle::open(SC_MANAGER_CONNECT)?;
    let access = SERVICE_QUERY_STATUS
        | match change {
            Change::Start => SERVICE_START,
            Change::Stop => SERVICE_STOP,
            Change::Restart => SERVICE_START | SERVICE_STOP,
            Change::Pause | Change::Resume => SERVICE_PAUSE_CONTINUE,
        };
    let service =
        Handle::from_raw(unsafe { OpenServiceW(manager.0, wide(name).as_ptr(), access) })?;
    match change {
        Change::Start => start(&service),
        Change::Stop => control(&service, SERVICE_CONTROL_STOP),
        Change::Pause => control(&service, SERVICE_CONTROL_PAUSE),
        Change::Resume => control(&service, SERVICE_CONTROL_CONTINUE),
        Change::Restart => {
            if status(&service)? != SERVICE_STOPPED {
                control(&service, SERVICE_CONTROL_STOP)?;
                let until = Instant::now() + Duration::from_secs(10);
                while status(&service)? != SERVICE_STOPPED {
                    if Instant::now() >= until {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            crate::i18n::text("等待服务停止超时"),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
            start(&service)
        }
    }
}

fn start(service: &Handle) -> io::Result<()> {
    if unsafe { StartServiceW(service.0, 0, null()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn control(service: &Handle, code: u32) -> io::Result<()> {
    let mut result = SERVICE_STATUS::default();
    if unsafe { ControlService(service.0, code, &mut result) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn status(service: &Handle) -> io::Result<u32> {
    let mut result = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    let success = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut result as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    };
    if success != 0 {
        Ok(result.dwCurrentState)
    } else {
        Err(io::Error::last_os_error())
    }
}
