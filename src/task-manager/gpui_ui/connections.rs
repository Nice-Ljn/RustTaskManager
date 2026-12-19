use super::{Context, Monitor, bytes, endpoints};
use endpoints::{Endpoint, TABLES};
use std::collections::HashMap;
use std::net::SocketAddr;

pub(super) const HEADERS: &[(&str, f32)] = &[
    ("进程", 230.),
    ("PID", 80.),
    ("协议", 100.),
    ("本地地址", 185.),
    ("本地端口", 100.),
    ("远程地址", 200.),
    ("远程端口", 100.),
    ("状态", 130.),
    ("进程总速率", 150.),
];

type Owners = HashMap<u32, (String, Option<u64>)>;
type Snapshot = [Result<Vec<Endpoint>, u32>; TABLES.len()];

#[derive(Default)]
pub(super) struct Connections {
    busy: bool,
    epoch: u64,
    loaded: bool,
    errors: Vec<String>,
    entries: Vec<Entry>,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Key {
    table: usize,
    pid: u32,
    local: SocketAddr,
    remote: Option<SocketAddr>,
}

struct Entry {
    key: Key,
    cells: Vec<String>,
}

fn address(socket: SocketAddr) -> String {
    match socket {
        SocketAddr::V6(v6) if v6.scope_id() != 0 => format!("{}%{}", v6.ip(), v6.scope_id()),
        _ => socket.ip().to_string(),
    }
}

fn entry(table: usize, endpoint: Endpoint, owners: &Owners) -> Entry {
    let Endpoint {
        pid,
        local,
        remote,
        status,
    } = endpoint;
    let (name, rate) = match owners.get(&pid) {
        _ if pid == 0 => ("无所属进程".into(), None),
        Some((name, rate)) => (name.clone(), *rate),
        None => (format!("进程 {pid}"), None),
    };
    let (peer, port) = match remote {
        Some(addr) => (address(addr), addr.port().to_string()),
        None => (
            if TABLES[table].1 {
                "等待连接"
            } else {
                "无固定对端"
            }
            .into(),
            "不适用".into(),
        ),
    };
    let cells = vec![
        name,
        pid.to_string(),
        TABLES[table].0.into(),
        address(local),
        local.port().to_string(),
        peer,
        port,
        status.into(),
        rate.map_or_else(|| "不可用".into(), |n| bytes(Some(n), true)),
    ];
    Entry {
        key: Key {
            table,
            pid,
            local,
            remote,
        },
        cells,
    }
}

impl Connections {
    pub(super) fn release(&mut self) {
        *self = Self {
            busy: self.busy,
            epoch: self.epoch.wrapping_add(1),
            ..Default::default()
        };
    }

    pub(super) fn rows(&self) -> Vec<Vec<String>> {
        self.entries.iter().map(|e| e.cells.clone()).collect()
    }

    pub(super) fn message(&self, count: usize) -> String {
        if !self.loaded {
            return "正在读取连接…".into();
        }
        if self.errors.is_empty() {
            format!("连接与监听端点   {count} 项    速率为进程合计，同一 PID 的多行请勿累加")
        } else {
            format!(
                "{count} 项    以下表读取失败，保留上次结果（Windows 错误）   {}",
                self.errors.join("、")
            )
        }
    }

    fn apply(&mut self, snapshot: Snapshot, owners: &Owners) {
        self.errors.clear();
        self.loaded = true;
        // Keep surviving rows in place across idle intervals, state changes and reordered reads.
        // Never replace a failed family with an empty result or relabel its stale PID.
        let order: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.key, i))
            .collect();
        let mut next: Vec<_> = self
            .entries
            .drain(..)
            .filter(|e| snapshot[e.key.table].is_err())
            .collect();
        for (table, result) in snapshot.into_iter().enumerate() {
            match result {
                Ok(endpoints) => {
                    next.extend(endpoints.into_iter().map(|e| entry(table, e, owners)))
                }
                Err(code) => self.errors.push(format!("{} ({code})", TABLES[table].0)),
            }
        }
        next.sort_by_cached_key(|e| order.get(&e.key).copied().unwrap_or(usize::MAX));
        self.entries = next;
    }
}

impl Monitor {
    pub(super) fn refresh_connections(&mut self, cx: &mut Context<Self>) {
        if self.ui.tab != 4 || self.connections.busy {
            return;
        }
        self.connections.busy = true;
        let epoch = self.connections.epoch;
        let owners: Owners = self
            .table
            .read(cx)
            .delegate()
            .items
            .iter()
            .map(|p| (p.id.pid, (p.label().to_owned(), p.network)))
            .collect();
        cx.spawn(async move |view, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(
                    async move { TABLES.map(|(_, tcp, family)| endpoints::snapshot(tcp, family)) },
                )
                .await;
            let _ = view.update(cx, |this, cx| {
                this.connections.busy = false;
                if this.ui.tab == 4 {
                    if epoch != this.connections.epoch {
                        this.refresh_connections(cx);
                        return;
                    }
                    this.connections.apply(snapshot, &owners);
                    this.update_page_rows(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-connections.rs"]
mod tests;
