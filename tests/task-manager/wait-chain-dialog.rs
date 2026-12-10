use super::super::Row;
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

#[test]
fn wait_chain_buttons_follow_the_selected_process_identity() {
    let own = ProcessId {
        pid: std::process::id(),
        started: 1,
    };
    let blocker = ProcessId {
        pid: u32::MAX,
        started: 2,
    };
    let report = Report {
        source: own,
        status: "Test".into(),
        rows: vec![
            Row {
                label: "Thread".into(),
                target: None,
            },
            Row {
                label: "Blocker".into(),
                target: Some(blocker),
            },
            Row {
                label: "Task Manager".into(),
                target: Some(own),
            },
        ],
    };
    let mut state = State {
        report: &report,
        choice: None,
    };
    let layout = template(own.pid);
    let dialog = unsafe {
        CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            layout.as_ptr().cast(),
            null_mut(),
            Some(dialog_proc),
            &mut state as *mut State<'_> as LPARAM,
        )
    };
    assert!(!dialog.is_null());
    let list = unsafe { GetDlgItem(dialog, LIST) };
    let enabled = |id| unsafe { IsWindowEnabled(GetDlgItem(dialog, id)) != 0 };
    assert!(!enabled(LOCATE) && !enabled(END));
    for (index, id, end) in [
        (0, None, false),
        (1, Some(blocker), true),
        (2, Some(own), false),
    ] {
        unsafe {
            SendMessageW(list, LB_SETCURSEL, index, 0);
            SendMessageW(
                dialog,
                WM_COMMAND,
                LIST as usize | (LBN_SELCHANGE as usize) << 16,
                list as LPARAM,
            );
        }
        assert_eq!(selected(list, &report), id);
        assert_eq!(enabled(LOCATE), id.is_some());
        assert_eq!(enabled(END), end);
    }
    assert!(state.choice.is_none());
    unsafe { DestroyWindow(dialog) };
}
