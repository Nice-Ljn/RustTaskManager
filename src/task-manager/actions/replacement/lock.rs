use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
};

pub(super) struct Lock(OwnedHandle);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.as_raw_handle()) };
    }
}
pub(super) fn acquire() -> io::Result<Lock> {
    let mut descriptor = null_mut();
    let security = crate::win::wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            security.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let handle = crate::win::owned(unsafe {
        CreateMutexW(
            &attributes,
            0,
            crate::win::wide(r"Global\RustTaskManager.SystemEntry").as_ptr(),
        )
    });
    unsafe { LocalFree(descriptor) };
    let handle = handle?;
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Lock(handle)),
        WAIT_TIMEOUT => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            crate::i18n::text("另一实例正在更改系统入口，请稍后重试"),
        )),
        _ => Err(io::Error::last_os_error()),
    }
}
