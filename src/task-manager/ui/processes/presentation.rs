use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::super::{App, app, scale, send, style};
use crate::model::{Column, Group, Row};
use crate::win::wide;

pub(in crate::ui) const HEADER_HEIGHT: i32 = 44;

pub(super) fn column_format(column: Column) -> i32 {
    match column {
        Column::Name
        | Column::Command
        | Column::Publisher
        | Column::ImageName
        | Column::Kind
        | Column::Isolation => LVCFMT_LEFT,
        Column::Status | Column::Engine => LVCFMT_CENTER,
        _ => LVCFMT_RIGHT,
    }
}

pub(super) fn install(list: HWND) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    if !header.is_null() {
        unsafe {
            SetWindowSubclass(list, Some(list_proc), 0, header as usize);
            SetWindowSubclass(header, Some(header_proc), 0, 0);
        }
    }
}

pub(in crate::ui) fn set_row_height(list: HWND, dpi: u32, process_list: bool) {
    // The report control reserves the small image slot before the process name.
    let width = if process_list { 51 } else { 32 };
    let spacing = unsafe { ImageList_Create(scale(width, dpi), scale(33, dpi), ILC_COLOR32, 1, 1) };
    if spacing != 0 {
        let old = send(
            list,
            LVM_SETIMAGELIST,
            LVSIL_SMALL as usize,
            spacing as LPARAM,
        );
        if old != 0 {
            unsafe { ImageList_Destroy(old as HIMAGELIST) };
        }
    }
}

unsafe extern "system" fn list_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    header: usize,
) -> LRESULT {
    unsafe {
        match message {
            WM_CONTEXTMENU if wparam == header => {
                if let Some(app) = app(GetParent(window)) {
                    let (mut x, mut y) = super::super::coordinates(lparam);
                    if (x, y) == (-1, -1) {
                        let mut r = RECT::default();
                        GetWindowRect(header as HWND, &mut r);
                        (x, y) = (r.left + 8, r.bottom);
                    }
                    super::choose_columns(app, x, y);
                }
                return 0;
            }
            WM_NOTIFY if lparam != 0 => {
                let notice = &*(lparam as *const NMHDR);
                if notice.code == NM_RCLICK
                    && notice.hwndFrom as usize == header
                    && let Some(app) = app(GetParent(window))
                {
                    let mut pt = POINT::default();
                    GetCursorPos(&mut pt);
                    super::choose_columns(app, pt.x, pt.y);
                    return 1;
                }
                if notice.code == NM_CUSTOMDRAW
                    && notice.hwndFrom as usize == header
                    && let Some(app) = app(GetParent(window))
                {
                    return draw_columns(app, &*(lparam as *const NMCUSTOMDRAW));
                }
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(window, Some(list_proc), subclass);
            }
            _ => {}
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

unsafe extern "system" fn header_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(header_proc), subclass);
        }
        let result = DefSubclassProc(window, message, wparam, lparam);
        if message == HDM_LAYOUT
            && result != 0
            && lparam != 0
            && let Some(app) = app(GetParent(GetParent(window)))
        {
            let layout = &*(lparam as *const HDLAYOUT);
            let position = &mut *layout.pwpos;
            position.cy = scale(HEADER_HEIGHT, app.dpi());
            (*layout.prc).top = position.y + position.cy;
        }
        result
    }
}

fn draw_columns(app: &App, item: &NMCUSTOMDRAW) -> LRESULT {
    let palette = app.palette.get();
    match item.dwDrawStage {
        CDDS_PREPAINT => {
            let mut rect = RECT::default();
            unsafe { GetClientRect(item.hdr.hwndFrom, &mut rect) };
            style::fill(item.hdc, rect, palette.table_header);
            header_rule(item.hdc, rect, palette.border);
            CDRF_NOTIFYITEMDRAW as LRESULT
        }
        CDDS_ITEMPREPAINT => {
            let Ok(state) = app.state.try_borrow() else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let Some(&column) = state.processes.columns.get(item.dwItemSpec) else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let sort = state.processes.sort;
            let usage = state.processes.header_usage[column as usize];
            let sorted = sort.column == column;
            let s = |value| scale(value, app.dpi());
            let rect = item.rc;
            let dc = item.hdc;
            let active = item.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
            let background = if active || sorted {
                palette.selection
            } else {
                palette.table_header
            };
            let contrast_selection = palette.high_contrast && (active || sorted);
            let primary = if contrast_selection {
                palette.selection_text
            } else {
                palette.text
            };
            let secondary = if contrast_selection {
                palette.selection_text
            } else {
                palette.muted
            };
            style::fill(dc, rect, background);
            header_rule(dc, rect, palette.border);
            style::fill(
                dc,
                RECT {
                    left: rect.right - 1,
                    top: rect.top + s(8),
                    bottom: rect.bottom - s(8),
                    ..rect
                },
                palette.border,
            );
            let align = match column_format(column) {
                LVCFMT_LEFT => DT_LEFT,
                LVCFMT_CENTER => DT_CENTER,
                _ => DT_RIGHT,
            };
            let mut text_rect = RECT {
                left: rect.left + s(10),
                right: rect.right - s(10),
                ..rect
            };
            if sorted && rect.right - rect.left >= s(39) {
                let x = if align == DT_LEFT {
                    text_rect.right -= s(12);
                    rect.right - s(13)
                } else {
                    text_rect.left += s(12);
                    rect.left + s(13)
                };
                let direction = if sort.descending {
                    Arrow::Down
                } else {
                    Arrow::Up
                };
                arrow(
                    dc,
                    (x, (rect.top + rect.bottom) / 2),
                    app,
                    direction,
                    primary,
                );
            }
            if let Some(value) = usage {
                style::text(
                    dc,
                    &format!("{value}%"),
                    RECT {
                        top: rect.top + s(2),
                        bottom: rect.top + s(25),
                        ..text_rect
                    },
                    app.reading_font.get(),
                    primary,
                    align,
                );
                text_rect.top = rect.top + s(25);
                text_rect.bottom = rect.bottom - s(4);
            }
            style::text(
                dc,
                column.title(),
                text_rect,
                app.small_font.get(),
                secondary,
                align,
            );
            CDRF_SKIPDEFAULT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

fn header_rule(dc: HDC, rect: RECT, color: COLORREF) {
    style::fill(
        dc,
        RECT {
            top: rect.bottom - 1,
            ..rect
        },
        color,
    );
}

pub(super) fn draw_rows(app: &App, info: &NMLVCUSTOMDRAW) -> LRESULT {
    match info.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
        CDDS_ITEMPREPAINT => {
            let Ok(state) = app.state.try_borrow() else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let Some(Row::Group(group, count)) =
                state.processes.rows.get(info.nmcd.dwItemSpec).copied()
            else {
                super::super::icons::clear_slot(app, info);
                return CDRF_NOTIFYPOSTPAINT as LRESULT;
            };
            let list = info.nmcd.hdr.hwndFrom;
            let mut rect = RECT {
                left: LVIR_BOUNDS as i32,
                ..Default::default()
            };
            if send(
                list,
                LVM_GETITEMRECT,
                info.nmcd.dwItemSpec,
                (&mut rect as *mut RECT) as LPARAM,
            ) == 0
            {
                return CDRF_DODEFAULT as LRESULT;
            }
            let mut client = RECT::default();
            unsafe { GetClientRect(list, &mut client) };
            rect.left = client.left;
            rect.right = client.right;
            let expanded = !state.processes.collapsed[group as usize];
            let collapsible = state.search.trim().is_empty();
            draw_group(
                app,
                info.nmcd.hdc,
                rect,
                GroupRow {
                    group,
                    count,
                    expanded,
                    collapsible,
                    state: info.nmcd.uItemState,
                },
            );
            CDRF_SKIPDEFAULT as LRESULT
        }
        CDDS_ITEMPOSTPAINT => {
            if let Ok(state) = app.state.try_borrow() {
                let row = state.processes.rows.get(info.nmcd.dwItemSpec);
                let process = match row {
                    Some(Row::Process(index) | Row::Child(index)) => {
                        state.snapshot.processes.get(*index)
                    }
                    Some(Row::Application(index)) => state
                        .processes
                        .applications
                        .items
                        .get(*index)
                        .map(|app| &app.summary),
                    _ => None,
                };
                if let Some(process) = process
                    && let Ok(mut icons) = app.icons.try_borrow_mut()
                {
                    icons.draw(app, process, info, matches!(row, Some(Row::Child(_))));
                    if let Some(index) = state
                        .processes
                        .columns
                        .iter()
                        .position(|c| *c == Column::Status)
                    {
                        super::super::icons::status::draw(app, process, info, index);
                    }
                    if process.isolation == Some(crate::model::Isolation::AgenticAppContainer)
                        && let Some(index) = state
                            .processes
                            .columns
                            .iter()
                            .position(|c| *c == Column::Isolation)
                    {
                        super::super::icons::status::isolation(app, info, index);
                    }
                    if matches!(row, Some(Row::Application(_))) || !process.services.is_empty() {
                        let mut label = RECT {
                            left: LVIR_LABEL as i32,
                            ..Default::default()
                        };
                        if send(
                            info.nmcd.hdr.hwndFrom,
                            LVM_GETITEMRECT,
                            info.nmcd.dwItemSpec,
                            (&mut label as *mut RECT) as LPARAM,
                        ) != 0
                        {
                            let expanded = !state.search.trim().is_empty()
                                || state.processes.applications.expanded.contains(&process.id);
                            let palette = app.palette.get();
                            let color = if palette.high_contrast
                                && info.nmcd.uItemState & CDIS_SELECTED != 0
                            {
                                palette.selection_text
                            } else if palette.high_contrast {
                                palette.muted
                            } else if palette.dark {
                                style::rgb(180, 180, 180)
                            } else {
                                style::rgb(128, 128, 128)
                            };
                            arrow(
                                info.nmcd.hdc,
                                (
                                    label.left - scale(40, app.dpi()),
                                    (label.top + label.bottom) / 2,
                                ),
                                app,
                                if expanded { Arrow::Down } else { Arrow::Right },
                                color,
                            );
                        }
                    }
                }
            }
            CDRF_DODEFAULT as LRESULT
        }
        _ => CDRF_DODEFAULT as LRESULT,
    }
}

struct GroupRow {
    group: Group,
    count: usize,
    expanded: bool,
    collapsible: bool,
    state: u32,
}

fn draw_group(app: &App, dc: HDC, rect: RECT, row: GroupRow) {
    let palette = app.palette.get();
    let selected = row.state & CDIS_SELECTED != 0;
    let rgb = style::rgb;
    let (accent, shade) = if palette.high_contrast {
        (palette.accent, palette.table_header)
    } else {
        match row.group {
            Group::App => (rgb(59, 105, 183), rgb(225, 235, 250)),
            Group::Background => (rgb(105, 96, 153), rgb(234, 232, 247)),
            Group::System => (rgb(44, 121, 126), rgb(224, 239, 240)),
        }
    };
    let s = |value| scale(value, app.dpi());
    let (foreground, accent) = if selected && palette.high_contrast {
        (palette.selection_text, palette.selection_text)
    } else {
        (palette.text, accent)
    };
    style::fill(dc, rect, palette.surface);
    let band = RECT {
        left: rect.left + s(3),
        right: rect.right - s(3),
        top: rect.top + s(2),
        bottom: rect.bottom - s(1),
    };
    let background = if selected { palette.selection } else { shade };
    style::rounded(dc, band, s(7), background, background);
    style::fill(
        dc,
        RECT {
            left: band.left + s(3),
            right: band.left + s(5),
            top: band.top + s(5),
            bottom: band.bottom - s(5),
        },
        accent,
    );
    let middle = (band.top + band.bottom) / 2;
    if row.collapsible {
        let direction = if row.expanded {
            Arrow::Down
        } else {
            Arrow::Right
        };
        arrow(dc, (rect.left + s(18), middle), app, direction, foreground);
    }
    let left = rect.left + s(29);
    let title = row.group.title();
    style::text(
        dc,
        title,
        RECT {
            left,
            right: band.right - s(8),
            ..band
        },
        app.strong_font.get(),
        foreground,
        DT_LEFT,
    );
    let badge = row.count.to_string();
    let badge_width = measure(dc, &badge, app.small_font.get()) + s(15);
    let badge_left = left + measure(dc, title, app.strong_font.get()) + s(12);
    if badge_left + badge_width < band.right - s(5) {
        let badge_rect = RECT {
            left: badge_left,
            right: badge_left + badge_width,
            top: middle - s(9),
            bottom: middle + s(9),
        };
        let badge_color = if selected && palette.high_contrast {
            background
        } else {
            palette.surface
        };
        style::rounded(dc, badge_rect, s(12), badge_color, badge_color);
        style::text(
            dc,
            &badge,
            badge_rect,
            app.small_font.get(),
            foreground,
            DT_CENTER,
        );
    }
    if row.state & CDIS_FOCUS != 0 {
        style::focus(dc, band, ODS_FOCUS);
    }
}

fn measure(dc: HDC, label: &str, font: HFONT) -> i32 {
    let label = wide(label);
    let mut size = SIZE::default();
    unsafe {
        let old_font = SelectObject(dc, font);
        GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut size);
        if !old_font.is_null() {
            SelectObject(dc, old_font);
        }
    }
    size.cx
}

enum Arrow {
    Up,
    Down,
    Right,
}

fn arrow(dc: HDC, (x, y): (i32, i32), app: &App, direction: Arrow, color: COLORREF) {
    let half = scale(10, app.dpi());
    let glyph = match direction {
        Arrow::Up => "\u{e70e}",
        Arrow::Down => "\u{e70d}",
        Arrow::Right => "\u{e76c}",
    };
    style::text(
        dc,
        glyph,
        RECT {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        },
        app.chevron_font.get(),
        color,
        DT_CENTER,
    );
}
