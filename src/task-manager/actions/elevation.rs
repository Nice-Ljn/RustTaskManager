//! User-initiated elevation through Windows UAC; no persistent privileged helper.
mod foreground;
use crate::{panels::Page, win::owned};
pub(super) use foreground::ReturnToForeground;
pub(crate) use foreground::{RETURNED, restore_after_authorization};
use std::{io, mem::size_of, os::windows::io::AsRawHandle, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub fn is_elevated() -> io::Result<bool> {
    process_elevated(unsafe { GetCurrentProcess() })
}

fn process_elevated(process: HANDLE) -> io::Result<bool> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let mut value = TOKEN_ELEVATION::default();
    let mut returned = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&mut value as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(value.TokenIsElevated != 0)
}

/// An override for this launch only; it never changes the saved default page.
pub fn launch_page(args: impl IntoIterator<Item = std::ffi::OsString>) -> io::Result<Option<Page>> {
    let mut args = args.into_iter();
    let Some(arg) = args.next() else {
        return Ok(None);
    };
    let page = arg
        .to_str()
        .and_then(|arg| arg.strip_prefix("--page="))
        .and_then(|value| value.parse::<usize>().ok())
        .and_then(Page::from_index);
    if args.next().is_some() || page.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("启动参数无效：使用 --page=0 到 --page=7"),
        ));
    }
    Ok(page)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/elevation.rs"]
mod tests;
