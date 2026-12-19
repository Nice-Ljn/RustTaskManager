mod data;
mod detail_columns;
mod detail_values;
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
use crate::model::{Process, ProcessId};
use crate::panels::{Page, PanelData, history::Mode, startup};
use crate::sampler::Snapshot;
use crate::win::wide;
use data::{EXTRA_DETAILS, Field, Record, Row, Target, columns};
pub(super) use menu::{GOTO_SERVICES, access_key};

pub(super) use menu::{GOTO_DETAILS, append_options, command, context, primary, primary_label};

const COLUMN_START: u16 = 200;
// The low bits retain the existing Details extra-column preference format.
const DETAIL_BASE: usize = 56;
const _: () = assert!(EXTRA_DETAILS.len() + 6 <= u64::BITS as usize);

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
            let visible = match page {
                Page::Startup => i < 3,
                Page::Users => !matches!(
                    field,
                    Field::Gpu | Field::GpuEngine | Field::Npu | Field::NpuEngine
                ),
                _ => true,
            };
            (bit, field, visible)
        })
        .chain(
            EXTRA_DETAILS
                .iter()
                .copied()
                .enumerate()
                .filter(move |_| page == Page::Details)
                .map(|(i, field)| (if i < DETAIL_BASE { i } else { i + 6 }, field, false)),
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
    pub(super) revealed_process: Option<ProcessId>,
    sort: [Sort; Page::ALL.len()],
    columns: Vec<Field>,
    masks: [u64; Page::ALL.len()],
    expanded: HashSet<u32>,
    expanded_startup: Vec<startup::ItemId>,
    collapsed_startup_matches: Vec<startup::ItemId>,
    startup_query: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            revealed_process: None,
            sort: [Sort::default(); Page::ALL.len()],
            columns: Vec::new(),
            masks: {
                // Description used to be optional. The stored V1 bits retain their meaning.
                let mut masks = [0; Page::ALL.len()];
                let bit = EXTRA_DETAILS
                    .iter()
                    .position(|f| *f == Field::Description)
                    .unwrap();
                masks[Page::Details as usize] = 1 << bit;
                masks
            },
            expanded: HashSet::new(),
            expanded_startup: Vec::new(),
            collapsed_startup_matches: Vec::new(),
            startup_query: String::new(),
        }
    }
}

impl View {
    pub(super) fn load_columns(&mut self) {
        for page in Page::ALL {
            if !columns(page).is_empty() {
                if let Some(mask) = crate::panels::preferences::load_columns(page) {
                    self.masks[page as usize] = mask;
                }
                let saved = crate::panels::preferences::read_view(&format!("Sort{}V1", page as u8));
                if let [id, desc] = saved.as_slice()
                    && let Some(field) = columns(page)
                        .iter()
                        .copied()
                        .chain(column_options(page).map(|(_, f, _)| f))
                        .find(|f| *f as u8 == *id)
                {
                    self.sort[page as usize] = Sort {
                        field,
                        descending: *desc == 1,
                    };
                }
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
        if page == Page::Details {
            self.columns.sort_by_key(|f| f.details_order());
        }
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

pub(super) fn set_page(app: &App, page: Page, detail: Option<ProcessId>) {
    let list = app.controls.get().unwrap().table;
    processes::set_row_height(list, app.dpi(), matches!(page, Page::Users | Page::Startup));
    {
        let mut state = app.state.borrow_mut();
        state.tables.rows.clear();
        state.tables.revealed_process = detail;
        state.tables.configure(page);
    }
    clear_selection(list);
    send(list, LVM_SETITEMCOUNT, 0, 0);
    setup_columns(app);
    refresh(app, None, false);
    if let Some(id) = detail {
        let index = {
            let state = app.state.borrow();
            state.tables.rows.iter().position(|row| {
                matches!(row.record(page, &state.snapshot), Some(Record::Process(p, _)) if p.id == id)
            })
        };
        if let Some(index) = index {
            processes::select(list, index, true);
        }
    }
}

fn setup_columns(app: &App) {
    let list = app.controls.get().unwrap().table;
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    while send(header, HDM_GETITEMCOUNT, 0, 0) > 0 {
        if send(list, LVM_DELETECOLUMN, 0, 0) == 0 {
            break;
        }
    }
    let page = app.state.borrow().page;
    let fields = app.state.borrow().tables.columns.clone();
    for (index, field) in fields.into_iter().enumerate() {
        let mut title = wide(field.title(page));
        let item = LVCOLUMNW {
            mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
            fmt: if field.numeric() {
                LVCFMT_RIGHT
            } else {
                LVCFMT_LEFT
            },
            cx: scale(field.width(page), app.dpi()),
            pszText: title.as_mut_ptr(),
            iSubItem: index as i32,
            ..Default::default()
        };
        send(list, LVM_INSERTCOLUMNW, index, &item as *const _ as LPARAM);
    }
    let state = app.state.borrow();
    app.grids.borrow_mut()[1].apply(
        list,
        state.page,
        state.tables.columns.iter().map(|f| *f as u8),
        app.dpi(),
    );
    drop(state);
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
            .target(&state.snapshot),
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
            || matches!(record, Record::Process(p, _) if page == Page::Details && Some(p.id) == view.revealed_process)
            || matches!(record, Record::User(user) if snapshot.processes.iter().any(
                |process| process.session == Some(user.id) && matches(Record::Process(process, true))
            ))
            || matches!(record, Record::Startup(entry, _) if entry.children.iter().any(
                |child| matches(Record::StartupProcess(entry, child, snapshot))
            ))
        {
            view.rows.push(row);
        }
    }
    view.rows.sort_unstable_by(compare);
    if let PanelData::Startup(entries) = &snapshot.panel
        && page == Page::Startup
    {
        view.expanded_startup
            .retain(|id| entries.iter().any(|entry| entry.id() == *id));
        if view.startup_query != query {
            view.startup_query.clear();
            view.startup_query.push_str(query);
            view.collapsed_startup_matches.clear();
        }
        if query.is_empty() && view.expanded_startup.is_empty() {
            return;
        }
        let roots = view.rows.clone();
        view.rows.clear();
        for row in roots {
            view.rows.push(row);
            let Row::Item(parent) = row else { continue };
            let entry = &entries[parent];
            if entry.children.is_empty() {
                continue;
            }
            let parent_matches = matches(row.record(page, snapshot).unwrap());
            let id = entry.id();
            if !view.expanded_startup.contains(&id)
                && (parent_matches || view.collapsed_startup_matches.contains(&id))
            {
                continue;
            }
            let start = view.rows.len();
            view.rows.extend(
                entry
                    .children
                    .iter()
                    .enumerate()
                    .filter_map(|(index, child)| {
                        (parent_matches || matches(Record::StartupProcess(entry, child, snapshot)))
                            .then_some(Row::StartupProcess(parent, index))
                    }),
            );
            view.rows[start..].sort_unstable_by(compare);
        }
    }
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
                let _ = crate::panels::preferences::write_view(
                    &format!("Sort{page}V1"),
                    &[field as u8, sort.descending as u8],
                );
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
                (Page::Users | Page::Startup, VK_RETURN) => expand(app, None),
                (Page::Users | Page::Startup, VK_LEFT) => expand(app, Some(false)),
                (Page::Users | Page::Startup, VK_RIGHT) => expand(app, Some(true)),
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
                && matches!(app.state.borrow().page, Page::Users | Page::Startup)
                && !on_expander(app, item)
            {
                expand(app, None);
            }
        }
        NM_CLICK => {
            let item = unsafe { &*(data as *const NMITEMACTIVATE) };
            if item.iItem >= 0
                && matches!(app.state.borrow().page, Page::Users | Page::Startup)
                && on_expander(app, item)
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
                                if process.isolation
                                    == Some(crate::model::Isolation::AgenticAppContainer)
                                    && let Some(column) = state
                                        .tables
                                        .columns
                                        .iter()
                                        .position(|f| *f == Field::Isolation)
                                {
                                    super::icons::status::isolation(app, item, column);
                                }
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
                                if !row.children.is_empty() {
                                    super::icons::expander(
                                        app,
                                        item,
                                        startup_children_visible(
                                            &state.tables,
                                            item.nmcd.dwItemSpec,
                                        ),
                                    );
                                }
                            }
                            Record::StartupProcess(_, child, _) => {
                                let source = child
                                    .image
                                    .path
                                    .as_ref()
                                    .map_or(Source::DefaultApplication, |p| {
                                        Source::File(p.to_string_lossy().as_ref().into())
                                    });
                                icons.draw_resource(app, source, item);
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
        (Record::Startup(entry, _), Field::Name) if !entry.children.is_empty() => {
            let _ = write!(buffer, "{} ({})", entry.name, entry.children.len());
        }
        (Record::StartupProcess(_, child, _), Field::Name) => {
            let _ = write!(buffer, "     {}", child.image.name);
        }
        (Record::Process(process, true), Field::Name) => {
            let _ = write!(buffer, "     {}", process.name);
        }
        _ if state.page == Page::Details => {
            let _ = detail_values::write(&mut buffer, field, record.value(field));
        }
        _ => {
            let _ = write!(buffer, "{}", record.value(field));
        }
    }
}

fn on_expander(app: &App, item: &NMITEMACTIVATE) -> bool {
    if item.iSubItem != 0 {
        return false;
    }
    let mut rect = RECT {
        left: LVIR_ICON as i32,
        ..Default::default()
    };
    send(
        item.hdr.hwndFrom,
        LVM_GETITEMRECT,
        item.iItem as usize,
        &mut rect as *mut _ as LPARAM,
    ) != 0
        && (rect.left..rect.left + scale(22, app.dpi())).contains(&item.ptAction.x)
}

fn startup_children_visible(view: &View, row: usize) -> bool {
    matches!(view.rows.get(row + 1), Some(Row::StartupProcess(..)))
}

fn expand(app: &App, expanded: Option<bool>) {
    let Some(selected) = selection(app) else {
        return;
    };
    let list = app.controls.get().unwrap().table;
    let Some(index) = processes::selected_index(list) else {
        return;
    };
    let mut state = app.state.borrow_mut();
    let view = &mut state.tables;
    match &selected {
        Target::User(user) => {
            if expanded.unwrap_or(!view.expanded.contains(&user.id)) {
                view.expanded.insert(user.id);
            } else {
                view.expanded.remove(&user.id);
            }
        }
        Target::Startup(entry) if !entry.children.is_empty() => {
            let id = entry.id();
            let open = expanded.unwrap_or(!startup_children_visible(view, index));
            view.expanded_startup.retain(|key| *key != id);
            view.collapsed_startup_matches.retain(|key| *key != id);
            if open {
                view.expanded_startup.push(id);
            } else if !view.startup_query.is_empty() {
                view.collapsed_startup_matches.push(id);
            }
        }
        Target::StartupProcess(..) if expanded == Some(false) => {
            let parent = view.rows[..index]
                .iter()
                .rposition(|r| matches!(r, Row::Item(_)));
            drop(state);
            if let Some(parent) = parent {
                processes::select(list, parent, true);
            }
            return;
        }
        _ => return,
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
    apply_column_changes(app, page, 1u64 << index);
    true
}

fn apply_column_changes(app: &App, page: Page, changed: u64) {
    if changed == 0 {
        return;
    }
    let selected = selection(app);
    app.grids.borrow_mut()[1].save(app.dpi());
    let mut state = app.state.borrow_mut();
    let view = &mut state.tables;
    view.masks[page as usize] ^= changed;
    let mask = view.masks[page as usize];
    let previous_sort = view.sort[page as usize].field;
    view.configure(page);
    let sort = view.sort[page as usize];
    if sort.field != previous_sort {
        let _ = crate::panels::preferences::write_view(
            &format!("Sort{}V1", page as u8),
            &[sort.field as u8, sort.descending as u8],
        );
    }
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
}

pub(super) fn choose_columns(app: &App, x: i32, y: i32) {
    let state = app.state.borrow();
    if state.page == Page::Details {
        let mask = state.tables.masks[Page::Details as usize];
        drop(state);
        match detail_columns::choose(app, mask) {
            Ok(Some(updated)) => apply_column_changes(app, Page::Details, mask ^ updated),
            Ok(None) => {}
            Err(error) => crate::win::message(app.window.get(), &error.to_string(), true),
        }
        return;
    }
    let entries: Vec<_> = column_options(state.page)
        .map(|(index, field, _)| {
            (
                COLUMN_START + index as u16,
                field.title(state.page),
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
            if history.loading_usage {
                return crate::local_format!(
                    "{} 个已安装应用 · 正在读取 Windows 使用量…",
                    "{} 個已安裝應用程式 · 正在讀取 Windows 使用量…",
                    "{} installed apps · Reading Windows usage…",
                    state.tables.rows.len()
                );
            }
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

pub(crate) fn local_date(seconds: u64) -> String {
    let ticks = seconds
        .saturating_add(11_644_473_600)
        .saturating_mul(10_000_000);
    local_filetime(ticks).unwrap_or_else(|| crate::i18n::text("首次采集").into())
}

pub(crate) fn local_filetime(ticks: u64) -> Option<String> {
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
                field.title(state.page),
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
