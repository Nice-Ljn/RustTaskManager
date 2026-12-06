//! Return from the UAC desktop on the window's own UI thread.
use std::mem::size_of;
use windows_sys::Win32::{
    Foundation::HWND,
    System::Threading::GetCurrentProcessId,
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::*,
    },
};

pub(crate) const RETURNED: u32 = WM_APP + 5;

pub(in crate::actions) struct ReturnToForeground {
    owner: HWND,
    foreground: HWND,
    input: u32,
    armed: bool,
}

impl ReturnToForeground {
    pub fn capture(owner: HWND) -> Self {
        let foreground = unsafe { GetForegroundWindow() };
        let interactive = owns_window(owner)
            && unsafe { IsWindowVisible(owner) } != 0
            && unsafe { GetAncestor(foreground, GA_ROOTOWNER) } == owner;
        Self {
            owner: if interactive {
                owner
            } else {
                std::ptr::null_mut()
            },
            foreground,
            input: 0,
            armed: false,
        }
    }

    pub fn prompt_returned(&mut self) {
        self.foreground = unsafe { GetForegroundWindow() };
        self.input = last_input();
        self.armed = true;
    }
}

impl Drop for ReturnToForeground {
    fn drop(&mut self) {
        if self.armed && owns_window(self.owner) {
            // Post before ACTION_DONE, including cancellation and failed reads.
            unsafe {
                PostMessageW(
                    self.owner,
                    RETURNED,
                    self.input as usize,
                    self.foreground as isize,
                )
            };
        }
    }
}

fn owns_window(window: HWND) -> bool {
    let mut pid = 0;
    !window.is_null()
        && unsafe { GetWindowThreadProcessId(window, &mut pid) } != 0
        && pid == unsafe { GetCurrentProcessId() }
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetLastInputInfo(&mut info) } != 0 {
        info.dwTime
    } else {
        0
    }
}

fn user_switched(owner: HWND, previous: HWND, current: HWND, before: u32, now: u32) -> bool {
    current != owner && current != previous && before != 0 && now != 0 && before != now
}

pub(crate) fn restore_after_authorization(window: HWND, previous: HWND, input: u32) -> bool {
    if !owns_window(window)
        || user_switched(
            window,
            previous,
            unsafe { GetForegroundWindow() },
            input,
            last_input(),
        )
        || (unsafe { IsWindowVisible(window) } == 0 && unsafe { IsIconic(window) } == 0)
    {
        return false;
    }
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        // Raise once within the existing z-order band; do not change WS_EX_TOPMOST.
        SetWindowPos(
            window,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        SetForegroundWindow(window) != 0
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/foreground.rs"]
mod tests;
