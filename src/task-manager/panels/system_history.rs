//! Read-only SRUM service access. The private ABI is loaded dynamically and
//! restricted to Windows x64; unsupported providers produce an explicit error.
use super::history::{Entry, Mode, Summary};
use crate::win::wide;
use std::{
    collections::HashMap,
    io,
    mem::size_of,
    ptr::null_mut,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, FreeLibrary, SYSTEMTIME},
    System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Time::FileTimeToSystemTime,
    },
};

#[repr(C)]
struct RecordSet {
    count: u32,
    records: *const Record,
}
#[repr(C)]
struct Record {
    time: SYSTEMTIME,
    app_type: u32,
    identity: *const u16,
    sid_length: u32,
    sid: *const u8,
    count: u16,
    fields: *const Field,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Field {
    id: u32,
    kind: u32,
    value: u64,
    extra: u64,
}
type Query = unsafe extern "system" fn(
    u32,
    *const SYSTEMTIME,
    *const SYSTEMTIME,
    u32,
    *mut *mut RecordSet,
) -> u32;
type Free = unsafe extern "system" fn(*mut RecordSet);
struct OwnedSet(*mut RecordSet, Free);
impl Drop for OwnedSet {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.1)(self.0) };
        }
    }
}
struct Com(bool);
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
struct Library(windows_sys::Win32::Foundation::HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

#[derive(Default)]
pub struct Cache {
    data: Option<(Instant, bool, Summary)>,
}
impl Cache {
    pub fn summarize(&mut self, out: &mut Summary, all: bool, mhz: Option<u32>) {
        if self
            .data
            .as_ref()
            .is_none_or(|(at, scope, _)| *scope != all || at.elapsed() >= Duration::from_secs(60))
        {
            self.data = Some((Instant::now(), all, query(all, mhz)));
        }
        *out = self.data.as_ref().unwrap().2.clone();
    }
    pub fn invalidate(&mut self) {
        self.data = None;
    }
}

fn date(seconds: u64) -> SYSTEMTIME {
    let ticks = (seconds + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut st = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&ft, &mut st) };
    st
}

fn query(all: bool, mhz: Option<u32>) -> Summary {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let since = now.saturating_sub(30 * 86400);
    let mut summary = Summary {
        since,
        mode: Mode::System,
        ..Summary::default()
    };
    match read(all, &date(since), &date(now), mhz) {
        Ok(rows) => summary.entries = rows,
        Err(e) => summary.error = Some(e.raw_os_error().unwrap_or(13)),
    }
    summary
}

fn read(
    all: bool,
    start: &SYSTEMTIME,
    end: &SYSTEMTIME,
    mhz: Option<u32>,
) -> io::Result<Vec<Entry>> {
    if !cfg!(target_arch = "x86_64") || size_of::<Record>() != 64 || size_of::<Field>() != 24 {
        return Err(io::Error::from_raw_os_error(50));
    }
    let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED as u32) };
    if hr < 0 && hr != 0x80010106u32 as i32 {
        return Err(io::Error::from_raw_os_error(hr));
    }
    let _com = Com(hr >= 0);
    let module = unsafe {
        LoadLibraryExW(
            wide("srumapi.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _library = Library(module);
    let query: Query = unsafe {
        std::mem::transmute(
            GetProcAddress(module, c"SruQueryStats".as_ptr().cast())
                .ok_or_else(|| io::Error::from_raw_os_error(127))?,
        )
    };
    let free: Free = unsafe {
        std::mem::transmute(
            GetProcAddress(module, c"SruFreeRecordSet".as_ptr().cast())
                .ok_or_else(|| io::Error::from_raw_os_error(127))?,
        )
    };
    let mut rows = HashMap::<String, Entry>::new();
    for provider in [0, 1] {
        let mut ptr = null_mut();
        let code = unsafe {
            query(
                provider,
                start,
                end,
                if all { 0x102 } else { 0x101 },
                &mut ptr,
            )
        };
        let set = OwnedSet(ptr, free);
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        if set.0.is_null() {
            continue;
        }
        // Pointers are owned by the system DLL until SruFreeRecordSet. Check
        // lengths/types before dereferencing the returned native arrays.
        let set = unsafe { &*set.0 };
        if set.count > 1_000_000 || (set.count != 0 && set.records.is_null()) {
            return Err(invalid());
        }
        for i in 0..set.count as usize {
            let record = unsafe { &*set.records.add(i) };
            if record.app_type > 2 || record.identity.is_null() {
                continue;
            }
            if record.count > 256 || (record.count != 0 && record.fields.is_null()) {
                return Err(invalid());
            }
            let mut len = 0;
            while len < 32768 && unsafe { *record.identity.add(len) } != 0 {
                len += 1;
            }
            if len == 0 || len == 32768 {
                continue;
            }
            let identity = String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(record.identity, len)
            });
            let key = identity.to_lowercase();
            if rows.len() >= 16384 && !rows.contains_key(&key) {
                return Err(invalid());
            }
            let name = if record.app_type == 0 {
                identity.rsplit('\\').next().unwrap_or(&identity)
            } else {
                identity.split('_').next().unwrap_or(&identity)
            };
            let row = rows.entry(key.clone()).or_insert_with(|| Entry {
                key: Arc::from(key),
                name: Arc::from(name),
                cpu: 0,
                received: None,
                sent: None,
                metered: None,
                unmetered: None,
                cpu_available: false,
                local: true,
            });
            let fields = if record.count == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(record.fields, record.count as usize) }
            };
            accumulate(row, provider, fields, mhz)?;
        }
    }
    Ok(rows.into_values().collect())
}

fn invalid() -> io::Error {
    io::Error::from_raw_os_error(13)
}
fn integer(fields: &[Field], id: u32, kind: u32) -> io::Result<u64> {
    let field = fields.iter().find(|f| f.id == id).ok_or_else(invalid)?;
    if field.kind != kind {
        return Err(invalid());
    }
    Ok(if kind == 0 {
        field.value & u64::from(u32::MAX)
    } else {
        field.value
    })
}
fn add(target: &mut Option<u64>, value: u64) {
    *target = Some(target.unwrap_or(0).saturating_add(value));
}
fn accumulate(
    row: &mut Entry,
    provider: u32,
    fields: &[Field],
    mhz: Option<u32>,
) -> io::Result<()> {
    if provider == 0 {
        let sent = integer(fields, 3, 1)?;
        let received = integer(fields, 4, 1)?;
        let metered = integer(fields, 2, 0)? & 1 != 0;
        add(&mut row.sent, sent);
        add(&mut row.received, received);
        add(
            &mut row.metered,
            if metered {
                sent.saturating_add(received)
            } else {
                0
            },
        );
        add(
            &mut row.unmetered,
            if metered {
                0
            } else {
                sent.saturating_add(received)
            },
        );
    } else {
        let cycles = integer(fields, 0, 1)?.saturating_add(integer(fields, 1, 1)?);
        if let Some(mhz) = mhz.filter(|&n| n != 0) {
            // SRUM stores cycles, not 100 ns process times. Convert using the
            // nominal processor frequency and label this estimate in the UI.
            let ticks =
                (u128::from(cycles) * 10 / u128::from(mhz)).min(u128::from(u64::MAX)) as u64;
            row.cpu = row.cpu.saturating_add(ticks);
            row.cpu_available = true;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/task-manager/system_history.rs"]
mod tests;
