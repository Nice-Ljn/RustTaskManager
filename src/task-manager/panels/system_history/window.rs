//! Windows 11 Task Manager stores one per-user reset timestamp in settings.json.
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::null,
};

use serde_json::value::RawValue;
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, ReplaceFileW},
    System::{
        Registry::{HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_64KEY, RRF_RT_REG_DWORD},
        SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime},
    },
    UI::Shell::FOLDERID_LocalAppData,
};

use crate::panels::registry::Key;
use crate::win::{known_folder, ticks};

const RESET_KEY: &str = "AppHistoryLastResetTime";
const SECOND: u64 = 10_000_000;
const UNIX_EPOCH: u64 = 11_644_473_600 * SECOND;
const DAY: u64 = 86_400 * SECOND;
const MONTH: u64 = 30 * DAY;

fn settings_path() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_LocalAppData)
        .map(|p| p.join(r"Microsoft\Windows\TaskManager\settings.json"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                crate::i18n::text("找不到当前用户的本地应用数据目录"),
            )
        })
}

pub(super) fn now() -> u64 {
    let mut time = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut time) };
    ticks(time)
}

pub(super) fn unix_seconds(time: u64) -> u64 {
    time.saturating_sub(UNIX_EPOCH) / SECOND
}

fn install_date() -> Option<u32> {
    let key = Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
    .ok()?;
    let mut buf = [0; 4];
    (key.read("InstallDate", RRF_RT_REG_DWORD, &mut buf).ok()? == buf.len())
        .then(|| u32::from_le_bytes(buf))
}

fn range_start(now: u64, reset: Option<u64>, install: Option<u32>) -> u64 {
    let start = reset
        .filter(|&t| t != 0)
        .or_else(|| install.map(|s| UNIX_EPOCH + u64::from(s) * SECOND));
    let oldest = now.saturating_sub(MONTH);
    start
        .filter(|t| (oldest..=now).contains(t))
        .unwrap_or(oldest)
}

fn fields(text: &str) -> io::Result<HashMap<String, &RawValue>> {
    Ok(serde_json::from_str(text.trim_start_matches('\u{feff}'))?)
}

fn read_reset(path: &Path) -> io::Result<Option<u64>> {
    let text = match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let fields = fields(&text)?;
    fields
        .get(RESET_KEY)
        .map(|v| {
            // Taskmgr serializes FILETIME as a WinRT JSON Number (binary64).
            let value: f64 = serde_json::from_str(v.get())?;
            if !(0.0..u64::MAX as f64).contains(&value) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    crate::i18n::text("无效的应用历史起点"),
                ));
            }
            Ok(value as u64)
        })
        .transpose()
}

pub(super) struct Window {
    pub since: u64,
    pub starts_at_reset: bool,
}

#[derive(Default)]
pub(super) struct Period {
    reset: Option<u64>,
    since: u64,
    local_day: Option<[u16; 3]>,
}

impl Period {
    pub(super) fn current(&mut self, now: u64) -> io::Result<Window> {
        let reset = read_reset(&settings_path()?)?;
        let mut date = SYSTEMTIME::default();
        unsafe { GetLocalTime(&mut date) };
        Ok(self.update(
            now,
            reset,
            install_date(),
            [date.wYear, date.wMonth, date.wDay],
        ))
    }

    fn update(
        &mut self,
        now: u64,
        reset: Option<u64>,
        install: Option<u32>,
        day: [u16; 3],
    ) -> Window {
        if self.local_day.is_none() || self.reset != reset || self.since > now {
            self.since = range_start(now, reset, install);
        } else if self.local_day.is_some_and(|last| day > last) && now - self.since > MONTH {
            // Retire the oldest UTC day when the local date advances. If sampling
            // stopped for multiple days, catch up to the oldest eligible day.
            let next_day = self.since / DAY + 1;
            let oldest_day = (now - MONTH) / DAY;
            self.since = next_day.max(oldest_day) * DAY;
        }
        self.reset = reset;
        self.local_day = Some(day);
        Window {
            since: self.since,
            starts_at_reset: reset == Some(self.since),
        }
    }
}

pub fn reset_usage() -> io::Result<()> {
    // GetSystemTime, used by the original reset, has millisecond precision.
    reset_at(&settings_path()?, now() / 10_000 * 10_000)
}

fn reset_at(path: &Path, time: u64) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(parent)?;
    // Deny other writers while merging. Allow the completed replacement to be renamed.
    let mut original = match File::options()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
    {
        Ok(file) => Some(file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    if let Some(file) = original.as_mut() {
        file.read_to_string(&mut text)?;
    } else {
        text.push_str("{}");
    }
    let obj = fields(&text)?;
    if let Some(value) = obj.get(RESET_KEY) {
        // The raw value borrows from this exact UTF-8 input. Preserve other keys,
        // whitespace, escaping, and numeric precision byte for byte.
        let raw = value.get();
        let offset = raw.as_ptr() as usize - text.as_ptr() as usize;
        let end = offset + raw.len();
        text.replace_range(offset..end, &time.to_string());
    } else {
        let comma = if obj.is_empty() { "" } else { "," };
        let closing = text.trim_end().len() - 1;
        text.insert_str(closing, &format!("{comma}\"{RESET_KEY}\":{time}"));
    }
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    if original.is_some() {
        // ReplaceFile also retains the original file's ACL and other metadata.
        let temp_path = temp.into_temp_path();
        let wide = |p: &Path| {
            p.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
        };
        if unsafe {
            ReplaceFileW(
                wide(path).as_ptr(),
                wide(&temp_path).as_ptr(),
                null(),
                0,
                null(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    } else {
        temp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/history-window.rs"]
mod tests;
