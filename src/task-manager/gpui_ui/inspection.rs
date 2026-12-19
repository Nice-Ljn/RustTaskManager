use crate::{actions, model::ProcessId, win};
use std::io;
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use std::path::{Component, Path, Prefix};
use windows_sys::Win32::{
    Foundation::{
        ERROR_BAD_LENGTH, ERROR_NO_MORE_FILES, FILETIME, INVALID_HANDLE_VALUE, TRUST_E_BAD_DIGEST,
        TRUST_E_NOSIGNATURE,
    },
    Security::WinTrust::*,
    Storage::FileSystem::GetDriveTypeW,
    System::{
        Diagnostics::ToolHelp::*,
        Threading::*,
        WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    },
};

type Facts = Vec<(String, String)>;

pub(super) fn inspect(id: ProcessId, tab: usize) -> Facts {
    read(id, tab).unwrap_or_else(|error| vec![("不可用".into(), error.to_string())])
}

fn read(id: ProcessId, tab: usize) -> io::Result<Facts> {
    let _process = actions::live_process(id, 0)?;
    let rows = match tab {
        4 => threads(id.pid)?,
        5 => modules(id.pid)?,
        6 => file_details(Path::new(&actions::image_path(id)?)),
        _ => return Ok(vec![]),
    };
    // Snapshot APIs address the target by PID. Reject any intervening PID reuse.
    actions::live_process(id, 0)?;
    Ok(rows)
}

fn check_end() -> io::Result<()> {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        Ok(())
    } else {
        Err(error)
    }
}

fn threads(pid: u32) -> io::Result<Facts> {
    let snapshot = win::owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    let mut rows = vec![];
    while more != 0 {
        if entry.th32OwnerProcessID == pid {
            let tid = entry.th32ThreadID;
            let cpu = thread_time(pid, tid).map_or_else(
                || "—".into(),
                |ticks| format!("{:.3} s", ticks as f64 / 10_000_000.),
            );
            rows.push((
                format!("TID {tid}"),
                format!("{}  /  {cpu}", entry.tpBasePri),
            ));
        }
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    check_end()?;
    rows.insert(
        0,
        (
            format!("{} 个线程", rows.len()),
            "基本优先级 / 累计 CPU".into(),
        ),
    );
    Ok(rows)
}

fn thread_time(pid: u32, tid: u32) -> Option<u64> {
    let thread =
        win::owned(unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid) }).ok()?;
    let handle = thread.as_raw_handle();
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    if unsafe { GetProcessIdOfThread(handle) } != pid
        || unsafe { GetThreadTimes(handle, &mut start, &mut exit, &mut kernel, &mut user) } == 0
    {
        return None;
    }
    Some(win::ticks(kernel).saturating_add(win::ticks(user)))
}

fn modules(pid: u32) -> io::Result<Facts> {
    let mut retries = 3;
    let snapshot = loop {
        let handle =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) };
        match win::owned(handle) {
            Err(e) if retries > 0 && e.raw_os_error() == Some(ERROR_BAD_LENGTH as i32) => {
                retries -= 1
            }
            result => break result?,
        }
    };
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Module32FirstW(snapshot.as_raw_handle(), &mut entry) };
    let mut rows = vec![];
    while more != 0 {
        let path = win::from_wide(&entry.szExePath);
        let name = win::from_wide(&entry.szModule);
        rows.push((
            format!("{} KiB", entry.modBaseSize.div_ceil(1024)),
            format!("{name} · {path}"),
        ));
        more = unsafe { Module32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    check_end()?;
    rows.insert(
        0,
        (
            format!("{} 个模块", rows.len()),
            "映像大小 / 文件名及路径".into(),
        ),
    );
    Ok(rows)
}

fn file_details(path: &Path) -> Facts {
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter),
            _ => None,
        },
        _ => None,
    };
    let local = drive.is_some_and(|letter| {
        let root = win::wide(&format!("{}:\\", char::from(letter)));
        matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_RAMDISK | DRIVE_REMOVABLE
        )
    });
    if !local || !path.is_absolute() {
        return vec![("文件检查".into(), "仅支持本地磁盘".into())];
    }
    let mut rows = vec![
        ("嵌入签名".into(), signature(path)),
        ("验证范围".into(), "本地文件，未检查吊销".into()),
    ];
    for (label, field) in [
        ("文件版本", "FileVersion"),
        ("产品名称", "ProductName"),
        ("产品版本", "ProductVersion"),
        ("原始文件名", "OriginalFilename"),
    ] {
        rows.push((
            label.into(),
            win::version_string(path, field).map_or_else(|| "—".into(), |s| s.to_string()),
        ));
    }
    rows
}

fn signature(path: &Path) -> String {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        dwStateAction: WTD_STATEACTION_IGNORE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // No provider state retained. Both the UTF-16 path and union target outlive this call.
    match unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast()) } {
        0 => "本地验证通过".into(),
        TRUST_E_NOSIGNATURE => "未找到嵌入签名".into(),
        TRUST_E_BAD_DIGEST => "文件摘要不匹配".into(),
        code => format!("未通过 (0x{code:08X})"),
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-inspection.rs"]
mod tests;
