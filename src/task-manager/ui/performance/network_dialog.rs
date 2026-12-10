use super::{App, Key, readings, send};
use crate::{
    actions::{push_dword, push_text},
    model::Device,
    win::{self, wide},
};
use std::{cell::Cell, time::Instant};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Controls::*, WindowsAndMessaging::*},
};

pub(super) const SHOW: u16 = 397;
const LIST: i32 = 601;

pub(super) fn counters(device: &Device) -> Vec<(&'static str, String)> {
    let Some(t) = &device.network_totals else {
        return Vec::new();
    };
    let mut rows = vec![(
        "MTU",
        crate::local_format!("{} 字节", "{} 位元組", "{} bytes", t.mtu),
    )];
    for ([rx, tx], [receive, send]) in [
        (
            t.bytes,
            [crate::i18n::text("接收字节"), crate::i18n::text("发送字节")],
        ),
        (
            t.unicast,
            [
                crate::i18n::text("接收单播包"),
                crate::i18n::text("发送单播包"),
            ],
        ),
        (
            t.non_unicast,
            [
                crate::i18n::text("接收非单播包"),
                crate::i18n::text("发送非单播包"),
            ],
        ),
        (
            t.discarded,
            [
                crate::i18n::text("接收丢弃包"),
                crate::i18n::text("发送丢弃包"),
            ],
        ),
        (
            t.errors,
            [
                crate::i18n::text("接收错误包"),
                crate::i18n::text("发送错误包"),
            ],
        ),
    ] {
        rows.extend([(receive, rx.to_string()), (send, tx.to_string())]);
    }
    rows
}

struct State<'a> {
    app: &'a App,
    key: &'a Key,
    previous: Cell<Option<Instant>>,
}

pub(super) fn show(app: &App, key: &Key) {
    let state = State {
        app,
        key,
        previous: Cell::default(),
    };
    let layout = template();
    if unsafe {
        DialogBoxIndirectParamW(
            app.instance,
            layout.as_ptr().cast(),
            app.window.get(),
            Some(dialog),
            &state as *const _ as LPARAM,
        )
    } == -1
    {
        win::message(
            app.window.get(),
            &std::io::Error::last_os_error().to_string(),
            true,
        );
    }
}

fn template() -> Vec<u32> {
    let mut w = Vec::new();
    push_dword(
        &mut w,
        WS_POPUP
            | WS_CAPTION
            | WS_SYSMENU
            | DS_MODALFRAME as u32
            | DS_CENTER as u32
            | DS_SETFONT as u32,
    );
    push_dword(&mut w, 0);
    w.extend([2, 0, 0, 302, 225, 0, 0]);
    push_text(&mut w, crate::i18n::text("网络详细信息"));
    w.push(9);
    push_text(&mut w, "Segoe UI");
    for (id, class, label, rect, style) in [
        (
            LIST,
            "SysListView32",
            "",
            [7, 7, 288, 186],
            WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
        ),
        (
            IDCANCEL,
            "Button",
            crate::i18n::text("关闭"),
            [239, 200, 56, 17],
            BS_DEFPUSHBUTTON as u32,
        ),
    ] {
        if !w.len().is_multiple_of(2) {
            w.push(0);
        }
        push_dword(&mut w, WS_CHILD | WS_VISIBLE | WS_TABSTOP | style);
        push_dword(&mut w, 0);
        w.extend(rect);
        w.push(id as u16);
        push_text(&mut w, class);
        push_text(&mut w, label);
        w.push(0);
    }
    w.chunks(2)
        .map(|p| u32::from(p[0]) | u32::from(*p.get(1).unwrap_or(&0)) << 16)
        .collect()
}

unsafe extern "system" fn dialog(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    let list = unsafe { GetDlgItem(window, LIST) };
    match msg {
        WM_INITDIALOG => {
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, lp) };
            let mut rect = RECT::default();
            unsafe { GetClientRect(list, &mut rect) };
            send(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                0,
                (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as LPARAM,
            );
            for (i, (label, width)) in [
                (crate::i18n::text("属性"), rect.right / 3),
                (crate::i18n::text("值"), rect.right * 2 / 3 - 20),
            ]
            .into_iter()
            .enumerate()
            {
                let mut label = wide(label);
                let col = LVCOLUMNW {
                    mask: LVCF_WIDTH | LVCF_TEXT,
                    cx: width,
                    pszText: label.as_mut_ptr(),
                    ..Default::default()
                };
                send(list, LVM_INSERTCOLUMNW, i, &col as *const _ as LPARAM);
            }
            update(unsafe { &*(lp as *const State<'_>) }, list, true);
            unsafe { SetTimer(window, 1, 500, None) };
        }
        WM_TIMER if wp == 1 => {
            let ptr = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const State<'_>;
            if let Some(state) = unsafe { ptr.as_ref() } {
                update(state, list, false);
            }
        }
        WM_COMMAND if wp & 0xffff == IDCANCEL as usize => {
            unsafe { EndDialog(window, 0) };
        }
        WM_DESTROY => {
            unsafe { KillTimer(window, 1) };
        }
        _ => return 0,
    }
    1
}

fn update(state: &State<'_>, list: HWND, first: bool) {
    let rows = {
        let data = state.app.state.borrow();
        let snap = &data.snapshot;
        if state.previous.replace(snap.time) == snap.time && !first {
            return;
        }
        if let Some(d) = snap
            .devices
            .iter()
            .find(|d| d.kind == state.key.0 && d.id == state.key.1)
        {
            let mut rows = vec![(crate::i18n::text("适配器").to_owned(), d.title.to_string())];
            rows.extend(
                readings(d, snap)
                    .into_iter()
                    .chain(counters(d))
                    .map(|(k, v)| (k.to_owned(), v)),
            );
            rows
        } else {
            vec![(
                crate::i18n::text("状态").into(),
                crate::i18n::text("适配器已断开").into(),
            )]
        }
    };
    let count = send(list, LVM_GETITEMCOUNT, 0, 0) as usize;
    for i in (rows.len()..count).rev() {
        send(list, LVM_DELETEITEM, i, 0);
    }
    for (i, (name, value)) in rows.iter().enumerate() {
        for (sub, text) in [name, value].into_iter().enumerate() {
            let mut text = wide(text);
            let item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: i as i32,
                iSubItem: sub as i32,
                pszText: text.as_mut_ptr(),
                ..Default::default()
            };
            send(
                list,
                if sub == 0 && i >= count {
                    LVM_INSERTITEMW
                } else {
                    LVM_SETITEMTEXTW
                },
                i,
                &item as *const _ as LPARAM,
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/network-dialog.rs"]
mod tests;
