use std::io;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::Arc;

use windows_sys::Win32::System::RemoteDesktop::{
    WTS_INFO_CLASS, WTS_SESSION_INFOW, WTSActive, WTSClientName, WTSConnected,
    WTSDisconnectSession, WTSDisconnected, WTSDomainName, WTSEnumerateSessionsW, WTSFreeMemory,
    WTSINFOW, WTSLogoffSession, WTSQuerySessionInformationW, WTSSessionInfo, WTSUserName,
};

use crate::model::Process;
use crate::win::{from_wide, owned_wide};
mod names;

#[derive(Clone)]
pub struct User {
    pub id: u32,
    pub account: Arc<str>,
    pub name: Arc<str>,
    pub session: Arc<str>,
    pub client: Arc<str>,
    pub status: &'static str,
    pub count: usize,
    pub cpu: Option<f64>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
    pub network: Option<u64>,
    pub gpu: AcceleratorUsage,
    pub npu: AcceleratorUsage,
    pub logon_time: Option<i64>,
    pub connected: bool,
}

#[derive(Clone, Default)]
pub struct AcceleratorUsage {
    pub percent: Option<f64>,
    pub engine: Option<Arc<str>>,
}

impl AcceleratorUsage {
    // Task Manager selects the busiest individual process and its matching engine per session.
    fn include(&mut self, value: Option<f64>, engine: &Option<Arc<str>>) {
        if let Some(value) = value {
            let percent = self.percent.get_or_insert(0.0);
            if value > *percent && engine.is_some() {
                *percent = value.min(100.0);
                self.engine.clone_from(engine);
            }
        }
    }
}

impl User {
    pub fn same_session(&self, other: &Self) -> bool {
        self.id == other.id && self.logon_time == other.logon_time && self.account == other.account
    }

    pub(crate) fn collect_usage(&mut self, processes: &[Process]) {
        for process in processes.iter().filter(|p| p.session == Some(self.id)) {
            self.count += 1;
            if let Some(value) = process.cpu {
                self.cpu = Some((self.cpu.unwrap_or_default() + value).min(100.0));
            }
            add(&mut self.memory, process.memory);
            add(&mut self.disk, process.disk);
            add(&mut self.network, process.network);
            self.gpu.include(process.gpu, &process.gpu_engine);
            self.npu.include(process.npu, &process.npu_engine);
        }
    }
}

struct Allocation<T>(*mut T);

impl<T> Drop for Allocation<T> {
    fn drop(&mut self) {
        unsafe { WTSFreeMemory(self.0.cast()) };
    }
}

pub fn enumerate(processes: &[Process], full_account_name: bool) -> io::Result<Vec<User>> {
    let mut pointer = null_mut::<WTS_SESSION_INFOW>();
    let mut count = 0;
    if unsafe { WTSEnumerateSessionsW(null_mut(), 0, 1, &mut pointer, &mut count) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if count == 0 || pointer.is_null() {
        if !pointer.is_null() {
            unsafe { WTSFreeMemory(pointer.cast()) };
        }
        return Ok(Vec::new());
    }
    let data = Allocation(pointer);
    let computer = names::computer_name();
    let rows = unsafe { std::slice::from_raw_parts(data.0, count as usize) };
    Ok(rows
        .iter()
        .filter_map(|row| {
            let id = row.SessionId;
            let username = text(id, WTSUserName)?;
            if username.is_empty() || id == 0 {
                return None;
            }
            let domain = text(id, WTSDomainName).unwrap_or_default();
            let account = if domain.is_empty() {
                username.clone()
            } else {
                format!("{domain}\\{username}")
            };
            let name = names::display(&username, &domain, &computer, full_account_name);
            let mut user = User {
                id,
                account: account.into(),
                name: name.into(),
                session: unsafe { owned_wide(row.pWinStationName) }.into(),
                client: text(id, WTSClientName).unwrap_or_default().into(),
                status: if row.State == WTSActive {
                    crate::i18n::text("活动")
                } else if row.State == WTSConnected {
                    crate::i18n::text("已连接")
                } else if row.State == WTSDisconnected {
                    crate::i18n::text("已断开")
                } else {
                    crate::i18n::text("等待连接")
                },
                count: 0,
                cpu: None,
                memory: None,
                disk: None,
                network: None,
                gpu: AcceleratorUsage::default(),
                npu: AcceleratorUsage::default(),
                logon_time: logon_time(id),
                connected: row.State == WTSActive || row.State == WTSConnected,
            };
            user.collect_usage(processes);
            Some(user)
        })
        .collect())
}

fn add(total: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or_default().saturating_add(value));
    }
}

fn text(id: u32, kind: WTS_INFO_CLASS) -> Option<String> {
    let mut pointer = null_mut::<u16>();
    let mut bytes = 0;
    if unsafe { WTSQuerySessionInformationW(null_mut(), id, kind, &mut pointer, &mut bytes) } == 0
        || pointer.is_null()
    {
        return None;
    }
    let data = Allocation(pointer);
    Some(from_wide(unsafe {
        std::slice::from_raw_parts(data.0, bytes as usize / 2)
    }))
}

pub(crate) fn logon_time(id: u32) -> Option<i64> {
    let mut pointer = null_mut::<u16>();
    let mut bytes = 0;
    if unsafe {
        WTSQuerySessionInformationW(null_mut(), id, WTSSessionInfo, &mut pointer, &mut bytes)
    } == 0
        || pointer.is_null()
    {
        return None;
    }
    let data = Allocation(pointer);
    if bytes as usize >= size_of::<WTSINFOW>() {
        let info = unsafe { data.0.cast::<WTSINFOW>().read_unaligned() };
        if info.SessionId == id && info.LogonTime > 0 {
            return Some(info.LogonTime);
        }
    }
    None
}

pub fn end_session(user: &User, logoff: bool) -> io::Result<()> {
    let id = user.id;
    validate(user)?;
    let success = unsafe {
        if logoff {
            WTSLogoffSession(null_mut(), id, 0)
        } else {
            WTSDisconnectSession(null_mut(), id, 0)
        }
    };
    if success != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn validate(user: &User) -> io::Result<()> {
    let id = user.id;
    if user.logon_time.is_none() || user.logon_time != logon_time(id) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("无法验证原用户会话"),
        ));
    }
    Ok(())
}

pub fn current_session() -> Option<u32> {
    let mut id = 0;
    (unsafe {
        windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut id)
    } != 0)
        .then_some(id)
}

pub fn can_switch_account(user: &User) -> bool {
    user.logon_time.is_some()
        && current_session().is_some_and(|current| current != user.id)
        && !fast_switching_hidden()
}

fn fast_switching_hidden() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let mut policy = 0u32;
    let mut bytes = size_of_val(&policy) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System"),
            windows_sys::w!("HideFastUserSwitching"),
            RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            (&mut policy as *mut u32).cast(),
            &mut bytes,
        ) == 0
            && policy != 0
    }
}

pub fn switch_account(user: &User) -> io::Result<()> {
    validate(user)?;
    if !can_switch_account(user) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    type Switch = unsafe extern "system" fn(windows_sys::Win32::Foundation::HANDLE, u32) -> u8;
    let library = crate::win::SystemLibrary::load(windows_sys::w!("winsta.dll"))
        .ok_or_else(io::Error::last_os_error)?;
    let switch: Switch = unsafe {
        std::mem::transmute(
            library
                .symbol(c"WinStationConnectAndLockDesktop")
                .ok_or_else(io::Error::last_os_error)?,
        )
    };
    if unsafe { switch(null_mut(), user.id) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn connect(user: &User, password: &[u16]) -> io::Result<()> {
    use windows_sys::Win32::System::RemoteDesktop::WTSConnectSessionW;
    validate(user)?;
    let current = current_session().ok_or_else(io::Error::last_os_error)?;
    if current == user.id || password.last() != Some(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("无效的会话连接请求"),
        ));
    }
    if unsafe { WTSConnectSessionW(user.id, current, password.as_ptr(), 0) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn send_message(user: &User, message: &[u16]) -> io::Result<()> {
    use windows_sys::Win32::{
        System::RemoteDesktop::WTSSendMessageW,
        UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK},
    };
    validate(user)?;
    if message.last() != Some(&0) || message.len() < 2 || message.len() > 16385 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("请输入消息"),
        ));
    }
    let title = crate::win::wide(crate::i18n::text("任务管理器"));
    let mut response = 0;
    if unsafe {
        WTSSendMessageW(
            null_mut(),
            user.id,
            title.as_ptr(),
            ((title.len() - 1) * 2) as u32,
            message.as_ptr(),
            ((message.len() - 1) * 2) as u32,
            MB_OK | MB_ICONINFORMATION,
            30,
            &mut response,
            0,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
