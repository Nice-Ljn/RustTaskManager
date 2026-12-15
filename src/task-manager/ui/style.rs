use std::mem::size_of;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{
    App, DETAILS, DEVICE_HEADING, DEVICES, END, Layout, NAVIGATION, OPTIONS, RUN, performance,
    scale, send,
};
use crate::panels::{Page, preferences::Theme};
use crate::win::{wide, window_text};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub canvas_top: COLORREF,
    pub canvas_bottom: COLORREF,
    pub surface: COLORREF,
    pub rail: COLORREF,
    pub field: COLORREF,
    pub text: COLORREF,
    pub muted: COLORREF,
    pub border: COLORREF,
    pub table_header: COLORREF,
    pub selection: COLORREF,
    pub selection_text: COLORREF,
    pub accent: COLORREF,
    pub grid: COLORREF,
    pub plot_fill: COLORREF,
    pub second_line: COLORREF,
    pub high_contrast: bool,
    pub dark: bool,
}

impl Palette {
    pub fn new(theme: Theme) -> Self {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                (&mut contrast as *mut HIGHCONTRASTW).cast(),
                0,
            );
        }
        if contrast.dwFlags & HCF_HIGHCONTRASTON != 0 {
            let color = |index| unsafe { GetSysColor(index) };
            return Self {
                canvas_top: color(COLOR_WINDOW),
                canvas_bottom: color(COLOR_WINDOW),
                surface: color(COLOR_WINDOW),
                rail: color(COLOR_WINDOW),
                field: color(COLOR_WINDOW),
                text: color(COLOR_WINDOWTEXT),
                muted: color(COLOR_WINDOWTEXT),
                border: color(COLOR_WINDOWTEXT),
                table_header: color(COLOR_WINDOW),
                selection: color(COLOR_HIGHLIGHT),
                selection_text: color(COLOR_HIGHLIGHTTEXT),
                accent: color(COLOR_HIGHLIGHT),
                grid: color(COLOR_GRAYTEXT),
                plot_fill: color(COLOR_WINDOW),
                second_line: color(COLOR_WINDOWTEXT),
                high_contrast: true,
                dark: false,
            };
        }
        if theme.dark() {
            return Self {
                canvas_top: rgb(25, 34, 48),
                canvas_bottom: rgb(21, 28, 41),
                surface: rgb(31, 41, 57),
                rail: rgb(26, 36, 51),
                field: rgb(36, 47, 65),
                text: rgb(231, 238, 249),
                muted: rgb(166, 185, 211),
                border: rgb(64, 81, 106),
                table_header: rgb(38, 50, 69),
                selection: rgb(52, 75, 111),
                selection_text: rgb(222, 234, 255),
                accent: rgb(114, 165, 247),
                grid: rgb(50, 65, 87),
                plot_fill: rgb(38, 54, 78),
                second_line: rgb(85, 208, 207),
                high_contrast: false,
                dark: true,
            };
        }
        Self {
            canvas_top: rgb(221, 234, 249),
            canvas_bottom: rgb(230, 236, 247),
            surface: rgb(255, 255, 255),
            rail: rgb(227, 237, 248),
            field: rgb(239, 245, 253),
            text: rgb(0x18, 0x24, 0x36),
            muted: rgb(75, 92, 117),
            border: rgb(200, 215, 233),
            table_header: rgb(228, 237, 249),
            selection: rgb(215, 229, 251),
            selection_text: rgb(0x1d, 0x4f, 0xaf),
            accent: rgb(0x2c, 0x64, 0xd6),
            grid: rgb(222, 232, 245),
            plot_fill: rgb(0xec, 0xf3, 0xff),
            second_line: rgb(0x08, 0x79, 0x7c),
            high_contrast: false,
            dark: false,
        }
    }
}

fn frame_margins(dpi: u32) -> MARGINS {
    MARGINS {
        cxLeftWidth: scale(8, dpi),
        cxRightWidth: scale(8, dpi),
        cyTopHeight: scale(14, dpi),
        cyBottomHeight: scale(8, dpi),
    }
}

pub(super) fn set_backdrop(window: HWND, dpi: u32, acrylic: bool, dark: bool) -> bool {
    let dark = i32::from(dark);
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            std::ptr::from_ref(&dark).cast(),
            size_of::<i32>() as u32,
        )
    };
    let apply = |backdrop: i32| unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            std::ptr::from_ref(&backdrop).cast(),
            size_of::<i32>() as u32,
        )
    };
    if acrylic
        && apply(DWMSBT_TRANSIENTWINDOW) >= 0
        && unsafe { DwmExtendFrameIntoClientArea(window, &frame_margins(dpi)) } >= 0
    {
        return true;
    }
    apply(DWMSBT_NONE);
    unsafe { DwmExtendFrameIntoClientArea(window, &MARGINS::default()) };
    false
}

pub(super) fn paint_chrome(app: &App, dc: HDC, printing: bool) {
    if dc.is_null() {
        return;
    }
    let palette = app.palette.get();
    let client = app.client();
    if app.performance_summary() != super::performance::Summary::Off {
        fill(dc, client, palette.surface);
        return;
    }
    let dpi = app.dpi();
    let layout = Layout::new(client, dpi);
    let s = |value| scale(value, dpi);
    let bounds = if app.acrylic.get() {
        // The GDI controls stay inside the opaque client, outside the DWM frame.
        fill(dc, client, if printing { palette.rail } else { 0 });
        let margins = frame_margins(dpi);
        RECT {
            left: client.left + margins.cxLeftWidth,
            right: client.right - margins.cxRightWidth,
            top: client.top + margins.cyTopHeight,
            bottom: client.bottom - margins.cyBottomHeight,
        }
    } else {
        client
    };
    fill(dc, bounds, palette.canvas_top);
    let fade = RECT {
        top: layout.top + s(44),
        bottom: layout.footer,
        ..bounds
    };
    gradient(dc, fade, palette.canvas_top, palette.canvas_bottom);
    fill(
        dc,
        RECT {
            top: fade.bottom,
            ..bounds
        },
        palette.canvas_bottom,
    );
    fill(
        dc,
        RECT {
            right: layout.rail,
            ..bounds
        },
        palette.rail,
    );
    fill(
        dc,
        RECT {
            left: layout.rail - 1,
            right: layout.rail,
            ..bounds
        },
        palette.border,
    );
    fill(
        dc,
        RECT {
            left: layout.left,
            right: layout.right,
            top: layout.footer,
            bottom: layout.footer + 1,
        },
        palette.border,
    );
    let Some(controls) = app.controls.get() else {
        return;
    };
    let page = app.state.borrow().page;
    let panel = layout.content_panel(page, dpi);
    rounded(dc, panel, s(16), palette.surface, palette.border);
    if page.searchable() {
        let rect = layout.search;
        let stroke = if unsafe { GetFocus() } == controls.search {
            palette.accent
        } else {
            palette.border
        };
        rounded(dc, rect, scale(12, dpi), palette.field, stroke);
        glyph(
            dc,
            (rect.left + scale(17, dpi), (rect.top + rect.bottom) / 2),
            app,
            Glyph::Search,
            palette.muted,
        );
    }
}

fn gradient(dc: HDC, rect: RECT, top: COLORREF, bottom: COLORREF) {
    if top == bottom || rect.top >= rect.bottom {
        return;
    }
    let vertex = |x, y, color| TRIVERTEX {
        x,
        y,
        Red: (color as u16 & 0xff) << 8,
        Green: color as u16 & 0xff00,
        Blue: ((color >> 8) as u16) & 0xff00,
        Alpha: 0,
    };
    let vertices = [
        vertex(rect.left, rect.top, top),
        vertex(rect.right, rect.bottom, bottom),
    ];
    let mesh = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    unsafe {
        GdiGradientFill(
            dc,
            vertices.as_ptr(),
            2,
            std::ptr::from_ref(&mesh).cast(),
            1,
            GRADIENT_FILL_RECT_V,
        )
    };
}

pub(super) fn control_color(app: &App, control: HWND, dc: HDC) -> LRESULT {
    let palette = app.palette.get();
    let (background, foreground) = match app.controls.get() {
        Some(c) if control == c.search => (palette.field, palette.text),
        Some(c) if control == c.navigation => (palette.rail, palette.text),
        Some(c) if control == c.heading => (palette.canvas_top, palette.text),
        Some(c) if control == c.status => (palette.canvas_bottom, palette.muted),
        _ => (palette.surface, palette.text),
    };
    unsafe {
        SetBkColor(dc, background);
        SetTextColor(dc, foreground);
        SetDCBrushColor(dc, background);
        GetStockObject(DC_BRUSH) as LRESULT
    }
}

pub(super) fn draw_item(app: &App, item: &DRAWITEMSTRUCT) -> bool {
    match item.CtlID as u16 {
        NAVIGATION => picker(app, item),
        DEVICES => performance::paint_device_row(app, item),
        RUN | END | OPTIONS => button(app, item),
        DETAILS => performance::paint_metrics(app, item.hDC, item.rcItem),
        DEVICE_HEADING => performance::paint_device_heading(app, item.hDC, item.rcItem),
        _ => return false,
    }
    true
}

fn picker(app: &App, item: &DRAWITEMSTRUCT) {
    let palette = app.palette.get();
    let dc = item.hDC;
    let selected = item.itemState & ODS_SELECTED != 0;
    let rect = item.rcItem;
    fill(dc, rect, palette.rail);
    let index = item.itemID as usize;
    let Some(page) = Page::from_index(index) else {
        return;
    };
    let dpi = app.dpi();
    let s = |value| scale(value, dpi);
    let row = RECT {
        top: rect.top + s(2),
        bottom: rect.bottom - s(2),
        ..rect
    };
    let color = if selected {
        rounded(dc, row, s(12), palette.selection, palette.selection);
        palette.selection_text
    } else {
        palette.text
    };
    glyph(
        dc,
        (rect.left + s(19), (rect.top + rect.bottom) / 2),
        app,
        match page {
            Page::Processes => Glyph::Processes,
            Page::Performance => Glyph::Performance,
            Page::History => Glyph::History,
            Page::Startup => Glyph::Startup,
            Page::Users => Glyph::Users,
            Page::Details => Glyph::Details,
            Page::Services => Glyph::Services,
            Page::Settings => Glyph::Settings,
        },
        if selected { color } else { palette.muted },
    );
    text(
        dc,
        page.nav_label(),
        RECT {
            left: rect.left + s(35),
            right: rect.right - s(8),
            ..row
        },
        if selected {
            app.strong_font.get()
        } else {
            app.font.get()
        },
        color,
        DT_LEFT,
    );
    focus(dc, row, item.itemState);
}

fn button(app: &App, item: &DRAWITEMSTRUCT) {
    let palette = app.palette.get();
    let dpi = app.dpi();
    let s = |value| scale(value, dpi);
    let dc = item.hDC;
    let rect = item.rcItem;
    let state = item.itemState;
    let active = state & ODS_SELECTED != 0;
    let hot =
        state & ODS_HOTLIGHT != 0 || send(item.hwndItem, BM_GETSTATE, 0, 0) & BST_HOT as isize != 0;
    let enabled = state & ODS_DISABLED == 0;
    let fill_color = if active {
        palette.selection
    } else if hot && enabled {
        palette.field
    } else {
        palette.surface
    };
    let stroke = if hot && enabled {
        palette.accent
    } else {
        palette.border
    };
    fill(dc, rect, palette.canvas_top);
    rounded(dc, rect, s(12), fill_color, stroke);
    let color = if active {
        palette.selection_text
    } else if enabled {
        palette.text
    } else {
        palette.muted
    };
    let id = item.CtlID as u16;
    glyph(
        dc,
        (
            if id == OPTIONS {
                (rect.left + rect.right) / 2
            } else {
                rect.left + s(17)
            },
            (rect.top + rect.bottom) / 2,
        ),
        app,
        match id {
            RUN => Glyph::NewWindow,
            END => match app.state.borrow().page {
                Page::History => Glyph::Delete,
                Page::Processes if window_text(item.hwndItem) == crate::i18n::text("重新启动") => {
                    Glyph::Restart
                }
                Page::Processes | Page::Details => Glyph::Blocked,
                Page::Startup | Page::Services => match window_text(item.hwndItem).as_str() {
                    caption
                        if [crate::i18n::text("禁用"), crate::i18n::text("停止服务")]
                            .contains(&caption) =>
                    {
                        Glyph::Blocked
                    }
                    _ => Glyph::Play,
                },
                _ => Glyph::Disconnect,
            },
            _ => Glyph::More,
        },
        color,
    );
    if id != OPTIONS {
        text(
            dc,
            &window_text(item.hwndItem),
            RECT {
                left: rect.left + s(29),
                right: rect.right - s(6),
                ..rect
            },
            app.font.get(),
            color,
            DT_LEFT,
        );
    }
    focus(dc, rect, state);
}

pub(super) fn watch_search_focus(search: HWND) {
    unsafe { SetWindowSubclass(search, Some(search_proc), 0, 0) };
}

unsafe extern "system" fn search_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match message {
            WM_SETFOCUS | WM_KILLFOCUS => {
                let parent = GetParent(window);
                if let Some(app) = super::app(parent) {
                    let layout = Layout::new(app.client(), app.dpi());
                    InvalidateRect(parent, &layout.search, 0);
                }
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(window, Some(search_proc), subclass);
            }
            _ => {}
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

pub(super) fn text(
    dc: HDC,
    content: &str,
    mut rect: RECT,
    font: HFONT,
    color: COLORREF,
    align: u32,
) {
    if content.is_empty() {
        return;
    }
    let content = wide(content);
    unsafe {
        let previous = if font.is_null() {
            font
        } else {
            SelectObject(dc, font)
        };
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            content.as_ptr(),
            content.len() as i32 - 1,
            &mut rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
    }
}

pub(super) fn fill(dc: HDC, rect: RECT, color: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, &rect, GetStockObject(DC_BRUSH));
    }
}

pub(super) fn rounded(dc: HDC, rect: RECT, diameter: i32, background: COLORREF, border: COLORREF) {
    unsafe {
        let pen = SelectObject(dc, GetStockObject(DC_PEN));
        let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
        SetDCPenColor(dc, border);
        SetDCBrushColor(dc, background);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            diameter,
            diameter,
        );
        SelectObject(dc, brush);
        SelectObject(dc, pen);
    }
}

pub(super) fn focus(dc: HDC, mut rect: RECT, state: u32) {
    if state & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS {
        unsafe {
            InflateRect(&mut rect, -3, -3);
            DrawFocusRect(dc, &rect);
        }
    }
}

// Unicode assignments from Microsoft's Segoe Fluent Icons catalog.
#[derive(Clone, Copy)]
enum Glyph {
    Processes,
    Performance,
    History,
    Startup,
    Users,
    Details,
    Services,
    Settings,
    Search,
    NewWindow,
    Blocked,
    Restart,
    Delete,
    Play,
    Disconnect,
    More,
}

impl Glyph {
    fn symbol(self) -> &'static str {
        match self {
            Self::Processes => "\u{f246}",
            Self::Performance => "\u{e9d9}",
            Self::History => "\u{e917}",
            Self::Startup => "\u{ec4a}",
            Self::Users => "\u{e716}",
            Self::Details => "\u{e8fd}",
            Self::Services => "\u{ea86}",
            Self::Settings => "\u{e713}",
            Self::Search => "\u{e721}",
            Self::NewWindow => "\u{f036}",
            Self::Blocked => "\u{e733}",
            Self::Restart => "\u{e72c}",
            Self::Delete => "\u{e74d}",
            Self::Play => "\u{e768}",
            Self::Disconnect => "\u{e8f8}",
            Self::More => "\u{e712}",
        }
    }
}

pub(super) fn create_icon_font(dpi: u32, size: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -scale(size, dpi),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            windows_sys::core::w!("Segoe Fluent Icons"),
        )
    }
}

fn glyph(dc: HDC, (x, y): (i32, i32), app: &App, icon: Glyph, color: COLORREF) {
    let half = scale(12, app.dpi());
    text(
        dc,
        icon.symbol(),
        RECT {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        },
        app.icon_font.get(),
        color,
        DT_CENTER,
    );
}

#[cfg(test)]
#[path = "../../../tests/task-manager/style-icons.rs"]
mod icon_tests;

pub(super) const fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
    (red as u32) | (green as u32) << 8 | (blue as u32) << 16
}
