use std::io;

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::{App, LABEL, Layout, place, scale, send, show};
use crate::panels::{
    Page,
    preferences::{KernelDumpOptions, Preferences, Theme},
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
const RESET: u16 = 313;
const REPLACEMENT: u16 = 310;
const FULL_ACCOUNT: u16 = 314;
const HISTORY_PROCESSES: u16 = 315;
const ABORT_ON_PRESSURE: u16 = 316;
const HYPERVISOR_PAGES: u16 = 317;
const NONESSENTIAL_PAGES: u16 = 318;
const USER_PAGES: u16 = 319;
const RESET_DUMP: u16 = 320;
pub(super) const FEEDBACK: u16 = 321;

const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
const RATE_LABELS: [&str; 4] = ["高（0.5 秒）", "正常（1 秒）", "低（4 秒）", "暂停"];

#[derive(Clone, Copy)]
pub(super) struct Controls {
    labels: [HWND; 3],
    combos: [HWND; 3],
    checks: [HWND; 9],
    dump_label: HWND,
    dump_checks: [HWND; 4],
    dump_reset: HWND,
    feedback: HWND,
    reset: HWND,
    replacement: HWND,
    entry_hint: HWND,
    entry_status: HWND,
}

impl Controls {
    pub(super) fn access_key(self, app: &App, key: u8, alt: bool) -> bool {
        // In an open selector the access keys refer to its choices. For
        // example, N means normal speed here and Run new task outside it.
        const CHOICES: [&[u8]; 3] = [b"PEITULV", b"HNLP", b"SLD"];
        for (index, combo) in self.combos.into_iter().enumerate() {
            if send(combo, CB_GETDROPPEDSTATE, 0, 0) != 0 {
                let Some(choice) = CHOICES[index].iter().position(|&k| k == key) else {
                    return false;
                };
                send(combo, CB_SETCURSEL, choice, 0);
                send(combo, CB_SHOWDROPDOWN, 0, 0);
                app.command(START_PAGE + index as u16, CBN_SELCHANGE as u16);
                return true;
            }
        }
        if !alt {
            return false;
        }
        if let Some(index) = b"DUT".iter().position(|&k| k == key) {
            unsafe { SetFocus(self.combos[index]) };
            send(self.combos[index], CB_SHOWDROPDOWN, 1, 0);
            return true;
        }
        let control = match key {
            b'A' => self.checks[1],
            b'S' => self.checks[3],
            b'P' => self.checks[4],
            b'M' => self.checks[6],
            b'H' => self.checks[7],
            b'F' => self.feedback,
            _ => return false,
        };
        send(control, BM_CLICK, 0, 0);
        true
    }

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
                label(crate::i18n::text("默认起始页"))?,
                label(crate::i18n::text("实时更新速度"))?,
                label(crate::i18n::text("应用主题"))?,
            ],
            combos: [combo(START_PAGE)?, combo(RATE)?, combo(THEME)?],
            checks: [
                check(ACRYLIC, crate::i18n::text("启用磨砂玻璃背景"))?,
                check(TOPMOST, crate::i18n::text("始终置顶"))?,
                check(GROUPED, crate::i18n::text("在进程页按类型分组"))?,
                check(FULL_ACCOUNT, crate::i18n::text("显示完整账户名"))?,
                check(
                    HISTORY_PROCESSES,
                    crate::i18n::text("显示所有进程的历史记录"),
                )?,
                check(HISTORY, crate::i18n::text("显示所有用户的历史记录"))?,
                check(MINIMIZE, crate::i18n::text("切换到应用后最小化"))?,
                check(HIDE, crate::i18n::text("最小化时隐藏到任务栏通知区域"))?,
                check(CONFIRM, crate::i18n::text("应用效率模式前确认"))?,
            ],
            dump_label: label(crate::i18n::text("实时内核内存转储选项"))?,
            dump_checks: [
                check(ABORT_ON_PRESSURE, crate::i18n::text("如果内存不足，则中止"))?,
                check(
                    HYPERVISOR_PAGES,
                    crate::i18n::text("捕获虚拟机监控程序页面"),
                )?,
                check(NONESSENTIAL_PAGES, crate::i18n::text("包括非必要页面"))?,
                check(USER_PAGES, crate::i18n::text("捕获用户页面"))?,
            ],
            feedback: app.child(
                w!("BUTTON"),
                crate::i18n::text("提供反馈"),
                WS_TABSTOP,
                0,
                FEEDBACK,
            )?,
            dump_reset: app.child(
                w!("BUTTON"),
                crate::i18n::text("重置转储选项"),
                WS_TABSTOP,
                0,
                RESET_DUMP,
            )?,
            reset: app.child(
                w!("BUTTON"),
                crate::i18n::text("重置所有个人设置"),
                WS_TABSTOP,
                0,
                RESET,
            )?,
            replacement: check(
                REPLACEMENT,
                crate::i18n::text("替代系统任务管理器（两种入口同时启用）"),
            )?,
            entry_hint: app.child(
                w!("STATIC"),
                crate::i18n::text("Ctrl+Shift+Esc；安全界面（Ctrl+Alt+Delete）的任务管理器"),
                LABEL,
                0,
                311,
            )?,
            entry_status: app.child(w!("STATIC"), crate::i18n::text("已关闭"), LABEL, 0, 312)?,
        };
        for (control, labels) in [
            (this.combos[0], Page::ALL.map(Page::title).as_slice()),
            (this.combos[1], RATE_LABELS.as_slice()),
            (
                this.combos[2],
                [
                    crate::i18n::text("使用系统设置"),
                    crate::i18n::text("浅色"),
                    crate::i18n::text("深色"),
                ]
                .as_slice(),
            ),
        ] {
            for label in labels {
                send(
                    control,
                    CB_ADDSTRING,
                    0,
                    wide(crate::i18n::text(label)).as_ptr() as LPARAM,
                );
            }
        }
        Ok(this)
    }

    pub(super) fn all(self) -> impl Iterator<Item = HWND> {
        self.labels
            .into_iter()
            .chain(self.combos)
            .chain(self.checks)
            .chain(self.dump_checks)
            .chain([
                self.dump_label,
                self.dump_reset,
                self.feedback,
                self.reset,
                self.replacement,
                self.entry_hint,
                self.entry_status,
            ])
    }

    pub(super) fn show(self, visible: bool) {
        if visible {
            let installed = crate::win::identity::package_installed(
                "Microsoft.WindowsFeedbackHub_8wekyb3d8bbwe",
            );
            unsafe { EnableWindow(self.feedback, i32::from(installed)) };
        }
        for control in self.all() {
            show(control, visible);
        }
    }

    pub(super) fn focus_dump_options(self) {
        unsafe { SetFocus(self.dump_checks[0]) };
    }

    pub(super) fn layout(self, layout: &Layout, dpi: u32) {
        let s = |value| scale(value, dpi);
        let left = layout.left + s(18);
        let dense = layout.footer - layout.device_top(dpi) < s(440);
        let top = layout.device_top(dpi) + s(if dense { 10 } else { 20 });
        let width = layout.right - left - s(8);
        let gap = s(12);
        let reset_left = left + width - s(136);
        let selector_width = ((reset_left - left - 3 * gap) / 3).min(s(185));
        for (index, (label, combo)) in self.labels.into_iter().zip(self.combos).enumerate() {
            let x = left + index as i32 * (selector_width + gap);
            place(label, x, top, selector_width, s(20));
            place(combo, x, top + s(22), selector_width, s(265));
        }
        place(self.reset, reset_left, top + s(20), s(136), s(28));
        let options_top = top + s(if dense { 61 } else { 76 });
        let row_height = s(if dense { 23 } else { 28 });
        let dump_left = left + (width * 55 / 100).min(s(360));
        let dump_width = left + width - dump_left;
        for (index, check) in self.checks.into_iter().enumerate() {
            place(
                check,
                left,
                options_top + index as i32 * row_height,
                dump_left - left - gap,
                row_height,
            );
        }
        place(
            self.dump_label,
            dump_left,
            options_top,
            dump_width,
            row_height,
        );
        for (index, check) in self.dump_checks.into_iter().enumerate() {
            let indent = if index == 2 { s(20) } else { 0 };
            place(
                check,
                dump_left + indent,
                options_top + (index as i32 + 1) * row_height,
                dump_width - indent,
                row_height,
            );
        }
        place(
            self.dump_reset,
            dump_left,
            options_top + 5 * row_height + s(6),
            s(136),
            s(28),
        );
        place(
            self.feedback,
            dump_left,
            options_top + 7 * row_height,
            s(136),
            s(28),
        );
        let y = options_top + 9 * row_height + s(if dense { 6 } else { 12 });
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
        let dump = preferences.kernel_dump;
        for (check, value) in self.checks.into_iter().chain(self.dump_checks).zip([
            preferences.acrylic,
            preferences.topmost,
            preferences.grouped,
            preferences.full_account_name,
            preferences.history_all_processes,
            preferences.all_history,
            preferences.minimize_on_use,
            preferences.hide_when_minimized,
            preferences.confirm_efficiency,
            dump.abort_on_pressure,
            dump.hypervisor_pages,
            dump.nonessential_pages,
            dump.user_pages,
        ]) {
            send(
                check,
                BM_SETCHECK,
                if value { BST_CHECKED } else { BST_UNCHECKED } as usize,
                0,
            );
        }
        unsafe { EnableWindow(self.dump_checks[2], i32::from(dump.hypervisor_pages)) };
    }

    pub(super) fn sync_replacement(self, busy: bool) {
        use crate::actions::replacement::{self, Status};
        let state = replacement::status();
        let (checked, available, text) = match state {
            Ok(Status::Disabled) => (
                false,
                true,
                crate::i18n::text("已关闭 · 更改需要管理员授权（本机所有用户）").to_owned(),
            ),
            Ok(Status::Enabled) => (
                true,
                true,
                if replacement::registered_here().unwrap_or(false) {
                    crate::i18n::text("已启用 · 关闭可恢复原生；移动或删除程序前请先关闭")
                } else {
                    crate::i18n::text("已启用（其他位置的程序）；关闭后重新开启可更新入口")
                }
                .to_owned(),
            ),
            Ok(Status::Conflict) => (
                false,
                false,
                crate::i18n::text("系统入口已有其他接管设置，未覆盖").to_owned(),
            ),
            Err(e) => (
                false,
                false,
                crate::local_format!(
                    "无法读取系统入口设置：{e}",
                    "無法讀取系統入口設定：{e}",
                    "Could not read the system entry: {e}"
                ),
            ),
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
                crate::i18n::text("正在处理操作，请稍候…")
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
        FEEDBACK if notification == BN_CLICKED as u16 => {
            if unsafe { IsWindowEnabled(settings.feedback) } != 0 {
                app.run_job(|owner| crate::actions::feedback(owner).map(|()| super::Effect::None));
            }
        }
        RESET_DUMP if notification == BN_CLICKED as u16 => {
            app.change_preferences(|p| p.kernel_dump = KernelDumpOptions::default());
        }
        RESET if notification == BN_CLICKED as u16 => {
            if app.confirm(crate::i18n::text(
                "将主题、起始页、更新速度、列和其他个人设置恢复默认值？",
            )) {
                if let Err(e) = crate::panels::preferences::reset() {
                    crate::win::message(
                        app.window.get(),
                        &crate::local_format!(
                            "重置设置失败：{e}",
                            "重設設定失敗：{e}",
                            "Could not reset settings: {e}"
                        ),
                        true,
                    );
                } else {
                    *app.grids.borrow_mut() = Default::default();
                    app.change_preferences(|p| *p = Preferences::default());
                    {
                        let mut s = app.state.borrow_mut();
                        s.tables = super::tables::View::default();
                        s.processes = super::processes::View::default();
                        s.processes.grouped = s.preferences.grouped;
                        s.performance = super::performance::View::default();
                    }
                    super::processes::configure_columns(app, 0);
                    app.switch_page(Page::Settings);
                    if let Some(sampler) = app.sampler.get() {
                        sampler.refresh();
                    }
                }
            }
        }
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
        ACRYLIC | TOPMOST | GROUPED | HISTORY | MINIMIZE | HIDE | CONFIRM | FULL_ACCOUNT
        | HISTORY_PROCESSES | ABORT_ON_PRESSURE | HYPERVISOR_PAGES | NONESSENTIAL_PAGES
        | USER_PAGES
            if notification == BN_CLICKED as u16 =>
        {
            let check = unsafe { GetDlgItem(app.window.get(), i32::from(id)) };
            let checked = send(check, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
            app.change_preferences(|preferences| match id {
                ACRYLIC => preferences.acrylic = checked,
                TOPMOST => preferences.topmost = checked,
                GROUPED => preferences.grouped = checked,
                HISTORY => preferences.all_history = checked,
                MINIMIZE => preferences.minimize_on_use = checked,
                HIDE => preferences.hide_when_minimized = checked,
                CONFIRM => preferences.confirm_efficiency = checked,
                FULL_ACCOUNT => preferences.full_account_name = checked,
                HISTORY_PROCESSES => preferences.history_all_processes = checked,
                ABORT_ON_PRESSURE => preferences.kernel_dump.abort_on_pressure = checked,
                HYPERVISOR_PAGES => preferences.kernel_dump.hypervisor_pages = checked,
                NONESSENTIAL_PAGES if preferences.kernel_dump.hypervisor_pages => {
                    preferences.kernel_dump.nonessential_pages = checked;
                }
                USER_PAGES => preferences.kernel_dump.user_pages = checked,
                _ => {}
            });
        }
        _ => return false,
    }
    true
}
