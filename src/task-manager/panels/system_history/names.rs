use super::{
    Com, Entry,
    apps::{property, shell_string},
};
use crate::win::{self, identity::shell_identity};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock, Mutex},
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN_NORMALDISPLAY,
};
use windows::core::{Interface, Result, w};
use windows_sys::Win32::{
    Storage::FileSystem::GetDriveTypeW,
    System::{
        Com::{COINIT_MULTITHREADED, CoInitializeEx},
        WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK},
    },
};

type Names = HashMap<String, Option<Arc<str>>>;
// Some launchers install the actual executable under app or app-<version>.
// Keep the directory above those components and the exact executable name.
fn launcher_path(path: &str) -> Option<String> {
    let (mut dir, exe) = path.rsplit_once('\\')?;
    let original = dir;
    for _ in 0..2 {
        let Some((parent, part)) = dir.rsplit_once('\\') else {
            break;
        };
        let version = part
            .strip_prefix("app-")
            .or_else(|| part.strip_prefix('v'))
            .unwrap_or(part);
        if part != "app"
            && !(version.contains('.')
                && version
                    .split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        {
            break;
        }
        dir = parent;
    }
    (dir != original && dir.contains('\\')).then(|| format!("{dir}\\{exe}"))
}
fn register(links: &mut Names, target: &str, name: &str) {
    if !name.chars().any(|c| ('一'..='鿿').contains(&c)) || name.chars().any(char::is_control) {
        return;
    }
    let target = target.to_lowercase();
    insert(links, &target, name);
    if let Some(alias) = launcher_path(&target) {
        insert(links, &alias, name);
    }
}
fn insert(links: &mut Names, target: &str, name: &str) {
    // Shortcuts with different arguments can use the same launcher.
    links
        .entry(target.to_owned())
        .and_modify(|old| {
            if old.as_deref() != Some(name) {
                *old = None
            }
        })
        .or_insert_with(|| Some(name.into()));
}
fn shortcuts() -> Result<Names> {
    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
    let _com = Com(hr >= 0);
    let folder: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)? };
    let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems)? };
    let target = property(w!("System.Link.TargetParsingPath"))?;
    let mut links = Names::new();
    loop {
        let mut next = [None];
        unsafe { items.Next(&mut next, None)? };
        let [Some(item)] = next else { break };
        if let Ok(item) = item.cast::<IShellItem2>()
            && let Some(path) = shell_string(unsafe { item.GetString(&target) })
            && let Some(name) = shell_string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) })
        {
            register(&mut links, &path, &name);
        }
    }
    Ok(links)
}
fn lookup(links: &Names, path: &str) -> Option<Arc<str>> {
    links
        .get(path)
        .or_else(|| links.get(&launcher_path(path)?))
        .cloned()
        .flatten()
}
fn resolve(key: &str) -> Option<Arc<str>> {
    static LINKS: LazyLock<Names> = LazyLock::new(|| shortcuts().unwrap_or_default());
    let path = shell_identity(key)?.to_lowercase();
    if let Some(name) = lookup(&LINKS, &path) {
        return Some(name);
    }
    let [letter, b':', b'\\', ..] = path.as_bytes() else {
        return None;
    };
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    let root = win::wide(&path[..3]);
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_RAMDISK
    ) {
        return None;
    }
    win::chinese_name(Path::new(&path))
}
// Called only for complete lists on background workers, never for each chart bucket.
pub(crate) fn localize(entries: &mut [Entry]) {
    static CACHE: LazyLock<Mutex<Names>> = LazyLock::new(Mutex::default);
    let mut names = CACHE.lock().unwrap_or_else(|err| err.into_inner());
    if names.len() > 16384 {
        names.clear()
    }
    apply(entries, &mut names, resolve);
}
fn apply(entries: &mut [Entry], cache: &mut Names, resolve: impl Fn(&str) -> Option<Arc<str>>) {
    for entry in entries {
        if !entry.key.ends_with(".exe") || !entry.key.contains('\\') || entry.is_packaged() {
            continue;
        }
        let name = cache
            .entry(entry.key.to_string())
            .or_insert_with(|| resolve(&entry.key));
        if let Some(name) = name {
            entry.name = name.clone();
        }
    }
}
#[cfg(test)]
#[path = "../../../../tests/task-manager/history-names.rs"]
mod tests;
