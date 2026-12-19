use super::Usage;
use crate::panels::history::SystemAppKind;
use crate::win::identity::package_family;
use std::collections::{HashMap, hash_map::Entry};
use std::sync::Arc;
use windows::Win32::{
    Foundation::PROPERTYKEY,
    UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
        KF_FLAG_DEFAULT, PropertiesSystem::PSGetPropertyKeyFromName, SHGetKnownFolderItem,
        SIGDN_NORMALDISPLAY,
    },
};
use windows::core::{Interface, PCWSTR, PWSTR, Result, w};

const SETTINGS_APP: &str =
    "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

struct Package {
    key: String,
    name: Arc<str>,
    kind: SystemAppKind,
}

#[derive(Default)]
pub(super) struct Catalog {
    families: HashMap<String, Package>,
}

impl Catalog {
    // The packaged-app view starts with the Shell inventory, including apps with no usage.
    pub(super) fn read() -> Result<Self> {
        let folder: IShellItem =
            unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)? };
        let items: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems)? };
        let host = property(w!("System.AppUserModel.HostEnvironment"))?;
        let parent = property(w!("System.AppUserModel.ParentID"))?;
        let app_id = property(w!("System.AppUserModel.ID"))?;
        let package_name = property(w!("System.AppUserModel.PackageFullName"))?;
        let mut catalog = Self::default();
        loop {
            let mut next = [None];
            unsafe { items.Next(&mut next, None)? };
            let [Some(item)] = next else { break };
            let Ok(item) = item.cast::<IShellItem2>() else {
                continue;
            };
            if !matches!(unsafe { item.GetUInt32(&host) }, Ok(1 | 2))
                || shell_string(unsafe { item.GetString(&parent) }).is_some()
            {
                continue;
            }
            if let (Some(id), Some(full), Some(name)) = (
                shell_string(unsafe { item.GetString(&app_id) }),
                shell_string(unsafe { item.GetString(&package_name) }),
                shell_string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }),
            ) {
                catalog.register(&id, &full, &name);
            }
        }
        Ok(catalog)
    }

    fn register(&mut self, id: &str, full: &str, name: &str) {
        let Some((family, _)) = id.split_once('!') else {
            return;
        };
        self.families
            .entry(family.to_lowercase())
            .or_insert_with(|| Package {
                key: full.to_lowercase(),
                name: name.into(),
                kind: if id.eq_ignore_ascii_case(SETTINGS_APP) {
                    SystemAppKind::Other
                } else if name.eq_ignore_ascii_case("Microsoft Edge") {
                    SystemAppKind::Edge
                } else {
                    SystemAppKind::Packaged
                },
            });
    }

    pub(super) fn pending_entries(&self) -> Vec<crate::panels::history::Entry> {
        self.families
            .values()
            .map(|app| crate::panels::history::Entry {
                key: app.key.as_str().into(),
                name: app.name.clone(),
                system_kind: Some(app.kind),
                local: true,
                cpu: 0,
                cpu_available: false,
                received: None,
                sent: None,
                metered: None,
                unmetered: None,
                tile_bytes: None,
                system_network_total: None,
            })
            .collect()
    }

    pub(super) fn apply(&self, rows: &mut HashMap<String, Usage>) {
        self.map_recorded(rows);
        for package in self.families.values() {
            rows.entry(package.key.clone()).or_insert_with(|| {
                let mut usage = Usage::new(&package.name);
                usage.kind = package.kind;
                usage.local = true;
                usage
            });
        }
    }

    pub(super) fn map_recorded(&self, rows: &mut HashMap<String, Usage>) {
        for (mut key, mut usage) in std::mem::take(rows) {
            if usage.kind == SystemAppKind::Packaged {
                let identity = key.split(['!', ' ']).next().unwrap_or(&key);
                let installed = self.families.get(identity).or_else(|| {
                    package_family(identity)
                        .and_then(|family| self.families.get(&family.to_lowercase()))
                });
                if let Some(package) = installed {
                    key.clone_from(&package.key);
                    usage.name = package.name.clone();
                    usage.kind = package.kind;
                } else {
                    // Keep uninstalled and non-launchable package records in the all-process view.
                    usage.kind = SystemAppKind::Other;
                }
            }
            match rows.entry(key) {
                Entry::Occupied(mut row) => row.get_mut().merge(usage),
                Entry::Vacant(row) => {
                    row.insert(usage);
                }
            }
        }
    }
}

pub(super) fn property(name: PCWSTR) -> Result<PROPERTYKEY> {
    let mut key = PROPERTYKEY::default();
    unsafe { PSGetPropertyKeyFromName(name, &mut key)? };
    Ok(key)
}

pub(super) fn shell_string(value: Result<PWSTR>) -> Option<String> {
    let value = value.ok()?;
    let text = unsafe { crate::win::owned_wide(value.0) };
    unsafe { windows_sys::Win32::System::Com::CoTaskMemFree(value.0.cast()) };
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/history-catalog.rs"]
mod tests;
