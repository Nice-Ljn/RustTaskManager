use super::*;
use windows_sys::Win32::{Graphics::Gdi::*, UI::Controls::*};

pub(in crate::ui) fn draw(
    app: &super::super::App,
    process: &Process,
    info: &NMLVCUSTOMDRAW,
    column: usize,
) {
    if process.hung {
        return;
    }
    let (symbol, color) = if process.suspended == Some(true) {
        ("\u{e769}", super::super::style::rgb(190, 128, 0))
    } else if process.efficient == Some(true) {
        ("\u{f1e8}", super::super::style::rgb(16, 124, 16))
    } else {
        return;
    };
    draw_symbol(app, info, column, symbol, color, None);
}

pub(in crate::ui) fn isolation(app: &super::super::App, info: &NMLVCUSTOMDRAW, column: usize) {
    draw_symbol(
        app,
        info,
        column,
        "\u{f2ae}",
        app.palette.get().accent,
        Some("AppContainer"),
    );
}

fn draw_symbol(
    app: &super::super::App,
    info: &NMLVCUSTOMDRAW,
    column: usize,
    symbol: &str,
    color: u32,
    label: Option<&str>,
) {
    let palette = app.palette.get();
    let mut rect = RECT {
        top: column as i32,
        left: LVIR_BOUNDS as i32,
        ..Default::default()
    };
    if send(
        info.nmcd.hdr.hwndFrom,
        LVM_GETSUBITEMRECT,
        info.nmcd.dwItemSpec,
        (&mut rect as *mut RECT) as LPARAM,
    ) == 0
        || rect.right - rect.left < 4
    {
        return;
    }
    let dc = info.nmcd.hdc;
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
        // Sample the cell's actual themed selection background before replacing
        // its visible text. The list still exposes the status string to accessibility.
        let background = GetPixel(dc, rect.right - 2, rect.top + 2);
        super::super::style::fill(
            dc,
            rect,
            if background == CLR_INVALID {
                palette.surface
            } else {
                background
            },
        );
        let foreground = if info.nmcd.uItemState & CDIS_SELECTED != 0 && palette.high_contrast {
            palette.selection_text
        } else {
            palette.text
        };
        let color = if palette.high_contrast {
            foreground
        } else {
            color
        };
        let mut icon_rect = rect;
        if let Some(label) = label {
            icon_rect.right = (rect.left + scale(23, app.dpi())).min(rect.right);
            rect.left = icon_rect.right;
            super::super::style::text(dc, label, rect, app.reading_font.get(), foreground, DT_LEFT);
        }
        super::super::style::text(dc, symbol, icon_rect, app.icon_font.get(), color, DT_CENTER);
        RestoreDC(dc, saved);
    }
}
