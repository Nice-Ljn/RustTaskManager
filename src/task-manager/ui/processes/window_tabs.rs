use crate::model::ProcessId;
use std::{
    io,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    UI::Accessibility::*,
};

pub(super) fn report(id: ProcessId, hwnd: isize) -> io::Result<String> {
    let _process = crate::actions::live_process(id, 0)?;
    let owner = || {
        let mut pid = 0;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                hwnd as _, &mut pid,
            )
        };
        pid == id.pid && pid != 0
    };
    if !owner() {
        return Err(io::Error::other(crate::i18n::text("窗口已关闭")));
    }
    let text = collect(HWND(hwnd as _)).map_err(|e| io::Error::other(e.to_string()))?;
    if !owner() {
        return Err(io::Error::other(crate::i18n::text("窗口已改变")));
    }
    Ok(text)
}

fn collect(hwnd: HWND) -> windows::core::Result<String> {
    let api: IUIAutomation2 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)? };
    unsafe {
        api.SetConnectionTimeout(500)?;
        api.SetTransactionTimeout(500)?;
    }
    let walker = unsafe { api.ControlViewWalker()? };
    let root = unsafe { api.ElementFromHandle(hwnd)? };
    let mut pending = vec![(root, 0usize)];
    let mut titles = Vec::new();
    let mut seen = 0;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut truncated = false;
    while let Some((element, depth)) = pending.pop() {
        seen += 1;
        if seen > 384 || Instant::now() >= deadline || titles.len() >= 20 {
            truncated = true;
            break;
        }
        if depth != 0
            && let Ok(next) = unsafe { walker.GetNextSiblingElement(&element) }
        {
            pending.push((next, depth));
        }
        let Ok(kind) = (unsafe { element.CurrentControlType() }) else {
            continue;
        };
        if kind == UIA_TabItemControlTypeId {
            if let Ok(name) = unsafe { element.CurrentName() } {
                let name: String = name
                    .to_string()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect();
                if !name.trim().is_empty() {
                    titles.push(name);
                }
            }
        } else if depth < 22
            && kind != UIA_DocumentControlTypeId
            && let Ok(first) = unsafe { walker.GetFirstChildElement(&element) }
        {
            pending.push((first, depth + 1));
        }
    }
    if truncated {
        titles.push(crate::i18n::text("（仅显示已读取的部分）").into());
    }
    Ok(if titles.is_empty() {
        crate::i18n::text("窗口未公开标签页名称。").into()
    } else {
        titles.join("\n")
    })
}
