use super::{from_wide, wide};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::Arc;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::core::w;

pub fn version_string(path: &Path, field: &str) -> Option<Arc<str>> {
    let (version, translations) = version_info(path)?;
    string(&version, *translations.first()?, field)
}

pub(crate) fn chinese_name(path: &Path) -> Option<Arc<str>> {
    let (version, mut translations) = version_info(path)?;
    // A file may list English first even on a Chinese system.
    translations.sort_by_key(|(lang, _)| lang & 0x3ff != 4);
    for field in ["FileDescription", "ProductName"] {
        for &translation in &translations {
            if let Some(name) = string(&version, translation, field)
                && name.chars().any(|c| ('一'..='鿿').contains(&c))
                && !name.chars().any(char::is_control)
            {
                return Some(name);
            }
        }
    }
    None
}

type Translation = (u16, u16);
fn version_info(path: &Path) -> Option<(Vec<u32>, Vec<Translation>)> {
    use std::path::{Component, Prefix};
    // Resolve metadata only on local executable paths. A registry command may be a UNC path.
    if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut reserved = 0;
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut reserved) };
    if size == 0 || size > 256 * 1024 {
        return None;
    }
    let mut version = vec![0u32; (size as usize).div_ceil(4)];
    let block = version.as_mut_ptr().cast();
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, block) } == 0 {
        return None;
    }
    let mut pointer = null_mut();
    let mut length = 0;
    if unsafe {
        VerQueryValueW(
            block,
            w!("\\VarFileInfo\\Translation"),
            &mut pointer,
            &mut length,
        )
    } == 0
        || pointer.is_null()
        || length < 4
    {
        return None;
    }
    let translations = (0..(length as usize / 4).min(64))
        .map(|index| {
            let pair = unsafe { pointer.cast::<u16>().add(index * 2) };
            unsafe { (pair.read_unaligned(), pair.add(1).read_unaligned()) }
        })
        .collect();
    Some((version, translations))
}

fn string(version: &[u32], (language, page): Translation, field: &str) -> Option<Arc<str>> {
    let block = version.as_ptr().cast();
    let mut pointer = null_mut();
    let mut length = 0;
    let name = wide(&format!(
        "\\StringFileInfo\\{language:04x}{page:04x}\\{field}"
    ));
    if unsafe { VerQueryValueW(block, name.as_ptr(), &mut pointer, &mut length) } == 0
        || pointer.is_null()
        || length == 0
    {
        return None;
    }
    let text = from_wide(unsafe { std::slice::from_raw_parts(pointer.cast(), length as usize) });
    (!text.trim().is_empty()).then(|| Arc::from(text.trim()))
}
