use super::*;

#[test]
fn history_file_and_search_follow_the_selected_identity() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("Example.exe");
    std::fs::write(&image, []).unwrap();
    let key = image.to_str().unwrap();
    assert_eq!(history_file(key).as_deref(), Some(image.as_path()));
    assert_eq!(
        history_search(key, "Example App"),
        "Example.exe Example App"
    );
    assert_eq!(history_search(key, "example.exe"), "Example.exe");
    std::fs::remove_file(&image).unwrap();
    assert!(history_file(key).is_none());
    assert_eq!(
        history_search(key, "Example App"),
        "Example.exe Example App"
    );
    assert_eq!(history_search("Absent_vendor!App", "应用 A"), "应用 A");
    assert!(history_file("Absent_vendor!App").is_none());
    assert!(history_file("System").unwrap().ends_with("ntoskrnl.exe"));
}

#[test]
fn package_properties_resolve_only_the_exact_or_unambiguous_application_image() {
    let xml = r#"<Package><Applications>
        <Application Id="First" Executable="bin\one.exe"><Extensions><Extension Executable="other.exe"/></Extensions></Application>
        <Application Id="Second" Executable="bin\two.exe"/>
        </Applications></Package>"#;
    assert_eq!(
        manifest_executable(xml, Some("FIRST")),
        Some(r"bin\one.exe".into())
    );
    assert!(manifest_executable(xml, Some("deleted")).is_none());
    assert!(manifest_executable(xml, None).is_none());
    assert_eq!(
        manifest_executable(&xml.replace("two.exe", "one.exe"), None),
        Some(r"bin\one.exe".into())
    );
    assert!(
        manifest_executable(&xml.replace(r"bin\one.exe", r"..\other.exe"), Some("First")).is_none()
    );
}

#[test]
fn package_history_activates_one_registered_app_or_returns_all_choices() {
    let a = ("Vendor_test!First".to_owned(), "应用 A".to_owned());
    let b = ("Vendor_test!Second".to_owned(), "应用 B".to_owned());
    assert!(matches!(
        choose_or_open(vec![a.clone()], |id| {
            assert_eq!(id, a.0);
            Ok(1)
        })
        .unwrap(),
        HistoryLaunch::Opened
    ));
    let HistoryLaunch::Choose(choices) = choose_or_open(vec![a.clone(), b.clone()], |_| {
        panic!("must wait for selection")
    })
    .unwrap() else {
        panic!()
    };
    assert_eq!(choices, [a, b]);
    assert!(choose_or_open(Vec::new(), |_| panic!()).is_err());
}

#[test]
#[ignore = "opens Windows Calculator through its installed app ID and closes only the newly started window"]
fn live_history_activation() {
    use std::{
        os::windows::io::AsRawHandle,
        ptr::{null, null_mut},
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{Com::*, SystemInformation::GetSystemTimeAsFileTime, Threading::*},
        UI::WindowsAndMessaging::*,
    };
    let family = "microsoft.windowscalculator_8wekyb3d8bbwe";
    assert!(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = Com;
    let apps = history_package_apps(family).unwrap();
    let [(id, _)] = apps.as_slice() else {
        panic!("Windows Calculator is required");
    };
    let path = history_file(id).expect("the installed calculator has an application executable");
    assert!(
        path.is_file()
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    );
    let mut before = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut before) };
    let pid = activate_app(id).unwrap();
    let handle =
        crate::win::owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
            .unwrap();
    let mut times = [FILETIME::default(); 4];
    assert_ne!(
        unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut times[0],
                &mut times[1],
                &mut times[2],
                &mut times[3],
            )
        },
        0
    );
    let newly_opened = crate::win::ticks(times[0]) >= crate::win::ticks(before);
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        let mut hwnd = null_mut();
        loop {
            hwnd = unsafe { FindWindowExW(null_mut(), hwnd, null(), null()) };
            if hwnd.is_null() {
                break;
            }
            let mut class = [0u16; 128];
            unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
            if unsafe { IsWindowVisible(hwnd) } != 0
                && crate::win::app_window::owner(hwnd) == pid
                // A UWP CoreWindow can appear on the desktop before it joins its Shell frame.
                && crate::win::from_wide(&class) != "Windows.UI.Core.CoreWindow"
                && !crate::win::window_text(hwnd).is_empty()
            {
                if newly_opened {
                    assert_ne!(unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }, 0);
                    while unsafe { IsWindowVisible(hwnd) } != 0
                        && crate::win::app_window::owner(hwnd) == pid
                    {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "fixture window stayed open"
                        );
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                return;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the activated Calculator window did not appear"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
