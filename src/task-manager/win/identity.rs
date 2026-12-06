use std::sync::Arc;
use windows_sys::Win32::Foundation::HWND;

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
