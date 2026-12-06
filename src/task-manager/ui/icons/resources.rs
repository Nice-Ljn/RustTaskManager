//! Artwork for rows without a live process. Resolution stays on a worker so a
//! shortcut, package registration, or account lookup cannot block the list.
use super::*;
use crate::win::identity::window_property;
use std::path::{Path, PathBuf};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::ConvertSidToStringSidW, LookupAccountNameW, SidTypeUser},
    Storage::FileSystem::QueryDosDeviceW,
    System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
    UI::Shell::{
        FOLDERID_ProgramData, SHGSI_ICON, SHGSI_SMALLICON, SHGetStockIconInfo, SHSTOCKICONINFO,
        SIID_APPLICATION,
    },
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::ui) enum Source {
    Identity(Arc<str>),
    File(Arc<str>),
    Startup {
        family: Arc<str>,
        task: Arc<str>,
        fallback: Option<Arc<str>>,
    },
    Account(Arc<str>),
    Service,
    DefaultApplication,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ResourceKey {
    source: Source,
    dpi: u32,
}

struct ResourceWorker {
    requests: SyncSender<ResourceKey>,
    results: Receiver<(ResourceKey, Option<Arc<Icon>>)>,
    stopped: Arc<AtomicBool>,
}
impl Drop for ResourceWorker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Resources {
    entries: HashMap<ResourceKey, Cached>,
    pending: HashSet<ResourceKey>,
    worker: Option<ResourceWorker>,
    clock: u64,
}
impl Resources {
    pub fn drain(&mut self) {
        if let Some(worker) = &self.worker {
            while let Ok((key, icon)) = worker.results.try_recv() {
                self.pending.remove(&key);
                if self.entries.len() >= CAPACITY
                    && !self.entries.contains_key(&key)
                    && let Some(old) = self
                        .entries
                        .iter()
                        .min_by_key(|(_, value)| value.used)
                        .map(|(key, _)| key.clone())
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
    pub fn get(&mut self, source: Source, dpi: u32, window: HWND) -> Option<Arc<Icon>> {
        self.drain();
        self.clock = self.clock.wrapping_add(1);
        let key = ResourceKey { source, dpi };
        let entry = self.entries.get_mut(&key);
        let stale = entry.as_ref().is_none_or(|e| e.read.elapsed() >= REFRESH);
        let icon = entry.and_then(|entry| {
            entry.used = self.clock;
            entry.icon.clone()
        });
        if stale && self.pending.len() < PENDING && !self.pending.contains(&key) {
            if self.worker.is_none() {
                self.worker = worker(window);
            }
            if self
                .worker
                .as_ref()
                .is_some_and(|w| w.requests.try_send(key.clone()).is_ok())
            {
                self.pending.insert(key);
            }
        }
        icon
    }
    pub fn stop(&mut self) {
        self.worker = None;
        self.pending.clear();
    }
}

fn worker(window: HWND) -> Option<ResourceWorker> {
    let (requests, incoming) = mpsc::sync_channel::<ResourceKey>(PENDING);
    let (results, outgoing) = mpsc::sync_channel(PENDING);
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    let window = window as isize;
    thread::Builder::new()
        .name("task-manager-artwork".into())
        .spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_ok();
            while let Ok(key) = incoming.recv() {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let icon = load_source(&key.source, key.dpi);
                if stop.load(Ordering::Acquire) || results.send((key, icon)).is_err() {
                    break;
                }
                unsafe { PostMessageW(window as HWND, READY, 0, 0) };
            }
            if initialized {
                unsafe { RoUninitialize() };
            }
        })
        .ok()?;
    Some(ResourceWorker {
        requests,
        results: outgoing,
        stopped,
    })
}

fn load_source(source: &Source, dpi: u32) -> Option<Arc<Icon>> {
    let size = scale(ICON_DIP, dpi);
    match source {
        Source::Identity(identity) => match shell_identity(identity) {
            Some(name) => raster::shell_image(&name, size),
            None => package_logo(&package_family(identity)?, size),
        },
        Source::File(path) => file_icon(path, size),
        Source::Startup {
            family,
            task,
            fallback,
        } => crate::panels::startup::package_icon_identity(family, task)
            .and_then(|id| raster::shell_image(&format!("shell:AppsFolder\\{id}"), size))
            .or_else(|| fallback.as_ref().and_then(|path| file_icon(path, size))),
        Source::Account(account) => account_picture(account, size).or_else(|| {
            crate::win::known_folder(&FOLDERID_ProgramData).and_then(|folder| {
                raster::image_file(
                    &folder.join("Microsoft/User Account Pictures/user.png"),
                    size,
                    true,
                )
            })
        }),
        // Windows 11 Task Manager's service gears, then the Services console's artwork.
        Source::Service => icon_resource(r"%SystemRoot%\System32\Taskmgr.exe", -30653, size)
            .or_else(|| icon_resource(r"%SystemRoot%\System32\filemgmt.dll", 0, size)),
        Source::DefaultApplication => fallback().and_then(|icon| raster::scaled(&icon, size)),
    }
}

fn package_family(full_name: &str) -> Option<String> {
    use windows_sys::Win32::Storage::Packaging::Appx::PackageFamilyNameFromFullName;
    if full_name.chars().any(char::is_control) {
        return None;
    }
    let mut family = [0u16; 256];
    let mut length = family.len() as u32;
    let result = unsafe {
        PackageFamilyNameFromFullName(wide(full_name).as_ptr(), &mut length, family.as_mut_ptr())
    };
    (result == 0).then(|| from_wide(&family))
}

// SRUM can retain many old package versions. Its package-level records do not
// identify an individual application in a multi-app package.
fn package_logo(family: &str, size: i32) -> Option<Arc<Icon>> {
    use windows::{Management::Deployment::PackageManager, core::HSTRING};
    use windows_sys::Win32::UI::Shell::PathCreateFromUrlW;
    let packages = PackageManager::new()
        .ok()?
        .FindPackagesByUserSecurityIdPackageFamilyName(&HSTRING::new(), &family.into())
        .ok()?;
    packages.into_iter().find_map(|package| {
        if package.IsResourcePackage().ok()? || package.IsBundle().ok()? {
            return None;
        }
        let uri = package.Logo().ok()?;
        if !uri
            .SchemeName()
            .ok()?
            .to_string()
            .eq_ignore_ascii_case("file")
        {
            return None;
        }
        let url = uri.AbsoluteUri().ok()?;
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        if unsafe { PathCreateFromUrlW(url.as_ptr(), path.as_mut_ptr(), &mut length, 0) } < 0 {
            return None;
        }
        raster::image_file(Path::new(&from_wide(&path)), size, false)
    })
}

fn file_icon(path: &str, size: i32) -> Option<Arc<Icon>> {
    if Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        use windows::{
            Win32::{
                System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
                UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink},
            },
            core::{Interface, PCWSTR},
        };
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            file.Load(PCWSTR(wide(path).as_ptr()), STGM_READ).ok()?;
            let mut location = vec![0u16; 32768];
            let mut index = 0;
            if link.GetIconLocation(&mut location, &mut index).is_ok()
                && location[0] != 0
                && let Some(icon) = icon_resource(&from_wide(&location), index, size)
            {
                return Some(icon);
            }
            location.fill(0);
            link.GetPath(&mut location, null_mut(), SLGP_RAWPATH.0 as u32)
                .ok()?;
            return raster::shell_image(&from_wide(&location), size);
        }
    }
    raster::shell_image(path, size)
}

fn icon_resource(path: &str, index: i32, size: i32) -> Option<Arc<Icon>> {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let mut expanded = vec![0u16; 32768];
    let length = unsafe {
        ExpandEnvironmentStringsW(
            wide(path).as_ptr(),
            expanded.as_mut_ptr(),
            expanded.len() as u32,
        )
    };
    if length == 0 || length as usize > expanded.len() {
        return None;
    }
    let mut icon = null_mut();
    unsafe {
        windows_sys::Win32::UI::Shell::SHDefExtractIconW(
            expanded.as_ptr(),
            index,
            0,
            &mut icon,
            null_mut(),
            size as u32,
        )
    };
    let icon = Icon::owned(icon)?;
    Some(raster::scaled(&icon, size).unwrap_or(icon))
}

pub(super) fn stock(id: i32) -> Option<Arc<Icon>> {
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_SMALLICON, &mut info) };
    Icon::owned(info.hIcon)
}

pub(super) fn fallback() -> Option<Arc<Icon>> {
    stock(SIID_APPLICATION)
}

fn shell_identity(identity: &str) -> Option<String> {
    if identity.is_empty() || identity.chars().any(char::is_control) {
        return None;
    }
    if identity.starts_with("shell:AppsFolder\\") {
        return Some(identity.into());
    }
    if identity.contains('!') && !identity.contains(['\\', '/']) {
        return Some(format!("shell:AppsFolder\\{identity}"));
    }
    if identity.to_ascii_lowercase().starts_with("\\device\\") {
        for drive in b'A'..=b'Z' {
            let drive = format!("{}:", drive as char);
            let mut buffer = [0u16; 32768];
            if unsafe {
                QueryDosDeviceW(
                    wide(&drive).as_ptr(),
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                )
            } == 0
            {
                continue;
            }
            let device = from_wide(&buffer);
            if let Some(rest) = strip_device(identity, &device) {
                return Some(format!("{drive}{rest}"));
            }
        }
        return None;
    }
    let identity = identity.strip_prefix("\\??\\").unwrap_or(identity);
    Path::new(identity).is_absolute().then(|| identity.into())
}

pub(super) fn window_identity(window: HWND) -> Option<String> {
    window_property(window, 5)
}

pub(super) fn window_artwork(window: HWND, size: i32) -> Option<Arc<Icon>> {
    let location = window_property(window, 3)?;
    let (path, index) = resource_location(&location);
    icon_resource(path, index, size)
}

fn resource_location(location: &str) -> (&str, i32) {
    let (path, index) = location
        .rsplit_once(',')
        .and_then(|(path, index)| Some((path, index.trim().parse().ok()?)))
        .unwrap_or((location, 0));
    (path.trim().trim_start_matches('@').trim_matches('"'), index)
}

fn strip_device<'a>(identity: &'a str, device: &str) -> Option<&'a str> {
    let prefix = identity.get(..device.len())?;
    let rest = identity.get(device.len()..)?;
    (prefix.eq_ignore_ascii_case(device) && rest.starts_with('\\')).then_some(rest)
}

fn account_picture(account: &str, size: i32) -> Option<Arc<Icon>> {
    let account = wide(account);
    let (mut sid_size, mut domain_size) = (0, 0);
    let mut kind = SidTypeUser;
    unsafe {
        LookupAccountNameW(
            null(),
            account.as_ptr(),
            null_mut(),
            &mut sid_size,
            null_mut(),
            &mut domain_size,
            &mut kind,
        )
    };
    if sid_size == 0 || sid_size > 65536 || domain_size > 32768 {
        return None;
    }
    let mut sid = vec![0u8; sid_size as usize];
    let mut domain = vec![0u16; domain_size as usize];
    if unsafe {
        LookupAccountNameW(
            null(),
            account.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_size,
            domain.as_mut_ptr(),
            &mut domain_size,
            &mut kind,
        )
    } == 0
    {
        return None;
    }
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(sid.as_mut_ptr().cast(), &mut text) } == 0 {
        return None;
    }
    let sid = unsafe { crate::win::owned_wide(text) };
    unsafe { LocalFree(text.cast()) };
    let key = wide(&format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{sid}"
    ));
    for name in ["Image96", "Image64", "Image48", "Image192", "Image32"] {
        let mut value = vec![0u16; 32768];
        let mut bytes = (value.len() * 2) as u32;
        if unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut bytes,
            )
        } != 0
        {
            continue;
        }
        if let Some(icon) = raster::image_file(&PathBuf::from(from_wide(&value)), size, true) {
            return Some(icon);
        }
    }
    None
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/icon-resources.rs"]
mod tests;
