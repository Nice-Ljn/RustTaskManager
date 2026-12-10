use super::{check_critical, live_process, privileged::Action};
use crate::{model::ProcessId, panels::preferences::KernelDumpOptions, win::owned};
use std::{
    fs::{self, File},
    io::{self, Seek},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, HWND, WAIT_OBJECT_0},
    Storage::FileSystem::{FILE_TYPE_DISK, GetFileType},
    System::{
        Diagnostics::Debug::{MiniDumpWithFullMemory, MiniDumpWriteDump},
        Threading::*,
    },
};

pub fn write_dump(owner: HWND, id: ProcessId, path: &Path) -> io::Result<bool> {
    save(path, |file| {
        Action::Dump(id, file.as_raw_handle() as usize).run(owner)
    })
}

fn save(path: &Path, write: impl FnOnce(&File) -> io::Result<bool>) -> io::Result<bool> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.partial", std::process::id()));
    let temporary = Path::new(&temporary);
    let file = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(temporary)?;
    let result = write(&file);
    drop(file);
    let result = match result {
        Ok(true) => fs::rename(temporary, path).map(|_| true),
        result => result,
    };
    if !matches!(result, Ok(true)) {
        fs::remove_file(temporary)?;
    }
    result
}

fn save_cancellable(
    path: &Path,
    cancel: &OwnedHandle,
    write: impl FnOnce(&File) -> io::Result<bool>,
) -> io::Result<bool> {
    let cancelled = || {
        let status = unsafe { WaitForSingleObject(cancel.as_raw_handle(), 0) };
        status == WAIT_OBJECT_0
    };
    save(path, |file| {
        if cancelled() {
            return Ok(false);
        }
        let result = write(file);
        if cancelled() { Ok(false) } else { result }
    })
}

// The helper receives only an already-open output in the verified caller.
// It never opens or renames a destination with administrator filesystem rights.
pub(super) fn write_once(id: ProcessId, caller: HANDLE, output: usize) -> io::Result<()> {
    let process = live_process(id, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
    check_critical(&process)?;
    let file = output_file(caller, output)?;
    if unsafe {
        MiniDumpWriteDump(
            process.as_raw_handle(),
            id.pid,
            file.as_raw_handle(),
            MiniDumpWithFullMemory,
            null(),
            null(),
            null(),
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        // DbgHelp returns an HRESULT in GetLastError, including HRESULT_FROM_WIN32.
        return Err(match error.raw_os_error().map(|code| code as u32) {
            Some(hr) if hr >> 16 == 0x8007 => io::Error::from_raw_os_error((hr & 0xffff) as i32),
            _ => error,
        });
    }
    file.sync_all()
}

fn output_file(caller: HANDLE, output: usize) -> io::Result<File> {
    let mut duplicate = null_mut();
    if unsafe {
        DuplicateHandle(
            caller,
            output as HANDLE,
            GetCurrentProcess(),
            &mut duplicate,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut file = File::from(owned(duplicate)?);
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK || !file.metadata()?.is_file()
    {
        return Err(io::Error::other(crate::i18n::text("转储目标不是普通文件")));
    }
    file.set_len(0)?;
    file.rewind()?;
    Ok(file)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernelDump {
    Full,
    Stacks,
}

impl KernelDump {
    pub fn filename(self) -> &'static str {
        match self {
            Self::Full => "LiveKernel.dmp",
            Self::Stacks => "KernelStacks.dmp",
        }
    }

    pub fn write(
        self,
        owner: HWND,
        path: &Path,
        options: KernelDumpOptions,
        cancel: &OwnedHandle,
    ) -> io::Result<bool> {
        save_cancellable(path, cancel, |file| {
            Action::KernelDump(
                self,
                options,
                file.as_raw_handle() as usize,
                Some(cancel.as_raw_handle() as usize),
            )
            .run(owner)
        })
    }

    pub(super) fn capture(
        self,
        options: KernelDumpOptions,
        caller: HANDLE,
        output: usize,
        cancel: Option<usize>,
    ) -> io::Result<()> {
        if !super::elevation::is_elevated()? {
            return Err(io::Error::from_raw_os_error(5));
        }
        let file = output_file(caller, output)?;
        let cancel = cancel
            .map(|event| kernel::cancel_event(caller, event))
            .transpose()?;
        kernel::capture(
            self,
            options,
            &file,
            cancel
                .as_ref()
                .map_or(null_mut(), AsRawHandle::as_raw_handle),
        )?;
        if file.metadata()?.len() == 0 {
            return Err(io::Error::other(crate::i18n::text(
                "Windows 没有写入转储数据",
            )));
        }
        file.sync_all()
    }
}

mod kernel;

#[cfg(test)]
#[path = "../../../tests/task-manager/dump.rs"]
mod tests;
