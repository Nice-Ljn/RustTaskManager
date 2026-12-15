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
    present: Cell<bool>,
    last: Cell<Option<[Option<u8>; 4]>>,
}

impl Tray {
    pub(super) fn new() -> Self {
        Self {
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            hidden: Cell::new(false),
            present: Cell::new(false),
            last: Cell::new(None),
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
        for (slot, character) in data
            .szTip
            .iter_mut()
            .zip(crate::i18n::text(TITLE).encode_utf16())
        {
            *slot = character;
        }
        data
    }

    pub(super) fn update(&self, window: HWND, snapshot: &crate::sampler::Snapshot) {
        use crate::model::DeviceKind;
        let percent = |v: Option<f64>| {
            v.filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 100.0).round() as u8)
        };
        let device = |kind| {
            snapshot
                .devices
                .iter()
                .find(|d| d.kind == kind)
                .and_then(|d| d.value)
        };
        let values = [
            percent(device(DeviceKind::Cpu)),
            percent(device(DeviceKind::Memory)),
            percent(snapshot.disk_busy),
            percent(snapshot.network_busy),
        ];
        if self.present.get() && self.last.get() == Some(values) {
            return;
        }
        self.publish(window, values);
    }

    fn publish(&self, window: HWND, values: [Option<u8>; 4]) {
        let mut data = Self::data(window);
        let icon = values[0].map(load_icon).unwrap_or(null_mut());
        if !icon.is_null() {
            data.hIcon = icon;
        }
        let text = |value: Option<u8>| value.map_or_else(|| "—".to_owned(), |n| format!("{n}%"));
        let tip = crate::local_format!(
            "CPU {}  内存 {}  磁盘 {}  网络 {}",
            "CPU {}  記憶體 {}  磁碟 {}  網路 {}",
            "CPU {}  Memory {}  Disk {}  Network {}",
            text(values[0]),
            text(values[1]),
            text(values[2]),
            text(values[3])
        );
        data.szTip.fill(0);
        for (slot, ch) in data.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *slot = ch;
        }
        let op = if self.present.get() {
            NIM_MODIFY
        } else {
            NIM_ADD
        };
        let ok = unsafe { Shell_NotifyIconW(op, &data) } != 0
            || (op == NIM_ADD && unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0);
        if !icon.is_null() {
            unsafe { DestroyIcon(icon) };
        }
        self.present.set(ok);
        if ok {
            self.last.set(Some(values));
        } else if self.hidden.get() {
            self.restore(window);
        }
    }

    pub(super) fn hide(&self, window: HWND) {
        if self.present.get() || unsafe { Shell_NotifyIconW(NIM_ADD, &Self::data(window)) } != 0 {
            self.present.set(true);
            self.hidden.set(true);
            unsafe { ShowWindow(window, SW_HIDE) };
        }
    }
    pub(super) fn delete(&self, window: HWND) {
        if self.present.replace(false) {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &Self::data(window)) };
        }
        self.last.set(None);
    }
    pub(super) fn shown(&self) {
        self.hidden.set(false);
    }

    fn restore(&self, window: HWND) {
        self.shown();
        unsafe {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
    }
    pub(super) fn recreate(&self, window: HWND) {
        self.present.set(false);
        self.publish(window, self.last.get().unwrap_or([None; 4]));
    }

    pub(super) fn notify(&self, app: &super::App, event: u32) {
        let window = app.window.get();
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
                    AppendMenuW(
                        menu,
                        MF_STRING,
                        1,
                        crate::win::wide(crate::i18n::text("还原")).as_ptr(),
                    );
                    AppendMenuW(
                        menu,
                        MF_STRING,
                        2,
                        crate::win::wide(crate::i18n::text("关闭")).as_ptr(),
                    );
                    AppendMenuW(menu, MF_SEPARATOR, 0, null_mut());
                    AppendMenuW(
                        menu,
                        MF_STRING | super::checked(app.state.borrow().preferences.topmost),
                        3,
                        crate::win::wide(crate::i18n::text("置于顶层")).as_ptr(),
                    );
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
                    3 => app.command(super::TOPMOST, 0),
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

fn load_icon(usage: u8) -> HICON {
    let mut pixels = [0u8; 16 * 16 * 4];
    let fill = (usize::from(usage.min(100)) * 14).div_ceil(100);
    for (index, px) in pixels.chunks_exact_mut(4).enumerate() {
        let (x, y) = (index % 16, index / 16);
        let color = if !(1..15).contains(&x) || !(1..15).contains(&y) {
            [0x68, 0x78, 0x86, 0xff]
        } else if y >= 15 - fill {
            [0x52, 0xd8, 0x69, 0xff]
        } else {
            [0x32, 0x31, 0x27, 0xff]
        };
        px.copy_from_slice(&color);
    }
    unsafe {
        CreateIcon(
            std::ptr::null_mut(),
            16,
            16,
            1,
            32,
            [0u8; 32].as_ptr(),
            pixels.as_ptr(),
        )
    }
}
