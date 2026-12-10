mod data;
mod menu;

use std::collections::HashSet;
use std::fmt::Write;
use std::ptr::null;
use std::slice;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_LEFT, VK_RETURN, VK_RIGHT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{App, END, app, processes, scale, send, style};
use crate::model::Process;
use crate::panels::{Page, PanelData, history::Mode};
use crate::sampler::Snapshot;
use crate::win::wide;
use data::{EXTRA_DETAILS, Field, Record, Row, Target, columns};
pub(super) use menu::{GOTO_SERVICES, access_key};

pub(super) use menu::{GOTO_DETAILS, append_options, command, context, primary, primary_label};

const COLUMN_START: u16 = 200;
// The low bits retain the existing Details extra-column preference format.
const DETAIL_BASE: usize = 56;
const _: () = assert!(EXTRA_DETAILS.len() <= DETAIL_BASE);

fn column_options(page: Page) -> impl Iterator<Item = (usize, Field, bool)> {
    columns(page)
        .iter()
        .copied()
        .skip(1)
        .enumerate()
        .map(move |(i, field)| {
            let bit = match (page, field) {
                (Page::Details, _) => DETAIL_BASE + i,
                // Keep saved column choices when presenting disk before CPU.
                (Page::Startup, Field::StartupCpu) => 3,
                (Page::Startup, Field::StartupDisk) => 4,
                _ => i,
            };
            (bit, field, page != Page::Startup || i < 3)
        })
        .chain(
            EXTRA_DETAILS
                .iter()
                .copied()
                .enumerate()
                .filter(move |_| page == Page::Details)
                .map(|(i, field)| (i, field, false)),
        )
}

#[derive(Clone, Copy)]
struct Sort {
    field: Field,
    descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            field: Field::Name,
            descending: false,
        }
    }
}

pub(super) struct View {
    rows: Vec<Row>,
    sort: [Sort; Page::ALL.len()],
    columns: Vec<Field>,
    masks: [u64; Page::ALL.len()],
    expanded: HashSet<u32>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            sort: [Sort::default(); Page::ALL.len()],
            columns: Vec::new(),
            masks: [0; Page::ALL.len()],
            expanded: HashSet::new(),
        }
    }
}

impl View {
    pub(super) fn load_columns(&mut self) {
        for page in Page::ALL {
            if !columns(page).is_empty() {
                self.masks[page as usize] = crate::panels::preferences::load_columns(page);
            }
        }
    }

    fn configure(&mut self, page: Page) {
        let mask = self.masks[page as usize];
        self.columns.clear();
        self.columns.extend(columns(page).first().copied());
        self.columns.extend(
            column_options(page).filter_map(|(i, field, default)| {
                (default ^ (mask & (1 << i) != 0)).then_some(field)
            }),
        );
        if !self.columns.contains(&self.sort[page as usize].field) {
            self.sort[page as usize] = Sort::default();
        }
    }
}

pub(super) fn initialize(list: HWND) {
    let style = LVS_EX_FULLROWSELECT | LVS_EX_LABELTIP | LVS_EX_HEADERDRAGDROP;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, style as LPARAM);
    send(list, LVM_SETUNICODEFORMAT, 1, 0);
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    if !header.is_null() {
        unsafe { SetWindowSubclass(list, Some(table_proc), 0, header as usize) };
    }
}

pub(super) fn set_page(app: &App, page: Page) {
    let list = app.controls.get().unwrap().table;
    processes::set_row_height(list, app.dpi(), page == Page::Users);
    {
        let mut state = app.state.borrow_mut();
        state.tables.rows.clear();
        state.tables.configure(page);
    }
    clear_selection(list);
    send(list, LVM_SETITEMCOUNT, 0, 0);
    setup_columns(app);
    refresh(app, None, false);
}

fn setup_columns(app: &App) {
    let list = app.controls.get().unwrap().table;
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    while send(header, HDM_GETITEMCOUNT, 0, 0) > 0 {
        if send(list, LVM_DELETECOLUMN, 0, 0) == 0 {
            break;
        }
    }
    let fields = app.state.borrow().tables.columns.clone();
    for (index, field) in fields.into_iter().enumerate() {
        let mut title = wide(field.title());
        let item = LVCOLUMNW {
            mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
            fmt: if field.numeric() {
                LVCFMT_RIGHT
            } else {
                LVCFMT_LEFT
            },
            cx: scale(field.width(), app.dpi()),
            pszText: title.as_mut_ptr(),
            iSubItem: index as i32,
            ..Default::default()
        };
        send(list, LVM_INSERTCOLUMNW, index, &item as *const _ as LPARAM);
    }
    sort_arrow(app);
}

pub(super) fn resize_columns(list: HWND, previous_dpi: u32, dpi: u32) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    for index in 0..send(header, HDM_GETITEMCOUNT, 0, 0).max(0) as usize {
        let width = send(list, LVM_GETCOLUMNWIDTH, index, 0);
        send(
            list,
            LVM_SETCOLUMNWIDTH,
            index,
            width * dpi as isize / previous_dpi as isize,
        );
    }
}

fn sort_arrow(app: &App) {
    let state = app.state.borrow();
    let sort = state.tables.sort[state.page as usize];
    let sorted = state
        .tables
        .columns
        .iter()
        .position(|&field| field == sort.field);
    drop(state);
    let list = app.controls.get().unwrap().table;
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    for index in 0..send(header, HDM_GETITEMCOUNT, 0, 0).max(0) as usize {
        let mut item = HDITEMW {
            mask: HDI_FORMAT,
            ..Default::default()
        };
        send(header, HDM_GETITEMW, index, &mut item as *mut _ as LPARAM);
        item.fmt &= !(HDF_SORTDOWN | HDF_SORTUP);
        if sorted == Some(index) {
            item.fmt |= if sort.descending {
                HDF_SORTDOWN
            } else {
                HDF_SORTUP
            };
        }
        send(header, HDM_SETITEMW, index, &item as *const _ as LPARAM);
    }
    unsafe { InvalidateRect(header, null(), 0) };
}

pub(super) fn selected_process(app: &App) -> Option<Process> {
    match selection(app)? {
        Target::Process(process) => Some(*process),
        _ => None,
    }
}

pub(super) fn selection(app: &App) -> Option<Target> {
    let list = app.controls.get()?.table;
    let row = processes::selected_index(list)?;
    let state = app.state.try_borrow().ok()?;
    Some(
        state
            .tables
            .rows
            .get(row)?
            .record(state.page, &state.snapshot)?
            .target(),
    )
}

pub(super) fn refresh(app: &App, selected: Option<&Target>, reveal: bool) {
    let Some(c) = app.controls.get() else { return };
    let list = c.table;
    let (count, row) = {
        let mut state = app.state.borrow_mut();
        let state = &mut *state;
        rebuild(
            &mut state.tables,
            state.page,
            &state.snapshot,
            state.preferences.history_all_processes,
            state.search.trim(),
        );
        let view = &state.tables;
        let row = selected.and_then(|selected| {
            view.rows.iter().position(|row| {
                row.record(state.page, &state.snapshot)
                    .is_some_and(|record| selected.matches(record))
            })
        });
        (view.rows.len(), row)
    };
    let current = processes::selected_index(list);
    if current != row {
        clear_selection(list);
    }
    send(
        list,
        LVM_SETITEMCOUNT,
        count,
        (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as LPARAM,
    );
    if let Some(row) = row
        && (current != Some(row) || reveal)
    {
        processes::select(list, row, reveal);
    }
    unsafe { InvalidateRect(list, null(), 0) };
    app.button_state();
}

pub(super) fn reveal_process(app: &App, process: Process) {
    refresh(app, Some(&Target::Process(Box::new(process))), true);
}

fn clear_selection(list: HWND) {
    if let Some(index) = processes::selected_index(list) {
        let item = LVITEMW {
            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
            ..Default::default()
        };
        send(list, LVM_SETITEMSTATE, index, &item as *const _ as LPARAM);
    }
}

fn rebuild(
    view: &mut View,
    page: Page,
    snapshot: &Snapshot,
    history_all_processes: bool,
    query: &str,
) {
    let pid = query.parse().ok();
    let sort = view.sort[page as usize];
    let count = match &snapshot.panel {
        _ if page == Page::Details => snapshot.processes.len(),
        PanelData::History(summary) if page == Page::History => summary.entries.len(),
        PanelData::Startup(entries) if page == Page::Startup => entries.len(),
        PanelData::Users(users) if page == Page::Users => users.len(),
        PanelData::Services(services) if page == Page::Services => services.len(),
        _ => 0,
    };
    let matches = |record: Record<'_>| record.matches(query, pid);
    let compare = |left: &Row, right: &Row| {
        let left = left.record(page, snapshot).unwrap();
        let right = right.record(page, snapshot).unwrap();
        left.value(sort.field)
            .order(right.value(sort.field), sort.descending)
            .then_with(|| data::text_order(left.name(), right.name()))
            .then_with(|| left.ordinal().cmp(&right.ordinal()))
    };
    view.rows.clear();
    for row in (0..count).map(Row::Item) {
        let record = row.record(page, snapshot).unwrap();
        if !history_all_processes
            && matches!(record, Record::History(entry, Mode::System) if !entry.visible_without_desktop_processes())
        {
            continue;
        }
        if matches(record)
            || matches!(record, Record::User(user) if snapshot.processes.iter().any(
                |process| process.session == Some(user.id) && matches(Record::Process(process, true))
            ))
        {
            view.rows.push(row);
        }
    }
    view.rows.sort_unstable_by(compare);
    if let PanelData::Users(users) = &snapshot.panel
        && page == Page::Users
    {
        view.expanded
            .retain(|id| users.iter().any(|user| user.id == *id));
        let mut index = 0;
        while index < view.rows.len() {
            let Some(Record::User(user)) = view.rows[index].record(page, snapshot) else {
                break;
            };
            let expanded = view.expanded.contains(&user.id);
            if expanded || !matches(Record::User(user)) {
                let end = view.rows.len();
                view.rows
                    .extend(
                        snapshot
                            .processes
                            .iter()
                            .enumerate()
                            .filter_map(|(row, process)| {
                                (process.session == Some(user.id)
                                    && (matches(Record::User(user))
                                        || matches(Record::Process(process, true))))
                                .then_some(Row::UserProcess(row))
                            }),
                    );
                view.rows[end..].sort_unstable_by(compare);
                let children = view.rows.len() - end;
                index += 1;
                view.rows[index..].rotate_right(children);
                index += children;
            } else {
                index += 1;
            }
        }
    }
}

pub(super) fn notify(app: &App, code: u32, data: LPARAM) -> LRESULT {
    match code {
        LVN_GETDISPINFOW => display(app, &mut unsafe { &mut *(data as *mut NMLVDISPINFOW) }.item),
        LVN_COLUMNCLICK => {
            let index = unsafe { &*(data as *const NMLISTVIEW) }.iSubItem as usize;
            let selected = selection(app);
            let mut state = app.state.borrow_mut();
            if let Some(&field) = state.tables.columns.get(index) {
                let page = state.page as usize;
                let sort = &mut state.tables.sort[page];
                sort.descending = if sort.field == field {
                    !sort.descending
                } else {
                    field.numeric() && field != Field::Pid
                };
                sort.field = field;
                drop(state);
                sort_arrow(app);
                refresh(app, selected.as_ref(), true);
            }
        }
        LVN_ITEMCHANGED | LVN_ODSTATECHANGED => app.button_state(),
        LVN_KEYDOWN => {
            let key = unsafe { &*(data as *const NMLVKEYDOWN) }.wVKey;
            let page = app.state.borrow().page;
            match (page, key) {
                (Page::History, VK_RETURN) => menu::switch_history(app),
                (Page::Users, VK_RETURN) => expand(app, None),
                (Page::Users, VK_LEFT) => expand(app, Some(false)),
                (Page::Users, VK_RIGHT) => expand(app, Some(true)),
                (Page::Details, VK_DELETE) => app.command(END, 0),
                _ => {}
            }
        }
        NM_DBLCLK => {
            let item = unsafe { &*(data as *const NMITEMACTIVATE) };
            if item.iItem >= 0 && app.state.borrow().page == Page::History {
                menu::switch_history(app);
            }
            if item.iItem >= 0
                && (item.iSubItem != 0 || item.ptAction.x >= scale(52, app.dpi()))
                && app.state.borrow().page == Page::Users
            {
                expand(app, None);
            }
        }
        NM_CLICK => {
            let item = unsafe { &*(data as *const NMITEMACTIVATE) };
            if item.iItem >= 0
                && item.iSubItem == 0
                && item.ptAction.x < scale(52, app.dpi())
                && app.state.borrow().page == Page::Users
            {
                expand(app, None);
            }
        }
        NM_CUSTOMDRAW => {
            let item = unsafe { &mut *(data as *mut NMLVCUSTOMDRAW) };
            match item.nmcd.dwDrawStage {
                CDDS_PREPAINT => return CDRF_NOTIFYITEMDRAW as LRESULT,
                CDDS_ITEMPREPAINT => {
                    super::icons::clear_slot(app, item);
                    let palette = app.palette.get();
                    if item.nmcd.uItemState & CDIS_SELECTED == 0
                        && let Ok(state) = app.state.try_borrow()
                        && state.page == Page::Users
                        && matches!(
                            state.tables.rows.get(item.nmcd.dwItemSpec),
                            Some(Row::Item(_))
                        )
                    {
                        item.clrText = palette.text;
                        item.clrTextBk = palette.table_header;
                        let font = app.strong_font.get();
                        if !font.is_null() {
                            unsafe { SelectObject(item.nmcd.hdc, font) };
                            return (CDRF_NEWFONT | CDRF_NOTIFYPOSTPAINT) as LRESULT;
                        }
                    }
                    return CDRF_NOTIFYPOSTPAINT as LRESULT;
                }
                CDDS_ITEMPOSTPAINT => {
                    if let Ok(state) = app.state.try_borrow()
                        && let Some(record) = state
                            .tables
                            .rows
                            .get(item.nmcd.dwItemSpec)
                            .and_then(|row| row.record(state.page, &state.snapshot))
                        && let Ok(mut icons) = app.icons.try_borrow_mut()
                    {
                        use super::icons::Source;
                        match record {
                            Record::Process(process, child) => {
                                icons.draw(app, process, item, child);
                                if let Some(column) = state
                                    .tables
                                    .columns
                                    .iter()
                                    .position(|field| *field == Field::Status)
                                {
                                    super::icons::status::draw(app, process, item, column);
                                }
                            }
                            Record::History(row, _) => {
                                icons.draw_resource(app, Source::Identity(row.key.clone()), item)
                            }
                            Record::Startup(row, _) => {
                                let fallback = row.path.as_ref().map(|path| {
                                    std::sync::Arc::from(path.to_string_lossy().as_ref())
                                });
                                let source = if let Some((family, task)) = row.package_task() {
                                    Some(Source::Startup {
                                        family: family.into(),
                                        task: task.into(),
                                        fallback,
                                    })
                                } else {
                                    fallback.map(Source::File)
                                };
                                icons.draw_resource(
                                    app,
                                    source.unwrap_or(Source::DefaultApplication),
                                    item,
                                );
                            }
                            Record::User(row) => {
                                icons.draw_resource(
                                    app,
                                    Source::Account(row.account.clone()),
                                    item,
                                );
                                let expanded = state.tables.expanded.contains(&row.id)
                                    || state
                                        .tables
                                        .rows
                                        .get(item.nmcd.dwItemSpec + 1)
                                        .is_some_and(|r| matches!(r, Row::UserProcess(_)));
                                super::icons::expander(app, item, expanded);
                            }
                            Record::Service(_) => icons.draw_resource(app, Source::Service, item),
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    0
}

fn display(app: &App, item: &mut LVITEMW) {
    if item.mask & LVIF_TEXT == 0 || item.pszText.is_null() || item.cchTextMax <= 0 {
        return;
    }
    let mut buffer = processes::CellText::new(unsafe {
        slice::from_raw_parts_mut(item.pszText, item.cchTextMax as usize)
    });
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let Some(field) = state.tables.columns.get(item.iSubItem as usize).copied() else {
        return;
    };
    let Some(record) = state
        .tables
        .rows
        .get(item.iItem as usize)
        .and_then(|row| row.record(state.page, &state.snapshot))
    else {
        return;
    };
    match (record, field) {
        (Record::User(user), Field::Name) => {
            let _ = write!(buffer, "{} ({})", user.name, user.count);
        }
        (Record::Process(process, true), Field::Name) => {
            let _ = write!(buffer, "     {}", process.name);
        }
        _ => {
            let _ = write!(buffer, "{}", record.value(field));
        }
    }
}

fn expand(app: &App, expanded: Option<bool>) {
    let Some(selected @ Target::User(_)) = selection(app) else {
        return;
    };
    let Target::User(user) = &selected else {
        unreachable!()
    };
    let mut state = app.state.borrow_mut();
    if expanded.unwrap_or(!state.tables.expanded.contains(&user.id)) {
        state.tables.expanded.insert(user.id);
    } else {
        state.tables.expanded.remove(&user.id);
    }
    drop(state);
    refresh(app, Some(&selected), true);
}

pub(super) fn toggle_column(app: &App, command: u16) -> bool {
    if !(COLUMN_START..COLUMN_START + 64).contains(&command) {
        return false;
    }
    let page = app.state.borrow().page;
    let index = (command - COLUMN_START) as usize;
    if !column_options(page).any(|(i, _, _)| i == index) {
        return false;
    }
    let selected = selection(app);
    let mut state = app.state.borrow_mut();
    let view = &mut state.tables;
    view.masks[page as usize] ^= 1 << index;
    let mask = view.masks[page as usize];
    view.configure(page);
    drop(state);
    if let Err(error) = crate::panels::preferences::save_columns(page, mask) {
        crate::win::message(
            app.window.get(),
            &crate::local_format!(
                "无法保存列设置：{error}",
                "無法保存列設定：{error}",
                "Could not save column settings: {error}"
            ),
            true,
        );
    }
    setup_columns(app);
    refresh(app, selected.as_ref(), false);
    true
}

pub(super) fn choose_columns(app: &App, x: i32, y: i32) {
    let state = app.state.borrow();
    let entries: Vec<_> = column_options(state.page)
        .map(|(index, field, _)| {
            (
                COLUMN_START + index as u16,
                field.title(),
                super::checked(state.tables.columns.contains(&field)),
            )
        })
        .collect();
    drop(state);
    app.menu(&entries, x, y, TPM_LEFTALIGN);
}

pub(super) fn status(app: &App) -> String {
    let state = app.state.borrow();
    let panel = &state.snapshot.panel;
    if let PanelData::Unavailable(page, code) = panel
        && *page == state.page
    {
        return crate::local_format!(
            "无法读取{}（Windows 错误 {code}）",
            "無法讀取{}（Windows 錯誤 {code}）",
            "Could not read {} (Windows error {code})",
            page.title()
        );
    }
    if state.page != Page::Details && !panel.matches(state.page) {
        return crate::local_format!(
            "正在读取{}…",
            "正在讀取{}…",
            "Reading {}…",
            state.page.title()
        );
    }
    match (state.page, panel) {
        (Page::History, PanelData::History(history)) => {
            let scope = if state.preferences.all_history {
                if history.mode == Mode::System {
                    crate::i18n::text("所有用户")
                } else {
                    crate::i18n::text("所有可读取进程")
                }
            } else if history.mode != Mode::System {
                crate::i18n::text("当前用户会话")
            } else {
                crate::i18n::text("当前用户")
            };
            let mode = match history.mode {
                Mode::Saved => crate::i18n::text("本地采集"),
                Mode::Temporary => crate::i18n::text("仅本次运行"),
                Mode::ReadOnly => crate::i18n::text("另一实例正在记录"),
                Mode::System => crate::i18n::text("Windows 系统历史"),
            };
            let mut text = if history.since == 0 && history.error.is_some() {
                format!("{scope}   ·   {mode}")
            } else {
                crate::local_format!(
                    "自 {}   ·   {scope}   ·   {mode}",
                    "自 {}   ·   {scope}   ·   {mode}",
                    "Since {}   ·   {scope}   ·   {mode}",
                    local_date(history.since)
                )
            };
            if let Some(error) = history.error {
                let _ = crate::local_write!(
                    text,
                    "   ·   历史读取失败（{error}）{}",
                    "   ·   歷史讀取失敗（{error}）{}",
                    "   ·   Could not read history ({error}){}",
                    if error == 5 {
                        crate::i18n::text("，请以管理员身份运行或选择当前用户")
                    } else {
                        ""
                    }
                );
            } else if history.full {
                text.push_str(crate::i18n::text("   ·   已达记录上限"));
            }
            text
        }
        (Page::Startup, PanelData::Startup(entries)) => {
            let mut text = crate::local_format!(
                "{} 个启动项",
                "{} 個啟動項",
                "{} startup apps",
                entries.len()
            );
            if let Some(message) = app.diagnostic_failure.borrow().as_ref() {
                let _ = write!(text, " · {message}");
            } else if let Some(code) = entries.iter().find_map(|e| e.impact_error) {
                let _ = crate::local_write!(
                    text,
                    " · 启动诊断不可读取（{code}）{}",
                    " · 啟動診斷不可讀取（{code}）{}",
                    " · Startup diagnostics unavailable ({code}){}",
                    if code == 5 && !app.elevated {
                        crate::i18n::text("，可从更多选项授权读取启动诊断")
                    } else {
                        ""
                    }
                );
            } else if entries.iter().all(|e| e.impact.is_none()) {
                text.push_str(crate::i18n::text(
                    " · 最近一次 Windows 启动诊断没有可显示的逐项测量",
                ));
            } else {
                text.push_str(crate::i18n::text(
                    " · 启动影响来自最近一次 Windows 启动诊断",
                ));
            }
            if let Some(ms) = state.snapshot.firmware_post_ms {
                let _ = crate::local_write!(
                    text,
                    "   ·   上次 BIOS 所用时间 {:.1} 秒",
                    "   ·   上次 BIOS 所用時間 {:.1} 秒",
                    "   ·   Last BIOS time: {:.1} seconds",
                    f64::from(ms) / 1000.0
                );
            }
            text
        }
        (Page::Users, PanelData::Users(users)) => crate::local_format!(
            "{} 个用户会话",
            "{} 個使用者會話",
            "{} user sessions",
            users.len()
        ),
        (Page::Details, _) => crate::local_format!(
            "{} 个进程",
            "{} 個處理程序",
            "{} processes",
            state.snapshot.processes.len()
        ),
        (Page::Services, PanelData::Services(services)) => {
            crate::local_format!("{} 个服务", "{} 個服務", "{} services", services.len())
        }
        _ => String::new(),
    }
}

fn local_date(seconds: u64) -> String {
    let ticks = seconds
        .saturating_add(11_644_473_600)
        .saturating_mul(10_000_000);
    local_filetime(ticks).unwrap_or_else(|| crate::i18n::text("首次采集").into())
}

fn local_filetime(ticks: u64) -> Option<String> {
    let utc = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut date = SYSTEMTIME::default();
    if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0
        && unsafe { FileTimeToSystemTime(&local, &mut date) } != 0
    {
        Some(format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            date.wYear, date.wMonth, date.wDay, date.wHour, date.wMinute
        ))
    } else {
        None
    }
}

unsafe extern "system" fn table_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    header: usize,
) -> LRESULT {
    unsafe {
        if message == WM_CONTEXTMENU
            && wparam == header
            && let Some(app) = app(GetParent(window))
        {
            let (x, y) = super::coordinates(lparam);
            let mut bounds = RECT::default();
            GetWindowRect(header as HWND, &mut bounds);
            let (x, y) = if (x, y) == (-1, -1) {
                (bounds.left + 8, bounds.bottom)
            } else {
                (x, y)
            };
            choose_columns(app, x, y);
            return 0;
        }
        if message == WM_NOTIFY && lparam != 0 {
            let notice = &*(lparam as *const NMHDR);
            if notice.hwndFrom as usize == header
                && notice.code == NM_RCLICK
                && let Some(app) = app(GetParent(window))
            {
                let mut point = POINT::default();
                if GetCursorPos(&mut point) != 0 {
                    choose_columns(app, point.x, point.y);
                }
                return 1;
            }
            if notice.hwndFrom as usize == header
                && notice.code == NM_CUSTOMDRAW
                && let Some(app) = app(GetParent(window))
            {
                return draw_header(app, &*(lparam as *const NMCUSTOMDRAW));
            }
        }
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(table_proc), subclass);
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

fn draw_header(app: &App, item: &NMCUSTOMDRAW) -> LRESULT {
    let dc = item.hdc;
    let palette = app.palette.get();
    match item.dwDrawStage {
        CDDS_PREPAINT => {
            let mut bounds = RECT::default();
            unsafe { GetClientRect(item.hdr.hwndFrom, &mut bounds) };
            style::fill(dc, bounds, palette.table_header);
            CDRF_NOTIFYITEMDRAW as LRESULT
        }
        CDDS_ITEMPREPAINT => {
            let Ok(state) = app.state.try_borrow() else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let Some(field) = state.tables.columns.get(item.dwItemSpec).copied() else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let sort = state.tables.sort[state.page as usize];
            let active = field == sort.field || item.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
            let background = if active {
                palette.selection
            } else {
                palette.table_header
            };
            let foreground = if active {
                palette.selection_text
            } else {
                palette.text
            };
            let mut bounds = item.rc;
            style::fill(dc, bounds, background);
            style::fill(
                dc,
                RECT {
                    left: bounds.right - 1,
                    ..bounds
                },
                palette.border,
            );
            style::fill(
                dc,
                RECT {
                    top: bounds.bottom - 1,
                    ..bounds
                },
                palette.border,
            );
            bounds.left += scale(10, app.dpi());
            bounds.right -= scale(10, app.dpi());
            let align = if field.numeric() { DT_RIGHT } else { DT_LEFT };
            if field == sort.field {
                let mut arrow = bounds;
                arrow.left = arrow.right - scale(10, app.dpi());
                style::text(
                    dc,
                    if sort.descending { "▾" } else { "▴" },
                    arrow,
                    app.small_font.get(),
                    foreground,
                    DT_RIGHT,
                );
                bounds.right -= scale(14, app.dpi());
            }
            style::text(
                dc,
                field.title(),
                bounds,
                app.small_font.get(),
                foreground,
                align,
            );
            CDRF_SKIPDEFAULT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/tables.rs"]
mod tests;
