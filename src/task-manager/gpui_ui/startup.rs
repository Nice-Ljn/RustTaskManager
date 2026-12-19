use super::*;
use crate::panels::{
    PanelData,
    startup::{self as inventory, Entry, Status},
};
use gpui::WeakEntity;
use gpui_component::{Disableable, switch::Switch};
use std::sync::Arc;
use windows_sys::Win32::{
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    UI::Input::KeyboardAndMouse::GetActiveWindow,
};

#[derive(Default)]
pub(super) struct State {
    // Serialized readbacks prevent older inventory snapshots from undoing newer changes.
    pending: VecDeque<(Entry, bool)>,
    pub(super) message: Option<String>,
}

#[derive(Default)]
pub(super) struct Controls {
    entries: Arc<[Entry]>,
    monitor: Option<WeakEntity<Monitor>>,
    pending: Vec<inventory::ItemId>,
}

impl State {
    fn enqueue(&mut self, entry: Entry, enabled: bool) -> bool {
        if editable(entry.status) != Some(!enabled)
            || self.pending.iter().any(|(item, _)| item.same_item(&entry))
        {
            return false;
        }
        self.pending.push_back((entry, enabled));
        true
    }

    fn pending_ids(&self) -> Vec<inventory::ItemId> {
        self.pending.iter().map(|(item, _)| item.id()).collect()
    }

    pub(super) fn controls(
        &self,
        entries: &Arc<[Entry]>,
        monitor: WeakEntity<Monitor>,
    ) -> Controls {
        Controls {
            entries: entries.clone(),
            monitor: Some(monitor),
            pending: self.pending_ids(),
        }
    }
}

// Keep an index into this exact inventory with the sorted and filtered display cells.
// Display names and command lines are not unique, even within one startup source.
pub(super) fn rows(entries: &[Entry]) -> Vec<Vec<String>> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            vec![
                entry.name.to_string(),
                entry.publisher.as_deref().unwrap_or("—").into(),
                entry.status.title().into(),
                match entry.impact_level() {
                    None => "未测量",
                    Some(0) => "无",
                    Some(1) => "低",
                    Some(2) => "中",
                    Some(_) => "高",
                }
                .into(),
                entry.source().into(),
                entry.command.to_string(),
                index.to_string(),
            ]
        })
        .collect()
}

fn editable(status: Status) -> Option<bool> {
    match status {
        Status::Enabled => Some(true),
        Status::Disabled => Some(false),
        _ => None,
    }
}

impl Controls {
    fn entry(&self, row: &[String]) -> Option<&Entry> {
        self.entries.get(row.get(6)?.parse::<usize>().ok()?)
    }

    pub(super) fn cell(&self, row: &[String], _: usize, _: &App) -> gpui::Div {
        let Some(entry) = self.entry(row) else {
            return div().child("不可用");
        };
        let Some(checked) = editable(entry.status) else {
            return div().text_sm().child(entry.status.title());
        };
        let Some(monitor) = self.monitor.clone() else {
            return div().child(entry.status.title());
        };
        let pending = self.pending.contains(&entry.id());
        // A sorted row index can move to another registration and replay its animation.
        let id =
            gpui::SharedString::from(format!("startup-switch:{}:{}", entry.source(), entry.key));
        let entry = entry.clone();
        div().h_flex().child(
            Switch::new(id)
                .small()
                .checked(checked)
                .disabled(pending)
                .label(if pending {
                    "更新中"
                } else {
                    entry.status.title()
                })
                .tooltip(if pending {
                    "正在更新启动状态"
                } else if checked {
                    "禁用开机启动"
                } else {
                    "启用开机启动"
                })
                .on_click(move |enabled, _, cx| {
                    let _ = monitor.update(cx, |this, cx| {
                        this.toggle_startup(entry.clone(), *enabled, cx)
                    });
                }),
        )
    }
}

fn apply_change(entry: &Entry, enabled: bool, owner: usize) -> io::Result<bool> {
    if let Some(action) = inventory::machine_request(entry, enabled) {
        action.run(owner as _)
    } else {
        inventory::change(entry, enabled).map(|()| true)
    }
}

fn change_and_verify(
    entry: &Entry,
    enabled: bool,
    apply: impl FnOnce(&Entry, bool) -> io::Result<bool>,
    read: impl FnOnce() -> Arc<[Entry]>,
) -> (Arc<[Entry]>, String) {
    let result = apply(entry, enabled);
    let entries = read();
    let status = entries
        .iter()
        .find(|e| e.same_item(entry) && e.command == entry.command)
        .map(|e| e.status);
    let message = match result {
        Ok(false) => "已取消更改".to_owned(),
        Err(error) => format!("更改失败 · {error}"),
        Ok(true) => match status {
            Some(state) if editable(state) == Some(enabled) => state.title().to_owned(),
            Some(state) => format!("Windows 未保留更改 · 当前状态为{}", state.title()),
            None => "启动项已更改或移除，无法核实状态".into(),
        },
    };
    (entries, format!("{} · {message}", entry.name))
}

impl Monitor {
    fn toggle_startup(&mut self, entry: Entry, enabled: bool, cx: &mut Context<Self>) {
        if self.page != Page::Startup || !self.startup.enqueue(entry, enabled) {
            return;
        }
        if self.startup.pending.len() == 1 {
            self.startup.message = None;
            self.dispatch_startup(cx);
        }
        self.update_page_rows(cx);
        cx.notify();
    }

    fn dispatch_startup(&mut self, cx: &mut Context<Self>) {
        let Some((entry, enabled)) = self.startup.pending.front().cloned() else {
            return;
        };
        if self.startup.message.is_none() {
            self.startup.message = Some(format!("正在更新 {}…", entry.name));
        }
        // Resolve the owning window on the foreground UI thread before dispatching UAC.
        let owner = unsafe { GetActiveWindow() } as usize;
        cx.spawn(async move |view, cx| {
            let (entries, message) = cx
                .background_executor()
                .spawn(async move {
                    let com =
                        unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) }
                            >= 0;
                    let result = change_and_verify(
                        &entry,
                        enabled,
                        |e, on| apply_change(e, on, owner),
                        inventory::enumerate,
                    );
                    if com {
                        unsafe { CoUninitialize() };
                    }
                    result
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.startup.pending.pop_front();
                this.startup.message = Some(message);
                this.dispatch_startup(cx);
                if this.page == Page::Startup {
                    if let Some(data) = &this.page_data {
                        data.replace_startup(entries.clone());
                    }
                    this.panel = PanelData::Startup(entries);
                    this.update_page_rows(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-startup.rs"]
mod tests;
