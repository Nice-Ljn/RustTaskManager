//! Use the same per-user command history and MRU ordering as the Shell Run dialog.
use crate::win::{SystemLibrary, from_wide, wide};
use std::{
    ffi::c_void,
    mem::{size_of, transmute},
    ptr::null_mut,
};
use windows_sys::Win32::{Foundation::HANDLE, System::Registry::*};
use windows_sys::core::{PCWSTR, w};

const SHELL_RUN_MRU: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU");

#[repr(C)]
struct MruInfo {
    size: u32,
    capacity: u32,
    flags: u32,
    key: HKEY,
    subkey: PCWSTR,
    compare: *mut c_void,
}

struct List {
    _library: SystemLibrary,
    handle: HANDLE,
    add: unsafe extern "system" fn(HANDLE, PCWSTR) -> i32,
    enumerate: unsafe extern "system" fn(HANDLE, i32, *mut c_void, u32) -> i32,
    free: unsafe extern "system" fn(HANDLE),
}

impl Drop for List {
    fn drop(&mut self) {
        unsafe { (self.free)(self.handle) };
    }
}

impl List {
    fn open(subkey: PCWSTR) -> Option<Self> {
        let library = SystemLibrary::load(w!("comctl32.dll"))?;
        unsafe {
            type Create = unsafe extern "system" fn(*const MruInfo) -> HANDLE;
            let create: Create = transmute(library.ordinal(400)?);
            let add: unsafe extern "system" fn(HANDLE, PCWSTR) -> i32 =
                transmute(library.ordinal(401)?);
            let enumerate: unsafe extern "system" fn(HANDLE, i32, *mut c_void, u32) -> i32 =
                transmute(library.ordinal(403)?);
            let free: unsafe extern "system" fn(HANDLE) = transmute(library.ordinal(152)?);
            let info = MruInfo {
                size: size_of::<MruInfo>() as u32,
                capacity: 26,
                flags: 0,
                key: HKEY_CURRENT_USER,
                subkey,
                compare: null_mut(),
            };
            let handle = create(&info);
            if handle.is_null() {
                return None;
            }
            Some(Self {
                _library: library,
                handle,
                add,
                enumerate,
                free,
            })
        }
    }

    fn entries(&self) -> Vec<String> {
        let mut result = Vec::new();
        let mut buffer = vec![0u16; 32768];
        for index in 0..26 {
            buffer[0] = 0;
            if unsafe {
                (self.enumerate)(
                    self.handle,
                    index,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 2) as u32,
                )
            } < 0
            {
                break;
            }
            let raw = from_wide(&buffer);
            let command = raw.strip_suffix(r"\1").unwrap_or(&raw);
            if !command.is_empty() {
                result.push(command.to_owned());
            }
        }
        result
    }

    fn insert(&self, command: &str) {
        let value = wide(&format!(r"{command}\1"));
        unsafe { (self.add)(self.handle, value.as_ptr()) };
    }
}

fn dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = 4;
    (unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    } == 0)
        .then_some(value)
}

fn tracking() -> bool {
    let policy = w!(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .all(|root| {
            dword(root, policy, w!("NoRecentDocsHistory")).unwrap_or(0) == 0
                && dword(root, policy, w!("NoInstrumentation")).unwrap_or(0) == 0
        })
        && dword(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            w!("Start_TrackProgs"),
        ) != Some(0)
}

pub(super) fn recent() -> Vec<String> {
    if tracking() {
        read_existing(SHELL_RUN_MRU)
    } else {
        Vec::new()
    }
}

fn read_existing(subkey: PCWSTR) -> Vec<String> {
    let mut bytes = 0;
    if unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            w!("MRUList"),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    } != 0
        || bytes <= 2
    {
        return Vec::new();
    }
    List::open(subkey).map_or_else(Vec::new, |list| list.entries())
}

pub(super) fn remember(command: &str) {
    if tracking()
        && !command.is_empty()
        && let Some(list) = List::open(SHELL_RUN_MRU)
    {
        list.insert(command);
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/run-history.rs"]
mod tests;
