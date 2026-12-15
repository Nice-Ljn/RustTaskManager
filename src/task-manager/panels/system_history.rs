//! Read-only SRUM service access. The private ABI is loaded dynamically and
//! restricted to Windows x64; unsupported providers produce an explicit error.
mod apps;
mod usage;
mod window;

use super::history::{Entry, Mode, Summary};
use crate::win::wide;
use std::{collections::HashMap, io, mem::size_of, ptr::null_mut, sync::Arc};
use usage::{CostBytes, Usage};
pub use window::reset_usage;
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
pub struct Reader {
    previous: Option<(bool, Arc<Summary>)>,
    period: window::Period,
}
impl Reader {
    pub fn read(&mut self, all: bool, preview: &dyn Fn(Arc<Summary>)) -> Arc<Summary> {
        let previous = self
            .previous
            .as_ref()
            .filter(|(scope, data)| *scope == all && data.error.is_none())
            .map(|(_, data)| data.entries.as_slice())
            .unwrap_or_default();
        let data = Arc::new(query(all, None, previous, &mut self.period, preview));
        self.previous = Some((all, data.clone()));
        data
    }
}

fn date(ticks: u64) -> SYSTEMTIME {
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut st = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&ft, &mut st) };
    st
}

fn query(
    all: bool,
    mhz: Option<u32>,
    previous: &[Entry],
    period: &mut window::Period,
    preview: &dyn Fn(Arc<Summary>),
) -> Summary {
    let now = window::now();
    let mut summary = Summary {
        mode: Mode::System,
        ..Summary::default()
    };
    let result = period.current(now).and_then(|window| {
        summary.since = window::unix_seconds(window.since);
        let known_apps = if window.starts_at_reset {
            previous
        } else {
            &[]
        };
        read(
            all,
            &date(window.since),
            &date(now),
            usage::processor_mhz(mhz),
            known_apps,
            &|catalog| {
                if !all {
                    let entries = catalog.pending_entries();
                    if !entries.is_empty() {
                        preview(Arc::new(Summary {
                            since: summary.since,
                            mode: Mode::System,
                            entries,
                            loading_usage: true,
                            ..Summary::default()
                        }));
                    }
                }
            },
        )
    });
    match result {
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
    known_apps: &[Entry],
    preview: &dyn Fn(&apps::Catalog),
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
    // Installed apps already belong in the native history list before Windows
    // returns usage. Read the Shell inventory once for both stages.
    let catalog = apps::Catalog::read().ok();
    if let Some(catalog) = &catalog {
        preview(catalog);
    }
    let user_sid = all.then(current_user_sid).flatten();
    let mut rows = HashMap::new();
    let mut hosts = [CostBytes::default(); 2];
    let mut load = |provider, rows: &mut HashMap<String, Usage>| -> io::Result<()> {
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
            return Ok(());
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
            let local = !all
                || user_sid.as_ref().is_some_and(|sid| {
                    !record.sid.is_null()
                        && record.sid_length as usize == sid.len()
                        && (unsafe { std::slice::from_raw_parts(record.sid, sid.len()) })
                            == sid.as_slice()
                });
            let row = rows
                .entry(key)
                .or_insert_with(|| Usage::from_record(&identity, record.app_type));
            row.local |= local;
            let fields = if record.count == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(record.fields, record.count as usize) }
            };
            row.accumulate(provider, fields, &mut hosts)?;
        }
        Ok(())
    };
    load(0, &mut rows)?;
    load(1, &mut rows)?;
    // The WPN provider is optional. Discard its whole result on a schema
    // mismatch without dropping independently validated CPU/network data.
    let mut notification_rows = HashMap::new();
    let notifications_available = load(2, &mut notification_rows).is_ok();
    if notifications_available {
        usage::deduct_notification_traffic(&mut rows, hosts);
        for (key, notification) in notification_rows {
            match rows.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut app) => {
                    app.get_mut().merge(notification)
                }
                std::collections::hash_map::Entry::Vacant(app) => {
                    app.insert(notification);
                }
            }
        }
    }
    retain_reset_rows(&mut rows, known_apps);
    if let Some(catalog) = catalog {
        catalog.apply(&mut rows);
    }
    Ok(rows
        .into_iter()
        .map(|(key, app)| app.finish(key, mhz, notifications_available))
        .collect())
}

// Clearing the native view zeros its existing app rows. Only identities from
// the same user scope may survive the reset; all metrics come from the new query.
fn retain_reset_rows(rows: &mut HashMap<String, Usage>, known_apps: &[Entry]) {
    for app in known_apps {
        if !rows.contains_key(app.key.as_ref()) {
            let mut usage = Usage::new(&app.name);
            usage.local = app.local();
            usage.kind = app.system_kind.unwrap_or_default();
            rows.insert(app.key.to_string(), usage);
        }
    }
}

fn current_user_sid() -> Option<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{Authorization::ConvertStringSidToSidW, GetLengthSid},
        System::Threading::GetCurrentProcess,
    };
    let string = super::startup::impact::process_sid(unsafe { GetCurrentProcess() }).ok()?;
    let mut sid = std::ptr::null_mut();
    if unsafe { ConvertStringSidToSidW(crate::win::wide(&string).as_ptr(), &mut sid) } == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize) }
        .to_vec();
    unsafe { LocalFree(sid) };
    Some(bytes)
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
#[cfg(test)]
#[path = "../../../tests/task-manager/system_history.rs"]
mod tests;
