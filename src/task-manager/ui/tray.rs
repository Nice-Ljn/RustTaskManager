use std::cell::Cell;
use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use crate::win::TITLE;

pub(super) const CALLBACK: u32 = WM_APP + 3;

pub(super) struct Tray {
    pub(super) taskbar_created: u32,
    hidden: Cell<bool>,
}

impl Tray {
    pub(super) fn new() -> Self {
        Self {
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            hidden: Cell::new(false),
        }
    }

    fn data(window: HWND) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: super::icons::application_icon(unsafe {
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
            }),
            ..Default::default()
        };
        for (slot, character) in data.szTip.iter_mut().zip(TITLE.encode_utf16()) {
            *slot = character;
        }
        data
    }

    pub(super) fn hide(&self, window: HWND) {
        if !self.hidden.get() && unsafe { Shell_NotifyIconW(NIM_ADD, &Self::data(window)) } != 0 {
            self.hidden.set(true);
            unsafe { ShowWindow(window, SW_HIDE) };
        }
    }

    pub(super) fn delete(&self, window: HWND) {
        if self.hidden.replace(false) {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &Self::data(window)) };
        }
    }

    fn restore(&self, window: HWND) {
        self.delete(window);
        unsafe {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
    }

    pub(super) fn recreate(&self, window: HWND) {
        if self.hidden.get() && unsafe { Shell_NotifyIconW(NIM_ADD, &Self::data(window)) } == 0 {
            self.restore(window);
        }
    }

    pub(super) fn notify(&self, window: HWND, event: u32) {
        match event {
            WM_LBUTTONUP => self.restore(window),
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let menu = unsafe { CreatePopupMenu() };
                if menu.is_null() {
                    return;
                }
                let mut point = POINT::default();
                let selected = unsafe {
                    GetCursorPos(&mut point);
                    SetForegroundWindow(window);
                    AppendMenuW(menu, MF_STRING, 1, w!("还原任务管理器"));
                    AppendMenuW(menu, MF_STRING, 2, w!("退出"));
                    let command = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        point.x,
                        point.y,
                        0,
                        window,
                        null_mut(),
                    );
                    DestroyMenu(menu);
                    PostMessageW(window, WM_NULL, 0, 0);
                    command
                };
                match selected {
                    1 => self.restore(window),
                    2 => {
                        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
