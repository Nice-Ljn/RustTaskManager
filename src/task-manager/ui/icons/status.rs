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
    let palette = app.palette.get();
    let (symbol, color) = if process.suspended == Some(true) {
        ("\u{e769}", super::super::style::rgb(190, 128, 0))
    } else if process.efficient == Some(true) {
        ("\u{f1e8}", super::super::style::rgb(16, 124, 16))
    } else {
        return;
    };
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
        let color = if palette.high_contrast {
            palette.text
        } else {
            color
        };
        super::super::style::text(dc, symbol, rect, app.icon_font.get(), color, DT_CENTER);
        RestoreDC(dc, saved);
    }
}
