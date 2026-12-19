mod dump_result;
pub(crate) mod icons;
mod layout_settings;
pub(crate) mod page_data;
mod performance;
mod processes;
mod settings;
mod style;
mod tables;
pub(crate) use tables::{local_date, local_filetime};
#[cfg(test)]
#[path = "../../tests/task-manager/ui.rs"]
mod tests;
mod tray;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{
    SS_CENTERIMAGE, SS_ENDELLIPSIS, SS_NOPREFIX, SS_OWNERDRAW,
};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_F5, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use crate::actions;
use crate::model::{Pressure, Process, ProcessId};
use crate::panels::{Page, preferences::Preferences};
use crate::sampler::{Rate, SNAPSHOT_READY, Sampler, Snapshot};
use crate::win::{self, TITLE, wide};
use style::Palette;

const CLASS: PCWSTR = w!("RustTaskManagerWindow");
const NAVIGATION: u16 = 100;
const RUN: u16 = 101;
const OPTIONS: u16 = 102;
const SEARCH: u16 = 103;
const END: u16 = 104;
const EFFICIENCY: u16 = 105;
const LIST: u16 = 106;
const DEVICES: u16 = 107;
const REFRESH: u16 = 108;
const FAST: u16 = 109;
const NORMAL: u16 = 110;
const LOW: u16 = 111;
const PAUSE: u16 = 112;
const GROUP: u16 = 113;
const TOPMOST: u16 = 114;
const STATUS: u16 = 115;
const SWITCH: u16 = 116;
const DEBUG: u16 = 386;
const LOCATION: u16 = 117;
const PROPERTIES: u16 = 118;
const ONLINE: u16 = 119;
const DUMP: u16 = 120;
const NORMS: u16 = 121;
const GRAPH: u16 = 122;
const DISK_PERCENT: u16 = 132;
const NETWORK_PERCENT: u16 = 133;
const SUMMARY: u16 = 134;
const SIDEBAR_SUMMARY: u16 = 136;
const SIDEBAR_GRAPHS: u16 = 137;
const GPUI_PROCESSES: u16 = 135;
const COPY: u16 = 123;
const DETAILS: u16 = 124;
const DEVICE_HEADING: u16 = 125;
const TABLE: u16 = 126;
const EXPAND_ALL: u16 = 127;
const COLLAPSE_ALL: u16 = 128;
const RESOURCE_MONITOR: u16 = 129;
const READ_DIAGNOSTICS: u16 = 130;
const RESTART_EXPLORER: u16 = 131;
const ACTION_DONE: u32 = WM_APP + 2;
const MIN_CLIENT: (i32, i32) = (730, 490);

const PICKER: u32 =
    (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32;
const LABEL: u32 = SS_CENTERIMAGE | SS_ENDELLIPSIS | SS_NOPREFIX;

#[derive(Clone, Copy)]
struct Controls {
    navigation: HWND,
    run: HWND,
    options: HWND,
    search: HWND,
    end: HWND,
    efficiency: HWND,
    list: HWND,
    table: HWND,
    devices: HWND,
    graph: HWND,
    details: HWND,
    heading: HWND,
    device_title: HWND,
    status: HWND,
    settings: settings::Controls,
}

impl Controls {
    fn all(self) -> impl Iterator<Item = HWND> {
        [
            self.navigation,
            self.run,
            self.options,
            self.search,
            self.end,
            self.efficiency,
            self.list,
            self.table,
            self.devices,
            self.graph,
            self.details,
            self.heading,
            self.device_title,
            self.status,
        ]
        .into_iter()
        .chain(self.settings.all())
    }
}

struct Layout {
    rail: i32,
    left: i32,
    right: i32,
    top: i32,
    footer: i32,
    search: RECT,
    compact: bool,
}

impl Layout {
    fn new(client: RECT, dpi: u32) -> Self {
        let s = |value| scale(value, dpi);
        let compact = client.right < s(940);
        let rail = s(if compact { 132 } else { 148 });
        let margin = s(if compact { 20 } else { 28 });
        let left = rail + margin;
        let right = client.right - margin;
        let top = s(if client.bottom < s(550) { 20 } else { 28 });
        Self {
            rail,
            left,
            right,
            top,
            footer: client.bottom - s(42),
            search: RECT {
                left,
                top: top + s(54),
                right: left + (right - left).clamp(1, s(356)),
                bottom: top + s(90),
            },
            compact,
        }
    }

    fn table_top(&self, dpi: u32) -> i32 {
        self.search.bottom + scale(20, dpi)
    }

    fn device_top(&self, dpi: u32) -> i32 {
        self.top + scale(65, dpi)
    }

    fn content_panel(&self, page: Page, dpi: u32) -> RECT {
        let top = if page.searchable() {
            self.table_top(dpi)
        } else {
            self.device_top(dpi)
        };
        RECT {
            left: self.left - scale(8, dpi),
            right: self.right + scale(8, dpi),
            top: top - scale(8, dpi),
            bottom: self.footer - scale(5, dpi),
        }
    }
}

#[derive(Default)]
struct State {
    search: String,
    snapshot: Snapshot,
    processes: processes::View,
    performance: performance::View,
    tables: tables::View,
    page: Page,
    preferences: Preferences,
    priorities: HashMap<ProcessId, u32>,
}

struct App {
    icons: RefCell<icons::Cache>,
    elevated: bool,
    diagnostics: RefCell<Option<crate::panels::startup::impact::DisplayDiagnostics>>,
    diagnostic_failure: RefCell<Option<String>>,
    diagnostic_prompt: RefCell<actions::diagnostics::PromptState>,
    window: Cell<HWND>,
    instance: HINSTANCE,
    controls: OnceCell<Controls>,
    sampler: OnceCell<Sampler>,
    page_data: RefCell<Option<page_data::PageData>>,
    state: RefCell<State>,
    previous_dpi: Cell<u32>,
    grids: RefCell<[layout_settings::Grid; 2]>,
    placement: [Cell<Option<[i32; 5]>>; 2],
    palette: Cell<Palette>,
    acrylic: Cell<bool>,
    sync_search: Cell<bool>,
    list_frozen: Cell<bool>,
    pending_list: RefCell<Option<Snapshot>>,
    cancel_dump: RefCell<Option<Arc<std::os::windows::io::OwnedHandle>>>,
    cancelling: Cell<bool>,
    tray: tray::Tray,
    font: Cell<HFONT>,
    small_font: Cell<HFONT>,
    strong_font: Cell<HFONT>,
    heading_font: Cell<HFONT>,
    device_font: Cell<HFONT>,
    reading_font: Cell<HFONT>,
    icon_font: Cell<HFONT>,
    chevron_font: Cell<HFONT>,
    job: RefCell<Option<JoinHandle<()>>>,
    result: Arc<Mutex<Option<io::Result<Effect>>>>,
}

enum Effect {
    HistoryLaunch(actions::HistoryLaunch),
    Diagnostics(crate::panels::startup::impact::Diagnostics),
    DiagnosticFailed(actions::diagnostics::ReadError),
    Updated,
    PageChanged(Page),
    Efficiency(ProcessId, Option<u32>),
    Dump(std::path::PathBuf),
    WindowTabs(String),
    WaitChain(actions::inspection::Report),
    Switched,
    None,
}

impl App {
    fn new(instance: HINSTANCE, preferences: Preferences) -> Self {
        let mut state = State {
            page: preferences.start_page,
            preferences,
            ..State::default()
        };
        state.processes.grouped = preferences.grouped;
        state.tables.load_columns();
        state.performance.load_sidebar();
        Self {
            icons: RefCell::new(icons::Cache::default()),
            elevated: actions::elevation::is_elevated().unwrap_or(false),
            diagnostics: RefCell::new(None),
            diagnostic_failure: RefCell::new(None),
            diagnostic_prompt: RefCell::new(actions::diagnostics::PromptState::default()),
            window: Cell::new(null_mut()),
            instance,
            controls: OnceCell::new(),
            sampler: OnceCell::new(),
            page_data: RefCell::default(),
            state: RefCell::new(state),
            previous_dpi: Cell::new(0),
            grids: RefCell::default(),
            placement: Default::default(),
            palette: Cell::new(Palette::new(preferences.theme)),
            acrylic: Cell::new(false),
            sync_search: Cell::new(false),
            list_frozen: Cell::new(false),
            pending_list: RefCell::default(),
            cancel_dump: RefCell::default(),
            cancelling: Cell::new(false),
            tray: tray::Tray::new(),
            font: Cell::new(null_mut()),
            small_font: Cell::new(null_mut()),
            strong_font: Cell::new(null_mut()),
            heading_font: Cell::new(null_mut()),
            device_font: Cell::new(null_mut()),
            reading_font: Cell::new(null_mut()),
            icon_font: Cell::new(null_mut()),
            chevron_font: Cell::new(null_mut()),
            job: RefCell::new(None),
            result: Arc::default(),
        }
    }

    fn create(&self) -> io::Result<()> {
        let navigation = self.child(w!("LISTBOX"), "", WS_TABSTOP | PICKER, 0, NAVIGATION)?;
        let button = WS_TABSTOP | BS_OWNERDRAW as u32;
        let end = self.child(w!("BUTTON"), crate::i18n::text("结束任务"), button, 0, END)?;
        let efficiency = self.child(
            w!("BUTTON"),
            crate::i18n::text("效率模式"),
            WS_TABSTOP | (BS_CHECKBOX | BS_PUSHLIKE) as u32,
            0,
            EFFICIENCY,
        )?;
        let run = self.child(
            w!("BUTTON"),
            crate::i18n::text("运行新任务"),
            button,
            0,
            RUN,
        )?;
        let options = self.child(
            w!("BUTTON"),
            crate::i18n::text("更多选项"),
            button,
            0,
            OPTIONS,
        )?;
        let search = self.child(
            w!("EDIT"),
            "",
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            SEARCH,
        )?;
        let list = self.child(
            WC_LISTVIEWW,
            "",
            WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
            0,
            LIST,
        )?;
        let table = self.child(
            WC_LISTVIEWW,
            "",
            WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
            0,
            TABLE,
        )?;
        let devices = self.child(
            w!("LISTBOX"),
            "",
            WS_TABSTOP | WS_VSCROLL | PICKER,
            0,
            DEVICES,
        )?;
        let graph = self.child(
            performance::CLASS,
            crate::i18n::text("性能图表"),
            WS_TABSTOP,
            0,
            0,
        )?;
        let details = self.child(w!("STATIC"), "", SS_OWNERDRAW, 0, DETAILS)?;
        let heading = self.child(w!("STATIC"), "", LABEL, 0, 0)?;
        let device_title = self.child(w!("STATIC"), "", SS_OWNERDRAW, 0, DEVICE_HEADING)?;
        let status = self.child(
            w!("STATIC"),
            crate::i18n::text("正在采集系统数据…"),
            LABEL,
            0,
            STATUS,
        )?;
        let controls = Controls {
            navigation,
            run,
            options,
            search,
            end,
            efficiency,
            list,
            table,
            devices,
            graph,
            details,
            heading,
            device_title,
            status,
            settings: settings::Controls::new(self)?,
        };
        let _ = self.controls.set(controls);
        for page in Page::ALL {
            send(
                navigation,
                LB_ADDSTRING,
                0,
                wide(page.nav_label()).as_ptr() as LPARAM,
            );
        }
        send(search, EM_SETLIMITTEXT, 256, 0);
        send(
            search,
            EM_SETCUEBANNER,
            1,
            crate::win::wide(crate::i18n::text("搜索进程名称或 PID")).as_ptr() as LPARAM,
        );
        style::watch_search_focus(search);
        processes::initialize(self, list);
        tables::initialize(table);
        self.update_fonts();
        let preferences = self.state.borrow().preferences;
        controls.settings.sync(preferences);
        self.apply_palette();
        self.set_topmost(preferences.topmost);
        self.switch_page(preferences.start_page);
        Ok(())
    }

    fn child(
        &self,
        class: PCWSTR,
        title: &str,
        style: u32,
        extended: u32,
        id: u16,
    ) -> io::Result<HWND> {
        let window = unsafe {
            CreateWindowExW(
                extended,
                class,
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                1,
                1,
                self.window.get(),
                usize::from(id) as HMENU,
                self.instance,
                null(),
            )
        };
        if window.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(window)
        }
    }

    fn dpi(&self) -> u32 {
        unsafe { GetDpiForWindow(self.window.get()) }.max(96)
    }

    fn update_fonts(&self) {
        let Some(controls) = self.controls.get().copied() else {
            return;
        };
        let dpi = self.dpi();
        let previous_dpi = self.previous_dpi.replace(dpi);
        if previous_dpi != 0 && previous_dpi != dpi {
            processes::resize_columns(controls.list, previous_dpi, dpi);
            tables::resize_columns(controls.table, previous_dpi, dpi);
        }
        let mut old = [null_mut(); 6];
        for (previous, (slot, size, weight)) in old.iter_mut().zip([
            (&self.font, 14, FW_NORMAL),
            (&self.small_font, 12, FW_NORMAL),
            (&self.strong_font, 14, FW_SEMIBOLD),
            (&self.heading_font, 30, FW_SEMIBOLD),
            (&self.device_font, 23, FW_SEMIBOLD),
            (&self.reading_font, 18, FW_SEMIBOLD),
        ]) {
            *previous = slot.replace(create_font(size, weight as i32, dpi));
        }
        for window in controls.all() {
            let chosen = if window == controls.heading {
                self.heading_font.get()
            } else if window == controls.status {
                self.small_font.get()
            } else {
                self.font.get()
            };
            if !chosen.is_null() {
                send(window, WM_SETFONT, chosen as usize, 1);
            }
        }
        delete_fonts(old);
        for (slot, size) in [(&self.icon_font, 16), (&self.chevron_font, 12)] {
            let old_font = slot.replace(style::create_icon_font(dpi, size));
            if !old_font.is_null() {
                unsafe { DeleteObject(old_font) };
            }
        }
        send(
            controls.navigation,
            LB_SETITEMHEIGHT,
            0,
            scale(42, dpi) as LPARAM,
        );
        send(
            controls.devices,
            LB_SETITEMHEIGHT,
            0,
            scale(performance::DEVICE_ROW_HEIGHT, dpi) as LPARAM,
        );
        processes::set_row_height(controls.list, dpi, true);
        processes::set_row_height(
            controls.table,
            dpi,
            matches!(self.state.borrow().page, Page::Users | Page::Startup),
        );
    }

    fn client(&self) -> RECT {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.window.get(), &mut rect) };
        rect
    }

    fn apply_palette(&self) {
        let palette = Palette::new(self.state.borrow().preferences.theme);
        self.palette.set(palette);
        self.update_backdrop();
        if let Some(c) = self.controls.get() {
            for list in [c.list, c.table] {
                send(list, LVM_SETBKCOLOR, 0, palette.surface as LPARAM);
                send(list, LVM_SETTEXTBKCOLOR, 0, palette.surface as LPARAM);
                send(list, LVM_SETTEXTCOLOR, 0, palette.text as LPARAM);
            }
        }
        unsafe {
            RedrawWindow(
                self.window.get(),
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
    }

    fn update_backdrop(&self) {
        self.acrylic.set(style::set_backdrop(
            self.window.get(),
            self.dpi(),
            self.state.borrow().preferences.acrylic && !self.palette.get().high_contrast,
            self.palette.get().dark,
        ));
    }

    fn performance_summary(&self) -> performance::Summary {
        let state = self.state.borrow();
        if state.page == Page::Performance {
            state.performance.summary
        } else {
            performance::Summary::Off
        }
    }

    fn show_performance_controls(&self) {
        let Some(c) = self.controls.get() else { return };
        let page = self.state.borrow().page;
        let summary = self.performance_summary();
        let full = summary == performance::Summary::Off;
        for hwnd in [c.navigation, c.heading, c.options, c.status] {
            show(hwnd, full);
        }
        show(c.run, full && page != Page::Settings);
        let performance = page == Page::Performance;
        show(
            c.devices,
            performance && summary != performance::Summary::Graph,
        );
        show(
            c.graph,
            performance && summary != performance::Summary::Sidebar,
        );
        show(c.details, performance && full);
        show(c.device_title, performance && full);
    }

    fn layout(&self) {
        let Some(c) = self.controls.get().copied() else {
            return;
        };
        let dpi = self.dpi();
        let s = |value| scale(value, dpi);
        let summary = self.performance_summary();
        if summary != performance::Summary::Off {
            let client = self.client();
            let control = if summary == performance::Summary::Graph {
                c.graph
            } else {
                c.devices
            };
            let margin = s(4);
            place(
                control,
                margin,
                margin,
                client.right - 2 * margin,
                client.bottom - 2 * margin,
            );
            unsafe { InvalidateRect(self.window.get(), null(), 0) };
            return;
        }
        let layout = Layout::new(self.client(), dpi);
        let Layout {
            rail,
            left,
            right,
            top,
            footer,
            search,
            compact,
        } = layout;
        let width = right - left;
        let side_margin = s(12);
        place(
            c.navigation,
            side_margin,
            top,
            rail - 2 * side_margin,
            Page::ALL.len() as i32 * s(42),
        );

        let options = right - s(36);
        let run = options - s(134);
        let end = run - s(148);
        let heading_right = if self.state.borrow().page == Page::Processes && !compact {
            end - s(142)
        } else {
            end
        };
        place(
            c.heading,
            left,
            top - s(2),
            heading_right - left - s(8),
            s(42),
        );
        if compact {
            place(c.efficiency, right - s(134), search.top, s(134), s(36));
        } else {
            place(c.efficiency, end - s(142), top + s(2), s(134), s(36));
        }
        place(c.end, end, top + s(2), s(140), s(36));
        place(c.run, run, top + s(2), s(126), s(36));
        place(c.options, options, top + s(2), s(36), s(36));
        place(
            c.search,
            search.left + s(36),
            search.top + s(9),
            search.right - search.left - s(48),
            s(19),
        );
        let table_top = layout.table_top(dpi);
        place(c.list, left, table_top, width, footer - table_top - s(12));
        place(c.table, left, table_top, width, footer - table_top - s(12));
        c.settings.layout(&layout, dpi);

        let device_top = layout.device_top(dpi);
        let sidebar = s(if compact { 168 } else { 204 }).min(width / 3);
        let plot_left = left + sidebar + s(if compact { 18 } else { 30 });
        let plot_width = right - plot_left;
        place(
            c.devices,
            left,
            device_top,
            sidebar,
            footer - device_top - s(12),
        );
        place(c.device_title, plot_left, device_top, plot_width, s(34));
        let plot_top = device_top + s(44);
        let metrics_height = {
            let state = self.state.borrow();
            state
                .performance
                .metrics_height(&state.snapshot, plot_width, dpi)
        };
        let metrics_top = footer - s(12) - metrics_height;
        place(
            c.graph,
            plot_left,
            plot_top,
            plot_width,
            metrics_top - plot_top - s(20),
        );
        place(
            c.details,
            plot_left,
            metrics_top,
            plot_width,
            metrics_height,
        );
        place(c.status, left, footer + s(7), width, s(26));
        unsafe { InvalidateRect(self.window.get(), null(), 0) };
    }

    fn switch_page(&self, page: Page) {
        self.switch_page_to(page, None);
    }

    fn switch_page_to(&self, page: Page, detail: Option<ProcessId>) {
        let Some(c) = self.controls.get().copied() else {
            return;
        };
        if self.state.borrow().page == Page::Processes && page != Page::Processes {
            processes::leave(self);
        }
        let change_frame = self.state.borrow().performance.summary != performance::Summary::Off
            && (self.state.borrow().page == Page::Performance) != (page == Page::Performance);
        if change_frame {
            layout_settings::save_window(self);
        }
        self.grids.borrow_mut()[1].save(self.dpi());
        self.set_list_frozen(false);
        self.state.borrow_mut().page = page;
        if page != Page::Startup
            && let Some(data) = self.diagnostics.borrow_mut().as_mut()
        {
            data.leave_page();
        }
        send(c.navigation, LB_SETCURSEL, page as usize, 0);
        win::set_text(c.heading, page.title());
        show(c.search, page.searchable());
        show(c.efficiency, page == Page::Processes);
        show(c.list, page == Page::Processes);
        show(c.table, page.uses_table());
        show(c.run, page != Page::Settings);
        c.settings.show(page == Page::Settings);
        if page.searchable() {
            let (cue, query) = {
                let state = self.state.borrow();
                let cue = match page {
                    Page::Processes | Page::Details => crate::i18n::text("搜索进程名称或 PID"),
                    Page::History => crate::i18n::text("搜索应用名称"),
                    Page::Startup => crate::i18n::text("搜索启动应用"),
                    Page::Users => crate::i18n::text("搜索用户、会话或进程"),
                    Page::Services => crate::i18n::text("搜索服务名称、描述或 PID"),
                    _ => "",
                };
                (cue, state.search.clone())
            };
            self.sync_search.set(true);
            win::set_text(c.search, &query);
            self.sync_search.set(false);
            send(c.search, EM_SETCUEBANNER, 1, wide(cue).as_ptr() as LPARAM);
        }
        self.restore_page_data();
        tables::set_page(self, page, detail);
        if page == Page::Processes {
            let selected = processes::selection(self).map(|p| p.id);
            processes::refresh(self, selected, false);
        }
        if page == Page::Performance {
            performance::refresh(self);
        }
        self.show_performance_controls();
        if change_frame {
            layout_settings::switch_window(self);
        }
        if let Some(sampler) = self.sampler.get() {
            sampler.select_page(page);
        }
        self.button_state();
        self.status();
        self.layout();
    }

    fn update(&self) {
        let Some(sampler) = self.sampler.get() else {
            return;
        };
        let Some(snapshot) = sampler.snapshot() else {
            return;
        };
        self.tray.update(self.window.get(), &snapshot);
        {
            let mut state = self.state.borrow_mut();
            if state.preferences.rate != Rate::Paused {
                state.performance.graph_rate = state.preferences.rate;
            }
            state.performance.record(&snapshot);
        }
        if self.list_frozen.get() {
            if let Some(older) = self.pending_list.replace(Some(snapshot)) {
                sampler.recycle(older);
            }
        } else {
            self.display_snapshot(sampler, snapshot);
        }
    }

    fn set_list_frozen(&self, held: bool) {
        let page = self.state.borrow().page;
        let freeze = held
            && matches!(
                page,
                Page::Processes | Page::Details | Page::Users | Page::Services
            );
        if self.list_frozen.replace(freeze) && !freeze {
            let pending = self.pending_list.take();
            if let (Some(snapshot), Some(sampler)) = (pending, self.sampler.get()) {
                self.display_snapshot(sampler, snapshot);
            }
        }
    }

    fn display_snapshot(&self, sampler: &Sampler, mut snapshot: Snapshot) {
        {
            let state = self.state.borrow();
            self.apply_page_data(state.page, state.preferences, &mut snapshot);
        }
        let selected = processes::selection(self).map(|process| process.id);
        let table_selection = tables::selection(self);
        let old = {
            let mut state = self.state.borrow_mut();
            if snapshot.process_error {
                std::mem::swap(&mut snapshot.processes, &mut state.snapshot.processes);
            }
            if !state.priorities.is_empty() {
                state
                    .priorities
                    .retain(|id, _| snapshot.processes.iter().any(|process| process.id == *id));
            }
            std::mem::replace(&mut state.snapshot, snapshot)
        };
        sampler.recycle(old);
        processes::refresh(self, selected, false);
        processes::update_headers(self);
        let page = self.state.borrow().page;
        match page {
            Page::Performance => performance::refresh(self),
            _ if page.uses_table() => tables::refresh(self, table_selection.as_ref(), false),
            _ => {}
        }
        self.status();
        self.maybe_read_diagnostics();
    }

    fn apply_page_data(&self, page: Page, prefs: Preferences, snapshot: &mut Snapshot) {
        if !matches!(page, Page::History | Page::Startup) {
            return;
        }
        if let Some(data) = self.page_data.borrow().as_ref() {
            let revision = if prefs.local_history && page == Page::History {
                self.sampler
                    .get()
                    .map_or(0, Sampler::local_history_revision)
            } else {
                0
            };
            data.apply(page, prefs, snapshot, revision);
            if page == Page::Startup
                && let crate::panels::PanelData::Startup(entries) = &mut snapshot.panel
            {
                self.update_startup_diagnostics(entries);
            }
        }
    }

    fn restore_page_data(&self) {
        let mut state = self.state.borrow_mut();
        self.apply_page_data(state.page, state.preferences, &mut state.snapshot);
    }

    fn refresh_page_data(&self, page: Page) {
        if self.state.borrow().page == page && matches!(page, Page::History | Page::Startup) {
            let selected = tables::selection(self);
            self.restore_page_data();
            tables::refresh(self, selected.as_ref(), false);
            self.status();
            self.maybe_read_diagnostics();
        }
    }

    fn update_startup_diagnostics(&self, entries: &mut Arc<[crate::panels::startup::Entry]>) {
        let denied = entries.iter().any(|e| e.impact_error == Some(5));
        self.diagnostic_prompt.borrow_mut().access_denied = denied;
        if denied {
            if let Some(data) = self.diagnostics.borrow_mut().as_mut() {
                data.apply(entries);
            }
        } else {
            self.diagnostics.borrow_mut().take();
            self.diagnostic_failure.borrow_mut().take();
        }
    }

    fn maybe_read_diagnostics(&self) {
        let state = self.state.borrow();
        let should = self.diagnostic_prompt.borrow().should_prompt(
            state.page == Page::Startup,
            self.elevated,
            self.job.borrow().is_some(),
            self.diagnostics.borrow().is_some(),
        );
        drop(state);
        // Background refresh must not steal focus or repeatedly prompt. Unit
        // tests exercise the gate independently without displaying UAC.
        if !cfg!(test) && should && unsafe { GetForegroundWindow() } == self.window.get() {
            self.read_diagnostics();
        }
    }

    fn read_diagnostics(&self) {
        if !self
            .diagnostic_prompt
            .borrow()
            .can_request(self.state.borrow().page == Page::Startup, self.elevated)
            || self.job.borrow().is_some()
        {
            return;
        }
        self.diagnostic_prompt.borrow_mut().attempted();
        if !self.confirm(crate::i18n::text("读取启动影响诊断需要管理员授权。是否允许临时读取？\n\n只授权这次读取，完成后辅助进程自动退出；当前窗口保持原有权限。取消不影响其他功能。")) { return; }
        self.run_job(|owner| {
            Ok(match actions::diagnostics::request(owner) {
                Ok(data) => data.map_or(Effect::None, Effect::Diagnostics),
                Err(error) => Effect::DiagnosticFailed(error),
            })
        });
    }

    fn status(&self) {
        let Some(c) = self.controls.get() else { return };
        let state = self.state.borrow();
        let snapshot = &state.snapshot;
        let mode = match (state.preferences.rate, snapshot.pressure) {
            (Rate::Paused, _) => String::from(crate::i18n::text("已暂停")),
            (_, Pressure::Normal) => crate::local_format!(
                "每 {:.1} 秒刷新",
                "每 {:.1} 秒重新整理",
                "Refresh every {:.1} s",
                snapshot.interval.as_secs_f64()
            ),
            (_, Pressure::High | Pressure::Critical) => {
                crate::local_format!(
                    "内存压力升高 · 每 {:.1} 秒刷新",
                    "記憶體壓力升高 · 每 {:.1} 秒重新整理",
                    "High memory pressure · Refresh every {:.1} s",
                    snapshot.interval.as_secs_f64()
                )
            }
        };
        let mut text = if state.page == Page::Settings {
            String::from(crate::i18n::text(
                "常规设置按用户保存；系统入口接管适用于本机所有用户",
            ))
        } else if snapshot.time.is_none() {
            String::from(crate::i18n::text("正在采集系统数据…"))
        } else {
            crate::local_format!(
                "{} 个进程   ·   {mode}",
                "{} 個處理程序   ·   {mode}",
                "{} processes   ·   {mode}",
                snapshot.processes.len()
            )
        };
        let missing_io = match (
            snapshot.disk_via_process_counters,
            snapshot.network_via_process_counters,
        ) {
            (true, true) => None,
            (true, false) => Some(crate::i18n::text("进程网络")),
            (false, true) => Some(crate::i18n::text("进程磁盘")),
            (false, false) => Some(crate::i18n::text("进程磁盘和网络")),
        };
        if state.page == Page::Processes
            && let (Some(error), Some(metrics)) = (snapshot.io_error, missing_io)
        {
            use std::fmt::Write;
            if error == 5 {
                let _ = crate::local_write!(
                    text,
                    "   ·   {metrics}需要系统跟踪权限",
                    "   ·   {metrics}需要系統跟蹤權限",
                    "   ·   {metrics} requires system tracing permission"
                );
            } else {
                let _ = crate::local_write!(
                    text,
                    "   ·   {metrics}不可用（{error}）",
                    "   ·   {metrics}不可用（{error}）",
                    "   ·   {metrics} unavailable ({error})"
                );
            }
        }
        let page = state.page;
        if snapshot.process_error && matches!(page, Page::Processes | Page::Details | Page::Users) {
            text.push_str(crate::i18n::text("   ·   进程采样失败，将重试"));
        }
        drop(state);
        if page.uses_table() {
            text = tables::status(self);
            if mode == crate::i18n::text("已暂停") {
                text.push_str(crate::i18n::text("   ·   已暂停"));
            }
        }
        if self.job.borrow().is_some() {
            text.push_str(crate::i18n::text("   ·   正在处理操作…"));
        }
        win::set_text(c.status, &text);
    }

    fn button_state(&self) {
        let Some(c) = self.controls.get() else { return };
        if self.state.borrow().page == Page::Settings {
            c.settings.sync_replacement(self.job.borrow().is_some());
        }
        let page = self.state.borrow().page;
        if page == Page::Processes {
            let selected = processes::selection(self);
            let enabled = selected
                .as_ref()
                .is_some_and(|p| self.efficiency_allowed(p));
            if !enabled && unsafe { GetFocus() } == c.efficiency {
                unsafe { SetFocus(c.list) };
            }
            unsafe { EnableWindow(c.efficiency, i32::from(enabled)) };
            send(
                c.efficiency,
                BM_SETCHECK,
                usize::from(selected.is_some_and(|p| p.efficient == Some(true))),
                0,
            );
        }
        if self.cancel_dump.borrow().is_some() {
            win::set_text(
                c.end,
                if self.cancelling.get() {
                    crate::i18n::text("正在取消转储…")
                } else {
                    crate::i18n::text("取消转储")
                },
            );
            show(c.end, true);
            unsafe {
                EnableWindow(c.end, i32::from(!self.cancelling.get()));
            }
            return;
        }
        let primary = match page {
            Page::Processes => processes::selection(self)
                .filter(|process| process.id.started != 0)
                .map(|p| {
                    (
                        if p.desktop_shell {
                            crate::i18n::text("重新启动")
                        } else {
                            crate::i18n::text("结束任务")
                        },
                        true,
                    )
                }),
            _ if page.uses_table() => tables::primary_label(self),
            _ => None,
        };
        if let Some((label, _)) = primary
            && win::window_text(c.end) != label
        {
            win::set_text(c.end, label);
        }
        if primary.is_none() && unsafe { GetFocus() } == c.end {
            unsafe {
                SetFocus(match page {
                    Page::Processes => c.list,
                    _ if page.uses_table() => c.table,
                    _ => c.navigation,
                })
            };
        }
        show(c.end, primary.is_some());
        unsafe {
            EnableWindow(
                c.end,
                i32::from(
                    primary.is_some_and(|(_, enabled)| enabled) && self.job.borrow().is_none(),
                ),
            )
        };
    }

    fn command(&self, id: u16, notification: u16) {
        let Some(c) = self.controls.get().copied() else {
            return;
        };
        if id == END && self.cancel_dump.borrow().is_some() {
            self.cancel_kernel_dump();
            self.button_state();
            return;
        }
        if settings::command(self, id, notification)
            || processes::column_command(self, id)
            || tables::toggle_column(self, id)
            || tables::command(self, id)
        {
            return;
        }
        match id {
            NAVIGATION if u32::from(notification) == LBN_SELCHANGE => {
                let selected = send(c.navigation, LB_GETCURSEL, 0, 0);
                if let Some(page) = Page::from_index(selected as usize) {
                    self.switch_page(page);
                }
            }
            RUN => {
                if let Err(error) = actions::run_new_task(self.instance, self.window.get()) {
                    win::message(self.window.get(), &error.to_string(), true);
                }
            }
            OPTIONS => self.options(),
            GPUI_PROCESSES => {
                let result = std::env::current_exe()
                    .and_then(|path| std::process::Command::new(path).arg("--gpui").spawn());
                if let Err(error) = result {
                    win::message(self.window.get(), &error.to_string(), true);
                }
            }
            SEARCH if u32::from(notification) == EN_CHANGE && !self.sync_search.get() => {
                let page = self.state.borrow().page;
                let query = win::window_text(c.search);
                {
                    let mut state = self.state.borrow_mut();
                    state.tables.revealed_process = None;
                    state.search = query;
                }
                if page == Page::Processes {
                    let selected = processes::selection(self).map(|process| process.id);
                    processes::refresh(self, selected, true);
                } else if page.uses_table() {
                    let selected = tables::selection(self);
                    tables::refresh(self, selected.as_ref(), true);
                }
            }
            DEVICES if u32::from(notification) == LBN_DBLCLK => self.command(SIDEBAR_SUMMARY, 0),
            DEVICES if u32::from(notification) == LBN_SELCHANGE => performance::change_device(self),
            REFRESH => {
                let page = self.state.borrow().page;
                if let Some(data) = self.page_data.borrow().as_ref() {
                    data.refresh(page, self.state.borrow().preferences, false);
                }
                self.refresh_page_data(page);
                if let Some(sampler) = self.sampler.get() {
                    sampler.refresh();
                }
            }
            FAST | NORMAL | LOW | PAUSE => {
                let rate = match id {
                    FAST => Rate::Fast,
                    NORMAL => Rate::Normal,
                    LOW => Rate::Low,
                    _ => Rate::Paused,
                };
                self.change_preferences(|preferences| preferences.rate = rate);
            }
            GROUP => {
                self.change_preferences(|preferences| preferences.grouped = !preferences.grouped);
            }
            EXPAND_ALL | COLLAPSE_ALL => processes::expand_all(self, id == EXPAND_ALL),
            RESOURCE_MONITOR => {
                self.run_job(|owner| actions::resource_monitor(owner).map(|()| Effect::None))
            }
            READ_DIAGNOSTICS if self.state.borrow().page == Page::Startup => {
                self.read_diagnostics()
            }
            NORMS => {
                let mut state = self.state.borrow_mut();
                state.processes.memory_percent = !state.processes.memory_percent;
                state.processes.save_units();
                drop(state);
                unsafe { InvalidateRect(c.list, null(), 0) };
            }
            DISK_PERCENT | NETWORK_PERCENT => {
                let selected = processes::selection(self).map(|p| p.id);
                let mut state = self.state.borrow_mut();
                if id == DISK_PERCENT {
                    state.processes.disk_percent = !state.processes.disk_percent;
                } else {
                    state.processes.network_percent = !state.processes.network_percent;
                }
                state.processes.save_units();
                drop(state);
                processes::refresh(self, selected, false);
            }
            TOPMOST => {
                self.change_preferences(|preferences| preferences.topmost = !preferences.topmost);
            }
            GRAPH => {
                let mut state = self.state.borrow_mut();
                state.performance.per_cpu = !state.performance.per_cpu;
                state.performance.numa = false;
                drop(state);
                unsafe { InvalidateRect(c.graph, null(), 0) };
            }
            SUMMARY | SIDEBAR_SUMMARY if self.state.borrow().page == Page::Performance => {
                let target = if id == SUMMARY {
                    performance::Summary::Graph
                } else {
                    performance::Summary::Sidebar
                };
                let previous = self.performance_summary();
                let change_frame = previous == performance::Summary::Off || previous == target;
                if change_frame {
                    layout_settings::save_window(self);
                }
                self.state.borrow_mut().performance.toggle_summary(target);
                self.show_performance_controls();
                if change_frame {
                    layout_settings::switch_window(self);
                }
                self.layout();
                unsafe { SetFocus(if id == SUMMARY { c.graph } else { c.devices }) };
            }
            SIDEBAR_GRAPHS => {
                self.state.borrow_mut().performance.toggle_sidebar_graphs();
                unsafe { InvalidateRect(c.devices, null(), 0) };
            }
            COPY => performance::copy(self),
            END if self.state.borrow().page != Page::Processes => tables::primary(self),
            END | RESTART_EXPLORER | EFFICIENCY | SWITCH | DEBUG | LOCATION | PROPERTIES
            | ONLINE | DUMP => self.process_action(id),
            _ => {}
        }
    }

    fn options(&self) {
        let Some(c) = self.controls.get() else { return };
        let (
            page,
            Preferences {
                rate,
                grouped,
                topmost,
                ..
            },
        ) = {
            let state = self.state.borrow();
            (state.page, state.preferences)
        };
        let mut rect = RECT::default();
        unsafe { GetWindowRect(c.options, &mut rect) };
        let mut entries = vec![
            (REFRESH, crate::i18n::text("立即刷新\tF5"), 0),
            (GPUI_PROCESSES, crate::gpui_ui::title(), 0),
            (0, "", MF_SEPARATOR),
            (
                FAST,
                crate::i18n::text("高频刷新（0.5 秒）"),
                checked(rate == Rate::Fast),
            ),
            (
                NORMAL,
                crate::i18n::text("正常刷新（1 秒）"),
                checked(rate == Rate::Normal),
            ),
            (
                LOW,
                crate::i18n::text("低频刷新（4 秒）"),
                checked(rate == Rate::Low),
            ),
            (
                PAUSE,
                crate::i18n::text("暂停刷新"),
                checked(rate == Rate::Paused),
            ),
            (0, "", MF_SEPARATOR),
            (TOPMOST, crate::i18n::text("始终置顶"), checked(topmost)),
        ];
        if page == Page::Processes {
            entries.extend([
                (processes::CHOOSE_COLUMNS, crate::i18n::text("选择列…"), 0),
                (GROUP, crate::i18n::text("按类型分组(&G)"), checked(grouped)),
                (EXPAND_ALL, crate::i18n::text("全部展开(&X)"), 0),
                (COLLAPSE_ALL, crate::i18n::text("全部折叠(&C)"), 0),
            ]);
        }
        if page == Page::Performance {
            entries.push((RESOURCE_MONITOR, crate::i18n::text("打开资源监视器"), 0));
        }
        tables::append_options(self, page, &mut entries);
        if self
            .diagnostic_prompt
            .borrow()
            .can_request(page == Page::Startup, self.elevated)
        {
            entries.push((
                READ_DIAGNOSTICS,
                crate::i18n::text("授权读取启动诊断…"),
                if self.job.borrow().is_some() {
                    MF_GRAYED
                } else {
                    0
                },
            ));
        }
        self.menu(
            &entries,
            rect.right,
            rect.bottom + scale(4, self.dpi()),
            TPM_RIGHTALIGN,
        );
    }

    fn menu(&self, entries: &[(u16, &str, u32)], x: i32, y: i32, alignment: u32) {
        if let Some(id) = self.menu_choice(entries, x, y, alignment) {
            self.command(id, 0);
        }
    }

    fn menu_choice(
        &self,
        entries: &[(u16, &str, u32)],
        x: i32,
        y: i32,
        alignment: u32,
    ) -> Option<u16> {
        self.menu_with_submenus(entries, x, y, alignment, |_| {})
    }

    fn menu_with_submenus(
        &self,
        entries: &[(u16, &str, u32)],
        x: i32,
        y: i32,
        alignment: u32,
        add: impl FnOnce(HMENU),
    ) -> Option<u16> {
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return None;
        }
        for &(id, label, style) in entries {
            unsafe {
                AppendMenuW(
                    menu,
                    MF_STRING | style,
                    usize::from(id),
                    wide(label).as_ptr(),
                )
            };
        }
        add(menu);
        let id = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | alignment,
                x,
                y,
                0,
                self.window.get(),
                null(),
            )
        };
        unsafe { DestroyMenu(menu) };
        (id != 0).then_some(id as u16)
    }

    fn set_topmost(&self, topmost: bool) {
        unsafe {
            SetWindowPos(
                self.window.get(),
                if topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn change_preferences(&self, change: impl FnOnce(&mut Preferences)) {
        let (previous, preferences) = {
            let mut state = self.state.borrow_mut();
            let previous = state.preferences;
            change(&mut state.preferences);
            state.processes.grouped = state.preferences.grouped;
            (previous, state.preferences)
        };
        if previous == preferences {
            return;
        }
        if let Some(c) = self.controls.get() {
            c.settings.sync(preferences);
        }
        if previous.topmost != preferences.topmost {
            self.set_topmost(preferences.topmost);
        }
        if previous.acrylic != preferences.acrylic || previous.theme != preferences.theme {
            self.apply_palette();
        }
        if previous.grouped != preferences.grouped {
            let selected = processes::selection(self).map(|process| process.id);
            processes::refresh(self, selected, false);
        }
        if previous.history_all_processes != preferences.history_all_processes
            && self.state.borrow().page == Page::History
        {
            let selected = tables::selection(self);
            tables::refresh(self, selected.as_ref(), false);
        }
        if let Some(sampler) = self.sampler.get() {
            if previous.rate != preferences.rate {
                sampler.change_rate(preferences.rate);
            }
            if previous.full_account_name != preferences.full_account_name {
                sampler.set_full_account_name(preferences.full_account_name);
            }
            if previous.all_history != preferences.all_history {
                sampler.set_history_scope(preferences.all_history);
            }
            if previous.local_history != preferences.local_history {
                sampler.set_history_source(preferences.local_history);
            }
        }
        if previous.all_history != preferences.all_history
            || previous.local_history != preferences.local_history
        {
            if let Some(data) = self.page_data.borrow().as_ref() {
                data.prepare_history(preferences);
            }
            self.refresh_page_data(Page::History);
        }
        self.status();
        self.button_state();
        if let Err(error) = preferences.save() {
            win::message(
                self.window.get(),
                &crate::local_format!(
                    "无法保存设置\n{error}",
                    "無法保存設定\n{error}",
                    "Could not save settings\n{error}"
                ),
                true,
            );
        }
    }

    fn show_details(&self, id: ProcessId) {
        self.switch_page_to(Page::Details, Some(id));
        if let Some(c) = self.controls.get() {
            unsafe { SetFocus(c.table) };
        }
    }

    fn show_services(&self, query: String) {
        self.state.borrow_mut().search = query;
        self.switch_page(Page::Services);
        if let Some(c) = self.controls.get() {
            unsafe { SetFocus(c.table) };
        }
    }

    fn confirm(&self, text: &str) -> bool {
        unsafe {
            MessageBoxW(
                self.window.get(),
                wide(text).as_ptr(),
                wide(crate::i18n::text(TITLE)).as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            ) == IDYES
        }
    }

    fn process_action(&self, command: u16) {
        let page = self.state.borrow().page;
        let selected = if page == Page::Processes {
            processes::selection(self)
        } else {
            tables::selected_process(self)
        };
        if (command == RESTART_EXPLORER || (command == END && page == Page::Processes))
            && let Some(process) = selected.as_ref().filter(|p| p.desktop_shell)
        {
            let id = process.id;
            if self.job.borrow().is_none()
                && self.confirm(crate::i18n::text(
                    "重新启动 Windows 资源管理器？桌面和任务栏会暂时消失。",
                ))
            {
                self.run_job(move |_| actions::restart_explorer(id).map(|()| Effect::Updated));
            }
            return;
        }
        if command == RESTART_EXPLORER {
            return;
        }
        if page == Page::Processes
            && command == END
            && let Some(mut members) = processes::selected_members(self)
        {
            members.sort_unstable_by_key(|id| id.started);
            self.privileged_action(actions::privileged::Action::End(members));
            return;
        }
        if let Some(process) = selected {
            self.process_action_on(command, process);
        }
    }

    fn efficiency_allowed(&self, process: &Process) -> bool {
        let page = self.state.borrow().page;
        self.job.borrow().is_none()
            && (page == Page::Details
                || (page == Page::Processes && processes::selected_application(self).is_none()))
            && process.efficient.is_some()
            && actions::efficiency::available(process.id)
    }

    fn process_action_on(&self, command: u16, process: Process) {
        if self.job.borrow().is_some() {
            return;
        }
        let id = process.id;
        if id.started == 0 && command != ONLINE {
            return;
        }
        if command == END {
            self.privileged_action(actions::privileged::Action::End(vec![id]));
            return;
        }
        if command == EFFICIENCY && !self.efficiency_allowed(&process) {
            return;
        }
        if command == EFFICIENCY
            && process.efficient != Some(true)
            && self.state.borrow().preferences.confirm_efficiency
            && !self.confirm(&crate::local_format!(
                "对 {} 启用效率模式？",
                "對 {} 啟用效率模式？",
                "Enable efficiency mode for {}?",
                process.name
            ))
        {
            return;
        }
        let priority = self.state.borrow().priorities.get(&id).copied();
        let path = if command == DUMP {
            let Some(path) = actions::dump_path(self.window.get(), id) else {
                return;
            };
            Some(path)
        } else {
            None
        };
        self.run_job(move |owner| match command {
            END => actions::end_task(id).map(|_| Effect::Updated),
            EFFICIENCY => actions::efficiency::toggle(id, priority)
                .map(|priority| Effect::Efficiency(id, priority)),
            DEBUG => actions::debugger::attach(id).map(|()| Effect::None),
            SWITCH => actions::switch_to(id, process.window as HWND).map(|_| Effect::Switched),
            LOCATION => actions::open_file_location(owner, id).map(|_| Effect::None),
            PROPERTIES => actions::properties(owner, id).map(|_| Effect::None),
            ONLINE => actions::search_online(owner, &process.name).map(|_| Effect::None),
            DUMP => {
                let path = path.expect("the dump dialog returned a path");
                actions::write_dump(owner, id, &path).map(|saved| {
                    if saved {
                        Effect::Dump(path)
                    } else {
                        Effect::None
                    }
                })
            }
            _ => Ok(Effect::None),
        });
    }

    fn cancel_kernel_dump(&self) {
        use std::os::windows::io::AsRawHandle;
        if let Some(event) = self.cancel_dump.borrow().as_ref() {
            unsafe {
                windows_sys::Win32::System::Threading::SetEvent(event.as_raw_handle());
            }
            self.cancelling.set(true);
        }
    }

    fn kernel_dump(&self, mode: actions::KernelDump, path: std::path::PathBuf) {
        use windows_sys::Win32::System::Threading::CreateEventW;
        let event = match win::owned(unsafe { CreateEventW(null(), 1, 0, null()) }) {
            Ok(event) => Arc::new(event),
            Err(e) => {
                win::message(self.window.get(), &e.to_string(), true);
                return;
            }
        };
        *self.cancel_dump.borrow_mut() = Some(event.clone());
        self.cancelling.set(false);
        let options = self.state.borrow().preferences.kernel_dump;
        self.run_job(move |window| {
            mode.write(window, &path, options, &event).map(|saved| {
                if saved {
                    Effect::Dump(path)
                } else {
                    Effect::None
                }
            })
        });
        if self.job.borrow().is_none() {
            self.cancel_dump.borrow_mut().take();
            self.button_state();
        }
    }

    fn run_job(&self, execute: impl FnOnce(HWND) -> io::Result<Effect> + Send + 'static) {
        self.run_com_job(COINIT_APARTMENTTHREADED as u32, execute);
    }

    fn run_com_job(
        &self,
        apartment_type: u32,
        execute: impl FnOnce(HWND) -> io::Result<Effect> + Send + 'static,
    ) {
        if self.job.borrow().is_some() {
            return;
        }
        let window = self.window.get() as isize;
        let completion = self.result.clone();
        let worker = thread::Builder::new()
            .name("task-manager-action".into())
            .stack_size(384 * 1024)
            .spawn(move || {
                let apartment = unsafe {
                    CoInitializeEx(null(), apartment_type | COINIT_DISABLE_OLE1DDE as u32)
                };
                let owner = window as HWND;
                let result = execute(owner);
                if apartment >= 0 {
                    unsafe { CoUninitialize() };
                }
                *completion.lock().unwrap() = Some(result);
                unsafe { PostMessageW(owner, ACTION_DONE, 0, 0) };
            });
        match worker {
            Ok(worker) => self.job.replace(Some(worker)),
            Err(error) => {
                win::message(self.window.get(), &error.to_string(), true);
                return;
            }
        };
        self.button_state();
        self.status();
    }

    fn privileged_action(&self, action: actions::privileged::Action) {
        self.run_job(move |owner| {
            action.run(owner).map(|performed| {
                if performed {
                    Effect::Updated
                } else {
                    Effect::None
                }
            })
        });
    }

    fn action_done(&self) {
        let job = self.job.borrow_mut().take();
        if let Some(job) = job {
            let _ = job.join();
        }
        self.cancel_dump.borrow_mut().take();
        self.cancelling.set(false);
        let result = self.result.lock().unwrap().take();
        match result {
            Some(Ok(Effect::Diagnostics(diagnostics)))
                if self.diagnostic_prompt.borrow().access_denied =>
            {
                let mut diagnostics =
                    crate::panels::startup::impact::DisplayDiagnostics::new(diagnostics);
                self.diagnostic_failure.borrow_mut().take();
                let selected = tables::selection(self);
                let on_startup = self.state.borrow().page == Page::Startup;
                if on_startup
                    && let crate::panels::PanelData::Startup(entries) =
                        &mut self.state.borrow_mut().snapshot.panel
                {
                    diagnostics.apply(entries);
                }
                *self.diagnostics.borrow_mut() = Some(diagnostics);
                if self.state.borrow().page == Page::Startup {
                    tables::refresh(self, selected.as_ref(), false);
                }
            }
            Some(Ok(Effect::DiagnosticFailed(error)))
                if self.diagnostic_prompt.borrow().access_denied =>
            {
                self.record_diagnostic_failure(error.to_string(), error.code());
                win::message(self.window.get(), &error.to_string(), true);
            }
            Some(Ok(Effect::Updated)) => self.command(REFRESH, 0),
            Some(Ok(Effect::PageChanged(page))) => {
                if let Some(data) = self.page_data.borrow().as_ref() {
                    data.refresh(page, self.state.borrow().preferences, true);
                }
                self.refresh_page_data(page);
                if let Some(sampler) = self.sampler.get() {
                    sampler.refresh();
                }
            }
            Some(Ok(Effect::Efficiency(id, priority))) => {
                let mut state = self.state.borrow_mut();
                if let Some(priority) = priority {
                    state.priorities.insert(id, priority);
                } else {
                    state.priorities.remove(&id);
                }
                drop(state);
                self.command(REFRESH, 0);
            }
            Some(Ok(Effect::Dump(path))) => {
                dump_result::show(self, &path);
            }
            Some(Ok(Effect::WindowTabs(text))) => win::message(self.window.get(), &text, false),
            Some(Ok(Effect::WaitChain(report))) => self.wait_chain_result(&report),
            Some(Ok(Effect::HistoryLaunch(actions::HistoryLaunch::Choose(apps)))) => {
                let labels: Vec<_> = apps.iter().map(|(_, title)| title.as_str()).collect();
                if let Some(index) = choose_history_app(self.window.get(), &labels) {
                    let id = apps[index].0.clone();
                    self.run_job(move |_| actions::activate_app(&id).map(|_| Effect::Switched));
                }
            }
            Some(Ok(Effect::Switched | Effect::HistoryLaunch(actions::HistoryLaunch::Opened)))
                if self.state.borrow().preferences.minimize_on_use =>
            {
                unsafe { ShowWindow(self.window.get(), SW_MINIMIZE) };
            }
            Some(Err(error)) => win::message(self.window.get(), &error.to_string(), true),
            _ => {}
        }
        self.button_state();
        self.status();
    }

    fn wait_chain_result(&self, report: &actions::inspection::Report) {
        use actions::inspection::{Choice, show};
        let owner = self.window.get();
        let choice = match show(self.instance, owner, report) {
            Ok(Some(choice)) => choice,
            Ok(None) => return,
            Err(error) => {
                win::message(owner, &error.to_string(), true);
                return;
            }
        };
        let id = match choice {
            Choice::Locate(id) | Choice::End(id) => id,
        };
        let process = self
            .state
            .borrow()
            .snapshot
            .processes
            .iter()
            .find(|row| row.id == id)
            .cloned();
        let Some(process) = process else {
            win::message(
                owner,
                crate::i18n::text("原进程已退出或无法验证其身份，请重新分析等待链。"),
                true,
            );
            return;
        };
        match choice {
            Choice::Locate(_) => self.show_details(id),
            Choice::End(_) => {
                if self.confirm(&crate::local_format!(
                    "确定要结束 {}（PID {}）吗？未保存的工作可能丢失。",
                    "確定要結束 {}（PID {}）嗎？未保存的工作可能丟失。",
                    "End {} (PID {})? Unsaved work may be lost.",
                    process.name,
                    id.pid
                )) {
                    self.privileged_action(actions::privileged::Action::End(vec![id]));
                }
            }
        }
    }

    fn record_diagnostic_failure(&self, message: String, code: i32) {
        self.diagnostics.borrow_mut().take();
        *self.diagnostic_failure.borrow_mut() = Some(message);
        if let crate::panels::PanelData::Startup(entries) =
            &mut self.state.borrow_mut().snapshot.panel
        {
            for entry in Arc::make_mut(entries) {
                entry.impact = None;
                entry.impact_error = Some(code);
            }
        }
    }

    fn start_sampler(&self, window: HWND) -> io::Result<()> {
        let state = self.state.borrow();
        *self.page_data.borrow_mut() = Some(page_data::PageData::start(window, state.preferences)?);
        let sampler = Sampler::start(window, state.page, state.preferences)?;
        let _ = self.sampler.set(sampler);
        Ok(())
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(sampler) = self.sampler.take() {
            drop(sampler);
        }
        if let Some(job) = self.job.get_mut().take() {
            let _ = job.join();
        }
        delete_fonts([
            self.font.get(),
            self.small_font.get(),
            self.strong_font.get(),
            self.heading_font.get(),
            self.device_font.get(),
            self.reading_font.get(),
        ]);
        if !self.icon_font.get().is_null() {
            unsafe { DeleteObject(self.icon_font.get()) };
        }
        if !self.chevron_font.get().is_null() {
            unsafe { DeleteObject(self.chevron_font.get()) };
        }
    }
}

pub fn run() -> io::Result<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let entry = actions::replacement::entry_mode(&args)?;
    if entry && actions::replacement::activate_or_launch()? {
        return Ok(());
    }
    let page = if entry {
        None
    } else {
        actions::elevation::launch_page(args)?
    };
    let instance = unsafe { GetModuleHandleW(null()) };
    let app = Box::new(App::new(instance, Preferences::load()));
    let window = create_window(&app)?;
    if app.elevated {
        win::set_text(
            window,
            &crate::local_format!(
                "{}（管理员）",
                "{}（系統管理員）",
                "{} (Administrator)",
                crate::i18n::text(TITLE)
            ),
        );
    }
    if let Some(page) = page {
        app.switch_page(page);
    }
    if let Err(error) = app.start_sampler(window) {
        unsafe { DestroyWindow(window) };
        return Err(error);
    }
    let apartment = unsafe {
        CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    let result = message_loop(&app, window);
    drop(app);
    if apartment >= 0 {
        unsafe { CoUninitialize() };
    }
    result
}

fn message_loop(app: &App, window: HWND) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::{
        GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    let mut startup = STARTUPINFOW::default();
    unsafe { GetStartupInfoW(&mut startup) };
    let show = if startup.dwFlags & STARTF_USESHOWWINDOW != 0 {
        i32::from(startup.wShowWindow)
    } else {
        SW_SHOWDEFAULT
    };
    let maximize = layout_settings::restore_window(app, true) == Some(true);
    unsafe { ShowWindow(window, show) };
    if maximize && unsafe { IsWindowVisible(window) } != 0 && unsafe { IsIconic(window) } == 0 {
        unsafe { ShowWindow(window, SW_MAXIMIZE) };
    }
    let mut message = MSG::default();
    loop {
        let next = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if next < 0 {
            let error = io::Error::last_os_error();
            unsafe { DestroyWindow(window) };
            return Err(error);
        }
        if next == 0 {
            return Ok(());
        }
        if message.wParam == VK_CONTROL as usize && matches!(message.message, WM_KEYDOWN | WM_KEYUP)
        {
            let held = message.message == WM_KEYDOWN;
            app.set_list_frozen(held);
        }
        if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && let Some(c) = app.controls.get()
        {
            let held = |key| unsafe { GetKeyState(key as i32) < 0 };
            let alt = held(VK_MENU);
            let ctrl = held(VK_CONTROL);
            let page = app.state.borrow().page;
            let repeat = message.lParam & (1 << 30) != 0;
            if page == Page::Settings
                && !ctrl
                && !held(VK_SHIFT)
                && !repeat
                && let Ok(key) = u8::try_from(message.wParam)
                && c.settings.access_key(app, key, alt)
            {
                continue;
            }
            if !held(VK_SHIFT)
                && (alt ^ ctrl)
                && message.wParam == b'F' as usize
                && app.state.borrow().page.searchable()
            {
                unsafe { SetFocus(c.search) };
                send(c.search, EM_SETSEL, 0, -1);
                continue;
            }
            if ctrl
                && !alt
                && !held(VK_SHIFT)
                && page == Page::Performance
                && message.wParam == b'C' as usize
            {
                app.command(COPY, 0);
                continue;
            }
            if alt
                && !ctrl
                && !held(VK_SHIFT)
                && let Ok(key) = u8::try_from(message.wParam)
            {
                if repeat {
                    continue;
                }
                let action = match (page, key) {
                    (_, b'N') => RUN,
                    (Page::Processes, b'E') => END,
                    (Page::Processes, b'M') => EFFICIENCY,
                    (Page::Processes, b'R') => RESTART_EXPLORER,
                    (Page::Processes, b'V') => OPTIONS,
                    (Page::Processes, b'O') => LOCATION,
                    (Page::Processes, b'I') => PROPERTIES,
                    (Page::Processes, b'L') => ONLINE,
                    (Page::Performance, b'C') => COPY,
                    (Page::Performance, b'R') => RESOURCE_MONITOR,
                    _ => 0,
                };
                if action != 0 {
                    app.command(action, 0);
                    continue;
                }
                if tables::access_key(app, key) {
                    continue;
                }
            }
        }
        if message.message == WM_KEYDOWN {
            if message.wParam == VK_ESCAPE as usize {
                match app.performance_summary() {
                    performance::Summary::Graph => {
                        app.command(SUMMARY, 0);
                        continue;
                    }
                    performance::Summary::Sidebar => {
                        app.command(SIDEBAR_SUMMARY, 0);
                        continue;
                    }
                    performance::Summary::Off => {}
                }
            }
            if message.wParam == VK_F5 as usize {
                app.command(REFRESH, 0);
                continue;
            }
            if let Some(c) = app.controls.get()
                && message.wParam == VK_ESCAPE as usize
                && unsafe { GetFocus() } == c.search
            {
                win::set_text(c.search, "");
                continue;
            }
        }
        if unsafe { IsDialogMessageW(window, &message) } == 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

fn create_window(app: &App) -> io::Result<HWND> {
    let common = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    if unsafe { InitCommonControlsEx(&common) } == 0 {
        return Err(io::Error::last_os_error());
    }
    performance::register(app.instance)?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: app.instance,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hIcon: icons::application_icon(app.instance),
        hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        return Err(io::Error::last_os_error());
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let (mut width, mut height) = (scale(1240, dpi), scale(736, dpi));
    let mut work = RECT::default();
    let available =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) }
            != 0;
    let (x, y) = if available {
        let (work_width, work_height) = (work.right - work.left, work.bottom - work.top);
        width = width.min(work_width);
        height = height.min(work_height);
        (
            work.left + (work_width - width) / 2,
            work.top + (work_height - height) / 2,
        )
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };
    let window = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            CLASS,
            wide(crate::i18n::text(TITLE)).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            app.instance,
            (app as *const App).cast(),
        )
    };
    if window.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(window)
    }
}

fn app(window: HWND) -> Option<&'static App> {
    let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const App;
    // The pointer is cleared at WM_NCDESTROY before the owning message loop returns.
    unsafe { pointer.as_ref() }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let data = unsafe { &*(lparam as *const CREATESTRUCTW) };
        let app = unsafe { &*(data.lpCreateParams as *const App) };
        app.window.set(window);
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, app as *const App as isize) };
        // The default procedure initializes the caption from CREATESTRUCTW.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    let Some(app) = app(window) else {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_CREATE => {
            return match app.create() {
                Ok(()) => 0,
                Err(error) => {
                    unsafe { SetLastError(error.raw_os_error().unwrap_or(1) as u32) };
                    -1
                }
            };
        }
        WM_CLOSE | WM_QUERYENDSESSION | WM_EXITSIZEMOVE => {
            for grid in app.grids.borrow_mut().iter_mut() {
                grid.save(app.dpi());
            }
            layout_settings::save_window(app);
        }
        WM_ACTIVATEAPP if wparam == 0 => {
            app.set_list_frozen(false);
        }
        WM_SIZE => {
            if wparam != SIZE_MINIMIZED as usize {
                app.layout();
            } else if app.state.borrow().preferences.hide_when_minimized {
                app.tray.hide(window);
            }
            return 0;
        }
        WM_DPICHANGED => {
            app.update_fonts();
            app.update_backdrop();
            let rect = unsafe { &*(lparam as *const RECT) };
            unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            app.layout();
            return 0;
        }
        WM_GETMINMAXINFO => {
            let dpi = app.dpi();
            let minimum = if app.performance_summary() == performance::Summary::Off {
                MIN_CLIENT
            } else {
                (184, 80)
            };
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: scale(minimum.0, dpi),
                bottom: scale(minimum.1, dpi),
            };
            unsafe { AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi) };
            let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            limits.ptMinTrackSize.x = rect.right - rect.left;
            limits.ptMinTrackSize.y = rect.bottom - rect.top;
            return 0;
        }
        WM_COMMAND => {
            app.command(wparam as u16, (wparam >> 16) as u16);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(window, &mut paint) };
            style::paint_chrome(app, dc, false);
            unsafe { EndPaint(window, &paint) };
            return 0;
        }
        WM_PRINTCLIENT => {
            style::paint_chrome(app, wparam as HDC, true);
            return 0;
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
            app.apply_palette()
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            return style::control_color(app, lparam as HWND, wparam as HDC);
        }
        WM_DRAWITEM if lparam != 0 => {
            let item = unsafe { &*(lparam as *const DRAWITEMSTRUCT) };
            let saved = unsafe { SaveDC(item.hDC) };
            let handled = style::draw_item(app, item);
            if saved != 0 {
                unsafe { RestoreDC(item.hDC, saved) };
            }
            if handled {
                return 1;
            }
        }
        WM_LBUTTONDOWN if app.state.borrow().page.searchable() => {
            let (x, y) = coordinates(lparam);
            let search = Layout::new(app.client(), app.dpi()).search;
            if let Some(c) = app.controls.get()
                && unsafe { PtInRect(&search, POINT { x, y }) } != 0
            {
                unsafe { SetFocus(c.search) };
                return 0;
            }
        }
        WM_NOTIFY if lparam != 0 => {
            let notice = unsafe { &*(lparam as *const NMHDR) };
            if notice.idFrom == usize::from(LIST) {
                return processes::notify(app, notice.code, lparam);
            }
            if notice.idFrom == usize::from(TABLE) {
                return tables::notify(app, notice.code, lparam);
            }
            return 0;
        }
        WM_CONTEXTMENU => {
            if let Some(c) = app.controls.get() {
                if wparam as HWND == c.devices {
                    performance::sidebar_context(app, coordinates(lparam));
                }
                if wparam as HWND == c.graph {
                    performance::context(app, coordinates(lparam));
                }
                if wparam as HWND == c.list {
                    processes::context(app, coordinates(lparam));
                }
                if wparam as HWND == c.table {
                    tables::context(app, coordinates(lparam));
                }
            }
            return 0;
        }
        processes::EDGE_READY => {
            if app.state.borrow().page == Page::Processes {
                let selected = processes::selection(app).map(|p| p.id);
                processes::refresh(app, selected, false);
            }
            return 0;
        }
        SNAPSHOT_READY => {
            app.update();
            return 0;
        }
        page_data::READY => {
            if let Some(page) = Page::from_index(wparam) {
                app.refresh_page_data(page);
            }
            return 0;
        }
        icons::READY => {
            app.icons.borrow_mut().drain();
            if let Some(c) = app.controls.get() {
                unsafe {
                    InvalidateRect(c.list, null(), 0);
                    InvalidateRect(c.table, null(), 0);
                }
            }
            return 0;
        }
        ACTION_DONE => {
            app.action_done();
            return 0;
        }
        actions::elevation::RETURNED => {
            actions::elevation::restore_after_authorization(window, lparam as HWND, wparam as u32);
            return 0;
        }
        actions::replacement::ACTIVATE => {
            app.tray.shown();
            actions::replacement::activate_window(window);
            return 1;
        }
        tray::CALLBACK => {
            app.tray.notify(app, lparam as u32);
            return 0;
        }
        message if message == app.tray.taskbar_created => {
            app.tray.recreate(window);
            return 0;
        }
        WM_DESTROY => {
            app.page_data.borrow_mut().take();
            app.cancel_kernel_dump();
            app.icons.borrow_mut().stop();
            app.tray.delete(window);
            if let Some(sampler) = app.sampler.get() {
                sampler.stop();
            }
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        WM_NCDESTROY => {
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn send(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { SendMessageW(window, message, wparam, lparam) }
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn place(window: HWND, x: i32, y: i32, width: i32, height: i32) {
    unsafe { MoveWindow(window, x, y, width.max(1), height.max(1), 1) };
}

fn show(window: HWND, visible: bool) {
    let shown = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32 & WS_VISIBLE != 0;
    if shown != visible {
        unsafe { ShowWindow(window, if visible { SW_SHOWNA } else { SW_HIDE }) };
    }
}

fn delete_fonts(fonts: [HFONT; 6]) {
    for font in fonts.into_iter().filter(|font| !font.is_null()) {
        unsafe { DeleteObject(font) };
    }
}

fn create_font(height: i32, weight: i32, dpi: u32) -> HFONT {
    unsafe {
        CreateFontW(
            -scale(height, dpi),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            w!("Segoe UI"),
        )
    }
}

fn checked(value: bool) -> u32 {
    if value { MF_CHECKED } else { MF_UNCHECKED }
}

fn coordinates(value: LPARAM) -> (i32, i32) {
    (i32::from(value as i16), i32::from((value >> 16) as i16))
}

fn choose_history_app(window: HWND, labels: &[&str]) -> Option<usize> {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return None;
    }
    let mut pt = POINT::default();
    let choice = unsafe {
        for (i, label) in labels.iter().enumerate() {
            AppendMenuW(
                menu,
                MF_STRING,
                i + 1,
                wide(&label.replace('&', "&&")).as_ptr(),
            );
        }
        GetCursorPos(&mut pt);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            window,
            null(),
        );
        DestroyMenu(menu);
        choice
    };
    usize::try_from(choice)
        .ok()?
        .checked_sub(1)
        .filter(|&i| i < labels.len())
}
