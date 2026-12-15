use super::{shell, wide};
use std::{
    io,
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::Foundation::HWND;

pub enum HistoryLaunch {
    Opened,
    Choose(Vec<(String, String)>),
}

fn desktop_image(identity: &str) -> Option<PathBuf> {
    if identity.eq_ignore_ascii_case("System") {
        return Some(
            crate::win::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_System)?
                .join("ntoskrnl.exe"),
        );
    }
    let path = PathBuf::from(crate::win::identity::shell_identity(identity)?);
    path.is_absolute().then_some(path)
}

pub fn history_search(identity: &str, name: &str) -> String {
    // Windows searches by image filename and display name, without the installation directory.
    let image = desktop_image(identity);
    match image
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
    {
        Some(file) if !file.eq_ignore_ascii_case(name) && !name.is_empty() => {
            format!("{file} {name}")
        }
        Some(file) => file.to_owned(),
        None => name.to_owned(),
    }
}

pub fn history_file(identity: &str) -> Option<PathBuf> {
    if let Some(path) = desktop_image(identity) {
        return path.is_file().then_some(path);
    }
    let id = identity
        .strip_prefix("shell:AppsFolder\\")
        .unwrap_or(identity);
    if id.contains(['\\', '/']) || id.chars().any(char::is_control) {
        return None;
    }
    let family;
    let (family, app) = if let Some((family, app)) = id.split_once('!') {
        (family, Some(app))
    } else {
        family = crate::win::identity::package_family(id)?;
        (family.as_str(), None)
    };
    crate::win::identity::package_manifest(family, |folder, full, xml| {
        if app.is_none() && !full.eq_ignore_ascii_case(id) {
            return None;
        }
        let path = folder.join(manifest_executable(xml, app)?);
        path.is_file().then_some(path)
    })
}

fn manifest_executable(xml: &str, app: Option<&str>) -> Option<PathBuf> {
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::new();
    let mut result: Option<PathBuf> = None;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                let name = tag.local_name();
                if name.as_ref() == b"Application"
                    && stack.len() == 2
                    && stack[0] == b"Package"
                    && stack[1] == b"Applications"
                {
                    let attribute = |key: &[u8]| {
                        tag.try_get_attribute(key)
                            .ok()
                            .flatten()?
                            .decode_and_unescape_value(reader.decoder())
                            .ok()
                            .map(|v| v.into_owned())
                    };
                    if app.is_none_or(|id| {
                        attribute(b"Id").is_some_and(|s| s.eq_ignore_ascii_case(id))
                    }) {
                        let path = PathBuf::from(attribute(b"Executable")?);
                        if path.as_os_str().is_empty()
                            || !path.components().all(|c| matches!(c, Component::Normal(_)))
                            || result.as_ref().is_some_and(|previous| {
                                !path.as_os_str().eq_ignore_ascii_case(previous.as_os_str())
                            })
                        {
                            return None;
                        }
                        result = Some(path);
                    }
                }
                if stack.len() >= 64 {
                    return None;
                }
                stack.push(name.as_ref().to_vec());
            }
            Event::End(_) => {
                stack.pop()?;
            }
            Event::Eof => return result,
            Event::DocType(_) => return None,
            _ => {}
        }
    }
}

pub fn open_history_app(window: HWND, identity: &str) -> io::Result<HistoryLaunch> {
    let missing = || {
        io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("此历史记录没有可打开的已安装应用"),
        )
    };
    if let Some(target) = crate::win::identity::shell_identity(identity) {
        if let Some(id) = target.strip_prefix("shell:AppsFolder\\") {
            let (family, _) = id.split_once('!').ok_or_else(missing)?;
            let canonical = history_package_apps(family)?
                .into_iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(id))
                .ok_or_else(missing)?;
            activate_app(&canonical.0)?;
        } else {
            let path = Path::new(&target);
            if !path.is_absolute()
                || !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                || !path.is_file()
            {
                return Err(missing());
            }
            shell(window, "open", path.as_os_str(), None)?;
        }
        return Ok(HistoryLaunch::Opened);
    }
    let family = crate::win::identity::package_family(identity).ok_or_else(missing)?;
    let apps = history_package_apps(&family)?;
    choose_or_open(apps, activate_app)
}

fn choose_or_open(
    apps: Vec<(String, String)>,
    activate: impl FnOnce(&str) -> io::Result<u32>,
) -> io::Result<HistoryLaunch> {
    match apps.as_slice() {
        [(id, _)] => {
            activate(id)?;
            Ok(HistoryLaunch::Opened)
        }
        [] => Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("此程序包没有可打开的已安装应用"),
        )),
        _ => Ok(HistoryLaunch::Choose(apps)),
    }
}

pub(super) fn history_package_apps(family: &str) -> io::Result<Vec<(String, String)>> {
    use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.map_err(io::Error::other)?;
    struct Runtime;
    impl Drop for Runtime {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _runtime = Runtime;
    let manager =
        windows::Management::Deployment::PackageManager::new().map_err(io::Error::other)?;
    let packages = manager
        .FindPackagesByUserSecurityIdPackageFamilyName(
            &windows::core::HSTRING::new(),
            &family.into(),
        )
        .map_err(io::Error::other)?;
    let mut apps = std::collections::BTreeMap::new();
    for package in packages {
        if package.IsResourcePackage().unwrap_or(true) || package.IsBundle().unwrap_or(true) {
            continue;
        }
        for entry in package.GetAppListEntries().map_err(io::Error::other)? {
            let id = entry
                .AppInfo()
                .and_then(|info| info.AppUserModelId())
                .map_err(io::Error::other)?
                .to_string();
            let title = entry
                .DisplayInfo()
                .and_then(|info| info.DisplayName())
                .ok()
                .map(|name| name.to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.clone());
            apps.insert(id, title);
        }
    }
    Ok(apps.into_iter().collect())
}

pub fn activate_app(id: &str) -> io::Result<u32> {
    use windows::Win32::{
        System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance},
        UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager},
    };
    use windows::core::PCWSTR;
    let manager: IApplicationActivationManager =
        unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) }
            .map_err(io::Error::other)?;
    unsafe { manager.ActivateApplication(PCWSTR(wide(id).as_ptr()), PCWSTR::null(), AO_NONE) }
        .map_err(io::Error::other)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/history-app.rs"]
mod tests;
