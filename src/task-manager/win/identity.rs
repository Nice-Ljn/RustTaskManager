use super::{from_wide, wide};
use std::{path::Path, sync::Arc};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;

pub(crate) fn indirect_name(source: &str) -> Option<String> {
    use windows_sys::Win32::UI::Shell::SHLoadIndirectString;
    let mut text = vec![0u16; 32768];
    let hr = unsafe {
        SHLoadIndirectString(
            super::wide(source).as_ptr(),
            text.as_mut_ptr(),
            text.len() as u32,
            std::ptr::null(),
        )
    };
    (hr >= 0 && text[0] != 0).then(|| super::from_wide(&text))
}

pub(crate) fn app_name(identity: &str) -> Option<Arc<str>> {
    use windows::{
        Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY},
        core::PCWSTR,
    };
    let name = super::wide(&format!("shell:AppsFolder\\{identity}"));
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let text = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = super::owned_wide(text.0);
        windows_sys::Win32::System::Com::CoTaskMemFree(text.0.cast());
        (!name.trim().is_empty()).then(|| name.into())
    }
}

pub(crate) fn window_property(window: HWND, property: u32) -> Option<String> {
    use windows::{
        Win32::{
            Foundation::{HWND as Window, PROPERTYKEY},
            System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
            UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
        },
        core::GUID,
    };
    if window.is_null() {
        return None;
    }
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(Window(window)).ok()?;
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: property,
        };
        let mut value = store.GetValue(&key).ok()?;
        let text = PropVariantToStringAlloc(&value);
        let _ = PropVariantClear(&mut value);
        let text = text.ok()?;
        let identity = crate::win::owned_wide(text.0);
        windows_sys::Win32::System::Com::CoTaskMemFree(text.0.cast());
        (!identity.is_empty()).then_some(identity)
    }
}

pub(crate) fn package_family(full_name: &str) -> Option<String> {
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

pub(crate) fn package_installed(family: &str) -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER, Storage::Packaging::Appx::GetPackagesByPackageFamily,
    };
    let (mut count, mut length) = (0, 0);
    let status = unsafe {
        GetPackagesByPackageFamily(
            wide(family).as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        )
    };
    status == ERROR_INSUFFICIENT_BUFFER && count != 0
}

pub(crate) fn package_manifest<T>(
    family: &str,
    mut select: impl FnMut(&Path, &str, &str) -> Option<T>,
) -> Option<T> {
    use std::{fs::File, io::Read, path::PathBuf, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::ERROR_INSUFFICIENT_BUFFER,
        Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily},
    };
    let family = wide(family);
    let (mut count, mut length) = (0, 0);
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        )
    } != ERROR_INSUFFICIENT_BUFFER
        || count > 256
        || length > 1_048_576
    {
        return None;
    }
    let mut names = vec![null_mut(); count as usize];
    let mut buffer = vec![0; length as usize];
    if unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    } != 0
    {
        return None;
    }
    for name in names.into_iter().take(count as usize) {
        let mut length = 0;
        if unsafe { GetPackagePathByFullName(name, &mut length, null_mut()) }
            != ERROR_INSUFFICIENT_BUFFER
            || length > 32768
        {
            continue;
        }
        let mut path = vec![0; length as usize];
        if unsafe { GetPackagePathByFullName(name, &mut length, path.as_mut_ptr()) } != 0 {
            continue;
        }
        let folder = PathBuf::from(from_wide(&path));
        let mut xml = String::new();
        if File::open(folder.join("AppxManifest.xml"))
            .and_then(|file| file.take(2_097_153).read_to_string(&mut xml))
            .is_err()
            || xml.len() > 2_097_152
        {
            continue;
        }
        if let Some(result) = select(&folder, &unsafe { crate::win::owned_wide(name) }, &xml) {
            return Some(result);
        }
    }
    None
}

pub(crate) fn shell_identity(identity: &str) -> Option<String> {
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

pub(crate) fn strip_device<'a>(identity: &'a str, device: &str) -> Option<&'a str> {
    let prefix = identity.get(..device.len())?;
    let rest = identity.get(device.len()..)?;
    (prefix.eq_ignore_ascii_case(device) && rest.starts_with('\\')).then_some(rest)
}
