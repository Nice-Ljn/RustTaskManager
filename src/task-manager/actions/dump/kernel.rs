//! Windows 11 live dump capture. Both modes operate on System and write to
//! the regular file the caller opened through the Save dialog.
use super::{KernelDump, KernelDumpOptions};
use std::{fs::File, io, os::windows::io::AsRawHandle, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HANDLE, RtlNtStatusToDosError},
    Security::{ImpersonateSelf, RevertToSelf, SecurityImpersonation},
};

#[repr(C)]
struct StackSelection {
    version: u32,
    size: u32,
    flags: u64,
    reserved: [u64; 4],
}

#[repr(C)]
struct LiveDumpRequest {
    version: u32,
    code: u32,
    parameters: [usize; 4],
    output: HANDLE,
    cancel: HANDLE,
    flags: u32,
    additional_pages: u32,
    selection: *mut StackSelection,
}

const INCLUDE_USER_SPACE_MEMORY_PAGES: u32 = 1 << 2;
const ABORT_IF_MEMORY_PRESSURE: u32 = 1 << 3;
const SELECTIVE_DUMP: u32 = 1 << 4;
const HYPERVISOR_PAGES: u32 = 1;
const NONESSENTIAL_HYPERVISOR_PAGES: u32 = 1 << 1;

impl LiveDumpRequest {
    fn new(
        mode: KernelDump,
        options: KernelDumpOptions,
        output: HANDLE,
        cancel: HANDLE,
        selection: &mut StackSelection,
    ) -> Self {
        let mut flags = if options.abort_on_pressure {
            ABORT_IF_MEMORY_PRESSURE
        } else {
            0
        };
        let mut additional_pages = 0;
        let selection = match mode {
            KernelDump::Full => {
                if options.user_pages {
                    flags |= INCLUDE_USER_SPACE_MEMORY_PAGES;
                }
                if options.hypervisor_pages {
                    additional_pages = HYPERVISOR_PAGES;
                    if options.nonessential_pages {
                        additional_pages |= NONESSENTIAL_HYPERVISOR_PAGES;
                    }
                }
                null_mut()
            }
            KernelDump::Stacks => {
                flags |= SELECTIVE_DUMP;
                selection as *mut _
            }
        };
        Self {
            version: 2,
            code: 0x161, // LIVE_SYSTEM_DUMP
            parameters: [0; 4],
            output,
            cancel,
            flags,
            additional_pages,
            selection,
        }
    }
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSystemDebugControl(
        command: u32,
        input: *mut LiveDumpRequest,
        input_size: u32,
        output: *mut std::ffi::c_void,
        output_size: u32,
        returned: *mut u32,
    ) -> i32;
}

pub(super) fn cancel_event(
    caller: HANDLE,
    source: usize,
) -> io::Result<std::os::windows::io::OwnedHandle> {
    use windows_sys::Win32::{Foundation::DuplicateHandle, System::Threading::GetCurrentProcess};
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryEvent(
            handle: HANDLE,
            class: u32,
            info: *mut i32,
            size: u32,
            returned: *mut u32,
        ) -> i32;
    }
    let mut copy = null_mut();
    // Only query and wait on the verified caller's event.
    if unsafe {
        DuplicateHandle(
            caller,
            source as HANDLE,
            GetCurrentProcess(),
            &mut copy,
            0x0010_0001,
            0,
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let event = crate::win::owned(copy)?;
    let mut info = [0i32; 2];
    let status = unsafe {
        NtQueryEvent(
            copy,
            0,
            info.as_mut_ptr(),
            size_of_val(&info) as u32,
            null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    if info[1] != 0 {
        return Err(io::Error::from_raw_os_error(1223));
    }
    Ok(event)
}

pub(super) fn capture(
    mode: KernelDump,
    options: KernelDumpOptions,
    file: &File,
    cancel: HANDLE,
) -> io::Result<()> {
    struct ThreadToken;
    impl Drop for ThreadToken {
        fn drop(&mut self) {
            unsafe { RevertToSelf() };
        }
    }

    if unsafe { ImpersonateSelf(SecurityImpersonation) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _token = ThreadToken;
    super::super::privileged::enable_thread_debug()?;

    let mut selection = StackSelection {
        version: 1,
        size: size_of::<StackSelection>() as u32,
        flags: 1,
        reserved: [0; 4],
    };
    let mut request =
        LiveDumpRequest::new(mode, options, file.as_raw_handle(), cancel, &mut selection);
    const SYSDBG_GET_LIVE_KERNEL_DUMP: u32 = 37;
    let status = unsafe {
        NtSystemDebugControl(
            SYSDBG_GET_LIVE_KERNEL_DUMP,
            &mut request,
            size_of::<LiveDumpRequest>() as u32,
            null_mut(),
            0,
            null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/kernel-dump.rs"]
mod tests;
