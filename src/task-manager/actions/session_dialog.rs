use super::{push_dword, push_text};
use crate::{panels::sessions::User, win};
use std::io;
use windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT;
use windows_sys::Win32::{
    Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::*,
};

pub struct Input(Vec<u16>);
impl Input {
    pub fn text(&self) -> &[u16] {
        &self.0
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        for word in &mut self.0 {
            unsafe { std::ptr::write_volatile(word, 0) };
        }
    }
}

struct State {
    connect: bool,
    text: Option<Input>,
}

pub fn prompt(
    instance: HINSTANCE,
    owner: HWND,
    user: &User,
    connect: bool,
) -> io::Result<Option<Input>> {
    let title = format!(
        "{} - {}",
        if connect {
            crate::i18n::text("连接用户")
        } else {
            crate::i18n::text("发送消息")
        },
        user.account
    );
    let mut state = State {
        connect,
        text: None,
    };
    let template = template(&title, connect);
    let result = unsafe {
        DialogBoxIndirectParamW(
            instance,
            template.as_ptr().cast(),
            owner,
            Some(dialog_proc),
            &mut state as *mut _ as LPARAM,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(state.text)
    }
}

fn template(title: &str, connect: bool) -> Vec<u32> {
    let mut words = Vec::new();
    push_dword(
        &mut words,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_SETFONT as u32,
    );
    push_dword(&mut words, 0);
    let height = if connect { 80 } else { 160 };
    words.extend([4, 0, 0, 300, height, 0, 0]);
    push_text(&mut words, title);
    words.push(9);
    push_text(&mut words, "Segoe UI");
    let mut item = |style, rect: [u16; 4], id, class, text| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        push_dword(&mut words, WS_CHILD | WS_VISIBLE | style);
        push_dword(&mut words, 0);
        words.extend(rect);
        words.extend([id, 0xffff, class]);
        push_text(&mut words, text);
        words.push(0);
    };
    item(
        0,
        [10, 8, 280, 12],
        0xffff,
        0x82,
        if connect {
            crate::i18n::text("密码")
        } else {
            crate::i18n::text("消息")
        },
    );
    item(
        WS_TABSTOP
            | WS_BORDER
            | if connect {
                ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32
            } else {
                ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32 | WS_VSCROLL
            },
        [10, 24, 280, height - 54],
        600,
        0x81,
        "",
    );
    item(
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        [174, height - 23, 54, 15],
        IDOK as u16,
        0x80,
        if connect {
            crate::i18n::text("连接")
        } else {
            crate::i18n::text("发送")
        },
    );
    item(
        WS_TABSTOP,
        [236, height - 23, 54, 15],
        IDCANCEL as u16,
        0x80,
        crate::i18n::text("取消"),
    );
    words
        .chunks(2)
        .map(|w| u32::from(w[0]) | (u32::from(*w.get(1).unwrap_or(&0)) << 16))
        .collect()
}

unsafe extern "system" fn dialog_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if message == WM_INITDIALOG {
        let state = unsafe { &*(lparam as *const State) };
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, lparam);
            SendMessageW(
                GetDlgItem(window, 600),
                EM_SETLIMITTEXT,
                if state.connect { 256 } else { 16384 },
                0,
            );
        }
        return 1;
    }
    if message != WM_COMMAND {
        return 0;
    }
    match (wparam & 0xffff) as i32 {
        IDOK => {
            let state = unsafe { &mut *(GetWindowLongPtrW(window, GWLP_USERDATA) as *mut State) };
            let edit = unsafe { GetDlgItem(window, 600) };
            let length = unsafe { GetWindowTextLengthW(edit) }.max(0) as usize;
            if length == 0 && !state.connect {
                win::message(window, crate::i18n::text("请输入消息。"), false);
                return 1;
            }
            let mut text = Input(vec![0; length + 1]);
            unsafe {
                GetWindowTextW(edit, text.0.as_mut_ptr(), text.0.len() as i32);
                SetWindowTextW(edit, win::wide("").as_ptr());
            }
            state.text = Some(text);
            unsafe { EndDialog(window, 1) };
            1
        }
        IDCANCEL => {
            unsafe { EndDialog(window, 0) };
            1
        }
        _ => 0,
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/session-dialog.rs"]
mod tests;
