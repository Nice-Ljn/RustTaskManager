use std::io;

use windows_sys::Win32::System::Registry::*;

use super::{Page, registry::Key};
use crate::sampler::Rate;

const PATH: &str = "Software\\RustTaskManager";

pub fn load_detail_columns() -> u64 {
    let mut bytes = [0; 8];
    Key::open(HKEY_CURRENT_USER, PATH, KEY_QUERY_VALUE | KEY_WOW64_64KEY)
        .and_then(|key| key.read("DetailColumnsV1", RRF_RT_REG_QWORD, &mut bytes))
        .ok()
        .filter(|&size| size == bytes.len())
        .map_or(0, |_| u64::from_le_bytes(bytes))
}

pub fn save_detail_columns(mask: u64) -> io::Result<()> {
    Key::create(HKEY_CURRENT_USER, PATH)?.write("DetailColumnsV1", REG_QWORD, &mask.to_le_bytes())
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
            theme: Theme::Light,
        }
    }
}

impl Preferences {
    pub fn load() -> Self {
        let mut data = [0; 5];
        let key = Key::open(HKEY_CURRENT_USER, PATH, KEY_QUERY_VALUE | KEY_WOW64_64KEY);
        if key
            .and_then(|key| key.read("Preferences", RRF_RT_REG_BINARY, &mut data))
            .is_ok_and(|size| size == data.len())
        {
            Self::decode(data)
        } else {
            Self::default()
        }
    }

    pub fn save(self) -> io::Result<()> {
        Key::create(HKEY_CURRENT_USER, PATH)?.write("Preferences", REG_BINARY, &self.encode())
    }

    fn encode(self) -> [u8; 5] {
        let flags = u8::from(self.grouped)
            | u8::from(self.topmost) << 1
            | u8::from(self.acrylic) << 2
            | u8::from(self.all_history) << 3
            | u8::from(self.minimize_on_use) << 4
            | u8::from(self.hide_when_minimized) << 5
            | u8::from(self.confirm_efficiency) << 6
            | u8::from(self.local_history) << 7;
        [
            1,
            self.start_page as u8,
            self.rate as u8,
            flags,
            self.theme as u8,
        ]
    }

    fn decode([version, page, rate, flags, theme]: [u8; 5]) -> Self {
        if version != 1 {
            return Self::default();
        }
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
