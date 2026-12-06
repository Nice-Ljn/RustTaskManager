use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

#[test]
fn session_dialog_masks_password_and_only_returns_explicitly_accepted_input() {
    for (connect, accept) in [(true, true), (false, true), (false, false)] {
        let mut state = State {
            connect,
            text: None,
        };
        let template = template("Session test", connect);
        let window = unsafe {
            CreateDialogIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                null_mut(),
                Some(dialog_proc),
                &mut state as *mut State as LPARAM,
            )
        };
        assert!(!window.is_null());
        let edit = unsafe { GetDlgItem(window, 600) };
        let style = unsafe { GetWindowLongW(edit, GWL_STYLE) } as u32;
        assert_eq!(style & ES_PASSWORD as u32 != 0, connect);
        win::set_text(edit, "测试 input");
        unsafe {
            SendMessageW(
                window,
                WM_COMMAND,
                if accept { IDOK } else { IDCANCEL } as usize,
                0,
            )
        };
        if accept {
            assert_eq!(
                crate::win::from_wide(state.text.as_ref().unwrap().text()),
                "测试 input"
            );
        } else {
            assert!(state.text.is_none());
        }
        unsafe { DestroyWindow(window) };
    }
}
