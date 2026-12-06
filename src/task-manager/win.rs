mod version;
pub use version::version_string;

use std::ffi::c_void;
use std::io;
use std::mem::transmute;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, NTSTATUS};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, MB_ICONERROR, MB_ICONINFORMATION, MessageBoxW,
    SetWindowTextW,
};
use windows_sys::core::{s, w};

pub const TITLE: &str = "Rust 任务管理器";

pub fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    let mut pointer = null_mut();
    let result = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut pointer) };
    let path =
        (result >= 0 && !pointer.is_null()).then(|| PathBuf::from(unsafe { owned_wide(pointer) }));
    unsafe { CoTaskMemFree(pointer.cast()) };
    path
}

pub type QuerySystem = unsafe extern "system" fn(i32, *mut c_void, u32, *mut u32) -> NTSTATUS;

pub fn system_information_query() -> Option<QuerySystem> {
    let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) };
    if ntdll.is_null() {
        return None;
    }
    let address = unsafe { GetProcAddress(ntdll, s!("NtQuerySystemInformation")) }?;
    // ntdll remains loaded for the life of the process.
    Some(unsafe { transmute::<unsafe extern "system" fn() -> isize, QuerySystem>(address) })
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn from_wide(text: &[u16]) -> String {
    let end = text
        .iter()
        .position(|code| *code == 0)
        .unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Copies a Win32-owned, null-terminated UTF-16 string while it remains valid.
pub unsafe fn owned_wide(text: windows_sys::core::PCWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut length = 0;
    unsafe {
        while length < 32768 && *text.add(length) != 0 {
            length += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
    }
}

pub fn window_text(window: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(window) }.clamp(0, 32767);
    let mut text = vec![0; length as usize + 1];
    unsafe { GetWindowTextW(window, text.as_mut_ptr(), length + 1) };
    from_wide(&text)
}

pub fn set_text(window: HWND, text: &str) {
    unsafe { SetWindowTextW(window, wide(text).as_ptr()) };
}

pub fn message(window: HWND, text: &str, error: bool) {
    let style = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe { MessageBoxW(window, wide(text).as_ptr(), wide(TITLE).as_ptr(), style) };
}

pub fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        // These handles are exclusively owned and closed with CloseHandle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

pub fn ticks(value: FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}
pub(crate) mod identity;
