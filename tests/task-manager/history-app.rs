use super::*;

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
            let mut owner = 0;
            unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
            if owner == pid
                && unsafe { IsWindowVisible(hwnd) } != 0
                && !crate::win::window_text(hwnd).is_empty()
            {
                if newly_opened {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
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
