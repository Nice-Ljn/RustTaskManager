use std::io;

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::{App, LABEL, Layout, place, scale, send, show};
use crate::panels::{
    Page,
    preferences::{Preferences, Theme},
};
use crate::sampler::Rate;
use crate::win::wide;

const START_PAGE: u16 = 300;
const RATE: u16 = 301;
const THEME: u16 = 302;
const ACRYLIC: u16 = 303;
const TOPMOST: u16 = 304;
const GROUPED: u16 = 305;
const HISTORY: u16 = 306;
const MINIMIZE: u16 = 307;
const HIDE: u16 = 308;
const CONFIRM: u16 = 309;
const REPLACEMENT: u16 = 310;

const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
const RATE_LABELS: [&str; 4] = ["高（0.5 秒）", "正常（1 秒）", "低（4 秒）", "暂停"];

#[derive(Clone, Copy)]
pub(super) struct Controls {
    labels: [HWND; 3],
    combos: [HWND; 3],
    checks: [HWND; 7],
    replacement: HWND,
    entry_hint: HWND,
    entry_status: HWND,
}

impl Controls {
    pub(super) fn new(app: &App) -> io::Result<Self> {
        let label = |title| app.child(w!("STATIC"), title, LABEL, 0, 0);
        let combo = |id| {
            app.child(
                w!("COMBOBOX"),
                "",
                WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                0,
                id,
            )
        };
        let check = |id, title| {
            app.child(
                w!("BUTTON"),
                title,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                0,
                id,
            )
        };
        let this = Self {
            labels: [
                label("默认起始页")?,
                label("实时更新速度")?,
                label("应用主题")?,
            ],
            combos: [combo(START_PAGE)?, combo(RATE)?, combo(THEME)?],
            checks: [
                check(ACRYLIC, "启用磨砂玻璃背景")?,
                check(TOPMOST, "始终置顶")?,
                check(GROUPED, "在进程页按类型分组")?,
                check(HISTORY, "历史记录包含所有用户（需要相应权限）")?,
                check(MINIMIZE, "切换到应用后最小化")?,
                check(HIDE, "最小化时隐藏到任务栏通知区域")?,
                check(CONFIRM, "应用效率模式前确认")?,
            ],
            replacement: check(REPLACEMENT, "替代系统任务管理器（两种入口同时启用）")?,
            entry_hint: app.child(
                w!("STATIC"),
                "Ctrl+Shift+Esc；安全界面（Ctrl+Alt+Delete）的任务管理器",
                LABEL,
                0,
                311,
            )?,
            entry_status: app.child(w!("STATIC"), "已关闭", LABEL, 0, 312)?,
        };
        for (control, labels) in [
            (this.combos[0], Page::ALL.map(Page::title).as_slice()),
            (this.combos[1], RATE_LABELS.as_slice()),
            (this.combos[2], ["使用系统设置", "浅色", "深色"].as_slice()),
        ] {
            for label in labels {
                send(control, CB_ADDSTRING, 0, wide(label).as_ptr() as LPARAM);
            }
        }
        Ok(this)
    }

    pub(super) fn all(self) -> impl Iterator<Item = HWND> {
        self.labels
            .into_iter()
            .chain(self.combos)
            .chain(self.checks)
            .chain([self.replacement, self.entry_hint, self.entry_status])
    }

    pub(super) fn show(self, visible: bool) {
        for control in self.all() {
            show(control, visible);
        }
    }

    pub(super) fn layout(self, layout: &Layout, dpi: u32) {
        let s = |value| scale(value, dpi);
        let left = layout.left + s(18);
        let dense = layout.footer - layout.device_top(dpi) < s(440);
        let top = layout.device_top(dpi) + s(if dense { 12 } else { 20 });
        for (index, (label, combo)) in self.labels.into_iter().zip(self.combos).enumerate() {
            let y = top + index as i32 * s(if dense { 32 } else { 40 });
            place(label, left, y, s(136), s(26));
            place(combo, left + s(144), y, s(185), s(265));
        }
        for (index, check) in self.checks.into_iter().enumerate() {
            place(
                check,
                left,
                top + s(if dense {
                    100 + index as i32 * 24
                } else {
                    128 + index as i32 * 28
                }),
                layout.right - left - s(8),
                s(24),
            );
        }
        let y = top + s(if dense { 276 } else { 336 });
        let width = layout.right - left - s(8);
        place(self.replacement, left, y, width, s(24));
        place(
            self.entry_hint,
            left + s(20),
            y + s(26),
            width - s(20),
            s(20),
        );
        place(
            self.entry_status,
            left + s(20),
            y + s(48),
            width - s(20),
            s(20),
        );
    }

    pub(super) fn sync(self, preferences: Preferences) {
        for (combo, value) in self.combos.into_iter().zip([
            preferences.start_page as usize,
            preferences.rate as usize,
            preferences.theme as usize,
        ]) {
            send(combo, CB_SETCURSEL, value, 0);
        }
        for (check, value) in self.checks.into_iter().zip([
            preferences.acrylic,
            preferences.topmost,
            preferences.grouped,
            preferences.all_history,
            preferences.minimize_on_use,
            preferences.hide_when_minimized,
            preferences.confirm_efficiency,
        ]) {
            send(
                check,
                BM_SETCHECK,
                if value { BST_CHECKED } else { BST_UNCHECKED } as usize,
                0,
            );
        }
    }

    pub(super) fn sync_replacement(self, busy: bool) {
        use crate::actions::replacement::{self, Status};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
        let state = replacement::status();
        let (checked, available, text) = match state {
            Ok(Status::Disabled) => (
                false,
                true,
                "已关闭 · 更改需要管理员授权（本机所有用户）".to_owned(),
            ),
            Ok(Status::Enabled) => (
                true,
                true,
                if replacement::registered_here().unwrap_or(false) {
                    "已启用 · 关闭可恢复原生；移动或删除程序前请先关闭"
                } else {
                    "已启用（其他位置的程序）；关闭后重新开启可更新入口"
                }
                .to_owned(),
            ),
            Ok(Status::Conflict) => (false, false, "系统入口已有其他接管设置，未覆盖".to_owned()),
            Err(e) => (false, false, format!("无法读取系统入口设置：{e}")),
        };
        send(
            self.replacement,
            BM_SETCHECK,
            if checked { BST_CHECKED } else { BST_UNCHECKED } as usize,
            0,
        );
        crate::win::set_text(
            self.entry_status,
            if busy {
                "正在处理操作，请稍候…"
            } else {
                &text
            },
        );
        unsafe {
            EnableWindow(self.replacement, i32::from(available && !busy));
        }
    }
}

pub(super) fn command(app: &App, id: u16, notification: u16) -> bool {
    let Some(controls) = app.controls.get() else {
        return false;
    };
    let settings = controls.settings;
    match id {
        REPLACEMENT if notification == BN_CLICKED as u16 => {
            let enabled = send(settings.replacement, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
            settings.sync_replacement(true);
            app.privileged_action(crate::actions::privileged::Action::TaskManagerEntry(
                enabled,
            ));
        }
        START_PAGE | RATE | THEME if notification == CBN_SELCHANGE as u16 => {
            let index = send(
                settings.combos[(id - START_PAGE) as usize],
                CB_GETCURSEL,
                0,
                0,
            );
            if let Ok(index) = usize::try_from(index) {
                app.change_preferences(|preferences| match id {
                    START_PAGE => {
                        if let Some(page) = Page::from_index(index) {
                            preferences.start_page = page;
                        }
                    }
                    RATE => {
                        if let Some(&rate) = Rate::ALL.get(index) {
                            preferences.rate = rate;
                        }
                    }
                    THEME => {
                        if let Some(&theme) = THEMES.get(index) {
                            preferences.theme = theme;
                        }
                    }
                    _ => {}
                });
            }
        }
        ACRYLIC | TOPMOST | GROUPED | HISTORY | MINIMIZE | HIDE | CONFIRM
            if notification == BN_CLICKED as u16 =>
        {
            let checked = send(settings.checks[(id - ACRYLIC) as usize], BM_GETCHECK, 0, 0)
                == BST_CHECKED as isize;
            app.change_preferences(|preferences| match id {
                ACRYLIC => preferences.acrylic = checked,
                TOPMOST => preferences.topmost = checked,
                GROUPED => preferences.grouped = checked,
                HISTORY => preferences.all_history = checked,
                MINIMIZE => preferences.minimize_on_use = checked,
                HIDE => preferences.hide_when_minimized = checked,
                CONFIRM => preferences.confirm_efficiency = checked,
                _ => {}
            });
        }
        _ => return false,
    }
    true
}
