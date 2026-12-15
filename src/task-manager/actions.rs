use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::slice;

use windows_sys::Win32::Foundation::{FILETIME, HINSTANCE, HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, IsDlgButtonChecked};
use windows_sys::Win32::UI::Shell::{
    CommandLineToArgvW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::model::{Process, ProcessId};
use crate::win::{self, owned, wide};

mod affinity;
pub mod debugger;
mod dump;
pub use dump::{KernelDump, write_dump};
pub mod diagnostics;
pub mod efficiency;
pub mod elevation;
mod explorer;
mod history_app;
mod run_history;
pub use history_app::{
    HistoryLaunch, activate_app, history_file, history_search, open_history_app,
};
pub mod inspection;
pub mod privileged;
pub mod replacement;
pub mod session_dialog;
pub mod verification;
pub use affinity::affinity_dialog;
pub use explorer::{desktop_shell_pid, restart_explorer};

#[cfg(test)]
#[path = "../../tests/task-manager/actions.rs"]
mod tests;

pub(crate) fn live_process(id: ProcessId, access: u32) -> io::Result<OwnedHandle> {
    let handle =
        owned(unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION, 0, id.pid) })?;
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if id.started == 0 || win::ticks(start) != id.started {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("原进程已退出或无法验证其身份"),
        ));
    }
    Ok(handle)
}

fn check_critical(handle: &OwnedHandle) -> io::Result<()> {
    let mut critical = 0;
    if unsafe { IsProcessCritical(handle.as_raw_handle(), &mut critical) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if critical != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            crate::i18n::text("此操作可能导致 Windows 停止运行"),
        ));
    }
    Ok(())
}

pub fn end_task(id: ProcessId) -> io::Result<()> {
    let handle = live_process(id, PROCESS_TERMINATE)?;
    check_critical(&handle)?;
    if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn process_tree(root: ProcessId, processes: &[Process]) -> Vec<ProcessId> {
    let mut tree = vec![root];
    let mut index = 0;
    while let Some(parent) = tree.get(index).copied() {
        tree.extend(processes.iter().filter_map(|row| {
            (row.parent_pid == parent.pid
                && row.id.pid != parent.pid
                && row.id.started > parent.started)
                .then_some(row.id)
        }));
        index += 1;
    }
    tree
}

pub fn end_tree(tree: &[ProcessId]) -> io::Result<()> {
    // Open and validate each process before terminating any member of the tree.
    let handles = tree
        .iter()
        .map(|&id| {
            let handle = live_process(id, PROCESS_TERMINATE)?;
            check_critical(&handle)?;
            Ok(handle)
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut failure = None;
    for handle in handles.iter().rev() {
        if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
            failure = Some(io::Error::last_os_error());
        }
    }
    failure.map_or(Ok(()), Err)
}

pub const PRIORITIES: [(u32, &str); 6] = [
    (REALTIME_PRIORITY_CLASS, "实时"),
    (HIGH_PRIORITY_CLASS, "高"),
    (ABOVE_NORMAL_PRIORITY_CLASS, "高于正常"),
    (NORMAL_PRIORITY_CLASS, "正常"),
    (BELOW_NORMAL_PRIORITY_CLASS, "低于正常"),
    (IDLE_PRIORITY_CLASS, "低"),
];

pub fn priority_name(priority: u32) -> Option<&'static str> {
    PRIORITIES
        .iter()
        .find_map(|&(code, name)| (priority == code).then(|| crate::i18n::text(name)))
}

pub fn change_priority(id: ProcessId, priority: u32) -> io::Result<()> {
    let handle = live_process(id, PROCESS_SET_INFORMATION)?;
    check_critical(&handle)?;
    if unsafe { SetPriorityClass(handle.as_raw_handle(), priority) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn set_virtualization(id: ProcessId, enabled: bool) -> io::Result<()> {
    use windows_sys::Win32::Security::{
        GetTokenInformation, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_QUERY,
        TokenVirtualizationAllowed, TokenVirtualizationEnabled,
    };
    let process = live_process(id, 0)?;
    let mut machine = 0;
    let mut native = 0;
    if unsafe { IsWow64Process2(process.as_raw_handle(), &mut machine, &mut native) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Tokens can retain the allowed bit on native 64-bit processes even though
    // Windows only implements UAC file/registry virtualization for 32-bit apps.
    let architecture = if machine == 0 { native } else { machine };
    if architecture != windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_I386 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            crate::i18n::text("此体系结构不支持 UAC 虚拟化"),
        ));
    }
    let mut token = std::ptr::null_mut();
    if unsafe {
        OpenProcessToken(
            process.as_raw_handle(),
            TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
            &mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let mut allowed = 0u32;
    let mut returned = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenVirtualizationAllowed,
            (&mut allowed as *mut u32).cast(),
            4,
            &mut returned,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if returned != 4 || allowed == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            crate::i18n::text("Windows 不允许此进程使用 UAC 虚拟化"),
        ));
    }
    let value = u32::from(enabled);
    if unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenVirtualizationEnabled,
            (&value as *const u32).cast(),
            4,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn apply_efficiency(handle: &OwnedHandle, former_priority: Option<u32>) -> io::Result<Option<u32>> {
    let handle = handle.as_raw_handle();
    let mut power = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    if unsafe {
        GetProcessInformation(
            handle,
            ProcessPowerThrottling,
            (&mut power as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
            size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let enabling = power.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED == 0;
    let previous = unsafe { GetPriorityClass(handle) };
    if previous == 0 {
        return Err(io::Error::last_os_error());
    }
    let next = if enabling {
        IDLE_PRIORITY_CLASS
    } else {
        former_priority.unwrap_or({
            if previous == IDLE_PRIORITY_CLASS {
                NORMAL_PRIORITY_CLASS
            } else {
                previous
            }
        })
    };
    if unsafe { SetPriorityClass(handle, next) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Task Manager releases control of execution speed when efficiency mode is turned off.
    power.ControlMask = if enabling {
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
    } else {
        0
    };
    power.StateMask = power.ControlMask;
    if unsafe {
        SetProcessInformation(
            handle,
            ProcessPowerThrottling,
            (&power as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size,
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        unsafe { SetPriorityClass(handle, previous) };
        return Err(error);
    }
    Ok(enabling.then_some(previous))
}

#[derive(Clone, Copy)]
pub enum WindowAction {
    Switch,
    Front,
    Minimize,
    Maximize,
}

pub fn switch_to(id: ProcessId, window: HWND) -> io::Result<()> {
    window_action(id, window, WindowAction::Switch)
}

pub fn window_action(id: ProcessId, window: HWND, action: WindowAction) -> io::Result<()> {
    let _handle = live_process(id, 0)?;
    if crate::win::app_window::owner(window) != id.pid {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("窗口已关闭"),
        ));
    }
    unsafe {
        match action {
            WindowAction::Switch => {
                if IsIconic(window) != 0 {
                    ShowWindowAsync(window, SW_RESTORE);
                }
                if SetForegroundWindow(window) == 0 && GetForegroundWindow() != window {
                    return Err(io::Error::from(io::ErrorKind::PermissionDenied));
                }
            }
            WindowAction::Front => {
                if SetWindowPos(
                    window,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            WindowAction::Minimize | WindowAction::Maximize => {
                let show = if matches!(action, WindowAction::Minimize) {
                    SW_MINIMIZE
                } else {
                    SW_MAXIMIZE
                };
                if ShowWindowAsync(window, show) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
    }
    Ok(())
}

pub fn image_path(id: ProcessId) -> io::Result<OsString> {
    let handle = live_process(id, 0)?;
    process_image_path(&handle)
}

fn process_image_path(handle: &OwnedHandle) -> io::Result<OsString> {
    let mut path = vec![0; 32768];
    let mut length = path.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(OsString::from_wide(&path[..length as usize]))
}

pub fn open_file_location(window: HWND, id: ProcessId) -> io::Result<()> {
    open_path_location(window, &image_path(id)?)
}

pub fn open_path_location(window: HWND, path: &OsStr) -> io::Result<()> {
    let mut args = OsString::from("/select,\"");
    args.push(path);
    args.push("\"");
    shell(window, "open", OsStr::new("explorer.exe"), Some(&args))
}

pub fn properties(window: HWND, id: ProcessId) -> io::Result<()> {
    file_properties(window, &image_path(id)?)
}

pub fn file_properties(window: HWND, path: &OsStr) -> io::Result<()> {
    let path = os_wide(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        hwnd: window,
        lpVerb: windows_sys::core::w!("properties"),
        lpFile: path.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn manage_users(window: HWND) -> io::Result<()> {
    let system = win::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_System)
        .ok_or_else(|| io::Error::other(crate::i18n::text("无法找到 Windows 系统目录")))?;
    shell(
        window,
        "open",
        system.join("control.exe").as_os_str(),
        Some(OsStr::new("/name Microsoft.UserAccounts")),
    )
}

pub fn feedback(window: HWND) -> io::Result<()> {
    shell(
        window,
        "open",
        OsStr::new("feedback-hub:?contextId=122"),
        None,
    )
}

pub fn startup_settings(window: HWND) -> io::Result<()> {
    shell(window, "open", OsStr::new("ms-settings:startupapps"), None)
}

pub fn services_console(window: HWND) -> io::Result<()> {
    let root = std::env::var_os("SystemRoot").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("无法找到 Windows 系统目录"),
        )
    })?;
    let file = Path::new(&root).join("System32").join("services.msc");
    shell(window, "open", file.as_os_str(), None)
}

pub fn resource_monitor(window: HWND) -> io::Result<()> {
    let root = std::env::var_os("SystemRoot").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("无法找到 Windows 系统目录"),
        )
    })?;
    shell(
        window,
        "open",
        Path::new(&root)
            .join("System32")
            .join("resmon.exe")
            .as_os_str(),
        None,
    )
}

pub fn search_online(window: HWND, name: &str) -> io::Result<()> {
    use std::fmt::Write;
    let mut url = String::from("https://www.bing.com/search?q=");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    shell(window, "open", OsStr::new(&url), None)
}

fn os_wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn shell(window: HWND, verb: &str, file: &OsStr, args: Option<&OsStr>) -> io::Result<()> {
    let args = args.map(os_wide);
    let result = unsafe {
        ShellExecuteW(
            window,
            wide(verb).as_ptr(),
            os_wide(file).as_ptr(),
            args.as_ref().map_or(null(), |args| args.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(io::Error::other(crate::local_format!(
            "Windows 无法执行该操作（ShellExecuteW 返回 {}）",
            "Windows 無法執行該操作（ShellExecuteW 返回 {}）",
            "Windows could not complete the operation (ShellExecuteW returned {})",
            result as isize
        )));
    }
    Ok(())
}

const RUN_COMMAND: i32 = 101;
const RUN_ADMIN: i32 = 102;
const RUN_BROWSE: i32 = 103;

pub(crate) fn push_dword(template: &mut Vec<u16>, value: u32) {
    template.extend([value as u16, (value >> 16) as u16]);
}

pub(crate) fn push_text(template: &mut Vec<u16>, value: &str) {
    template.extend(value.encode_utf16().chain([0]));
}

fn run_template() -> Vec<u32> {
    const BUTTON: u16 = 0x80;
    const COMBOBOX: u16 = 0x85;
    const STATIC: u16 = 0x82;
    let mut template = Vec::with_capacity(256);
    push_dword(
        &mut template,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_SETFONT as u32,
    );
    push_dword(&mut template, 0);
    template.extend([6, 0, 0, 275, 83, 0, 0]);
    push_text(&mut template, crate::i18n::text("运行新任务"));
    template.push(9);
    push_text(&mut template, "Segoe UI");
    let common = WS_CHILD | WS_VISIBLE;
    let tab = common | WS_TABSTOP;
    for (style, [x, y, width, height], id, class, title) in [
        (
            common,
            [8, 10, 250, 12],
            0xffff,
            STATIC,
            crate::i18n::text("输入程序或文档的名称，Windows 将打开它。"),
        ),
        (
            tab | WS_VSCROLL | CBS_DROPDOWN as u32 | CBS_AUTOHSCROLL as u32,
            [8, 25, 254, 110],
            RUN_COMMAND as u16,
            COMBOBOX,
            "",
        ),
        (
            tab | BS_AUTOCHECKBOX as u32,
            [8, 44, 250, 12],
            RUN_ADMIN as u16,
            BUTTON,
            crate::i18n::text("以管理员权限创建此任务"),
        ),
        (
            tab | BS_DEFPUSHBUTTON as u32,
            [98, 62, 50, 14],
            IDOK as u16,
            BUTTON,
            crate::i18n::text("确定"),
        ),
        (
            tab,
            [155, 62, 50, 14],
            IDCANCEL as u16,
            BUTTON,
            crate::i18n::text("取消"),
        ),
        (
            tab,
            [212, 62, 50, 14],
            RUN_BROWSE as u16,
            BUTTON,
            crate::i18n::text("浏览…"),
        ),
    ] {
        if template.len() % 2 != 0 {
            template.push(0);
        }
        push_dword(&mut template, style);
        push_dword(&mut template, 0);
        template.extend([x, y, width, height, id, 0xffff, class]);
        push_text(&mut template, title);
        template.push(0);
    }
    template
        .chunks(2)
        .map(|chunk| u32::from(chunk[0]) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 16))
        .collect()
}

pub fn run_new_task(instance: HINSTANCE, owner: HWND) -> io::Result<()> {
    let template = run_template();
    let result = unsafe {
        DialogBoxIndirectParamW(
            instance,
            template.as_ptr().cast(),
            owner,
            Some(run_dialog),
            0,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

unsafe extern "system" fn run_dialog(window: HWND, msg: u32, wparam: WPARAM, _: LPARAM) -> isize {
    let edit = unsafe { GetDlgItem(window, RUN_COMMAND) };
    if msg == WM_INITDIALOG {
        for command in run_history::recent() {
            unsafe { SendMessageW(edit, CB_ADDSTRING, 0, wide(&command).as_ptr() as LPARAM) };
        }
        unsafe { SendMessageW(edit, CB_LIMITTEXT, 32767, 0) };
        return 1;
    }
    if msg != WM_COMMAND {
        return 0;
    }
    match (wparam & 0xffff) as i32 {
        IDOK => {
            let input = win::window_text(edit);
            let admin = unsafe { IsDlgButtonChecked(window, RUN_ADMIN) } == BST_CHECKED;
            match launch_command(window, input.trim(), admin) {
                Ok(()) => {
                    run_history::remember(input.trim());
                    unsafe { EndDialog(window, 1) };
                }
                Err(error) => win::message(window, &error.to_string(), true),
            }
        }
        IDCANCEL => {
            unsafe { EndDialog(window, 0) };
        }
        RUN_BROWSE => {
            if let Some(path) = choose_path(window, None) {
                let mut command = OsString::from("\"");
                command.push(path);
                command.push("\"");
                unsafe { SetWindowTextW(edit, os_wide(&command).as_ptr()) };
            }
        }
        _ => return 0,
    }
    1
}

fn launch_command(window: HWND, input: &str, admin: bool) -> io::Result<()> {
    if input.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("请输入程序或文档的名称"),
        ));
    }
    let verb = if admin { "runas" } else { "open" };
    let clean_path = input.trim_matches('"');
    if Path::new(clean_path).exists() {
        return shell(window, verb, OsStr::new(clean_path), None);
    }

    if !admin {
        // Let Windows parse the command and preserve its argument quoting.
        let mut command = wide(input);
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut child = PROCESS_INFORMATION::default();
        if unsafe {
            CreateProcessW(
                null(),
                command.as_mut_ptr(),
                null(),
                null(),
                0,
                0,
                null(),
                null(),
                &startup,
                &mut child,
            )
        } != 0
        {
            let _process = owned(child.hProcess);
            let _thread = owned(child.hThread);
            return Ok(());
        }
    }

    let mut count = 0;
    let args = unsafe { CommandLineToArgvW(wide(input).as_ptr(), &mut count) };
    if args.is_null() {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe {
        let first = *args;
        let length = (0..).take_while(|offset| *first.add(*offset) != 0).count();
        OsString::from_wide(slice::from_raw_parts(first, length))
    };
    unsafe { windows_sys::Win32::Foundation::LocalFree(args.cast()) };
    let tail = if let Some(quoted) = input.strip_prefix('"') {
        quoted
            .split_once('"')
            .map_or("", |(_, args)| args.trim_start())
    } else {
        input
            .split_once(char::is_whitespace)
            .map_or("", |(_, args)| args.trim_start())
    };
    shell(
        window,
        verb,
        &file,
        (!tail.is_empty()).then(|| OsStr::new(tail)),
    )
}

fn choose_path(owner: HWND, save_name: Option<&str>) -> Option<PathBuf> {
    let mut path = vec![0; 32768];
    let filter = if let Some(name) = save_name {
        let name = wide(name);
        path[..name.len()].copy_from_slice(&name);
        wide(crate::i18n::text("内存转储 (*.dmp)\0*.dmp\0\0"))
    } else {
        wide(crate::i18n::text("所有文件 (*.*)\0*.*\0\0"))
    };
    let extension = wide("dmp");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    let result = unsafe {
        if save_name.is_some() {
            dialog.Flags |= OFN_OVERWRITEPROMPT;
            dialog.lpstrDefExt = extension.as_ptr();
            GetSaveFileNameW(&mut dialog)
        } else {
            dialog.Flags |= OFN_FILEMUSTEXIST;
            GetOpenFileNameW(&mut dialog)
        }
    };
    (result != 0).then(|| {
        let end = path
            .iter()
            .position(|code| *code == 0)
            .unwrap_or(path.len());
        PathBuf::from(OsString::from_wide(&path[..end]))
    })
}

pub fn kernel_dump_path(owner: HWND, mode: KernelDump) -> Option<PathBuf> {
    choose_path(owner, Some(mode.filename()))
}

pub fn dump_path(owner: HWND, id: ProcessId) -> Option<PathBuf> {
    choose_path(owner, Some(&format!("process-{}.dmp", id.pid)))
}
