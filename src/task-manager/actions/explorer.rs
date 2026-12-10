use super::*;
use windows_sys::Win32::System::RestartManager::*;
use windows_sys::Win32::UI::Shell::FOLDERID_Windows;

pub fn desktop_shell_pid() -> u32 {
    let mut pid = 0;
    let shell = unsafe { GetShellWindow() };
    if !shell.is_null() {
        unsafe { GetWindowThreadProcessId(shell, &mut pid) };
    }
    pid
}

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { RmEndSession(self.0) };
    }
}

fn checked(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

fn prepare(id: ProcessId) -> io::Result<Session> {
    if id.pid == 0 || id.pid != desktop_shell_pid() {
        return Err(io::Error::other(crate::i18n::text(
            "所选进程不是当前桌面的资源管理器",
        )));
    }
    let path = image_path(id)?;
    let expected = win::known_folder(&FOLDERID_Windows)
        .ok_or_else(io::Error::last_os_error)?
        .join("explorer.exe");
    if !path
        .to_string_lossy()
        .eq_ignore_ascii_case(&expected.to_string_lossy())
    {
        return Err(io::Error::other(crate::i18n::text(
            "无法验证 Windows 资源管理器的路径",
        )));
    }
    let target = RM_UNIQUE_PROCESS {
        dwProcessId: id.pid,
        ProcessStartTime: FILETIME {
            dwLowDateTime: id.started as u32,
            dwHighDateTime: (id.started >> 32) as u32,
        },
    };
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut handle = 0;
    checked(unsafe { RmStartSession(&mut handle, 0, key.as_mut_ptr()) })?;
    let session = Session(handle);
    checked(unsafe { RmRegisterResources(handle, 0, null(), 1, &target, 0, null()) })?;
    let (mut needed, mut count, mut reason) = (0, 1, 0);
    let mut info = RM_PROCESS_INFO::default();
    checked(unsafe { RmGetList(handle, &mut needed, &mut count, &mut info, &mut reason) })?;
    if count != 1
        || reason != 0
        || info.ApplicationType != RmExplorer
        || info.bRestartable == 0
        || info.Process.dwProcessId != id.pid
        || win::ticks(info.Process.ProcessStartTime) != id.started
        || desktop_shell_pid() != id.pid
    {
        return Err(io::Error::other(crate::i18n::text(
            "Windows 未确认此资源管理器可单独重新启动",
        )));
    }
    Ok(session)
}

pub fn restart_explorer(id: ProcessId) -> io::Result<()> {
    let session = prepare(id)?;
    let shutdown = checked(unsafe { RmShutdown(session.0, RmShutdownOnlyRegistered as u32, None) });
    // Recover any component already stopped, including after a partial shutdown.
    let restart = checked(unsafe { RmRestart(session.0, 0, None) });
    shutdown.and(restart)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/explorer.rs"]
mod tests;
