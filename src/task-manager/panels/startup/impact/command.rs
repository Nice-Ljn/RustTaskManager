use super::expand_environment;
use crate::win::{owned_wide, wide};
use std::{cmp::Ordering, ptr::null_mut};
use windows_sys::Win32::{
    Globalization::{CSTR_EQUAL, CSTR_LESS_THAN, CompareStringOrdinal},
    System::Com::CoTaskMemFree,
    UI::Shell::{PathIsNetworkPathW, SHEvaluateSystemCommandTemplate},
};

#[derive(Debug)]
pub(super) struct Command(Vec<u16>);

impl Command {
    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.0)
    }

    pub(super) fn literal(value: &str) -> Self {
        Self(value.encode_utf16().collect())
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        let expanded = expand_environment(value);
        let expanded = expanded.trim_start_matches(' ');
        if expanded.is_empty() || expanded.contains('\0') {
            return None;
        }
        let path = wide(expanded.trim_start_matches('"'));
        let parts = if unsafe { PathIsNetworkPathW(path.as_ptr()) } == 0 {
            shell_command(expanded)
        } else {
            None
        };
        let (exe, args) = parts
            .as_ref()
            .map(|(e, a)| (e.as_str(), a.as_str()))
            .or_else(|| split_command(expanded))?;
        let cmd = if args.is_empty() {
            format!("\"{exe}\"")
        } else {
            format!("\"{exe}\" {args}")
        };
        let key = Self::literal(&cmd);
        // The native diagnostic reader has room for 1023 UTF-16 units plus the terminator.
        (key.0.len() < 1024).then_some(key)
    }
}

fn shell_command(value: &str) -> Option<(String, String)> {
    let (mut exe, mut args) = (null_mut(), null_mut());
    let hr = unsafe {
        SHEvaluateSystemCommandTemplate(wide(value).as_ptr(), &mut exe, null_mut(), &mut args)
    };
    let parts = (hr >= 0 && !exe.is_null()).then(|| unsafe { (owned_wide(exe), owned_wide(args)) });
    unsafe {
        CoTaskMemFree(exe.cast());
        CoTaskMemFree(args.cast());
    }
    parts.filter(|(exe, _)| !exe.is_empty())
}

fn split_command(value: &str) -> Option<(&str, &str)> {
    let (exe, args) = if let Some(quoted) = value.strip_prefix('"') {
        quoted.split_once('"').unwrap_or((quoted, ""))
    } else {
        value.split_once(' ').unwrap_or((value, ""))
    };
    (!exe.is_empty()).then_some((exe, args.trim_start_matches(' ')))
}

impl Ord for Command {
    fn cmp(&self, other: &Self) -> Ordering {
        match unsafe {
            CompareStringOrdinal(
                self.0.as_ptr(),
                self.0.len() as i32,
                other.0.as_ptr(),
                other.0.len() as i32,
                1,
            )
        } {
            CSTR_LESS_THAN => Ordering::Less,
            CSTR_EQUAL => Ordering::Equal,
            _ => Ordering::Greater,
        }
    }
}
impl PartialOrd for Command {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Command {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Command {}
