use super::{shell, wide};
use std::{io, path::Path};
use windows_sys::Win32::Foundation::HWND;

pub enum HistoryLaunch {
    Opened,
    Choose(Vec<(String, String)>),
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
