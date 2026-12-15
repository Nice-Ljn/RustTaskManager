use std::io;

use windows_sys::Win32::System::Registry::*;

use super::{Page, registry::Key};
use crate::sampler::Rate;

#[cfg(not(test))]
fn settings_path() -> &'static str {
    r"Software\RustTaskManager"
}

#[cfg(test)]
pub(crate) fn settings_path() -> &'static str {
    static PATH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(
            r"Software\RustTaskManager\Tests\Preferences-{}",
            std::process::id()
        )
    });
    &PATH
}

fn cutoff_key(all: bool) -> &'static str {
    if all {
        "SystemHistoryAllSince"
    } else {
        "SystemHistoryUserSince"
    }
}

fn column_key(page: Page) -> &'static str {
    match page {
        Page::Processes => "ProcessColumnsV1",
        Page::Details => "DetailColumnsV1",
        Page::Startup => "StartupColumnsV1",
        Page::Users => "UserColumnsV1",
        Page::History => "HistoryColumnsV1",
        Page::Services => "ServiceColumnsV1",
        _ => unreachable!("not a table page"),
    }
}

pub fn reset() -> io::Result<()> {
    reset_in(&Key::create(HKEY_CURRENT_USER, settings_path())?)
}

fn reset_in(key: &Key) -> io::Result<()> {
    for page in [
        Page::Processes,
        Page::Details,
        Page::Services,
        Page::Startup,
        Page::Users,
        Page::History,
    ] {
        key.remove_value(column_key(page))?;
    }
    for page in Page::ALL {
        key.remove_value(&format!("Grid{}V1", page as u8))?;
        key.remove_value(&format!("Sort{}V1", page as u8))?;
    }
    for name in [
        cutoff_key(false),
        cutoff_key(true),
        "Preferences",
        "WindowPlacementV1",
        "SummaryWindowPlacementV1",
        "ResourceUnitsV1",
        "SidebarGraphsV1",
        "SidebarSummaryV1",
    ] {
        key.remove_value(name)?;
    }
    Ok(())
}

pub(crate) fn read_view(name: &str) -> Vec<u8> {
    let mut data = vec![0; 1024];
    let Ok(length) = Key::open(
        HKEY_CURRENT_USER,
        settings_path(),
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
    .and_then(|key| key.read(name, RRF_RT_REG_BINARY, &mut data)) else {
        return Vec::new();
    };
    data.truncate(length);
    data
}

pub(crate) fn write_view(name: &str, data: &[u8]) -> io::Result<()> {
    Key::create(HKEY_CURRENT_USER, settings_path())?.write(name, REG_BINARY, data)
}

pub fn load_columns(page: Page) -> Option<u64> {
    let mut bytes = [0; 8];
    Key::open(
        HKEY_CURRENT_USER,
        settings_path(),
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
    .and_then(|key| key.read(column_key(page), RRF_RT_REG_QWORD, &mut bytes))
    .ok()
    .filter(|&size| size == bytes.len())
    .map(|_| u64::from_le_bytes(bytes))
}

pub fn save_columns(page: Page, mask: u64) -> io::Result<()> {
    Key::create(HKEY_CURRENT_USER, settings_path())?.write(
        column_key(page),
        REG_QWORD,
        &mask.to_le_bytes(),
    )
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Theme {
    System,
    #[default]
    Light,
    Dark,
}

impl Theme {
    pub fn dark(self) -> bool {
        match self {
            Self::Dark => true,
            Self::Light => false,
            Self::System => {
                let key = Key::open(
                    HKEY_CURRENT_USER,
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                    KEY_QUERY_VALUE,
                );
                let mut value = [0; 4];
                key.and_then(|key| key.read("AppsUseLightTheme", RRF_RT_REG_DWORD, &mut value))
                    .is_ok_and(|_| u32::from_le_bytes(value) == 0)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelDumpOptions {
    pub abort_on_pressure: bool,
    pub hypervisor_pages: bool,
    pub nonessential_pages: bool,
    pub user_pages: bool,
}

impl Default for KernelDumpOptions {
    fn default() -> Self {
        Self {
            abort_on_pressure: true,
            hypervisor_pages: false,
            nonessential_pages: false,
            user_pages: false,
        }
    }
}

impl KernelDumpOptions {
    pub(crate) fn bits(self) -> u8 {
        u8::from(self.abort_on_pressure)
            | u8::from(self.hypervisor_pages) << 1
            | u8::from(self.nonessential_pages) << 2
            | u8::from(self.user_pages) << 3
    }

    pub(crate) fn from_bits(bits: u8) -> Option<Self> {
        (bits <= 0x0f).then_some(Self {
            abort_on_pressure: bits & 1 != 0,
            hypervisor_pages: bits & 2 != 0,
            nonessential_pages: bits & 4 != 0,
            user_pages: bits & 8 != 0,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences {
    pub start_page: Page,
    pub rate: Rate,
    pub grouped: bool,
    pub topmost: bool,
    pub acrylic: bool,
    pub all_history: bool,
    pub local_history: bool,
    pub minimize_on_use: bool,
    pub hide_when_minimized: bool,
    pub confirm_efficiency: bool,
    pub full_account_name: bool,
    pub history_all_processes: bool,
    pub kernel_dump: KernelDumpOptions,
    pub theme: Theme,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            start_page: Page::Processes,
            rate: Rate::Normal,
            grouped: true,
            topmost: false,
            acrylic: true,
            all_history: false,
            local_history: false,
            minimize_on_use: false,
            hide_when_minimized: false,
            confirm_efficiency: false,
            full_account_name: false,
            history_all_processes: false,
            kernel_dump: KernelDumpOptions::default(),
            theme: Theme::Light,
        }
    }
}

impl Preferences {
    pub fn load() -> Self {
        let mut data = [0; 7];
        let key = Key::open(
            HKEY_CURRENT_USER,
            settings_path(),
            KEY_QUERY_VALUE | KEY_WOW64_64KEY,
        );
        if let Ok(size) = key.and_then(|key| key.read("Preferences", RRF_RT_REG_BINARY, &mut data))
        {
            Self::decode(&data[..size])
        } else {
            Self::default()
        }
    }

    pub fn save(self) -> io::Result<()> {
        Key::create(HKEY_CURRENT_USER, settings_path())?.write(
            "Preferences",
            REG_BINARY,
            &self.encode(),
        )
    }

    fn encode(self) -> [u8; 7] {
        let flags = u8::from(self.grouped)
            | u8::from(self.topmost) << 1
            | u8::from(self.acrylic) << 2
            | u8::from(self.all_history) << 3
            | u8::from(self.minimize_on_use) << 4
            | u8::from(self.hide_when_minimized) << 5
            | u8::from(self.confirm_efficiency) << 6
            | u8::from(self.local_history) << 7;
        [
            2,
            self.start_page as u8,
            self.rate as u8,
            flags,
            self.theme as u8,
            u8::from(self.full_account_name) | u8::from(self.history_all_processes) << 1,
            self.kernel_dump.bits(),
        ]
    }

    fn decode(data: &[u8]) -> Self {
        let (display, kernel_dump) = match data {
            // Before v2 both the qualified account name and all process history were always shown.
            [1, _, _, _, _] => (3, KernelDumpOptions::default()),
            [2, _, _, _, _, display, dump] => (
                *display,
                KernelDumpOptions::from_bits(*dump).unwrap_or_default(),
            ),
            _ => return Self::default(),
        };
        let [page, rate, flags, theme] = [data[1], data[2], data[3], data[4]];
        Self {
            start_page: Page::from_index(page as usize).unwrap_or_default(),
            rate: Rate::ALL.get(rate as usize).copied().unwrap_or_default(),
            grouped: flags & 1 != 0,
            topmost: flags & 2 != 0,
            acrylic: flags & 4 != 0,
            all_history: flags & 8 != 0,
            local_history: flags & 128 != 0,
            minimize_on_use: flags & 16 != 0,
            hide_when_minimized: flags & 32 != 0,
            confirm_efficiency: flags & 64 != 0,
            full_account_name: display & 1 != 0,
            history_all_processes: display & 2 != 0,
            kernel_dump,
            theme: [Theme::System, Theme::Light, Theme::Dark]
                .get(theme as usize)
                .copied()
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/preferences.rs"]
mod tests;
