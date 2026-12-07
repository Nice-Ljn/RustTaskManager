mod presentation;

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

pub(super) struct View {
    rows: Vec<Row>,
    applications: Applications,
    selected_child: bool,
    sort: Sort,
    pub(super) search: String,
    pub(super) grouped: bool,
    collapsed: [bool; 3],
    header_usage: [Option<u8>; Column::ALL.len()],
    pub(super) memory_percent: bool,
    pub(super) disk_percent: bool,
    pub(super) network_percent: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            applications: Applications::default(),
            selected_child: false,
            sort: Sort::default(),
            search: String::new(),
            grouped: true,
            collapsed: [false; 3],
            header_usage: [None; Column::ALL.len()],
            memory_percent: false,
            disk_percent: false,
            network_percent: false,
        }
    }
}

pub(super) fn initialize(list: HWND, dpi: u32) {
    let style = LVS_EX_FULLROWSELECT | LVS_EX_LABELTIP | LVS_EX_HEADERDRAGDROP;
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, style as LPARAM);
    send(list, LVM_SETUNICODEFORMAT, 1, 0);
    presentation::install(list);
    for (index, column) in Column::ALL.into_iter().enumerate() {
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
    sort_arrow(list, Sort::default());
}

pub(super) fn resize_columns(list: HWND, previous_dpi: u32, dpi: u32) {
    for index in 0..Column::ALL.len() {
        let width = send(list, LVM_GETCOLUMNWIDTH, index, 0);
        send(
            list,
            LVM_SETCOLUMNWIDTH,
            index,
            width * dpi as isize / previous_dpi as isize,
        );
    }
}

fn sort_arrow(list: HWND, sort: Sort) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    for (index, column) in Column::ALL.into_iter().enumerate() {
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
        Row::Group(..) => None,
    }
}

pub(super) fn selected_members(app: &App) -> Option<Vec<ProcessId>> {
    let row = selected_index(app.controls.get()?.list)?;
    let state = app.state.borrow();
    let Row::Application(index) = *state.processes.rows.get(row)? else {
        return None;
    };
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
            view.sort,
            &view.search,
            view.grouped,
            &view.collapsed,
        );
        let index = view.rows.iter().position(|row| match *row {
            Row::Process(index) => selected == Some(processes[index].id),
            Row::Child(index) => view.selected_child && selected == Some(processes[index].id),
            Row::Application(index) => {
                !view.selected_child && selected == Some(view.applications.items[index].summary.id)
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
            let kind = match column {
                Column::Cpu => DeviceKind::Cpu,
                Column::Memory => DeviceKind::Memory,
                Column::Disk => DeviceKind::Disk,
                Column::Gpu => DeviceKind::Gpu,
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
    for (index, column) in Column::ALL.into_iter().enumerate() {
        if usage[index] == previous[index] {
            continue;
        }
        let name = column.title();
        let title =
            usage[index].map_or_else(|| name.to_owned(), |value| format!("{name} {value}%"));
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
            if let Some(column) = usize::try_from(notice.iSubItem)
                .ok()
                .and_then(|index| Column::ALL.get(index))
            {
                let selected = selection(app).map(|process| process.id);
                let sort = {
                    let mut state = app.state.borrow_mut();
                    state.processes.sort.click(*column);
                    state.processes.sort
                };
                if let Some(c) = app.controls.get() {
                    sort_arrow(c.list, sort);
                }
                refresh(app, selected, true);
            }
        }
        LVN_ITEMCHANGED | LVN_ODSTATECHANGED => {
            if let Some(index) = selected_index(app.controls.get().unwrap().list)
                && let Ok(mut state) = app.state.try_borrow_mut()
            {
                state.processes.selected_child =
                    matches!(state.processes.rows.get(index), Some(Row::Child(_)));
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
        Some(Row::Application(_)) => {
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

fn activate(app: &App, row: usize) {
    let current = app.state.borrow().processes.rows.get(row).copied();
    match current {
        Some(Row::Group(group, _)) => {
            let mut state = app.state.borrow_mut();
            if !state.processes.search.is_empty() {
                return;
            }
            let collapsed = &mut state.processes.collapsed[group as usize];
            *collapsed = !*collapsed;
            drop(state);
            refresh(app, None, false);
        }
        Some(Row::Application(index)) => {
            let mut state = app.state.borrow_mut();
            if !state.processes.search.is_empty() {
                return;
            }
            let id = state.processes.applications.items[index].summary.id;
            if !state.processes.applications.expanded.remove(&id) {
                state.processes.applications.expanded.insert(id);
            }
            drop(state);
            refresh(app, Some(id), false);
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
    let mut state = app.state.borrow_mut();
    let view = &mut state.processes;
    view.collapsed = [!expanded; 3];
    view.applications.expanded.clear();
    if expanded {
        view.applications
            .expanded
            .extend(view.applications.items.iter().map(|app| app.summary.id));
    }
    drop(state);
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
    let Some(column) = Column::ALL.get(item.iSubItem as usize) else {
        return;
    };
    let process = match *row {
        Row::Group(group, count) => {
            if *column == Column::Name {
                let closed =
                    state.processes.search.is_empty() && state.processes.collapsed[group as usize];
                let arrow = if closed { "▸" } else { "▾" };
                let _ = write!(cell, "{arrow}  {} ({count})", group.title());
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
            Row::Child(_) => {
                let _ = write!(cell, "   {}", process.label());
            }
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
                "未响应"
            } else if process.suspended == Some(true) {
                "已挂起"
            } else if process.efficient == Some(true) {
                "效率模式"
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
            let total: u64 = state.snapshot.processes.iter().filter_map(|p| p.disk).sum();
            metric(
                &mut cell,
                process
                    .disk
                    .and_then(|value| percent(value, total))
                    .map(Percent),
            );
        }
        Column::Disk => metric(&mut cell, process.disk.map(|value| Transfer(value as f64))),
        Column::Network if state.processes.network_percent => {
            let total: u64 = state
                .snapshot
                .processes
                .iter()
                .filter_map(|p| p.network)
                .sum();
            metric(
                &mut cell,
                process
                    .network
                    .and_then(|value| percent(value, total))
                    .map(Percent),
            );
        }
        Column::Network => metric(
            &mut cell,
            process.network.map(|value| Network(value as f64)),
        ),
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
        write!(f, "{}/秒", Size(self.0))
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

pub(super) struct Percent(pub f64);

impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.1}%", self.0)
    }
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
    let Some(item) = selection(app) else { return };
    let enabled = app.job.borrow().is_none() && item.id.started != 0;
    let disabled = if enabled { 0 } else { MF_GRAYED };
    let is_window = if enabled && item.window != 0 {
        0
    } else {
        MF_GRAYED
    };
    let memory_percent = app.state.borrow().processes.memory_percent;
    let individual = if selected_members(app).is_some() {
        MF_GRAYED
    } else {
        disabled
    };
    app.menu(
        &[
            (SWITCH, "切换到窗口", is_window),
            (
                if item.desktop_shell {
                    super::RESTART_EXPLORER
                } else {
                    END
                },
                if item.desktop_shell {
                    "重新启动"
                } else {
                    "结束任务\tDelete"
                },
                disabled,
            ),
            (
                EFFICIENCY,
                "效率模式",
                individual | checked(item.efficient == Some(true)),
            ),
            (DUMP, "创建内存转储文件…", disabled),
            (0, "", MF_SEPARATOR),
            (LOCATION, "打开文件所在的位置", disabled),
            (
                ONLINE,
                "联机搜索",
                if app.job.borrow().is_none() {
                    0
                } else {
                    MF_GRAYED
                },
            ),
            (PROPERTIES, "属性", disabled),
            (super::tables::GOTO_DETAILS, "转到详细信息", 0),
            (super::tables::GOTO_SERVICES, "转到服务", 0),
            (0, "", MF_SEPARATOR),
            (NORMS, "内存列显示百分比", checked(memory_percent)),
            (
                DISK_PERCENT,
                "磁盘列显示百分比",
                checked(app.state.borrow().processes.disk_percent),
            ),
            (
                NETWORK_PERCENT,
                "网络列显示百分比",
                checked(app.state.borrow().processes.network_percent),
            ),
        ],
        x,
        y,
        TPM_LEFTALIGN,
    );
}
