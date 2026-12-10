//! Opt-in replacement of the shared Windows Task Manager executable entry.
//! Only values owned by this app may be removed; unrelated IFEO settings remain.
use crate::win::{from_wide, wide};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
    System::Registry::*,
};

const KEY: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const OWNER: &str = "RustTaskManager.Debugger";
pub const ENTRY: &str = "--system-task-manager";
pub const ACTIVATE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 6;
mod launch;
pub use launch::{activate_or_launch, activate_window};
mod lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Disabled,
    Enabled,
    Conflict,
}

struct Registration(HKEY);
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}
fn result(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}
fn absent(code: u32) -> bool {
    matches!(code, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
}

impl Registration {
    fn open(root: HKEY, path: &str, write: bool) -> io::Result<Option<Self>> {
        let mut key = null_mut();
        let access = KEY_QUERY_VALUE | KEY_WOW64_64KEY | if write { KEY_SET_VALUE } else { 0 };
        let code = unsafe {
            if write {
                RegCreateKeyExW(
                    root,
                    wide(path).as_ptr(),
                    0,
                    null(),
                    0,
                    access,
                    null(),
                    &mut key,
                    null_mut(),
                )
            } else {
                RegOpenKeyExW(root, wide(path).as_ptr(), 0, access, &mut key)
            }
        };
        if absent(code) {
            return Ok(None);
        }
        result(code)?;
        Ok(Some(Self(key)))
    }
    fn text(&self, name: &str) -> io::Result<Option<String>> {
        let mut buffer = vec![0u16; 32768];
        let mut bytes = (buffer.len() * 2) as u32;
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if absent(code) {
            return Ok(None);
        }
        result(code)?;
        if !bytes.is_multiple_of(2) {
            return Err(io::Error::from_raw_os_error(13));
        }
        Ok(Some(from_wide(&buffer[..bytes as usize / 2])))
    }
    fn filtered(&self) -> io::Result<bool> {
        let mut value = 0u32;
        let mut bytes = 4;
        let code = unsafe {
            RegGetValueW(
                self.0,
                null(),
                wide("UseFilter").as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&mut value as *mut u32).cast(),
                &mut bytes,
            )
        };
        if absent(code) {
            return Ok(false);
        }
        result(code)?;
        Ok(value != 0)
    }
    fn write(&self, name: &str, value: &str) -> io::Result<()> {
        let value = wide(value);
        result(unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        })
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        let code = unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        if absent(code) { Ok(()) } else { result(code) }
    }
    fn owned(&self, debugger: &str) -> io::Result<bool> {
        Ok(self.text(OWNER)?.as_deref() == Some(debugger)
            && debugger.starts_with('"')
            && debugger.ends_with(&format!("\" {ENTRY}")))
    }
    fn status(&self) -> io::Result<Status> {
        if self.filtered()? {
            return Ok(Status::Conflict);
        }
        match self.text("Debugger")? {
            None => Ok(Status::Disabled),
            Some(value) if self.owned(&value)? => Ok(Status::Enabled),
            Some(_) => Ok(Status::Conflict),
        }
    }
    fn change(&self, enabled: bool, command: &str) -> io::Result<()> {
        if enabled && self.filtered()? {
            return Err(io::Error::other(crate::i18n::text(
                "系统任务管理器已有其他过滤规则，未修改现有设置",
            )));
        }
        let current = self.text("Debugger")?;
        if let Some(value) = &current
            && !self.owned(value)?
        {
            return Err(io::Error::other(crate::i18n::text(
                "系统任务管理器入口已由其他程序接管，未覆盖现有设置",
            )));
        }
        if enabled {
            if current.as_deref() == Some(command) {
                return Ok(());
            }
            if current.is_some() {
                return Err(io::Error::other(crate::i18n::text(
                    "另一份 Rust 任务管理器已接管系统入口，请先关闭接管再启用",
                )));
            }
            self.write(OWNER, command)?;
            self.write("Debugger", command)?;
            if self.text("Debugger")?.as_deref() != Some(command) {
                return Err(io::Error::other(crate::i18n::text(
                    "系统入口设置已被其他程序更改",
                )));
            }
        } else if current.is_some() {
            self.remove("Debugger")?;
            self.remove(OWNER)?;
        }
        Ok(())
    }
}

fn command(executable: &Path) -> io::Result<String> {
    if !executable.is_absolute()
        || !executable
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || executable
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("taskmgr.exe"))
    {
        return Err(io::Error::other(crate::i18n::text(
            "接管程序必须使用独立 EXE 的绝对路径，不能命名为 Taskmgr.exe",
        )));
    }
    let path = executable.to_str().ok_or_else(|| {
        io::Error::other(crate::i18n::text("程序路径包含无效字符，无法接管系统入口"))
    })?;
    Ok(format!("\"{path}\" {ENTRY}"))
}

pub fn status() -> io::Result<Status> {
    Registration::open(HKEY_LOCAL_MACHINE, KEY, false)?.map_or(Ok(Status::Disabled), |r| r.status())
}

pub fn registered_here() -> io::Result<bool> {
    let expected = command(&std::env::current_exe()?)?;
    let registration = Registration::open(HKEY_LOCAL_MACHINE, KEY, false)?;
    match registration {
        Some(key) => Ok(key
            .text("Debugger")?
            .is_some_and(|value| value.eq_ignore_ascii_case(&expected))),
        None => Ok(false),
    }
}

pub fn change(enabled: bool) -> io::Result<()> {
    let command = if enabled {
        let executable = std::env::current_exe()?;
        if !executable.is_file() {
            return Err(io::Error::other(crate::i18n::text(
                "当前程序文件已移动或删除，无法接管系统入口",
            )));
        }
        command(&executable)?
    } else {
        String::new()
    };
    // Disabling an absent entry does not create a registry key or request UAC.
    if !enabled && status()? == Status::Disabled {
        return Ok(());
    }
    if status()? == Status::Conflict {
        let removable = if !enabled {
            let registration = Registration::open(HKEY_LOCAL_MACHINE, KEY, false)?;
            match registration {
                Some(r) => match r.text("Debugger")? {
                    Some(value) => r.owned(&value)?,
                    None => return Ok(()),
                },
                None => return Ok(()),
            }
        } else {
            false
        };
        if !removable {
            return Err(io::Error::other(crate::i18n::text(
                "系统入口已有其他接管设置，未修改现有配置",
            )));
        }
    }
    if !super::elevation::is_elevated()? {
        return Err(io::Error::from_raw_os_error(5));
    }
    let _lock = lock::acquire()?;
    let registration = Registration::open(HKEY_LOCAL_MACHINE, KEY, true)?
        .ok_or_else(|| io::Error::from_raw_os_error(2))?;
    registration.change(enabled, &command)
}

fn system_targets() -> Vec<PathBuf> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_System, FOLDERID_SystemX86};
    [FOLDERID_System, FOLDERID_SystemX86]
        .iter()
        .filter_map(crate::win::known_folder)
        .map(|p| p.join("Taskmgr.exe"))
        .collect()
}

/// IFEO appends the original executable and its arguments after our fixed flag.
/// Never forward appended arguments to helper modes or launch them as commands.
pub fn entry_mode(args: &[OsString]) -> io::Result<bool> {
    if args.first().is_none_or(|s| s != ENTRY) {
        return Ok(false);
    }
    let target = args
        .get(1)
        .ok_or_else(|| io::Error::other(crate::i18n::text("系统任务管理器入口缺少原程序路径")))?;
    let name = target.to_string_lossy();
    let name = name
        .strip_prefix(r"\\?\")
        .or_else(|| name.strip_prefix(r"\??\"))
        .unwrap_or(&name);
    if !name.eq_ignore_ascii_case("taskmgr.exe")
        && !name.eq_ignore_ascii_case("taskmgr")
        && !system_targets()
            .iter()
            .any(|p| p.as_os_str().eq_ignore_ascii_case(name))
    {
        return Err(io::Error::other(crate::i18n::text(
            "系统任务管理器入口的原程序路径无效",
        )));
    }
    Ok(true)
}

pub fn recovery_mode(args: &[OsString]) -> Option<i32> {
    if args.len() != 1 || args[0] != "--restore-system-task-manager" {
        return None;
    }
    Some(
        match super::privileged::Action::TaskManagerEntry(false).run(null_mut()) {
            Ok(true) => {
                println!("The Rust Task Manager replacement was removed.");
                0
            }
            Ok(false) => 2,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
    )
}

#[cfg(test)]
#[path = "../../../tests/task-manager/replacement.rs"]
mod tests;
