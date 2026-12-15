use super::{App, Field, column_options, send};
use crate::{
    actions::{push_dword, push_text},
    panels::Page,
    win::wide,
};
use std::io;
use windows_sys::Win32::{
    Foundation::*,
    UI::{Controls::*, WindowsAndMessaging::*},
};

const LIST: i32 = 701;
const FIXED_NAME: i32 = 702;

#[cfg(test)]
#[path = "../../../../tests/task-manager/detail-columns.rs"]
mod tests;

struct Choices {
    options: Vec<(usize, Field, bool)>,
    mask: u64,
}

impl Choices {
    fn new(mask: u64) -> Self {
        let mut options: Vec<_> = column_options(Page::Details).collect();
        options.sort_by_key(|(_, field, _)| field.details_order());
        Self { options, mask }
    }

    fn read(&self, list: HWND) -> u64 {
        self.options
            .iter()
            .enumerate()
            .fold(0, |mask, (i, (bit, _, default))| {
                let state = send(list, LVM_GETITEMSTATE, i, LVIS_STATEIMAGEMASK as LPARAM);
                let visible = state >> 12 == 2;
                mask | (u64::from(visible ^ default) << bit)
            })
    }
}

pub(super) fn choose(app: &App, mask: u64) -> io::Result<Option<u64>> {
    let mut choices = Choices::new(mask);
    let template = template();
    let result = unsafe {
        DialogBoxIndirectParamW(
            app.instance,
            template.as_ptr().cast(),
            app.window.get(),
            Some(dialog),
            (&mut choices as *mut Choices) as LPARAM,
        )
    };
    match result {
        -1 => Err(io::Error::last_os_error()),
        1 => Ok(Some(choices.mask)),
        _ => Ok(None),
    }
}

fn template() -> Vec<u32> {
    let mut words = Vec::new();
    push_dword(
        &mut words,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_SETFONT as u32,
    );
    push_dword(&mut words, 0);
    words.extend([4, 0, 0, 240, 244, 0, 0]);
    push_text(&mut words, crate::i18n::text("选择列"));
    words.push(9);
    push_text(&mut words, "Segoe UI");
    for (id, style, rect, caption) in [
        (
            FIXED_NAME as u16,
            WS_DISABLED | BS_CHECKBOX as u32,
            [9, 6, 222, 12],
            Field::Name.title(Page::Details),
        ),
        (
            LIST as u16,
            WS_TABSTOP | WS_BORDER | WS_VSCROLL | LVS_REPORT | LVS_NOCOLUMNHEADER | LVS_SINGLESEL,
            [8, 22, 224, 194],
            "",
        ),
        (
            IDOK as u16,
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            [119, 222, 54, 15],
            crate::i18n::text("确定"),
        ),
        (
            IDCANCEL as u16,
            WS_TABSTOP,
            [178, 222, 54, 15],
            crate::i18n::text("取消"),
        ),
    ] {
        if !words.len().is_multiple_of(2) {
            words.push(0);
        }
        push_dword(&mut words, WS_CHILD | WS_VISIBLE | style);
        push_dword(&mut words, 0);
        words.extend(rect);
        words.push(id);
        if id == LIST as u16 {
            push_text(&mut words, "SysListView32");
        } else {
            words.extend([0xffff, 0x80]);
        }
        push_text(&mut words, caption);
        words.push(0);
    }
    words
        .chunks(2)
        .map(|pair| u32::from(pair[0]) | (u32::from(*pair.get(1).unwrap_or(&0)) << 16))
        .collect()
}

unsafe extern "system" fn dialog(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    let list = unsafe { GetDlgItem(window, LIST) };
    if msg == WM_INITDIALOG {
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, lp);
            CheckDlgButton(window, FIXED_NAME, BST_CHECKED);
        }
        let choices = unsafe { &*(lp as *const Choices) };
        send(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as LPARAM,
        );
        let mut bounds = RECT::default();
        unsafe { GetClientRect(list, &mut bounds) };
        let col = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx: bounds.right - unsafe { GetSystemMetrics(SM_CXVSCROLL) },
            ..Default::default()
        };
        send(
            list,
            LVM_INSERTCOLUMNW,
            0,
            (&col as *const LVCOLUMNW) as LPARAM,
        );
        for (i, (bit, field, default)) in choices.options.iter().enumerate() {
            let mut title = wide(field.title(Page::Details));
            let item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: i as i32,
                pszText: title.as_mut_ptr(),
                ..Default::default()
            };
            send(
                list,
                LVM_INSERTITEMW,
                0,
                (&item as *const LVITEMW) as LPARAM,
            );
            let checked = default ^ (choices.mask & (1u64 << bit) != 0);
            let state = LVITEMW {
                stateMask: LVIS_STATEIMAGEMASK,
                state: if checked { 2 << 12 } else { 1 << 12 },
                ..Default::default()
            };
            send(
                list,
                LVM_SETITEMSTATE,
                i,
                (&state as *const LVITEMW) as LPARAM,
            );
        }
        return 1;
    }
    if msg == WM_COMMAND {
        match (wp & 0xffff) as i32 {
            IDOK => {
                let data = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut Choices;
                if !data.is_null() {
                    unsafe {
                        (*data).mask = (*data).read(list);
                        EndDialog(window, 1);
                    }
                }
                return 1;
            }
            IDCANCEL => {
                unsafe { EndDialog(window, 0) };
                return 1;
            }
            _ => {}
        }
    }
    0
}
