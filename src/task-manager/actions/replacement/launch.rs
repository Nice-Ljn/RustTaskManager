use super::{ACTIVATE, ENTRY, system_targets};
use crate::win::{owned, wide};
use std::{
    io,
    mem::size_of,
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, HWND},
    Security::*,
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};

pub fn activate_or_launch() -> io::Result<bool> {
    if crate::actions::elevation::is_elevated()? {
        launch_as_desktop_user()?;
        return Ok(true);
    }
    let own = std::env::current_exe()?;
    let sid = crate::panels::startup::impact::process_sid(unsafe { GetCurrentProcess() })?;
    let mut window = null_mut();
    for _ in 0..64 {
        window = unsafe {
            FindWindowExW(
                null_mut(),
                window,
                wide("RustTaskManagerWindow").as_ptr(),
                null(),
            )
        };
        if window.is_null() {
            break;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid == unsafe { GetCurrentProcessId() } {
            continue;
        }
        let Ok(process) = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        else {
            continue;
        };
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
        } == 0
            || !crate::win::from_wide(&path[..length as usize])
                .eq_ignore_ascii_case(&own.to_string_lossy())
            || crate::panels::startup::impact::process_sid(process.as_raw_handle())
                .ok()
                .as_deref()
                != Some(&sid)
        {
            continue;
        }
        unsafe { AllowSetForegroundWindow(pid) };
        let mut result = 0;
        if unsafe {
            SendMessageTimeoutW(
                window,
                ACTIVATE,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                1000,
                &mut result,
            )
        } != 0
            && result == 1
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn activate_window(window: HWND) {
    unsafe {
        ShowWindow(
            window,
            if IsIconic(window) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetWindowPos(
            window,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        SetForegroundWindow(window);
    }
}

fn shell_token() -> io::Result<std::os::windows::io::OwnedHandle> {
    let shell = unsafe { GetShellWindow() };
    let mut pid = 0;
    if shell.is_null() || unsafe { GetWindowThreadProcessId(shell, &mut pid) } == 0 {
        return Err(io::Error::other(crate::i18n::text(
            "无法找到普通权限的桌面会话，请先启动 Windows 资源管理器",
        )));
    }
    let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut token = null_mut();
    if unsafe {
        OpenProcessToken(
            process.as_raw_handle(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    ordinary_primary(token.as_raw_handle())
}

fn ordinary_primary(token: HANDLE) -> io::Result<std::os::windows::io::OwnedHandle> {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut bytes = 0;
    if unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if elevation.TokenIsElevated != 0 {
        return Err(io::Error::other(crate::i18n::text(
            "桌面会话已提升权限，无法按普通权限启动任务管理器",
        )));
    }
    let mut primary = null_mut();
    if unsafe {
        DuplicateTokenEx(
            token,
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY,
            null(),
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    owned(primary)
}

fn desktop_token() -> io::Result<std::os::windows::io::OwnedHandle> {
    if let Ok(token) = shell_token() {
        return Ok(token);
    }
    // Explorer may itself need to be restarted. Use this account's linked
    // ordinary token when no desktop token is available.
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let mut linked = TOKEN_LINKED_TOKEN::default();
    let mut bytes = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenLinkedToken,
            (&mut linked as *mut TOKEN_LINKED_TOKEN).cast(),
            size_of::<TOKEN_LINKED_TOKEN>() as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::other(crate::i18n::text(
            "无法取得普通权限令牌，可使用 --restore-system-task-manager 恢复系统入口",
        )));
    }
    let linked = owned(linked.LinkedToken)?;
    ordinary_primary(linked.as_raw_handle())
}

fn launch_as_desktop_user() -> io::Result<()> {
    struct Environment(*mut std::ffi::c_void);
    impl Drop for Environment {
        fn drop(&mut self) {
            unsafe { DestroyEnvironmentBlock(self.0) };
        }
    }
    let token = desktop_token()?;
    let mut environment = null_mut();
    if unsafe { CreateEnvironmentBlock(&mut environment, token.as_raw_handle(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let environment = Environment(environment);
    let exe = std::env::current_exe()?;
    let target = system_targets()
        .into_iter()
        .next()
        .ok_or_else(|| io::Error::other(crate::i18n::text("无法定位系统任务管理器")))?;
    let application = wide(&exe.to_string_lossy());
    let mut command = wide(&format!(
        "\"{}\" {ENTRY} \"{}\"",
        exe.display(),
        target.display()
    ));
    let mut desktop = wide(r"winsta0\default");
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWNORMAL as u16,
        lpDesktop: desktop.as_mut_ptr(),
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    if unsafe {
        CreateProcessWithTokenW(
            token.as_raw_handle(),
            0,
            application.as_ptr(),
            command.as_mut_ptr(),
            CREATE_UNICODE_ENVIRONMENT,
            environment.0,
            null(),
            &startup,
            &mut process,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let _thread = owned(process.hThread as HANDLE)?;
    let _process = owned(process.hProcess as HANDLE)?;
    unsafe { AllowSetForegroundWindow(process.dwProcessId) };
    Ok(())
}
