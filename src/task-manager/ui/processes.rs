mod edge;
pub(super) const EDGE_READY: u32 = WM_APP + 17;
mod presentation;
mod window_tabs;

use std::fmt::{self, Write};
use std::ptr::null;
use std::slice;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_LEFT, VK_RETURN, VK_RIGHT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    App, DISK_PERCENT, DUMP, EFFICIENCY, END, LOCATION, NETWORK_PERCENT, NORMS, ONLINE, PROPERTIES,
    SWITCH, checked, scale, send,
};
use crate::model::{Applications, Column, DeviceKind, Process, ProcessId, Row, Sort, percent};
use crate::win::wide;
#[cfg(test)]
pub(super) use presentation::HEADER_HEIGHT;
pub(super) use presentation::set_row_height;

fn network_percent(rate: Option<u64>, capacity_bps: Option<u64>) -> Option<Percent> {
    let bytes = rate?;
    let capacity = capacity_bps.filter(|&bits| bits != 0 && bits != u64::MAX)?;
    // Task Manager keeps nonzero activity visible at one decimal place.
    Some(Percent(if bytes == 0 {
        0.0
    } else {
        (bytes as f64 * 800.0 / capacity as f64).clamp(0.1, 100.0)
    }))
}

#[cfg(test)]
#[path = "../../../tests/task-manager/io-shares.rs"]
mod io_share_tests;

pub(super) struct View {
    pub(super) columns: Vec<Column>,
    rows: Vec<Row>,
    applications: Applications,
    edge: edge::Tracker,
    selected_child: bool,
    selected_subrow: Option<(ProcessId, std::sync::Arc<str>)>,
    sort: Sort,
    pub(super) grouped: bool,
    collapsed: [bool; 3],
    header_usage: [Option<u8>; Column::ALL.len()],
    pub(super) memory_percent: bool,
    pub(super) disk_percent: bool,
    pub(super) network_percent: bool,
}

impl Default for View {
    fn default() -> Self {
        let units = crate::panels::preferences::read_view("ResourceUnitsV1")
            .first()
            .copied()
            .unwrap_or(0);
        let stored = crate::panels::preferences::read_view("Sort0V1");
        let columns = visible_columns(
            crate::panels::preferences::load_columns(crate::panels::Page::Processes).unwrap_or(0),
        );
        let mut sort = Sort::default();
        if let [id, descending] = stored.as_slice()
            && let Some(&column) = columns.iter().find(|c| **c as u8 == *id)
        {
            sort.column = column;
            sort.descending = *descending == 1;
        }
        Self {
            columns,
            rows: Vec::new(),
            applications: Applications::default(),
            edge: Default::default(),
            selected_child: false,
            selected_subrow: None,
            sort,
            grouped: true,
            collapsed: [false; 3],
            header_usage: [None; Column::ALL.len()],
            memory_percent: units & 1 != 0,
            disk_percent: units & 2 != 0,
            network_percent: units & 4 != 0,
        }
    }
}

impl View {
    pub(super) fn save_units(&self) {
        let units = self.memory_percent as u8
            | (self.disk_percent as u8) << 1
            | (self.network_percent as u8) << 2;
        let _ = crate::panels::preferences::write_view("ResourceUnitsV1", &[units]);
    }
}

pub(super) fn leave(app: &App) {
    let mut state = app.state.borrow_mut();
    let view = &mut state.processes;
    view.edge.suspend();
    for &id in &view.applications.expanded {
        view.edge.request(id);
    }
}

pub(super) const CHOOSE_COLUMNS: u16 = 410;
const FIRST_COLUMN: u16 = 420;

fn visible_columns(mask: u64) -> Vec<Column> {
    Column::ALL
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| (i == 0 || ((i < 9) ^ (mask & (1 << i) != 0))).then_some(c))
        .collect()
}

pub(super) fn choose_columns(app: &App, x: i32, y: i32) {
    let entries = {
        let state = app.state.borrow();
        Column::ALL
            .into_iter()
            .enumerate()
            .skip(1)
            .map(|(i, c)| {
                (
                    FIRST_COLUMN + i as u16,
                    c.title(),
                    checked(state.processes.columns.contains(&c)),
                )
            })
            .collect::<Vec<_>>()
    };
    app.menu(&entries, x, y, TPM_LEFTALIGN);
}

pub(super) fn column_command(app: &App, id: u16) -> bool {
    if app.state.borrow().page != crate::panels::Page::Processes {
        return false;
    }
    if id == CHOOSE_COLUMNS {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) };
        choose_columns(app, point.x, point.y);
        return true;
    }
    let Some(i) = id
        .checked_sub(FIRST_COLUMN)
        .map(usize::from)
        .filter(|i| (1..Column::ALL.len()).contains(i))
    else {
        return false;
    };
    let mask = {
        let state = app.state.borrow();
        Column::ALL.iter().enumerate().fold(0u64, |bits, (i, c)| {
            bits | (u64::from((i < 9) ^ state.processes.columns.contains(c)) << i)
        })
    } ^ (1 << i);
    if let Err(error) =
        crate::panels::preferences::save_columns(crate::panels::Page::Processes, mask)
    {
        crate::win::message(
            app.window.get(),
            &crate::local_format!(
                "无法保存列设置：{error}",
                "無法保存列設定：{error}",
                "Could not save column settings: {error}"
            ),
            true,
        );
        return true;
    }
    configure_columns(app, mask);
    true
}

pub(super) fn configure_columns(app: &App, mask: u64) {
    app.grids.borrow_mut()[0].save(app.dpi());
    let columns = visible_columns(mask);
    let sort = {
        let mut state = app.state.borrow_mut();
        if !columns.contains(&state.processes.sort.column) {
            state.processes.sort = Sort::default();
            let sort = state.processes.sort;
            let _ = crate::panels::preferences::write_view(
                "Sort0V1",
                &[sort.column as u8, sort.descending as u8],
            );
        }
        state.processes.columns = columns.clone();
        state.processes.header_usage.fill(None);
        state.processes.sort
    };
    let list = app.controls.get().unwrap().list;
    setup_columns(list, app.dpi(), &columns, sort);
    app.grids.borrow_mut()[0].apply(
        list,
        crate::panels::Page::Processes,
        columns.iter().map(|c| *c as u8),
        app.dpi(),
    );
    update_headers(app);
    refresh(app, selection(app).map(|p| p.id), false);
}

pub(super) fn initialize(app: &App, list: HWND) {
    let state = app.state.borrow();
    let view = &state.processes;
    let style = LVS_EX_FULLROWSELECT | LVS_EX_LABELTIP | LVS_EX_HEADERDRAGDROP;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, style as LPARAM);
    send(list, LVM_SETUNICODEFORMAT, 1, 0);
    presentation::install(list);
    setup_columns(list, app.dpi(), &view.columns, view.sort);
    app.grids.borrow_mut()[0].apply(
        list,
        crate::panels::Page::Processes,
        view.columns.iter().map(|c| *c as u8),
        app.dpi(),
    );
}

fn setup_columns(list: HWND, dpi: u32, columns: &[Column], sort: Sort) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    while send(header, HDM_GETITEMCOUNT, 0, 0) > 0 {
        if send(list, LVM_DELETECOLUMN, 0, 0) == 0 {
            break;
        }
    }
    for (index, &column) in columns.iter().enumerate() {
        let mut title = wide(column.title());
        let format = presentation::column_format(column);
        let item = LVCOLUMNW {
            mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM,
            fmt: format,
            cx: scale(column.width(), dpi),
            pszText: title.as_mut_ptr(),
            iSubItem: index as i32,
            ..Default::default()
        };
        send(
            list,
            LVM_INSERTCOLUMNW,
            index,
            (&item as *const LVCOLUMNW) as LPARAM,
        );
    }
    sort_arrow(list, sort, columns);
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

fn sort_arrow(list: HWND, sort: Sort, columns: &[Column]) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    for (index, &column) in columns.iter().enumerate() {
        let mut item = HDITEMW {
            mask: HDI_FORMAT,
            ..Default::default()
        };
        send(
            header,
            HDM_GETITEMW,
            index,
            (&mut item as *mut HDITEMW) as LPARAM,
        );
        item.fmt &= !(HDF_SORTDOWN | HDF_SORTUP);
        if sort.column == column {
            item.fmt |= if sort.descending {
                HDF_SORTDOWN
            } else {
                HDF_SORTUP
            };
        }
        send(
            header,
            HDM_SETITEMW,
            index,
            (&item as *const HDITEMW) as LPARAM,
        );
    }
}

pub(super) fn selected_index(list: HWND) -> Option<usize> {
    usize::try_from(send(
        list,
        LVM_GETNEXTITEM,
        usize::MAX,
        LVNI_SELECTED as LPARAM,
    ))
    .ok()
}

pub(super) fn selection(app: &App) -> Option<Process> {
    let list = app.controls.get()?.list;
    let index = selected_index(list)?;
    let state = app.state.try_borrow().ok()?;
    match *state.processes.rows.get(index)? {
        Row::Process(index) | Row::Child(index) => state.snapshot.processes.get(index).cloned(),
        Row::Application(index) => Some(state.processes.applications.items[index].summary.clone()),
        Row::Group(..) | Row::Service(..) | Row::BrowserTask(..) => None,
    }
}

pub(super) fn selected_application(app: &App) -> Option<usize> {
    let row = selected_index(app.controls.get()?.list)?;
    match *app.state.borrow().processes.rows.get(row)? {
        Row::Application(index) => Some(index),
        _ => None,
    }
}

pub(super) fn selected_members(app: &App) -> Option<Vec<ProcessId>> {
    let index = selected_application(app)?;
    let state = app.state.borrow();
    Some(
        state.processes.applications.items[index]
            .members
            .iter()
            .map(|&index| state.snapshot.processes[index].id)
            .collect(),
    )
}

pub(super) fn select(list: HWND, row: usize, reveal: bool) {
    let item = LVITEMW {
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        state: LVIS_SELECTED | LVIS_FOCUSED,
        ..Default::default()
    };
    send(
        list,
        LVM_SETITEMSTATE,
        row,
        (&item as *const LVITEMW) as LPARAM,
    );
    if reveal {
        send(list, LVM_ENSUREVISIBLE, row, 0);
    }
}

pub(super) fn refresh(app: &App, selected: Option<ProcessId>, reveal: bool) {
    let Some(controls) = app.controls.get() else {
        return;
    };
    let list = controls.list;
    let previous = selected_index(list);
    let (length, row) = {
        let mut state = app.state.borrow_mut();
        let state = &mut *state;
        let view = &mut state.processes;
        let processes = &state.snapshot.processes;
        let selected_group = previous.and_then(|index| match view.rows.get(index)? {
            Row::Group(group, _) => Some(*group),
            _ => None,
        });
        view.applications.rebuild(
            &mut view.rows,
            processes,
            Sort {
                disk_percent: view.disk_percent,
                ..view.sort
            },
            state.search.trim(),
            view.grouped,
            &view.collapsed,
        );
        if state.page == crate::panels::Page::Processes {
            view.edge
                .refresh(app.window.get(), &view.applications, processes);
            view.edge.shared_rows(&mut view.rows, processes);
        }
        let index = view.rows.iter().position(|row| match *row {
            Row::Process(index) => selected == Some(processes[index].id),
            Row::Child(index) => view.selected_child && selected == Some(processes[index].id),
            Row::Application(index) => {
                !view.selected_child && selected == Some(view.applications.items[index].summary.id)
            }
            Row::Service(host, i) => {
                previous.is_some()
                    && selected.is_none()
                    && view.selected_subrow.as_ref().is_some_and(|(id, name)| {
                        *id == processes[host].id && *name == processes[host].services[i].name
                    })
            }
            Row::BrowserTask(host, task) => {
                previous.is_some()
                    && selected.is_none()
                    && view.selected_subrow.as_ref().is_some_and(|(id, name)| {
                        *id == processes[host].id
                            && view
                                .edge
                                .names(*id)
                                .get(task)
                                .is_some_and(|title| title == name.as_ref())
                    })
            }
            Row::Group(group, _) => selected.is_none() && selected_group == Some(group),
        });
        (view.rows.len(), index)
    };
    send(
        list,
        LVM_SETITEMCOUNT,
        length,
        (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as LPARAM,
    );
    if selected_index(list) != row {
        let clear = LVITEMW {
            stateMask: LVIS_FOCUSED | LVIS_SELECTED,
            ..Default::default()
        };
        send(
            list,
            LVM_SETITEMSTATE,
            usize::MAX,
            (&clear as *const LVITEMW) as LPARAM,
        );
        if let Some(row) = row {
            select(list, row, reveal);
        }
    } else if reveal && let Some(row) = row {
        send(list, LVM_ENSUREVISIBLE, row, 0);
    }
    unsafe { InvalidateRect(list, null(), 0) };
    app.button_state();
}

pub(super) fn update_headers(app: &App) {
    let Some(controls) = app.controls.get() else {
        return;
    };
    let (usage, previous) = {
        let mut state = app.state.borrow_mut();
        let usage = Column::ALL.map(|column| {
            if matches!(column, Column::Disk | Column::Network) {
                return (if column == Column::Disk {
                    state.snapshot.disk_busy
                } else {
                    state.snapshot.network_busy
                })
                .map(|v| v.round().clamp(0.0, 100.0) as u8);
            }
            let kind = match column {
                Column::Cpu => DeviceKind::Cpu,
                Column::Memory => DeviceKind::Memory,
                Column::Gpu => DeviceKind::Gpu,
                Column::Npu => DeviceKind::Npu,
                _ => return None,
            };
            state
                .snapshot
                .devices
                .iter()
                .filter(|device| device.kind == kind)
                .filter_map(|device| device.value)
                .reduce(f64::max)
                .map(|value| value.round().clamp(0.0, 100.0) as u8)
        });
        let previous = std::mem::replace(&mut state.processes.header_usage, usage);
        (usage, previous)
    };
    let columns = app.state.borrow().processes.columns.clone();
    for (index, column) in columns.into_iter().enumerate() {
        if usage[column as usize] == previous[column as usize] {
            continue;
        }
        let name = column.title();
        let title = usage[column as usize]
            .map_or_else(|| name.to_owned(), |value| format!("{name} {value}%"));
        let mut text = wide(&title);
        let item = LVCOLUMNW {
            mask: LVCF_TEXT,
            pszText: text.as_mut_ptr(),
            ..Default::default()
        };
        send(
            controls.list,
            LVM_SETCOLUMNW,
            index,
            (&item as *const LVCOLUMNW) as LPARAM,
        );
    }
}

pub(super) fn notify(app: &App, code: u32, param: LPARAM) -> LRESULT {
    if app.controls.get().is_none() {
        return 0;
    }
    match code {
        LVN_GETDISPINFOW => {
            let info = unsafe { &mut *(param as *mut NMLVDISPINFOW) };
            display(app, &mut info.item);
        }
        NM_CUSTOMDRAW => {
            let info = unsafe { &mut *(param as *mut NMLVCUSTOMDRAW) };
            return presentation::draw_rows(app, info);
        }
        LVN_COLUMNCLICK => {
            let notice = unsafe { &*(param as *const NMLISTVIEW) };
            let clicked = usize::try_from(notice.iSubItem)
                .ok()
                .and_then(|index| app.state.borrow().processes.columns.get(index).copied());
            if let Some(column) = clicked {
                let selected = selection(app).map(|process| process.id);
                let sort = {
                    let mut state = app.state.borrow_mut();
                    state.processes.sort.click(column);
                    state.processes.sort
                };
                let _ = crate::panels::preferences::write_view(
                    "Sort0V1",
                    &[column as u8, sort.descending as u8],
                );
                if let Some(c) = app.controls.get() {
                    sort_arrow(c.list, sort, &app.state.borrow().processes.columns);
                }
                refresh(app, selected, true);
            }
        }
        LVN_ITEMCHANGED | LVN_ODSTATECHANGED => {
            if let Some(index) = selected_index(app.controls.get().unwrap().list)
                && let Ok(mut state) = app.state.try_borrow_mut()
            {
                let row = state.processes.rows.get(index).copied();
                state.processes.selected_child = matches!(row, Some(Row::Child(_)));
                state.processes.selected_subrow = match row {
                    Some(Row::BrowserTask(host, task)) => {
                        state.snapshot.processes.get(host).and_then(|p| {
                            state
                                .processes
                                .edge
                                .names(p.id)
                                .get(task)
                                .map(|title| (p.id, title.as_str().into()))
                        })
                    }
                    Some(Row::Service(host, service)) => state
                        .snapshot
                        .processes
                        .get(host)
                        .and_then(|p| p.services.get(service).map(|s| (p.id, s.name.clone()))),
                    _ => None,
                };
            }
            app.button_state();
        }
        NM_CLICK | NM_DBLCLK => {
            let click = unsafe { &*(param as *const NMITEMACTIVATE) };
            if let Ok(row) = usize::try_from(click.iItem)
                && (code == NM_CLICK) == on_expander(app, row, click.ptAction.x)
            {
                activate(app, row);
            }
        }
        LVN_KEYDOWN => {
            let key = unsafe { &*(param as *const NMLVKEYDOWN) };
            let list = app.controls.get().expect("the list is initialized").list;
            match key.wVKey {
                VK_RETURN => {
                    if let Some(row) = selected_index(list) {
                        activate(app, row);
                    }
                }
                VK_DELETE => app.command(END, 0),
                VK_LEFT | VK_RIGHT => {
                    if let Some(row) = selected_index(list) {
                        let expanded = key.wVKey == VK_RIGHT;
                        let toggle = {
                            let state = app.state.borrow();
                            match state.processes.rows.get(row) {
                                Some(Row::Group(group, _)) => {
                                    state.processes.collapsed[*group as usize] == expanded
                                }
                                Some(Row::Application(index)) => {
                                    let id = state.processes.applications.items[*index].summary.id;
                                    state.processes.applications.expanded.contains(&id) != expanded
                                }
                                Some(Row::Process(i))
                                    if !state.snapshot.processes[*i].services.is_empty() =>
                                {
                                    state
                                        .processes
                                        .applications
                                        .expanded
                                        .contains(&state.snapshot.processes[*i].id)
                                        != expanded
                                }
                                _ => false,
                            }
                        };
                        if toggle {
                            activate(app, row);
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

fn on_expander(app: &App, row: usize, x: i32) -> bool {
    let current = app.state.borrow().processes.rows.get(row).copied();
    match current {
        Some(Row::Group(..)) => (0..scale(28, app.dpi())).contains(&x),
        Some(Row::Application(_)) | Some(Row::Process(_))
            if {
                let s = app.state.borrow();
                matches!(current, Some(Row::Application(_)))
                    || matches!(current, Some(Row::Process(i)) if !s.snapshot.processes[i].services.is_empty())
            } =>
        {
            let mut label = RECT {
                left: LVIR_LABEL as i32,
                ..RECT::default()
            };
            let list = app.controls.get().unwrap().list;
            send(
                list,
                LVM_GETITEMRECT,
                row,
                &mut label as *mut RECT as LPARAM,
            ) != 0
                && (label.left - scale(51, app.dpi())..label.left - scale(29, app.dpi()))
                    .contains(&x)
        }
        _ => false,
    }
}

enum SubrowTarget {
    Service(crate::panels::services::HostedService),
    Details(ProcessId),
}

impl SubrowTarget {
    fn open(self, app: &App) {
        match self {
            Self::Service(service) => app.show_services(service.name.to_string()),
            Self::Details(id) => app.show_details(id),
        }
    }
}

fn subrow_target(app: &App, row: usize) -> Option<SubrowTarget> {
    let state = app.state.borrow();
    match *state.processes.rows.get(row)? {
        Row::Service(host, i) => Some(SubrowTarget::Service(
            state.snapshot.processes.get(host)?.services.get(i)?.clone(),
        )),
        Row::BrowserTask(host, _) => Some(SubrowTarget::Details(
            state.snapshot.processes.get(host)?.id,
        )),
        _ => None,
    }
}

fn activate(app: &App, row: usize) {
    let current = app.state.borrow().processes.rows.get(row).copied();
    match current {
        Some(Row::Group(group, _)) => {
            let mut state = app.state.borrow_mut();
            if !state.search.trim().is_empty() {
                return;
            }
            let collapsed = &mut state.processes.collapsed[group as usize];
            *collapsed = !*collapsed;
            drop(state);
            refresh(app, None, false);
        }
        Some(Row::Application(index)) => {
            let mut state = app.state.borrow_mut();
            if !state.search.trim().is_empty() {
                return;
            }
            let id = state.processes.applications.items[index].summary.id;
            if !state.processes.applications.expanded.remove(&id) {
                state.processes.applications.expanded.insert(id);
                state.processes.edge.request(id);
            }
            drop(state);
            refresh(app, Some(id), false);
        }
        Some(Row::Process(i)) if !app.state.borrow().snapshot.processes[i].services.is_empty() => {
            let mut state = app.state.borrow_mut();
            let id = state.snapshot.processes[i].id;
            if !state.processes.applications.expanded.remove(&id) {
                state.processes.applications.expanded.insert(id);
            }
            drop(state);
            refresh(app, Some(id), false);
        }
        Some(Row::Service(..) | Row::BrowserTask(..)) => {
            if let Some(target) = subrow_target(app, row) {
                target.open(app);
            }
        }
        Some(Row::Process(_) | Row::Child(_))
            if selection(app).is_some_and(|item| item.window != 0) =>
        {
            app.command(SWITCH, 0);
        }
        _ => {}
    }
}

pub(super) fn expand_all(app: &App, expanded: bool) {
    let selected = selection(app).map(|process| process.id);
    {
        let mut state = app.state.borrow_mut();
        let state = &mut *state;
        let view = &mut state.processes;
        view.collapsed = [!expanded; 3];
        view.applications.expanded.clear();
        if expanded {
            view.applications.expanded.extend(
                state
                    .snapshot
                    .processes
                    .iter()
                    .filter(|p| !p.services.is_empty())
                    .map(|p| p.id),
            );
            for item in &view.applications.items {
                view.applications.expanded.insert(item.summary.id);
                view.edge.request(item.summary.id);
            }
        }
    }
    refresh(app, selected, false);
}

fn display(app: &App, item: &mut LVITEMW) {
    if item.mask & LVIF_TEXT == 0 || item.pszText.is_null() || item.cchTextMax <= 0 {
        return;
    }
    // The common control owns this buffer for the duration of LVN_GETDISPINFO.
    let buffer = unsafe { slice::from_raw_parts_mut(item.pszText, item.cchTextMax as usize) };
    let mut cell = CellText::new(buffer);
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let Some(row) = state.processes.rows.get(item.iItem as usize) else {
        return;
    };
    let Some(column) = state.processes.columns.get(item.iSubItem as usize) else {
        return;
    };
    let process = match *row {
        Row::Group(group, count) => {
            if *column == Column::Name {
                let closed =
                    state.search.trim().is_empty() && state.processes.collapsed[group as usize];
                let arrow = if closed { "▸" } else { "▾" };
                let _ = write!(cell, "{arrow}  {} ({count})", group.title());
            }
            return;
        }
        Row::BrowserTask(host, index) => {
            let process = &state.snapshot.processes[host];
            match column {
                Column::Name => {
                    if let Some(title) = state.processes.edge.names(process.id).get(index) {
                        let _ = write!(cell, "        {title}");
                    }
                }
                Column::Pid => {
                    let _ = write!(cell, "{}", process.id.pid);
                }
                _ => {}
            }
            return;
        }
        Row::Service(host, index) => {
            if *column == Column::Name {
                let _ = write!(
                    cell,
                    "    {}",
                    state.snapshot.processes[host].services[index].display
                );
            }
            return;
        }
        Row::Process(index) | Row::Child(index) => &state.snapshot.processes[index],
        Row::Application(index) => &state.processes.applications.items[index].summary,
    };
    match column {
        Column::Name => match *row {
            Row::Application(index) => {
                let application = &state.processes.applications.items[index];
                let _ = write!(cell, "{} ({})", process.label(), application.members.len());
            }
            Row::Child(_) => match state.processes.edge.names(process.id) {
                [name] => {
                    let _ = write!(cell, "   {name}");
                }
                [] => {
                    let _ = write!(
                        cell,
                        "   {}",
                        edge::role(process).unwrap_or_else(|| process.label())
                    );
                }
                names => {
                    let _ = crate::local_write!(
                        cell,
                        "   共用进程（{} 项任务）",
                        "   共用處理程序（{} 項工作）",
                        "   Shared process ({} tasks)",
                        names.len()
                    );
                }
            },
            _ => {
                let _ = cell.write_str(process.label());
            }
        },
        Column::Pid => {
            if !matches!(row, Row::Application(_)) {
                let _ = write!(cell, "{}", process.id.pid);
            }
        }
        Column::Status => {
            let status = if process.hung {
                crate::i18n::text("未响应")
            } else if process.suspended == Some(true) {
                crate::i18n::text("已挂起")
            } else if process.efficient == Some(true) {
                crate::i18n::text("效率模式")
            } else {
                ""
            };
            let _ = cell.write_str(status);
        }
        Column::Cpu => metric(&mut cell, process.cpu.map(Percent)),
        Column::Memory if state.processes.memory_percent => {
            metric(
                &mut cell,
                process
                    .memory
                    .and_then(|bytes| percent(bytes, state.snapshot.memory.total))
                    .map(Percent),
            );
        }
        Column::Memory => metric(&mut cell, process.memory.map(|value| Size(value as f64))),
        Column::Disk if state.processes.disk_percent => {
            metric(&mut cell, process.disk_activity.map(DiskPercent));
        }
        Column::Disk => metric(&mut cell, process.disk.map(|value| Transfer(value as f64))),
        Column::Network if state.processes.network_percent => {
            metric(
                &mut cell,
                network_percent(process.network, state.snapshot.network_capacity_bps),
            );
        }
        Column::Network => metric(
            &mut cell,
            process.network.map(|value| Network(value as f64)),
        ),
        Column::Kind => metric(&mut cell, Some(process.group.title())),
        Column::Isolation => {
            let _ = cell.write_str(process.isolation.map_or("", |level| level.label()));
        }
        Column::Publisher => metric(&mut cell, process.publisher.as_deref()),
        Column::ImageName => metric(&mut cell, Some(&process.name)),
        Column::Command => metric(&mut cell, process.command.as_deref()),
        Column::Power => metric(&mut cell, process.power.map(crate::model::power::label)),
        Column::PowerTrend => metric(
            &mut cell,
            process.power_trend.map(crate::model::power::label),
        ),
        Column::Npu => metric(&mut cell, process.npu.map(Percent)),
        Column::NpuEngine => metric(&mut cell, process.npu_engine.as_deref()),
        Column::Gpu => metric(&mut cell, process.gpu.map(Percent)),
        Column::Engine => {
            let _ = cell.write_str(process.gpu_engine.as_deref().unwrap_or("—"));
        }
    }
}

fn metric(cell: &mut CellText<'_>, value: Option<impl fmt::Display>) {
    if let Some(value) = value {
        let _ = write!(cell, "{value}");
    } else {
        let _ = cell.write_str("—");
    }
}

pub(super) struct CellText<'a> {
    buffer: &'a mut [u16],
    position: usize,
}

impl<'a> CellText<'a> {
    pub(super) fn new(buffer: &'a mut [u16]) -> Self {
        buffer[0] = 0;
        Self {
            buffer,
            position: 0,
        }
    }
}

impl Write for CellText<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            let length = character.len_utf16();
            let end = self.position + length;
            if end >= self.buffer.len() {
                return Err(fmt::Error);
            }
            character.encode_utf16(&mut self.buffer[self.position..end]);
            self.position = end;
            self.buffer[end] = 0;
        }
        Ok(())
    }
}

pub(super) struct Size(pub f64);

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const KIB: f64 = 1024.0;
        const MIB: f64 = 1024.0 * KIB;
        const GIB: f64 = 1024.0 * MIB;
        if self.0 >= GIB {
            write!(f, "{:.1} GiB", self.0 / GIB)
        } else if self.0 >= MIB {
            write!(f, "{:.1} MiB", self.0 / MIB)
        } else if self.0 >= KIB {
            write!(f, "{:.1} KiB", self.0 / KIB)
        } else {
            write!(f, "{:.0} B", self.0)
        }
    }
}

pub(super) struct Transfer(pub f64);

impl fmt::Display for Transfer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        crate::local_write!(f, "{}/秒", "{}/秒", "{}/s", Size(self.0))
    }
}

pub(super) struct Network(pub f64);

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bits = self.0 * 8.0;
        if bits >= 1_000_000_000.0 {
            write!(f, "{:.1} Gbps", bits / 1_000_000_000.0)
        } else if bits >= 1_000_000.0 {
            write!(f, "{:.1} Mbps", bits / 1_000_000.0)
        } else {
            write!(f, "{:.1} Kbps", bits / 1000.0)
        }
    }
}

struct DiskPercent(f64);

impl fmt::Display for DiskPercent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0.0 {
            f.write_str("0%")
        } else {
            Percent(self.0.max(0.1)).fmt(f)
        }
    }
}

pub(super) struct Percent(pub f64);

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.1}%", self.0)
    }
}

const FRONT: u16 = 390;
const MINIMIZE: u16 = 391;
const MAXIMIZE: u16 = 392;

fn window_actions() -> [(u16, &'static str); 4] {
    [
        (SWITCH, crate::i18n::text("切换到窗口")),
        (FRONT, crate::i18n::text("前置")),
        (MINIMIZE, crate::i18n::text("最小化")),
        (MAXIMIZE, crate::i18n::text("最大化")),
    ]
}

fn change_window(app: &App, id: crate::model::ProcessId, hwnd: isize, command: u16) {
    use crate::actions::WindowAction;
    let action = match command {
        SWITCH => WindowAction::Switch,
        FRONT => WindowAction::Front,
        MINIMIZE => WindowAction::Minimize,
        MAXIMIZE => WindowAction::Maximize,
        _ => return,
    };
    app.run_job(move |_| {
        crate::actions::window_action(id, hwnd as HWND, action).map(|()| {
            if command == SWITCH {
                super::Effect::Switched
            } else {
                super::Effect::None
            }
        })
    });
}

pub(super) fn context(app: &App, (mut x, mut y): (i32, i32)) {
    let Some(controls) = app.controls.get() else {
        return;
    };
    let list = controls.list;
    if (x, y) == (-1, -1) {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(list, &mut rect) };
        (x, y) = (rect.left + 20, rect.top + 40);
    } else {
        let mut point = POINT { x, y };
        unsafe { ScreenToClient(list, &mut point) };
        let mut hit = LVHITTESTINFO {
            pt: point,
            ..Default::default()
        };
        let row = send(
            list,
            LVM_SUBITEMHITTEST,
            0,
            (&mut hit as *mut LVHITTESTINFO) as LPARAM,
        );
        if let Ok(row) = usize::try_from(row) {
            select(list, row, false);
        } else {
            return;
        }
    }
    if let Some(target) = selected_index(list).and_then(|row| subrow_target(app, row)) {
        if let SubrowTarget::Service(service) = &target {
            let entries = [
                (
                    1,
                    crate::i18n::text("停止"),
                    if service.can_stop && app.job.borrow().is_none() {
                        0
                    } else {
                        MF_GRAYED
                    },
                ),
                (2, crate::i18n::text("打开服务"), 0),
                (3, crate::i18n::text("在线搜索"), 0),
            ];
            match app.menu_choice(&entries, x, y, TPM_LEFTALIGN) {
                Some(1) if service.can_stop => {
                    app.privileged_action(crate::actions::privileged::Action::service(
                        &service.name,
                        crate::panels::services::Change::Stop,
                    ))
                }
                Some(2) => app
                    .run_job(|w| crate::actions::services_console(w).map(|()| super::Effect::None)),
                Some(3) => {
                    let name = service.display.clone();
                    app.run_job(move |w| {
                        crate::actions::search_online(w, &name).map(|()| super::Effect::None)
                    });
                }

                _ => {}
            }
        } else if app
            .menu_choice(
                &[(
                    super::tables::GOTO_DETAILS,
                    crate::i18n::text("转到详细信息"),
                    0,
                )],
                x,
                y,
                TPM_LEFTALIGN,
            )
            .is_some()
        {
            target.open(app);
        }
        return;
    }
    let Some(item) = selection(app) else { return };
    let enabled = app.job.borrow().is_none() && item.id.started != 0;
    let disabled = if enabled { 0 } else { MF_GRAYED };
    let is_window = if enabled && item.window != 0 {
        0
    } else {
        MF_GRAYED
    };
    let memory_percent = app.state.borrow().processes.memory_percent;
    let members = selected_members(app);
    let state = app.state.borrow();
    let windows: Vec<_> = state
        .snapshot
        .processes
        .iter()
        .filter(|p| {
            members
                .as_ref()
                .map_or(p.id == item.id, |m| m.contains(&p.id))
        })
        .flat_map(|p| {
            p.windows.iter().map(move |(h, title)| {
                (
                    p.id,
                    *h,
                    title.replace('&', "&&").replace(['\r', '\n', '\t'], " "),
                )
            })
        })
        .take((usize::from(u16::MAX) - usize::from(WINDOW_FIRST)) / 4)
        .collect();
    drop(state);
    let mut entries = vec![
        (SWITCH, crate::i18n::text("切换到窗口"), is_window),
        (FRONT, crate::i18n::text("前置"), is_window),
        (MINIMIZE, crate::i18n::text("最小化"), is_window),
        (MAXIMIZE, crate::i18n::text("最大化"), is_window),
        (
            super::DEBUG,
            crate::i18n::text("调试"),
            if enabled && item.id.pid > 4 && crate::actions::debugger::registered(item.id) {
                0
            } else {
                MF_GRAYED
            },
        ),
        (
            if item.desktop_shell {
                super::RESTART_EXPLORER
            } else {
                END
            },
            if item.desktop_shell {
                crate::i18n::text("重新启动")
            } else {
                crate::i18n::text("结束任务\tDelete")
            },
            disabled,
        ),
        (
            EFFICIENCY,
            crate::i18n::text("效率模式"),
            (if app.efficiency_allowed(&item) {
                0
            } else {
                MF_GRAYED
            }) | checked(item.efficient == Some(true)),
        ),
        (DUMP, crate::i18n::text("创建内存转储文件…"), disabled),
        (0, "", MF_SEPARATOR),
        (LOCATION, crate::i18n::text("打开文件所在的位置"), disabled),
        (
            ONLINE,
            crate::i18n::text("联机搜索"),
            if app.job.borrow().is_none() {
                0
            } else {
                MF_GRAYED
            },
        ),
        (PROPERTIES, crate::i18n::text("属性"), disabled),
        (
            super::tables::GOTO_DETAILS,
            crate::i18n::text("转到详细信息"),
            0,
        ),
        (
            super::tables::GOTO_SERVICES,
            crate::i18n::text("转到服务"),
            0,
        ),
        (0, "", MF_SEPARATOR),
        (
            NORMS,
            crate::i18n::text("内存列显示百分比"),
            checked(memory_percent),
        ),
        (
            DISK_PERCENT,
            crate::i18n::text("磁盘：显示百分比"),
            checked(app.state.borrow().processes.disk_percent),
        ),
        (
            NETWORK_PERCENT,
            crate::i18n::text("网络列显示带宽百分比"),
            checked(app.state.borrow().processes.network_percent),
        ),
    ];
    const WINDOW_FIRST: u16 = 1000;
    const WINDOW_TABS: u16 = 999;
    if !windows.is_empty() {
        entries.push((0, "", MF_SEPARATOR));
        entries.push((
            WINDOW_TABS,
            crate::i18n::text("查看代表窗口的标签页…"),
            is_window,
        ));
    }
    let actions = window_actions();
    let choice = app.menu_with_submenus(&entries, x, y, TPM_LEFTALIGN, |menu| {
        for (i, (_, _, title)) in windows.iter().enumerate() {
            let sub = unsafe { CreatePopupMenu() };
            if sub.is_null() {
                continue;
            }
            for (j, (_, label)) in actions.iter().enumerate() {
                unsafe {
                    AppendMenuW(
                        sub,
                        MF_STRING,
                        usize::from(WINDOW_FIRST) + actions.len() * i + j,
                        wide(label).as_ptr(),
                    )
                };
            }
            if unsafe {
                AppendMenuW(
                    menu,
                    MF_POPUP | disabled,
                    sub as usize,
                    wide(title).as_ptr(),
                )
            } == 0
            {
                unsafe { DestroyMenu(sub) };
            }
        }
    });
    if let Some(command) = choice {
        if let Some(n) = command.checked_sub(WINDOW_FIRST).map(usize::from)
            && let Some(&(id, hwnd, _)) = windows.get(n / actions.len())
        {
            change_window(app, id, hwnd, actions[n % actions.len()].0);
        } else if matches!(command, FRONT | MINIMIZE | MAXIMIZE) {
            change_window(app, item.id, item.window, command);
        } else if command == super::tables::GOTO_DETAILS {
            app.show_details(item.id);
        } else if command == EFFICIENCY {
            app.process_action_on(command, item);
        } else if command == WINDOW_TABS {
            let (id, hwnd) = (item.id, item.window);
            app.run_com_job(
                windows_sys::Win32::System::Com::COINIT_MULTITHREADED as u32,
                move |_| window_tabs::report(id, hwnd).map(super::Effect::WindowTabs),
            );
        } else {
            app.command(command, 0);
        }
    }
}
