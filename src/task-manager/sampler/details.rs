use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{HANDLE, UNICODE_STRING};
use windows_sys::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
    TokenVirtualizationAllowed, TokenVirtualizationEnabled,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_ARMNT,
    IMAGE_FILE_MACHINE_I386, IMAGE_FILE_MACHINE_UNKNOWN,
};
use windows_sys::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources, GetPriorityClass, GetProcessHandleCount,
    GetProcessIoCounters, IO_COUNTERS, IsWow64Process2, OpenProcessToken,
    QueryFullProcessImageNameW,
};
use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;

use crate::model::{ProcessDetails, ProcessIo};
use crate::win::{from_wide, owned};

#[cfg(test)]
#[path = "../../../tests/task-manager/details.rs"]
mod tests;

#[derive(Default)]
pub(super) struct Metrics {
    pub owner: Option<Arc<str>>,
    pub handles: Option<u32>,
    pub priority: Option<u32>,
    pub working_set: Option<u64>,
    pub commit: Option<u64>,
    pub architecture: Option<&'static str>,
    pub extended: ProcessDetails,
}

pub(super) fn immersive(process: HANDLE) -> bool {
    // The two immersive PROCESS_UICONTEXT kinds have zero active private memory while suspended.
    type ReadContext = unsafe extern "system" fn(HANDLE, *mut [u32; 2]) -> i32;
    static READ: std::sync::OnceLock<Option<ReadContext>> = std::sync::OnceLock::new();
    let read = READ.get_or_init(|| unsafe {
        let module = GetModuleHandleW(windows_sys::core::w!("user32.dll"));
        let address = GetProcAddress(module, c"GetProcessUIContextInformation".as_ptr().cast())?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            ReadContext,
        >(address))
    });
    let mut context = [0; 2];
    read.is_some_and(|f| unsafe { f(process, &mut context) } != 0 && matches!(context[0], 1 | 2))
}

pub(super) fn read(process: HANDLE, owner: Option<Arc<str>>) -> Metrics {
    let mut handles = 0;
    let handles = (unsafe { GetProcessHandleCount(process, &mut handles) } != 0).then_some(handles);
    let priority = unsafe { GetPriorityClass(process) };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let extended_memory_ok = unsafe {
        GetProcessMemoryInfo(
            process,
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            size,
        )
    } != 0;
    let memory_ok = extended_memory_ok
        || unsafe {
            GetProcessMemoryInfo(
                process,
                (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
        } != 0;
    let mut in_job = 0;
    let in_job = (unsafe {
        windows_sys::Win32::System::JobObjects::IsProcessInJob(process, null_mut(), &mut in_job)
    } != 0)
        .then_some(in_job != 0);
    let mut native = 0;
    let mut process_arch = 0;
    let architecture = if unsafe { IsWow64Process2(process, &mut process_arch, &mut native) } == 0 {
        None
    } else {
        match if process_arch == IMAGE_FILE_MACHINE_UNKNOWN {
            native
        } else {
            process_arch
        } {
            IMAGE_FILE_MACHINE_AMD64 => Some("x64"),
            IMAGE_FILE_MACHINE_ARM64 => Some("ARM64"),
            IMAGE_FILE_MACHINE_ARMNT => Some("ARM32"),
            IMAGE_FILE_MACHINE_I386 => Some("x86"),
            _ => None,
        }
    };
    let mut io = IO_COUNTERS::default();
    let io = (unsafe { GetProcessIoCounters(process, &mut io) } != 0).then_some(ProcessIo {
        reads: io.ReadOperationCount,
        writes: io.WriteOperationCount,
        other: io.OtherOperationCount,
        read_bytes: io.ReadTransferCount,
        write_bytes: io.WriteTransferCount,
        other_bytes: io.OtherTransferCount,
    });
    let mut cycles = 0;
    let cycles = (unsafe { QueryProcessCycleTime(process, &mut cycles) } != 0).then_some(cycles);
    Metrics {
        owner,
        handles,
        priority: (priority != 0).then_some(priority),
        working_set: memory_ok.then_some(memory.WorkingSetSize as u64),
        commit: memory_ok.then_some(memory.PrivateUsage as u64),
        architecture,
        extended: ProcessDetails {
            package: package_name(process),
            shadow_stack: shadow_stack(process),
            working_set: memory_ok.then_some(memory.WorkingSetSize as u64),
            private_working_set: extended_memory_ok.then_some(memory.PrivateWorkingSetSize as u64),
            shared_working_set: extended_memory_ok
                .then(|| {
                    memory
                        .WorkingSetSize
                        .checked_sub(memory.PrivateWorkingSetSize)
                        .map(|n| n as u64)
                })
                .flatten(),
            shared_commit: extended_memory_ok.then_some(memory.SharedCommitUsage),
            dep: dep(process),
            in_job,
            xfg: extended_control_flow_guard(process),
            peak_working_set: memory_ok.then_some(memory.PeakWorkingSetSize as u64),
            paged_pool: memory_ok.then_some(memory.QuotaPagedPoolUsage as u64),
            nonpaged_pool: memory_ok.then_some(memory.QuotaNonPagedPoolUsage as u64),
            page_faults: memory_ok.then_some(memory.PageFaultCount.into()),
            cycles,
            io,
            gdi_objects: gui_objects(process, GR_GDIOBJECTS),
            user_objects: gui_objects(process, GR_USEROBJECTS),
            elevated: token_flag(process, TokenElevation),
            protection: protection(process),
            dpi_awareness: dpi_awareness(process),
            virtualization: token_flag(process, TokenVirtualizationAllowed)
                .filter(|allowed| *allowed && architecture == Some("x86"))
                .and_then(|_| token_flag(process, TokenVirtualizationEnabled)),
            ..ProcessDetails::default()
        },
    }
}

// The compatibility provider returns an owned local copy of the process's effective
// switch context. Query it once per identity, including for 32-bit processes.
pub(super) fn os_context(handle: HANDLE) -> Option<&'static str> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    use std::sync::OnceLock;
    use windows_sys::Win32::System::{
        Memory::{GetProcessHeap, HeapSize},
        Threading::*,
    };
    type Read = unsafe extern "system" fn(HANDLE, *mut *mut std::ffi::c_void, u32) -> u32;
    type Free = unsafe extern "system" fn(*mut std::ffi::c_void);
    static LIB: OnceLock<Option<crate::win::SystemLibrary>> = OnceLock::new();
    let lib = LIB
        .get_or_init(|| {
            crate::win::SystemLibrary::load(windows_sys::w!("api-ms-win-core-appcompat-l1-1-1.dll"))
        })
        .as_ref()?;
    let read: Read =
        unsafe { std::mem::transmute(lib.symbol(c"BaseReadAppCompatDataForProcess")?) };
    let free: Free =
        unsafe { std::mem::transmute(lib.symbol(c"BaseFreeAppCompatDataForProcess")?) };
    let process = owned(unsafe {
        OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
            0,
            GetProcessId(handle),
        )
    })
    .ok()?;
    let mut data = null_mut();
    let result = unsafe { read(process.as_raw_handle(), &mut data, 0) };
    if data.is_null() {
        return None;
    }
    let id = if result == 0 {
        let size = unsafe { HeapSize(GetProcessHeap(), 0, data) };
        // Windows 11 x64 packed appcompat data, SWITCH_CONTEXT effective OS GUID.
        (size != usize::MAX && size >= 0x820).then(|| unsafe {
            data.cast::<u8>()
                .add(0x810)
                .cast::<windows_sys::core::GUID>()
                .read_unaligned()
        })
    } else {
        None
    };
    unsafe { free(data) };
    os_context_name(id?)
}

fn os_context_name(id: windows_sys::core::GUID) -> Option<&'static str> {
    let guid = windows::core::GUID::from_values(id.data1, id.data2, id.data3, id.data4).to_u128();
    Some(match guid {
        0x8e0f7a12_bfb3_4fe8_b9a5_48fd50a15a9a => "Windows 10",
        0x1f676c76_80e1_4239_95bb_83d0f6d0da78 => "Windows 8.1",
        0x4a2f28e3_53b9_4441_ba9c_d69d4a4a6e38 => "Windows 8",
        0x35138b9a_5d96_4fbd_8e2d_a2440225f93a => "Windows 7",
        0xe2011457_1546_43c5_a5fe_008deee3d3f0 => "Windows Vista",
        0xbeb1b341_6837_4c83_8366_2b451e7ce69b => "Windows XP",
        _ => return None,
    })
}

pub(super) fn working_set_delta(current: Option<u64>, previous: Option<u64>) -> Option<i64> {
    let delta = i128::from(current?) - i128::from(previous?);
    i64::try_from(delta).ok()
}

fn xfg_label(flags: u32) -> &'static str {
    crate::i18n::text(match flags & 0x18 {
        0x18 => "已启用(审核模式)",
        0x08 => "已启用",
        _ => "已禁用",
    })
}

fn extended_control_flow_guard(process: HANDLE) -> Option<&'static str> {
    use windows_sys::Win32::System::Threading::{
        GetProcessMitigationPolicy, ProcessControlFlowGuardPolicy,
    };
    let mut flags = 0u32;
    (unsafe {
        GetProcessMitigationPolicy(
            process,
            ProcessControlFlowGuardPolicy,
            (&mut flags as *mut u32).cast(),
            size_of_val(&flags),
        )
    } != 0)
        .then(|| xfg_label(flags))
}

fn dep(process: HANDLE) -> Option<bool> {
    use windows_sys::Win32::System::{
        SystemServices::PROCESS_MITIGATION_DEP_POLICY,
        Threading::{GetProcessMitigationPolicy, ProcessDEPPolicy},
    };
    let mut policy = PROCESS_MITIGATION_DEP_POLICY::default();
    (unsafe {
        GetProcessMitigationPolicy(
            process,
            ProcessDEPPolicy,
            (&mut policy as *mut PROCESS_MITIGATION_DEP_POLICY).cast(),
            size_of::<PROCESS_MITIGATION_DEP_POLICY>(),
        )
    } != 0)
        .then_some(unsafe { policy.Anonymous.Flags } & 1 != 0)
}

pub(crate) fn package_name(process: HANDLE) -> Option<Arc<str>> {
    use windows_sys::Win32::Storage::Packaging::Appx::{
        GetPackageFullName, PACKAGE_FULL_NAME_MAX_LENGTH,
    };
    let mut name = [0; PACKAGE_FULL_NAME_MAX_LENGTH as usize + 1];
    let mut len = name.len() as u32;
    (unsafe { GetPackageFullName(process, &mut len, name.as_mut_ptr()) } == 0)
        .then(|| Arc::from(from_wide(&name)))
}

fn shadow_stack_label(flags: u32) -> &'static str {
    crate::i18n::text(match (flags & 0x10 != 0, flags & 1 != 0, flags & 2 != 0) {
        (true, _, true) => "所有模块(审核模式)",
        (true, _, false) => "所有模块",
        (_, true, true) => "仅限兼容模块(审核模式)",
        (_, true, false) => "仅限兼容模块",
        _ => "已禁用",
    })
}

fn shadow_stack(process: HANDLE) -> Option<&'static str> {
    use windows_sys::Win32::System::{
        SystemServices::PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY,
        Threading::{GetProcessMitigationPolicy, ProcessUserShadowStackPolicy},
    };
    let mut policy = PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY::default();
    (unsafe {
        GetProcessMitigationPolicy(
            process,
            ProcessUserShadowStackPolicy,
            (&mut policy as *mut PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY).cast(),
            size_of_val(&policy),
        )
    } != 0)
        .then(|| shadow_stack_label(unsafe { policy.Anonymous.Flags }))
}

fn protection(process: HANDLE) -> Option<&'static str> {
    use windows_sys::Win32::System::Threading::*;
    let mut info = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
    if unsafe {
        GetProcessInformation(
            process,
            ProcessProtectionLevelInfo,
            (&mut info as *mut PROCESS_PROTECTION_LEVEL_INFORMATION).cast(),
            size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32,
        )
    } == 0
    {
        return None;
    }
    Some(match info.ProtectionLevel {
        PROTECTION_LEVEL_NONE => crate::i18n::text("无"),
        PROTECTION_LEVEL_WINTCB_LIGHT => crate::i18n::text("WinTcb (轻量)"),
        PROTECTION_LEVEL_WINDOWS => "Windows",
        PROTECTION_LEVEL_WINDOWS_LIGHT => crate::i18n::text("Windows (轻量)"),
        PROTECTION_LEVEL_ANTIMALWARE_LIGHT => crate::i18n::text("反恶意软件 (轻量)"),
        PROTECTION_LEVEL_LSA_LIGHT => crate::i18n::text("LSA (轻量)"),
        PROTECTION_LEVEL_WINTCB => "WinTcb",
        PROTECTION_LEVEL_CODEGEN_LIGHT => crate::i18n::text("CodeGen (轻量)"),
        PROTECTION_LEVEL_AUTHENTICODE => "Authenticode",
        PROTECTION_LEVEL_PPL_APP => crate::i18n::text("应用 (轻量)"),
        _ => return None,
    })
}

fn dpi_awareness(process: HANDLE) -> Option<&'static str> {
    use windows_sys::Win32::UI::HiDpi::*;
    let mut awareness = 0;
    if unsafe { GetProcessDpiAwareness(process, &mut awareness) } < 0 {
        return None;
    }
    Some(match awareness {
        PROCESS_DPI_UNAWARE => crate::i18n::text("不感知"),
        PROCESS_SYSTEM_DPI_AWARE => crate::i18n::text("系统"),
        PROCESS_PER_MONITOR_DPI_AWARE => crate::i18n::text("每显示器"),
        _ => return None,
    })
}

fn gui_objects(process: HANDLE, kind: u32) -> Option<u32> {
    unsafe { windows_sys::Win32::Foundation::SetLastError(0) };
    let count = unsafe { GetGuiResources(process, kind) };
    (count != 0 || unsafe { windows_sys::Win32::Foundation::GetLastError() } == 0).then_some(count)
}

fn token_flag(process: HANDLE, class: i32) -> Option<bool> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = owned(token).ok()?;
    token_value(token.as_raw_handle(), class)
}

pub(super) fn token_value(token: HANDLE, class: i32) -> Option<bool> {
    let mut value = 0u32;
    let mut length = 0;
    (unsafe {
        GetTokenInformation(
            token,
            class,
            (&mut value as *mut u32).cast(),
            4,
            &mut length,
        )
    } != 0
        && length == 4)
        .then_some(value != 0)
}

pub(super) fn image_path(process: HANDLE) -> Option<Arc<str>> {
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    (unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) } != 0)
        .then(|| Arc::from(String::from_utf16_lossy(&buffer[..length as usize])))
}

pub(crate) fn command_line(process: HANDLE) -> Option<Arc<str>> {
    type Query =
        unsafe extern "system" fn(HANDLE, i32, *mut std::ffi::c_void, u32, *mut u32) -> i32;
    static QUERY: std::sync::OnceLock<Option<Query>> = std::sync::OnceLock::new();
    let query = (*QUERY.get_or_init(|| {
        let module = unsafe { GetModuleHandleW(windows_sys::core::w!("ntdll.dll")) };
        let address =
            unsafe { GetProcAddress(module, windows_sys::core::s!("NtQueryInformationProcess")) }?;
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(address) })
    }))?;
    let mut needed = 0;
    // ProcessCommandLineInformation returns a UNICODE_STRING within the supplied buffer.
    unsafe { query(process, 60, null_mut(), 0, &mut needed) };
    for _ in 0..3 {
        if !(size_of::<UNICODE_STRING>() as u32..=1024 * 1024).contains(&needed) {
            return None;
        }
        let capacity = needed;
        let mut buffer = vec![0usize; (capacity as usize).div_ceil(size_of::<usize>())];
        let status = unsafe {
            query(
                process,
                60,
                buffer.as_mut_ptr().cast(),
                capacity,
                &mut needed,
            )
        };
        if status >= 0 {
            return decode_command(&buffer, capacity as usize).map(Arc::from);
        }
        if needed <= capacity {
            return None;
        }
    }
    None
}

fn decode_command(buffer: &[usize], length: usize) -> Option<String> {
    if length < size_of::<UNICODE_STRING>() || length > std::mem::size_of_val(buffer) {
        return None;
    }
    let string = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
    let start = buffer.as_ptr() as usize;
    let pointer = string.Buffer as usize;
    let bytes = usize::from(string.Length);
    if bytes > usize::from(string.MaximumLength)
        || !bytes.is_multiple_of(2)
        || !pointer.is_multiple_of(2)
        || pointer < start + size_of::<UNICODE_STRING>()
        || pointer.checked_add(bytes)? > start.checked_add(length)?
    {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(string.Buffer, bytes / 2)
    }))
}

pub(super) fn owner(process: HANDLE) -> Option<Arc<str>> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = owned(token).ok()?;
    let mut data = [0usize; 32];
    let mut needed = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size_of::<[usize; 32]>() as u32,
            &mut needed,
        )
    } == 0
        || needed < size_of::<TOKEN_USER>() as u32
    {
        return None;
    }
    let user = unsafe { &*data.as_ptr().cast::<TOKEN_USER>() };
    let mut name = [0; 256];
    let mut domain = [0; 256];
    let mut name_length = name.len() as u32;
    let mut domain_length = domain.len() as u32;
    let mut kind = 0;
    if unsafe {
        LookupAccountSidW(
            null(),
            user.User.Sid,
            name.as_mut_ptr(),
            &mut name_length,
            domain.as_mut_ptr(),
            &mut domain_length,
            &mut kind,
        )
    } == 0
    {
        return None;
    }
    let name = from_wide(&name);
    let domain = from_wide(&domain);
    Some(if domain.is_empty() {
        name.into()
    } else {
        Arc::from(format!("{domain}\\{name}"))
    })
}
