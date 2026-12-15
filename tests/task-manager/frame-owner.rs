use super::Content;

#[test]
fn frame_ownership_requires_one_distinct_foreign_content_process() {
    let frame_pid = 10;
    let mut content = Content {
        frame_pid,
        ..Default::default()
    };
    content.include(0);
    content.include(frame_pid);
    assert_eq!(content.owner(frame_pid), 0);
    content.include(31);
    content.include(31);
    assert_eq!(content.owner(frame_pid), 31);
    assert_eq!(content.owner(20), 0);
    content.include(32);
    content.include(31);
    assert_eq!(content.owner(frame_pid), 0);
}

#[test]
fn distinct_shell_registrations_on_one_pid_do_not_assign_the_host_to_either_app() {
    use std::{
        ptr::{null, null_mut},
        sync::Arc,
    };
    use windows::{
        Win32::{
            Foundation::{HWND, PROPERTYKEY},
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
        },
        core::GUID,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};
    use windows_sys::core::w;

    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0.0) };
        }
    }
    fn window() -> Window {
        let handle = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!("Grouped window"),
                0,
                0,
                0,
                20,
                20,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!handle.is_null());
        Window(HWND(handle))
    }
    fn register(window: &Window, id: &str) {
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(window.0).unwrap();
            store.SetValue(&key, &id.into()).unwrap();
            store.Commit().unwrap();
        }
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
    let _com = Com;
    let (a, b) = (window(), window());
    let handles = [a.0.0 as isize, b.0.0 as isize];
    let process: Arc<str> = r"c:\host.exe".into();
    let resolve =
        |pid, handles: &[isize]| super::identity(pid, handles.iter().copied(), Some(&process));
    let pid = std::process::id();
    assert_eq!(resolve(pid, &handles), (Some(process.clone()), false));
    register(&a, "Vendor.AppA");
    register(&b, "Vendor.AppA");
    assert_eq!(resolve(pid, &handles), (Some("vendor.appa".into()), false));
    register(&b, "Vendor.AppB");
    assert_eq!(resolve(pid, &handles), (None, true));
    assert_eq!(resolve(pid, &[handles[1], handles[0]]), (None, true));
    assert_eq!(
        resolve(pid, &handles[1..]),
        (Some("vendor.appb".into()), false)
    );
    assert_eq!(resolve(u32::MAX, &handles), (Some(process.clone()), false));
}
