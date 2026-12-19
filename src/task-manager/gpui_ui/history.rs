use super::*;
use crate::panels::{
    PanelData,
    history::{Mode, Summary},
};

const LABELS: [&str; 4] = ["Windows 应用包", "桌面程序", "系统目录", "其他"];
type Values = [Option<u64>; 7];
struct Record {
    name: String,
    key: String,
    values: Values,
}
#[derive(Default)]
pub(super) struct Groups {
    items: [Vec<Record>; 4],
    closed: [bool; 4],
    query: String,
    pub(super) processes: Option<Entity<TableState<Processes>>>,
    bars: Vec<(Values, Values)>,
}
fn category(packaged: bool, key: &str) -> usize {
    if packaged {
        0
    } else if key.contains(r"\windows\") {
        2
    } else if key.ends_with(".exe") {
        1
    } else {
        3
    }
}
fn total<'a>(records: impl Iterator<Item = &'a Record>) -> Values {
    let mut sums = [None; 7];
    for r in records {
        for (sum, n) in sums.iter_mut().zip(r.values) {
            if let Some(n) = n {
                *sum = Some(n.saturating_add(sum.unwrap_or(0)));
            }
        }
    }
    sums
}
fn display(i: usize, value: Option<u64>) -> String {
    if i != 0 {
        return bytes(value, false);
    }
    value.map_or_else(
        || "—".into(),
        |n| {
            let s = n / 10_000_000;
            format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        },
    )
}
fn line(name: String, v: Values, kind: &str, key: String) -> Vec<String> {
    let mut row = vec![name];
    row.extend(v.into_iter().enumerate().map(|(i, n)| display(i, n)));
    row.extend([kind.into(), key]);
    row
}
impl Groups {
    #[cfg(test)]
    pub(super) fn sample() -> Self {
        let mut groups = Self::default();
        groups.items[1].push(Record {
            key: "sample.exe".into(),
            name: "Sample".into(),
            values: [None; 7],
        });
        groups
    }

    pub(super) fn new(panel: &PanelData, filter: usize, query: &str, old: &Self) -> Self {
        let mut groups = Self {
            query: query.into(),
            ..Default::default()
        };
        if old.query == query {
            groups.closed = old.closed;
        }
        if let PanelData::History(h) = panel {
            for e in &h.entries {
                let key = e.key.to_lowercase();
                let k = category(e.is_packaged(), &key);
                if (filter == 0 || filter == k + 1)
                    && (query.is_empty()
                        || key.contains(query)
                        || e.name.to_lowercase().contains(query))
                {
                    groups.items[k].push(Record {
                        name: e.name.to_string(),
                        key: e.key.to_string(),
                        values: [
                            e.cpu_available.then_some(e.cpu),
                            e.network(),
                            e.received,
                            e.sent,
                            e.metered,
                            e.unmetered,
                            e.tile_bytes,
                        ],
                    });
                }
            }
        }
        groups
    }
    pub(super) fn rows(&mut self, sort: Option<(usize, ColumnSort)>) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        self.bars.clear();
        let sums = total(self.items.iter().flatten());
        for (i, items) in self.items.iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            let mut head = line(
                format!(
                    "{}  {} ({})",
                    if self.closed[i] { "▶" } else { "▼" },
                    LABELS[i],
                    items.len()
                ),
                total(items.iter()),
                "小计",
                String::new(),
            );
            head.push(i.to_string());
            rows.push(head);
            self.bars.push((total(items.iter()), sums));
            if self.closed[i] {
                continue;
            }
            let mut entries: Vec<_> = items.iter().collect();
            {
                let (col, dir) = sort.unwrap_or((1, ColumnSort::Descending));
                entries.sort_by(|a, b| {
                    if (1..=7).contains(&col)
                        && a.values[col - 1].is_some() != b.values[col - 1].is_some()
                    {
                        return b.values[col - 1]
                            .is_some()
                            .cmp(&a.values[col - 1].is_some());
                    }
                    let order = match col {
                        1..=7 => a.values[col - 1].cmp(&b.values[col - 1]),
                        9 => a.key.cmp(&b.key),
                        _ => a.name.cmp(&b.name),
                    };
                    let order = order.then_with(|| a.key.cmp(&b.key));
                    if dir == ColumnSort::Descending {
                        order.reverse()
                    } else {
                        order
                    }
                });
            }
            self.bars.extend(entries.iter().map(|r| (r.values, sums)));
            rows.extend(
                entries
                    .into_iter()
                    .map(|e| line(e.name.clone(), e.values, LABELS[i], e.key.clone())),
            );
        }
        rows
    }
    pub(super) fn bar(
        &self,
        row: usize,
        line: &[String],
        column: usize,
        cx: &App,
    ) -> impl IntoElement {
        let (values, sums) = self.bars[row];
        let i = column - 1;
        let ratio = share(values[i], sums[i]);
        div()
            .v_flex()
            .w_full()
            .child(line[column].clone())
            .when_some(ratio, |d, r| {
                d.child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .bg(cx.theme().border)
                        .child(div().h_full().w(gpui::relative(r)).bg(rgb(COLORS[i]))),
                )
            })
    }
    pub(super) fn cell(
        &self,
        line: &[String],
        row: usize,
        cx: &mut Context<TableState<pages::PageRows>>,
    ) -> impl IntoElement {
        let group = line.get(10).and_then(|n| n.parse::<usize>().ok());
        div()
            .id(("history-row", row))
            .h_flex()
            .gap_2()
            .w_full()
            .when_some(group, |d, i| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |table, _, _, cx| {
                        let data = table.delegate_mut();
                        data.history.closed[i] ^= true;
                        data.sort_rows();
                        cx.notify();
                    }))
            })
            .when(group.is_none(), |d| {
                let key = &line[9];
                let icon = self.processes.as_ref().and_then(|processes| {
                    processes.update(cx, |t, _| t.delegate_mut().icons.history(key))
                });
                d.pl_5()
                    .child(icon.map_or_else(
                        || {
                            Icon::new(IconName::PanelBottom)
                                .small()
                                .text_color(rgb(0x3483be))
                                .into_any_element()
                        },
                        |image| img(image).size(px(16.)).flex_shrink_0().into_any_element(),
                    ))
                    .cursor_pointer()
            })
            .child(clipped(("history-name", row), line[0].clone()))
    }
}
impl Monitor {
    pub(super) fn history_filters(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .h_flex()
            .gap_1()
            .children(
                std::iter::once("全部")
                    .chain(LABELS)
                    .enumerate()
                    .map(|(i, name)| {
                        Button::new(("history-filter", i))
                            .small()
                            .label(name)
                            .when(self.ui.history == i, |b| b.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui.history = i;
                                this.update_page_rows(cx);
                                this.page_table.update(cx, |t, cx| t.scroll_to_row(0, cx));
                                cx.notify();
                            }))
                    }),
            )
    }
    pub(super) fn history_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let groups = &self.page_table.read(cx).delegate().history;
        self.usage_chart(groups, cx)
    }
}
pub(super) fn caption(h: &Summary, all: bool) -> String {
    let source = match h.mode {
        Mode::System => "Windows SRUM",
        Mode::Saved => "本地采样",
        Mode::ReadOnly => "本地采样（只读）",
        Mode::Temporary => "临时采样",
    };
    let scope = match (h.mode, all) {
        (Mode::System, true) => "所有用户",
        (Mode::System, false) => "当前用户",
        (_, true) => "所有会话",
        _ => "当前会话",
    };
    let mut info = format!("{source} · {scope} · 仅汇总筛选结果中有记录的数值");
    if h.since != 0 {
        info.push_str(&format!(" · 自 {} 起", crate::ui::local_date(h.since)));
    }
    if h.loading_usage {
        info.push_str(" · 正在读取用量…");
    }
    if h.full {
        info.push_str(" · 记录已满");
    }
    if let Some(code) = h.error {
        info.push_str(&format!(" · Windows 错误 {code}"));
    }
    info
}
mod trends;
pub(super) use trends::Trends;
const COLORS: [u32; 7] = [
    0x4584dc, 0x8564cf, 0x119d8c, 0xd48837, 0xb15392, 0x2599ae, 0x998947,
];
fn share(v: Option<u64>, sum: Option<u64>) -> Option<f32> {
    v.zip(sum)
        .filter(|(_, s)| *s > 0)
        .map(|(n, s)| n as f32 / s as f32)
}
#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-history.rs"]
mod tests;
