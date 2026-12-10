use super::{App, actions, win};
use std::{path::Path, ptr::null_mut};
use windows_sys::Win32::UI::Controls::*;

pub(super) fn show(app: &App, path: &Path) {
    let owner = app.window.get();
    let title = win::wide(crate::i18n::text(win::TITLE));
    let heading = win::wide(crate::i18n::text("已保存内存转储"));
    let location = win::wide(&path.to_string_lossy());
    let open = win::wide(crate::i18n::text("打开文件位置"));
    let copy = win::wide(crate::i18n::text("复制路径"));
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: 101,
            pszButtonText: open.as_ptr(),
        },
        TASKDIALOG_BUTTON {
            nButtonID: 102,
            pszButtonText: copy.as_ptr(),
        },
    ];
    let dialog = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        dwCommonButtons: TDCBF_CLOSE_BUTTON,
        pszWindowTitle: title.as_ptr(),
        pszMainInstruction: heading.as_ptr(),
        pszContent: location.as_ptr(),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: windows_sys::Win32::UI::WindowsAndMessaging::IDCLOSE,
        ..Default::default()
    };
    let mut selected = 0;
    if unsafe { TaskDialogIndirect(&dialog, &mut selected, null_mut(), null_mut()) } < 0 {
        win::message(owner, &path.display().to_string(), false);
    } else if selected == 101 {
        if let Err(e) = actions::open_path_location(owner, path.as_os_str()) {
            win::message(owner, &e.to_string(), true);
        }
    } else if selected == 102 {
        win::copy_text(owner, &path.to_string_lossy());
    }
}
