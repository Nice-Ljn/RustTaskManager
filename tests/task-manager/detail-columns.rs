use super::*;
use crate::win;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

#[test]
fn chooser_stages_multiple_columns_in_windows_order_and_honors_cancel() {
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    assert_ne!(unsafe { InitCommonControlsEx(&controls) }, 0);
    let template = template();
    let original = 1u64 << 63;
    for button in [IDCANCEL, IDOK] {
        let mut choices = Choices::new(original);
        let window = unsafe {
            CreateDialogIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                null_mut(),
                Some(dialog),
                &mut choices as *mut _ as LPARAM,
            )
        };
        assert!(!window.is_null());
        let fixed = unsafe { GetDlgItem(window, FIXED_NAME) };
        assert_eq!(win::window_text(fixed), Field::Name.title(Page::Details));
        assert_eq!(send(fixed, BM_GETCHECK, 0, 0), BST_CHECKED as isize);
        assert_eq!(unsafe { IsWindowEnabled(fixed) }, 0);
        let list = unsafe { GetDlgItem(window, LIST) };
        assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 64);
        for (i, (field, _)) in super::super::data::WINDOWS_DETAILS[1..].iter().enumerate() {
            let mut buffer = [0; 120];
            let mut item = LVITEMW {
                pszText: buffer.as_mut_ptr(),
                cchTextMax: buffer.len() as i32,
                ..Default::default()
            };
            send(list, LVM_GETITEMTEXTW, i, &mut item as *mut _ as LPARAM);
            assert_eq!(win::from_wide(&buffer), field.title(Page::Details));
        }
        assert_eq!(choices.read(list), original);
        let mut changed = original;
        for i in [0, 1, choices.options.len() - 1] {
            let before = send(list, LVM_GETITEMSTATE, i, LVIS_STATEIMAGEMASK as LPARAM);
            let item = LVITEMW {
                stateMask: LVIS_STATEIMAGEMASK,
                state: if before == 2 << 12 { 1 << 12 } else { 2 << 12 },
                ..Default::default()
            };
            send(list, LVM_SETITEMSTATE, i, &item as *const _ as LPARAM);
            changed ^= 1 << choices.options[i].0;
        }
        assert_eq!(choices.mask, original);
        send(window, WM_COMMAND, button as usize, 0);
        assert_eq!(
            choices.mask,
            if button == IDOK { changed } else { original }
        );
        unsafe { DestroyWindow(window) };
    }
}
