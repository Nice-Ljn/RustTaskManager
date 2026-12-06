use super::*;
use std::ptr::{null, null_mut};
use windows_sys::{Win32::System::LibraryLoader::GetModuleHandleW, core::w};

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}
fn window() -> Window {
    let value = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC"),
            w!("Foreground test"),
            WS_OVERLAPPEDWINDOW,
            -4000,
            -4000,
            300,
            180,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    assert!(!value.is_null());
    Window(value)
}

#[test]
fn authorization_return_is_one_ui_message_and_hidden_checks_do_not_request_focus() {
    let window = window();
    let mut message = MSG::default();
    for owner in [null_mut(), window.0] {
        let mut guard = ReturnToForeground::capture(owner);
        guard.prompt_returned();
        drop(guard);
        assert_eq!(
            unsafe { PeekMessageW(&mut message, window.0, RETURNED, RETURNED, PM_REMOVE) },
            0
        );
    }
    let guard = ReturnToForeground {
        owner: window.0,
        foreground: null_mut(),
        input: 123,
        armed: false,
    };
    drop(guard);
    assert_eq!(
        unsafe { PeekMessageW(&mut message, window.0, RETURNED, RETURNED, PM_REMOVE) },
        0
    );
    let guard = ReturnToForeground {
        owner: window.0,
        foreground: null_mut(),
        input: 123,
        armed: true,
    };
    drop(guard);
    assert_ne!(
        unsafe { PeekMessageW(&mut message, window.0, RETURNED, RETURNED, PM_REMOVE) },
        0
    );
    assert_eq!(message.wParam, 123);
    assert_eq!(
        unsafe { PeekMessageW(&mut message, window.0, RETURNED, RETURNED, PM_REMOVE) },
        0
    );
}

#[test]
fn returning_window_restores_minimization_without_enabling_always_on_top() {
    let window = window();
    let foreground = unsafe { GetForegroundWindow() };
    unsafe { ShowWindow(window.0, SW_SHOWMINNOACTIVE) };
    assert_ne!(unsafe { IsIconic(window.0) }, 0);
    restore_after_authorization(window.0, foreground, 0);
    assert_eq!(unsafe { IsIconic(window.0) }, 0);
    assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
    assert_eq!(
        unsafe { GetWindowLongW(window.0, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST,
        0
    );
    if !foreground.is_null() {
        unsafe { SetForegroundWindow(foreground) };
    }
}

#[test]
fn deliberate_focus_changes_after_the_prompt_are_respected() {
    let owner = 1usize as HWND;
    let previous = 2usize as HWND;
    let other = 3usize as HWND;
    assert!(
        !user_switched(owner, previous, previous, 10, 11),
        "mouse movement alone does not suppress returning"
    );
    assert!(
        !user_switched(owner, previous, other, 10, 10),
        "UAC desktop changes are not user input"
    );
    assert!(!user_switched(owner, previous, owner, 10, 11));
    assert!(user_switched(owner, previous, other, 10, 11));
}
