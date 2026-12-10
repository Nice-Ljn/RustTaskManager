use std::io;

use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

use crate::{model::ProcessId, win::wide};

use super::{
    super::{push_dword, push_text},
    Report,
};

const LIST: i32 = 600;
const STATUS: i32 = 601;
const LOCATE: i32 = 602;
const END: i32 = 603;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Locate(ProcessId),
    End(ProcessId),
}

struct State<'a> {
    report: &'a Report,
    choice: Option<Choice>,
}

pub fn show(instance: HINSTANCE, owner: HWND, report: &Report) -> io::Result<Option<Choice>> {
    let mut state = State {
        report,
        choice: None,
    };
    let layout = template(report.source.pid);
    let result = unsafe {
        DialogBoxIndirectParamW(
            instance,
            layout.as_ptr().cast(),
            owner,
            Some(dialog_proc),
            &mut state as *mut State<'_> as LPARAM,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(state.choice)
    }
}

fn template(pid: u32) -> Vec<u32> {
    let mut words = Vec::new();
    push_dword(
        &mut words,
        WS_POPUP
            | WS_CAPTION
            | WS_SYSMENU
            | DS_MODALFRAME as u32
            | DS_SETFONT as u32
            | DS_CENTER as u32,
    );
    push_dword(&mut words, 0);
    words.extend([5, 0, 0, 320, 192, 0, 0]);
    push_text(
        &mut words,
        &crate::local_format!(
            "分析等待链（PID {pid}）",
            "分析等待鏈（PID {pid}）",
            "Analyze wait chain (PID {pid})"
        ),
    );
    words.push(9);
    push_text(&mut words, "Segoe UI");
    let mut item = |style, rect: [u16; 4], id: i32, class, label| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        push_dword(&mut words, WS_CHILD | WS_VISIBLE | style);
        push_dword(&mut words, 0);
        words.extend(rect);
        words.extend([id as u16, 0xffff, class]);
        push_text(&mut words, label);
        words.push(0);
    };
    item(0, [10, 9, 300, 15], STATUS, 0x82, "");
    item(
        WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
        [10, 27, 300, 128],
        LIST,
        0x83,
        "",
    );
    item(
        WS_TABSTOP | WS_DISABLED,
        [114, 165, 68, 16],
        LOCATE,
        0x80,
        crate::i18n::text("转到详细信息"),
    );
    item(
        WS_TABSTOP | WS_DISABLED,
        [188, 165, 62, 16],
        END,
        0x80,
        crate::i18n::text("结束进程…"),
    );
    item(
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        [256, 165, 54, 16],
        IDCANCEL,
        0x80,
        crate::i18n::text("关闭"),
    );
    words
        .chunks(2)
        .map(|w| u32::from(w[0]) | (u32::from(*w.get(1).unwrap_or(&0)) << 16))
        .collect()
}

fn selected(list: HWND, report: &Report) -> Option<ProcessId> {
    let row = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    if row < 0 {
        return None;
    }
    let data = unsafe { SendMessageW(list, LB_GETITEMDATA, row as usize, 0) };
    report
        .rows
        .get(usize::try_from(data).ok()?.checked_sub(1)?)?
        .target
}

fn can_end(id: ProcessId) -> bool {
    id.pid > 4 && id.pid != std::process::id()
}

unsafe extern "system" fn dialog_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if message == WM_INITDIALOG {
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, lparam) };
        let state = unsafe { &*(lparam as *const State<'_>) };
        let list = unsafe { GetDlgItem(window, LIST) };
        unsafe { SetDlgItemTextW(window, STATUS, wide(&state.report.status).as_ptr()) };
        for (index, row) in state.report.rows.iter().enumerate() {
            let item =
                unsafe { SendMessageW(list, LB_ADDSTRING, 0, wide(&row.label).as_ptr() as LPARAM) };
            if item >= 0 {
                unsafe { SendMessageW(list, LB_SETITEMDATA, item as usize, (index + 1) as LPARAM) };
            }
        }
        return 1;
    }
    if message != WM_COMMAND {
        return 0;
    }
    let state = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut State<'_> };
    let Some(state) = (unsafe { state.as_mut() }) else {
        return 0;
    };
    let list = unsafe { GetDlgItem(window, LIST) };
    match (wparam & 0xffff) as i32 {
        LIST if (wparam >> 16) as u32 == LBN_SELCHANGE => {
            let target = selected(list, state.report);
            unsafe {
                EnableWindow(GetDlgItem(window, LOCATE), i32::from(target.is_some()));
                EnableWindow(
                    GetDlgItem(window, END),
                    i32::from(target.is_some_and(can_end)),
                );
            }
        }
        LOCATE | END => {
            if let Some(id) = selected(list, state.report) {
                state.choice = if (wparam & 0xffff) as i32 == LOCATE {
                    Some(Choice::Locate(id))
                } else if can_end(id) {
                    Some(Choice::End(id))
                } else {
                    None
                };
                if state.choice.is_some() {
                    unsafe { EndDialog(window, 1) };
                }
            }
        }
        IDCANCEL => {
            unsafe { EndDialog(window, 0) };
        }
        _ => return 0,
    }
    1
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/wait-chain-dialog.rs"]
mod tests;
