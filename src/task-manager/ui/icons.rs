//! Visible-row icon requests run on a bounded background worker. Icon ownership
//! is independent of foreign windows, and process creation time prevents PID reuse.
use super::{scale, send};
mod raster;
mod resources;
pub(super) mod status;
use crate::{
    model::{Group, Process, ProcessId},
    win::{from_wide, owned, ticks, wide},
};
pub(super) use resources::Source;
use std::{
    collections::{HashMap, HashSet},
    mem::size_of,
    os::windows::io::AsRawHandle,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, HWND, LPARAM, RECT},
    Graphics::Gdi::{DT_CENTER, HDC},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    },
    UI::{
        Controls::{LVIR_ICON, LVM_GETITEMRECT, LoadIconWithScaleDown, NMLVCUSTOMDRAW},
        Shell::{
            SHDefExtractIconW, SHFILEINFOW, SHGFI_ICON, SHGFI_PIDL, SHGetFileInfoW,
            SHParseDisplayName,
        },
        WindowsAndMessaging::*,
    },
};

pub(super) const READY: u32 = WM_APP + 4;
// Keep the native Task Manager artwork alive for window classes and the tray.
// Use the embedded copy when the installed Windows resource is unavailable.
pub(super) fn application_icon(instance: windows_sys::Win32::Foundation::HINSTANCE) -> HICON {
    static ICON: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    *ICON.get_or_init(|| {
        let mut folder = [0u16; 32768];
        let length = unsafe {
            windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                folder.as_mut_ptr(),
                folder.len() as u32,
            )
        };
        let mut icon = null_mut();
        if length > 0 && (length as usize) < folder.len() {
            let path = wide(&format!("{}\\Taskmgr.exe", from_wide(&folder)));
            unsafe { SHDefExtractIconW(path.as_ptr(), 0, 0, &mut icon, null_mut(), 32) };
        }
        if icon.is_null() {
            icon = unsafe { LoadIconW(instance, 101usize as *const u16) };
        }
        icon as isize
    }) as HICON
}
const CAPACITY: usize = 512;
const PENDING: usize = 64;
const REFRESH: Duration = Duration::from_secs(60);
const ICON_DIP: i32 = 16;

// The spacing image list has no image to repaint. Clear its reserved area before
// the common control paints selection and text, then draw the current icon.
pub(super) fn clear_slot(app: &super::App, info: &NMLVCUSTOMDRAW) {
    if let Some(rect) = slot_rect(info) {
        erase_slot(info.nmcd.hdc, rect, app.palette.get().surface);
    }
}

fn erase_slot(dc: HDC, rect: RECT, background: u32) {
    super::style::fill(dc, rect, background);
}

fn slot_rect(info: &NMLVCUSTOMDRAW) -> Option<RECT> {
    let mut rect = RECT {
        left: LVIR_ICON as i32,
        ..Default::default()
    };
    (send(
        info.nmcd.hdr.hwndFrom,
        LVM_GETITEMRECT,
        info.nmcd.dwItemSpec,
        (&mut rect as *mut RECT) as LPARAM,
    ) != 0)
        .then_some(rect)
}

pub(super) fn expander(app: &super::App, info: &NMLVCUSTOMDRAW, expanded: bool) {
    let Some(slot) = slot_rect(info) else {
        return;
    };
    let mut rect = slot;
    rect.right = rect.left + scale(22, app.dpi());
    super::style::text(
        info.nmcd.hdc,
        if expanded { "\u{e70d}" } else { "\u{e76c}" },
        rect,
        app.chevron_font.get(),
        app.palette.get().muted,
        DT_CENTER,
    );
}

struct Icon(isize);
impl Icon {
    fn owned(handle: HICON) -> Option<Arc<Self>> {
        (!handle.is_null()).then(|| Arc::new(Self(handle as isize)))
    }
    fn copy(handle: HICON) -> Option<Arc<Self>> {
        if handle.is_null() {
            None
        } else {
            Self::owned(unsafe { CopyIcon(handle) })
        }
    }
    fn handle(&self) -> HICON {
        self.0 as HICON
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.handle()) };
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Key {
    id: ProcessId,
    window: isize,
    dpi: u32,
}
impl Key {
    fn new(process: &Process, dpi: u32) -> Self {
        Self {
            id: process.id,
            window: if process.shared_app_windows {
                0
            } else {
                process.window
            },
            dpi,
        }
    }
}
struct Cached {
    icon: Option<Arc<Icon>>,
    read: Instant,
    used: u64,
}
struct Worker {
    requests: SyncSender<Key>,
    results: Receiver<(Key, Option<Arc<Icon>>)>,
    stopped: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<Key, Cached>,
    pending: HashSet<Key>,
    clock: u64,
    worker: Option<Worker>,
    fallback: Option<Arc<Icon>>,
    system: Option<Arc<Icon>>,
    fallback_dpi: u32,
    resources: resources::Resources,
}
impl Cache {
    pub fn drain(&mut self) {
        self.resources.drain();
        if let Some(worker) = &self.worker {
            while let Ok((key, icon)) = worker.results.try_recv() {
                self.pending.remove(&key);
                if self.entries.len() >= CAPACITY
                    && !self.entries.contains_key(&key)
                    && let Some(old) = self
                        .entries
                        .iter()
                        .min_by_key(|(_, entry)| entry.used)
                        .map(|(key, _)| *key)
                {
                    self.entries.remove(&old);
                }
                self.entries.insert(
                    key,
                    Cached {
                        icon,
                        read: Instant::now(),
                        used: self.clock,
                    },
                );
            }
        }
    }
    fn get(&mut self, process: &Process, dpi: u32, window: HWND) -> Option<Arc<Icon>> {
        self.drain();
        self.clock = self.clock.wrapping_add(1);
        let key = Key::new(process, dpi);
        let entry = self.entries.get_mut(&key);
        let stale = entry
            .as_ref()
            .is_none_or(|entry| entry.read.elapsed() >= REFRESH);
        let icon = entry.and_then(|entry| {
            entry.used = self.clock;
            entry.icon.clone()
        });
        if stale
            && process.id.started != 0
            && self.pending.len() < PENDING
            && !self.pending.contains(&key)
        {
            if self.worker.is_none() {
                self.worker = worker(window);
            }
            if self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.requests.try_send(key).is_ok())
            {
                self.pending.insert(key);
            }
        }
        icon.or_else(|| {
            if self.fallback_dpi != dpi {
                self.system = None;
                self.fallback = None;
                self.fallback_dpi = dpi;
            }
            let slot = if process.group == Group::System {
                &mut self.system
            } else {
                &mut self.fallback
            };
            if slot.is_none() {
                let id = if process.group == Group::System {
                    IDI_WINLOGO
                } else {
                    IDI_APPLICATION
                };
                let size = scale(ICON_DIP, dpi);
                let mut handle = null_mut();
                unsafe { LoadIconWithScaleDown(null_mut(), id, size, size, &mut handle) };
                *slot = Icon::owned(handle)
                    .or_else(|| Icon::copy(unsafe { LoadIconW(null_mut(), id) }));
            }
            slot.clone()
        })
    }
    pub fn stop(&mut self) {
        self.resources.stop();
        self.worker = None;
        self.pending.clear();
    }
    pub fn draw(
        &mut self,
        app: &super::App,
        process: &Process,
        info: &NMLVCUSTOMDRAW,
        child: bool,
    ) {
        let dpi = app.dpi();
        let Some(icon) = self.get(process, dpi, app.window.get()) else {
            return;
        };
        draw_icon(app, info, child, &icon);
    }

    pub fn draw_resource(&mut self, app: &super::App, source: Source, info: &NMLVCUSTOMDRAW) {
        let icon = self
            .resources
            .get(source, app.dpi(), app.window.get())
            .or_else(|| {
                if self.fallback.is_none() {
                    self.fallback = resources::fallback();
                }
                self.fallback.clone()
            });
        if let Some(icon) = icon {
            draw_icon(app, info, false, &icon);
        }
    }
}

fn draw_icon(app: &super::App, info: &NMLVCUSTOMDRAW, child: bool, icon: &Icon) {
    let dpi = app.dpi();
    let Some(rect) = slot_rect(info) else {
        return;
    };
    let pixels = scale(ICON_DIP, dpi);
    let gap = scale(if child { 2 } else { 4 }, dpi);
    let x = (rect.right - pixels - gap).max(rect.left);
    unsafe {
        DrawIconEx(
            info.nmcd.hdc,
            x,
            rect.top + (rect.bottom - rect.top - pixels) / 2,
            icon.handle(),
            pixels,
            pixels,
            0,
            null_mut(),
            DI_NORMAL,
        )
    };
}

fn worker(window: HWND) -> Option<Worker> {
    let (requests, incoming) = mpsc::sync_channel::<Key>(PENDING);
    let (results, outgoing) = mpsc::sync_channel(PENDING);
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let window = window as isize;
    thread::Builder::new()
        .name("task-manager-icons".into())
        .spawn(move || {
            let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
            let mut files = HashMap::new();
            while let Ok(key) = incoming.recv() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let icon = load(key, &mut files);
                if stop.load(Ordering::Acquire) || results.send((key, icon)).is_err() {
                    break;
                }
                unsafe { PostMessageW(window as HWND, READY, 0, 0) };
            }
            if hr >= 0 {
                unsafe { CoUninitialize() };
            }
        })
        .ok()?;
    Some(Worker {
        requests,
        results: outgoing,
        stopped,
    })
}

type FileCache = HashMap<(String, u32), (Instant, Option<Arc<Icon>>)>;

/// Reuses the native process icon resolution path for the GPUI list renderer.
/// The caller owns this loader on its background thread.
#[derive(Default)]
pub(crate) struct PngLoader {
    files: FileCache,
}

impl PngLoader {
    pub(crate) fn identity(&mut self, identity: &str, dpi: u32) -> Option<Vec<u8>> {
        let source = resources::Source::Identity(identity.into());
        let icon = resources::load_source(&source, dpi)?;
        raster::png(&icon)
    }

    pub(crate) fn process(&mut self, process: &Process, dpi: u32) -> Option<Vec<u8>> {
        let icon = load(Key::new(process, dpi), &mut self.files)?;
        raster::png(&icon)
    }
}

fn load(key: Key, cache: &mut FileCache) -> Option<Arc<Icon>> {
    let process =
        owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, key.id.pid) }).ok()?;
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
        || ticks(start) != key.id.started
    {
        return None;
    }
    let mut model = [0u16; 512];
    let window = key.window as HWND;
    if key.window != 0
        && crate::win::app_window::owner(window) == key.id.pid
        && let Some(icon) = resources::window_identity(window)
            .and_then(|identity| {
                cached_file(
                    cache,
                    &format!("shell:AppsFolder\\{identity}"),
                    key.dpi,
                    true,
                )
            })
            .or_else(|| resources::window_artwork(window, scale(ICON_DIP, key.dpi)))
    {
        return Some(icon);
    }
    let mut length = model.len() as u32;
    if unsafe {
        GetApplicationUserModelId(process.as_raw_handle(), &mut length, model.as_mut_ptr())
    } == 0
    {
        let name = format!("shell:AppsFolder\\{}", from_wide(&model));
        if let Some(icon) = cached_file(cache, &name, key.dpi, true) {
            return Some(icon);
        }
    }
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    if unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
    } == 0
    {
        return scaled_window_icon(key);
    }
    cached_file(cache, &from_wide(&path[..length as usize]), key.dpi, false)
        .or_else(|| scaled_window_icon(key))
}

fn scaled_window_icon(key: Key) -> Option<Arc<Icon>> {
    let source = window_icon(key)?;
    Some(raster::scaled(&source, scale(ICON_DIP, key.dpi)).unwrap_or(source))
}

fn window_icon(key: Key) -> Option<Arc<Icon>> {
    if key.window == 0 {
        return None;
    }
    let window = key.window as HWND;
    if crate::win::app_window::owner(window) != key.id.pid {
        return None;
    }
    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        let mut result = 0;
        if unsafe {
            SendMessageTimeoutW(
                window,
                WM_GETICON,
                kind as usize,
                key.dpi as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                30,
                &mut result,
            )
        } == 0
        {
            break;
        }
        if let Some(icon) = Icon::copy(result as HICON) {
            return Some(icon);
        }
    }
    for kind in [GCLP_HICON, GCLP_HICONSM] {
        if let Some(icon) = Icon::copy(unsafe { GetClassLongPtrW(window, kind) } as HICON) {
            return Some(icon);
        }
    }
    None
}
fn cached_file(cache: &mut FileCache, name: &str, dpi: u32, package: bool) -> Option<Arc<Icon>> {
    let key = (name.to_lowercase(), dpi);
    if let Some((at, icon)) = cache.get(&key)
        && at.elapsed() < REFRESH
    {
        return icon.clone();
    }
    if cache.len() >= CAPACITY {
        cache.clear();
    }
    let size = scale(ICON_DIP, dpi);
    let icon = raster::shell_image(name, size).or_else(|| {
        shell_icon(name, dpi, package).map(|source| raster::scaled(&source, size).unwrap_or(source))
    });
    cache.insert(key, (Instant::now(), icon.clone()));
    icon
}
fn shell_icon(name: &str, dpi: u32, package: bool) -> Option<Arc<Icon>> {
    let name = wide(name);
    if !package {
        let mut handle = null_mut();
        // Ask for an executable's own resource. A browser window may advertise a site's favicon.
        unsafe {
            SHDefExtractIconW(
                name.as_ptr(),
                0,
                0,
                &mut handle,
                null_mut(),
                scale(ICON_DIP, dpi).max(32) as u32,
            )
        };
        return Icon::owned(handle);
    }
    let mut info = SHFILEINFOW::default();
    let mut pidl = null_mut();
    if unsafe { SHParseDisplayName(name.as_ptr(), null_mut(), &mut pidl, 0, null_mut()) } < 0 {
        return None;
    }
    unsafe {
        SHGetFileInfoW(
            pidl.cast(),
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_PIDL,
        )
    };
    if !pidl.is_null() {
        unsafe { CoTaskMemFree(pidl.cast()) };
    }
    Icon::owned(info.hIcon)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/icons.rs"]
pub(super) mod tests;
