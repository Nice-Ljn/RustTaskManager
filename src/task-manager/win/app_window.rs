//! Associate a visible Shell frame with the process that supplies its content.
use super::{from_wide, known_folder, owned};
use std::{
    ffi::OsStr,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{Arc, OnceLock},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{Shell::FOLDERID_System, WindowsAndMessaging::*},
};
use windows_sys::core::w;

fn window_pid(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

fn class_is(window: HWND, name: &str) -> bool {
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    class[..len.max(0) as usize]
        .iter()
        .copied()
        .eq(name.encode_utf16())
}

fn is_system_frame_host(pid: u32) -> bool {
    static PATHS: OnceLock<Option<[PathBuf; 2]>> = OnceLock::new();
    let Some(paths) = PATHS.get_or_init(|| {
        let system = known_folder(&FOLDERID_System)?;
        Some([
            system.join("ApplicationFrameHost.exe"),
            system.parent()?.join("explorer.exe"),
        ])
    }) else {
        return false;
    };
    let Ok(process) = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
    else {
        return false;
    };
    let mut image = [0; 1024];
    let mut len = image.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, image.as_mut_ptr(), &mut len)
    } == 0
    {
        return false;
    }
    let image = from_wide(&image[..len as usize]);
    paths
        .iter()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(OsStr::new(&image)))
}

#[derive(Default)]
struct Content {
    frame_pid: u32,
    pid: Option<u32>,
    ambiguous: bool,
}

impl Content {
    fn include(&mut self, pid: u32) {
        if pid != 0 && pid != self.frame_pid {
            self.ambiguous |= self.pid.is_some_and(|previous| previous != pid);
            self.pid = Some(pid);
        }
    }

    fn owner(&self, current_frame_pid: u32) -> u32 {
        if self.ambiguous || current_frame_pid != self.frame_pid {
            return 0;
        }
        self.pid.unwrap_or(0)
    }
}

unsafe extern "system" fn core_window(child: HWND, param: LPARAM) -> i32 {
    let content = unsafe { &mut *(param as *mut Content) };
    if unsafe { IsWindowVisible(child) } != 0 && class_is(child, "Windows.UI.Core.CoreWindow") {
        content.include(window_pid(child));
    }
    i32::from(!content.ambiguous)
}

fn has_app_id(pid: u32, id: &str) -> bool {
    let Ok(process) = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
    else {
        return false;
    };
    let mut app_id = [0; 256];
    let mut length = app_id.len() as u32;
    let status = unsafe {
        GetApplicationUserModelId(process.as_raw_handle(), &mut length, app_id.as_mut_ptr())
    };
    status == 0 && from_wide(&app_id).eq_ignore_ascii_case(id)
}

fn detached_content(frame: HWND, content: &mut Content) {
    // Minimizing a UWP app can detach its CoreWindow to the desktop. The shell
    // keeps the package's app ID on the outer frame, even across sampler restarts.
    let Some(id) = super::identity::window_property(frame, 5).filter(|id| id.contains('!')) else {
        return;
    };
    let mut child = null_mut();
    loop {
        child =
            unsafe { FindWindowExW(null_mut(), child, w!("Windows.UI.Core.CoreWindow"), null()) };
        if child.is_null() {
            break;
        }
        let pid = window_pid(child);
        if pid != 0 && pid != content.frame_pid && has_app_id(pid, &id) && window_pid(child) == pid
        {
            content.include(pid);
            if content.ambiguous {
                break;
            }
        }
    }
}

/// Returns the app PID for a visible window. Keep the original frame HWND for
/// switching, minimising and restoring it. A shared or empty frame owns no app row.
pub(crate) fn owner(window: HWND) -> u32 {
    let pid = window_pid(window);
    if pid == 0 || !class_is(window, "ApplicationFrameWindow") || !is_system_frame_host(pid) {
        return pid;
    }
    let mut content = Content {
        frame_pid: pid,
        ..Default::default()
    };
    unsafe {
        EnumChildWindows(
            window,
            Some(core_window),
            (&mut content as *mut Content) as LPARAM,
        )
    };
    if content.pid.is_none() && unsafe { IsIconic(window) } != 0 {
        detached_content(window, &mut content);
    }
    content.owner(window_pid(window))
}

/// A single process can present several differently registered apps. Keep its
/// resources and process actions together if its windows disagree on an app ID.
pub(crate) fn identity(
    pid: u32,
    handles: impl Iterator<Item = isize>,
    process_id: Option<&Arc<str>>,
) -> (Option<Arc<str>>, bool) {
    let mut registrations = handles
        .filter(|&handle| handle != 0 && owner(handle as HWND) == pid)
        .filter_map(|handle| super::identity::window_property(handle as HWND, 5))
        .map(|id| id.to_lowercase());
    let Some(first) = registrations.next() else {
        return (process_id.filter(|id| !id.is_empty()).cloned(), false);
    };
    if registrations.any(|id| id != first) {
        return (None, true);
    }
    (Some(first.into()), false)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/frame-owner.rs"]
mod tests;
