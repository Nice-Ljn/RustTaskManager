//! Hand the selected process to Windows' registered JIT debugger.
use super::{check_critical, live_process};
use crate::model::ProcessId;
use std::{io, os::windows::io::AsRawHandle, ptr::null_mut};
use windows::Win32::System::{
    Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    Variant::VARIANT,
    Wmi::{
        IWbemLocator, IWbemServices, WBEM_FLAG_CONNECT_USE_MAX_WAIT,
        WBEM_FLAG_RETURN_WBEM_COMPLETE, WbemLocator,
    },
};
use windows::core::{BSTR, w};
use windows_sys::Win32::System::{
    Registry::*, SystemInformation::IMAGE_FILE_MACHINE_I386, Threading::IsWow64Process2,
};

pub fn registered(id: ProcessId) -> bool {
    let Ok(process) = live_process(id, 0) else {
        return false;
    };
    let (mut target, mut native) = (0, 0);
    if unsafe { IsWow64Process2(process.as_raw_handle(), &mut target, &mut native) } == 0 {
        return false;
    }
    let machine = if target == 0 { native } else { target };
    let view = if machine == IMAGE_FILE_MACHINE_I386 {
        RRF_SUBKEY_WOW6432KEY
    } else {
        RRF_SUBKEY_WOW6464KEY
    };
    let mut size = 0;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AeDebug"),
            windows_sys::w!("Debugger"),
            view | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            null_mut(),
            null_mut(),
            &mut size,
        ) == 0
            && size > 2
    }
}

fn services() -> windows::core::Result<IWbemServices> {
    let empty = BSTR::default();
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        locator.ConnectServer(
            &BSTR::from(r"ROOT\CIMV2"),
            &empty,
            &empty,
            &empty,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &empty,
            None,
        )
    }
}

fn invoke(pid: u32) -> windows::core::Result<u32> {
    let path = BSTR::from(format!(r#"Win32_Process.Handle="{pid}""#));
    let mut result = None;
    let mut value = VARIANT::default();
    unsafe {
        services()?.ExecMethod(
            &path,
            &BSTR::from("AttachDebugger"),
            WBEM_FLAG_RETURN_WBEM_COMPLETE,
            None,
            None,
            Some(&mut result),
            None,
        )?;
        result.ok_or_else(windows::core::Error::empty)?.Get(
            w!("ReturnValue"),
            0,
            &mut value,
            None,
            None,
        )?;
    }
    u32::try_from(&value)
}

pub fn attach(id: ProcessId) -> io::Result<()> {
    // Keep the kernel process object alive across the PID-based WMI call.
    let handle = live_process(id, 0)?;
    check_critical(&handle)?;
    match invoke(id.pid).map_err(io::Error::other)? {
        0 => Ok(()),
        2 | 3 => Err(io::Error::from_raw_os_error(5)),
        9 => Err(io::Error::from(io::ErrorKind::NotFound)),
        code => Err(io::Error::other(crate::local_format!(
            "Windows 无法启动调试器 ({code})",
            "Windows 無法啟動調試器 ({code})",
            "Windows could not start the debugger ({code})"
        ))),
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/debugger.rs"]
mod tests;
