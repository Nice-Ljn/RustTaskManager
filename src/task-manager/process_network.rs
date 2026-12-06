use std::ffi::c_void;
use std::mem::{size_of, transmute};

use windows_sys::Win32::Foundation::{HANDLE, NTSTATUS};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::core::{s, w};

use crate::model::TransferCounters;

#[cfg(test)]
#[path = "../../tests/task-manager/process_network.rs"]
mod tests;

// An internal Windows process information class. Probe its availability at runtime.
const PROCESS_NETWORK_IO_COUNTERS: i32 = 114;
type QueryProcess = unsafe extern "system" fn(HANDLE, i32, *mut c_void, u32, *mut u32) -> NTSTATUS;

#[derive(Clone, Copy)]
pub struct NetworkQuery(QueryProcess);

impl NetworkQuery {
    pub fn load() -> Option<Self> {
        let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) };
        if ntdll.is_null() {
            return None;
        }
        let address = unsafe { GetProcAddress(ntdll, s!("NtQueryInformationProcess")) }?;
        // The export uses the NtQueryInformationProcess signature and ntdll stays loaded.
        let query = Self(unsafe {
            transmute::<unsafe extern "system" fn() -> isize, QueryProcess>(address)
        });
        query.read(unsafe { GetCurrentProcess() })?;
        Some(query)
    }

    pub fn read(self, process: HANDLE) -> Option<TransferCounters> {
        let mut counters = TransferCounters::default();
        let size = size_of::<TransferCounters>() as u32;
        let mut returned = 0;
        let status = unsafe {
            (self.0)(
                process,
                PROCESS_NETWORK_IO_COUNTERS,
                (&mut counters as *mut TransferCounters).cast(),
                size,
                &mut returned,
            )
        };
        (status >= 0 && returned == size).then_some(counters)
    }
}
