use super::*;
use crate::ui::icons;
use std::ptr::null_mut;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

#[test]
fn fluent_symbols_exist_and_application_icon_is_embedded() {
    let symbols = [
        Glyph::Processes,
        Glyph::Performance,
        Glyph::History,
        Glyph::Startup,
        Glyph::Users,
        Glyph::Details,
        Glyph::Services,
        Glyph::Settings,
        Glyph::Search,
        Glyph::NewWindow,
        Glyph::Blocked,
        Glyph::Delete,
        Glyph::Play,
        Glyph::Disconnect,
        Glyph::More,
    ];
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        assert!(!dc.is_null());
        for dpi in [96, 120, 144, 192] {
            let font = create_icon_font(dpi, 16);
            assert!(!font.is_null());
            let old = SelectObject(dc, font);
            let mut face = [0u16; 64];
            GetTextFaceW(dc, face.len() as i32, face.as_mut_ptr());
            assert_eq!(crate::win::from_wide(&face), "Segoe Fluent Icons");
            for glyph in symbols {
                let symbol = wide(glyph.symbol());
                let mut index = 0xffff;
                assert_ne!(
                    GetGlyphIndicesW(
                        dc,
                        symbol.as_ptr(),
                        1,
                        &mut index,
                        GGI_MARK_NONEXISTING_GLYPHS
                    ),
                    u32::MAX
                );
                assert_ne!(index, 0xffff);
                let mut size = SIZE::default();
                assert_ne!(GetTextExtentPoint32W(dc, symbol.as_ptr(), 1, &mut size), 0);
                assert!(size.cx > 0 && size.cx <= scale(24, dpi));
                assert!(size.cy > 0 && size.cy <= scale(24, dpi));
            }
            SelectObject(dc, old);
            DeleteObject(font);
        }
        DeleteDC(dc);
        let embedded = LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as *const u16);
        assert!(
            !embedded.is_null(),
            "the executable needs an embedded fallback"
        );
        let icon = icons::application_icon(GetModuleHandleW(std::ptr::null()));
        assert!(
            !icon.is_null(),
            "the executable needs an embedded application icon"
        );
        let mut info = ICONINFO::default();
        assert_ne!(GetIconInfo(icon, &mut info), 0);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
    }
}
