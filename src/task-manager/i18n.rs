//! Resolve shared labels from the installed Task Manager language resources.
use crate::win::{from_wide, known_folder, wide};
use std::{collections::HashMap, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::*,
    Globalization::GetUserDefaultUILanguage,
    System::LibraryLoader::*,
    UI::{Shell::SHLoadIndirectString, WindowsAndMessaging::*},
};

enum Resource {
    Custom,
    String(u32),
    Menu(u16, u32),
    Pri(&'static str),
}
mod catalog;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Language {
    Simplified,
    Traditional,
    English,
    System,
}

impl Language {
    fn from_id(id: u16) -> Self {
        match id {
            0x0804 | 0x1004 | 0x7804 | 0x0004 => Self::Simplified,
            0x0404 | 0x0c04 | 0x1404 | 0x7c04 => Self::Traditional,
            _ if id & 0x03ff == 9 => Self::English,
            _ => Self::System,
        }
    }
}

#[cfg(test)]
thread_local! {
    // Existing window fixtures assert Simplified Chinese captions. Locale tests
    // can exercise the same controls on their own UI thread without changing Windows.
    pub(crate) static TEST_LANGUAGE: std::cell::Cell<Language> = const { std::cell::Cell::new(Language::Simplified) };
}

pub(crate) fn language() -> Language {
    #[cfg(test)]
    {
        TEST_LANGUAGE.get()
    }
    #[cfg(not(test))]
    {
        static LANGUAGE: OnceLock<Language> = OnceLock::new();
        *LANGUAGE.get_or_init(|| Language::from_id(unsafe { GetUserDefaultUILanguage() }))
    }
}

pub(crate) fn text(source: &str) -> &str {
    type Catalog = OnceLock<HashMap<&'static str, String>>;
    static ENGLISH: Catalog = OnceLock::new();
    static TRADITIONAL: Catalog = OnceLock::new();
    static SYSTEM: Catalog = OnceLock::new();
    let lang = language();
    let catalog = match lang {
        Language::Simplified => return source,
        Language::English => &ENGLISH,
        Language::Traditional => &TRADITIONAL,
        Language::System => &SYSTEM,
    };
    catalog
        .get_or_init(|| catalog_for(lang))
        .get(source)
        .map_or(source, String::as_str)
}

fn catalog_for(lang: Language) -> HashMap<&'static str, String> {
    let native = lang != Language::English
        && lang == Language::from_id(unsafe { GetUserDefaultUILanguage() });
    let system = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_System);
    let module = if !native {
        std::ptr::null_mut()
    } else {
        system.as_ref().map_or(std::ptr::null_mut(), |p| unsafe {
            LoadLibraryExW(
                wide(&p.join("Taskmgr.exe").to_string_lossy()).as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
            )
        })
    };
    let pri = system
        .as_ref()
        .and_then(|p| p.parent())
        .map(|p| p.join(r"SystemResources\Windows.UI.TaskManager\Windows.UI.TaskManager.pri"));
    let mut menus = HashMap::new();
    let result = catalog::STRINGS
        .iter()
        .map(|&(source, traditional, english, ref resource)| {
            let mut buf = [0u16; 512];
            let ok = native
                && match resource {
                    Resource::String(id) if !module.is_null() => unsafe {
                        LoadStringW(module, *id, buf.as_mut_ptr(), buf.len() as i32) > 0
                    },
                    Resource::Menu(index, id) if !module.is_null() => {
                        let menu = *menus.entry(index).or_insert_with(|| unsafe {
                            LoadMenuW(module, usize::from(*index) as _)
                        });
                        !menu.is_null()
                            && unsafe {
                                GetMenuStringW(
                                    menu,
                                    *id,
                                    buf.as_mut_ptr(),
                                    buf.len() as i32,
                                    MF_BYCOMMAND,
                                ) > 0
                            }
                    }
                    Resource::Pri(key) => pri.as_ref().is_some_and(|path| {
                        let uri = wide(&format!(
                            "@{{{}?ms-resource://Windows.UI.TaskManager/resources/{key}}}",
                            path.display()
                        ));
                        unsafe {
                            SHLoadIndirectString(
                                uri.as_ptr(),
                                buf.as_mut_ptr(),
                                buf.len() as u32,
                                std::ptr::null(),
                            ) >= 0
                        }
                    }),
                    _ => false,
                };
            let label = if ok {
                clean_label(&from_wide(&buf))
            } else {
                String::new()
            };
            let fallback = if lang == Language::Traditional {
                traditional
            } else {
                english
            };
            (
                source,
                if label.is_empty() {
                    fallback.to_owned()
                } else {
                    label
                },
            )
        })
        .collect();
    for menu in menus.into_values().filter(|m| !m.is_null()) {
        unsafe { DestroyMenu(menu) };
    }
    if !module.is_null() {
        unsafe { FreeLibrary(module) };
    }
    result
}

fn clean_label(s: &str) -> String {
    let s = s.split('\t').next().unwrap_or(s);
    let mut chars = s.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '(' && chars.peek() == Some(&'&') {
            let mut rest = chars.clone();
            rest.next();
            rest.next();
            if rest.next() == Some(')') {
                chars = rest;
                continue;
            }
        }
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
            } else {
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[macro_export]
macro_rules! local_format { ($zh:literal,$hant:literal,$en:literal $(,$($args:tt)*)?) => {
    match $crate::i18n::language() {
        $crate::i18n::Language::Simplified => format!($zh $(,$($args)*)?),
        $crate::i18n::Language::Traditional => format!($hant $(,$($args)*)?),
        _ => format!($en $(,$($args)*)?),
    }
}; }
#[macro_export]
macro_rules! local_write { ($dst:expr,$zh:literal,$hant:literal,$en:literal $(,$($args:tt)*)?) => {
    match $crate::i18n::language() {
        $crate::i18n::Language::Simplified => write!($dst,$zh $(,$($args)*)?),
        $crate::i18n::Language::Traditional => write!($dst,$hant $(,$($args)*)?),
        _ => write!($dst,$en $(,$($args)*)?),
    }
}; }

#[cfg(test)]
#[path = "../../tests/task-manager/i18n.rs"]
mod tests;
