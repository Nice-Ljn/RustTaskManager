use super::*;
use crate::panels::{history::Entry, system_history};
use chrono::{Days, Local, NaiveDate, TimeZone};
use gpui::{Animation, AnimationExt};
use gpui_component::{calendar::Date, date_picker::DatePicker};
use std::collections::HashMap;
const METRICS: [&str; 7] = [
    "累计 CPU 时间",
    "总流量",
    "接收",
    "发送",
    "按流量计费",
    "非计费流量",
    "通知流量",
];
#[derive(Default)]
pub(crate) struct Trends {
    selected: Option<String>,
    selection_id: usize,
    metric: usize,
    epoch: u64,
    edges: Vec<u64>,
    data: Vec<HashMap<std::sync::Arc<str>, Values>>,
    busy: bool,
    panel: PanelData,
    warning: String,
    updated: i64,
    preset: Option<u64>,
}
impl Trends {
    pub(in crate::gpui_ui) fn release(&mut self) {
        // Let the single in-flight reader finish, but invalidate all of its data.
        self.epoch = self.epoch.wrapping_add(1);
        self.edges = Vec::new();
        self.data = Vec::new();
        self.panel = PanelData::None;
        self.updated = 0;
    }
}
fn bar_height(ratio: f32, progress: f32) -> f32 {
    130. * ratio * (1. - (1. - progress).powi(3))
}
fn preset(a: NaiveDate, b: NaiveDate, today: NaiveDate) -> Option<u64> {
    [1, 7, 30, 60]
        .into_iter()
        .find(|&n| b == today && (b - a).num_days() == n as i64 - 1)
}
fn boundaries(a: NaiveDate, b: NaiveDate) -> Result<Vec<u64>, String> {
    let now = Local::now();
    let span = (b - a).num_days() + 1;
    if span < 1 || b > now.date_naive() || a < NaiveDate::from_ymd_opt(1970, 1, 2).unwrap() {
        return Err("请选择有效日期，结束日期不能晚于今天".into());
    }
    let step = ((span + 59) / 60) as u64;
    let mut edges = vec![];
    for n in (0..span as u64).step_by(step as usize).chain([span as u64]) {
        let day = a + Days::new(n);
        let at = Local
            .from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap())
            .earliest()
            .ok_or("当地日期无效")?
            .timestamp()
            .min(now.timestamp()) as u64;
        edges.push(at);
    }
    if span == 1 {
        let end = edges[1];
        edges = (edges[0]..end).step_by(3600).chain([end]).collect();
    }
    Ok(edges)
}
fn values(e: &Entry) -> Values {
    [
        e.cpu_available.then_some(e.cpu),
        e.network(),
        e.received,
        e.sent,
        e.metered,
        e.unmetered,
        e.tile_bytes,
    ]
}
impl Monitor {
    pub(in crate::gpui_ui) fn history_panel(&self) -> &PanelData {
        if self.page == Page::History && !self.preferences.local_history {
            &self.trends.panel
        } else {
            &self.panel
        }
    }
    pub(in crate::gpui_ui) fn history_caption(&self, h: &Summary) -> String {
        if h.mode != Mode::System {
            return caption(h, self.preferences.all_history);
        }
        let mut s = caption(h, self.preferences.all_history);
        if let Some(end) = self.trends.edges.last() {
            s.push_str(&format!(" 至 {}", crate::ui::local_date(*end)));
        }
        s
    }
    pub(in crate::gpui_ui) fn ensure_history(&mut self, cx: &mut Context<Self>) {
        if self.preferences.local_history {
            return;
        }
        let now = Local::now();
        if now.timestamp() - self.trends.updated < 300 {
            return;
        }
        let b = now.date_naive();
        let a = b - Days::new(self.trends.preset.unwrap_or(1) - 1);
        let dates = self.dates.read(cx).date();
        self.pick_history(
            match dates {
                Date::Range(Some(_), Some(_)) if self.trends.preset.is_none() => dates,
                _ => Date::Range(Some(a), Some(b)),
            },
            cx,
        );
    }
    pub(in crate::gpui_ui) fn pick_history(&mut self, date: Date, cx: &mut Context<Self>) {
        if self.page != Page::History || self.preferences.local_history {
            return;
        }
        let Date::Range(Some(a), Some(b)) = date else {
            return;
        };
        let edges = match boundaries(a, b) {
            Ok(edges) => edges,
            Err(msg) => {
                self.trends.warning = msg;
                cx.notify();
                return;
            }
        };
        self.trends.preset = preset(a, b, Local::now().date_naive());
        self.trends.epoch = self.trends.epoch.wrapping_add(1);
        self.trends.edges = edges;
        self.trends.warning.clear();
        self.trends.updated = Local::now().timestamp();
        self.trends.data.clear();
        self.trends.panel = PanelData::None;
        self.update_page_rows(cx);
        cx.notify();
        if !self.trends.busy {
            self.load_history(cx);
        }
    }
    fn load_history(&mut self, cx: &mut Context<Self>) {
        self.trends.busy = true;
        let epoch = self.trends.epoch;
        let edges = self.trends.edges.clone();
        let all = self.preferences.all_history;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let days = system_history::timeline(all, &edges)?;
                    let mut entries = system_history::totals(&days);
                    let data: Vec<_> = days
                        .into_iter()
                        .map(|bucket| {
                            bucket
                                .into_iter()
                                .map(|e| (e.key.clone(), values(&e)))
                                .collect()
                        })
                        .collect();
                    system_history::localize(&mut entries);
                    Ok::<_, std::io::Error>((entries, data))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.trends.busy = false;
                if this.page != Page::History || this.trends.edges.is_empty() {
                    return;
                }
                if this.trends.epoch != epoch {
                    this.load_history(cx);
                    return;
                }
                let mut h = Summary {
                    mode: Mode::System,
                    since: this.trends.edges[0],
                    ..Default::default()
                };
                match result {
                    Ok((entries, data)) => {
                        h.entries = entries;
                        this.trends.data = data;
                    }
                    Err(e) => h.error = Some(e.raw_os_error().unwrap_or(13)),
                }
                this.trends.panel = PanelData::History(std::sync::Arc::new(h));
                this.update_page_rows(cx);
                this.page_table.update(cx, |t, cx| t.scroll_to_row(0, cx));
                cx.notify();
            });
        })
        .detach();
    }
    pub(in crate::gpui_ui) fn select_usage(&mut self, key: String, cx: &mut Context<Self>) {
        if self.trends.selected.as_ref() == Some(&key) {
            return;
        }
        self.trends.selected = Some(key);
        self.trends.selection_id = self.trends.selection_id.wrapping_add(1);
        cx.notify();
    }
    pub(in crate::gpui_ui) fn history_dates(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .h_flex()
            .gap_2()
            .when(!self.preferences.local_history, |d| {
                d.child("统计周期")
                    .children([1, 7, 30, 60].into_iter().map(|n| {
                        Button::new(("span", n as usize))
                            .small()
                            .when(self.trends.preset == Some(n), |b| b.primary())
                            .label(if n == 1 {
                                "今天".into()
                            } else {
                                format!("近 {n} 天")
                            })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let b = Local::now().date_naive();
                                let date = Date::Range(Some(b - Days::new(n - 1)), Some(b));
                                this.dates.update(cx, |s, cx| s.set_date(date, w, cx));
                                this.pick_history(date, cx);
                            }))
                    }))
                    .child(
                        div()
                            .w(px(260.))
                            .when(self.trends.preset.is_none(), |d| {
                                d.border_b_2().border_color(cx.theme().primary)
                            })
                            .child(
                                DatePicker::new(&self.dates)
                                    .small()
                                    .cleanable(false)
                                    .placeholder("自定义起止日期"),
                            ),
                    )
                    .child(self.trends.warning.clone())
            })
    }
    pub(super) fn usage_chart(&self, groups: &Groups, cx: &Context<Self>) -> impl IntoElement {
        let t = &self.trends;
        let i = t.metric;
        let selected = groups
            .items
            .iter()
            .flatten()
            .find(|r| Some(&r.key) == t.selected.as_ref());
        let shown = || groups.items.iter().flatten();
        let sums = selected.map_or_else(|| total(shown()), |row| row.values);
        let name = selected.map_or_else(|| "筛选结果合计".to_string(), |r| r.name.clone());
        let series: Vec<Option<u64>> = t
            .data
            .iter()
            .map(|day| {
                if let Some(row) = selected {
                    return day.get(row.key.as_str())?[i];
                }
                shown()
                    .filter_map(|r| day.get(r.key.as_str())?[i])
                    .fold(None, |acc, n| Some(n.saturating_add(acc.unwrap_or(0))))
            })
            .collect();
        let max = series.iter().copied().flatten().max();
        let local = self.preferences.local_history;
        let status = if local {
            "本地采样仅有累计值"
        } else if matches!(t.panel, PanelData::None) {
            "正在读取历史记录…"
        } else if max.is_none() {
            "所选期间没有可用记录"
        } else {
            ""
        };
        let unit = if t.edges.len() < 2 {
            0
        } else {
            t.edges[1] - t.edges[0]
        };
        card(cx)
            .v_flex()
            .gap_2()
            .p_3()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(clipped("usage-name", name))
                    .child(status)
                    .when(!local, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "CPU 时间按处理器用量折算 · 流量按 Windows 记录的程序路径统计",
                                ),
                        )
                    })
                    .when(t.selected.is_some(), |d| {
                        d.child(
                            Button::new("usage-close")
                                .small()
                                .label("返回汇总")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trends.selected = None;
                                    this.trends.selection_id =
                                        this.trends.selection_id.wrapping_add(1);
                                    this.page_table.update(cx, |t, cx| t.clear_selection(cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div().h_flex().gap_1().children(
                    METRICS
                        .iter()
                        .enumerate()
                        .take(if local { 4 } else { 7 })
                        .map(|(j, label)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .v_flex()
                                .gap_1()
                                .child(
                                    Button::new(("measure", j))
                                        .small()
                                        .label(*label)
                                        .when(i == j, |d| d.primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trends.metric = j;
                                            cx.notify();
                                        })),
                                )
                                .child(div().text_center().child(display(j, sums[j])))
                        }),
                ),
            )
            .when(!local, |d| {
                d.child(
                    div()
                        .h_flex()
                        .gap_1()
                        .w_full()
                        .id("history-usage-bars")
                        .mt_3()
                        .overflow_x_scroll()
                        .pb_2()
                        .children(series.iter().enumerate().map(|(j, &v)| {
                            let a = crate::ui::local_date(t.edges[j]);
                            let b = crate::ui::local_date(t.edges[j + 1]);
                            let ratio = share(v, max).unwrap_or(0.);
                            let hint = format!(
                                "{a} 至 {b} · {} {}",
                                METRICS[i],
                                v.map_or_else(|| "无记录".into(), |n| display(i, Some(n)))
                            );
                            let label = a
                                .get(if unit <= 3600 { 11..16 } else { 5..10 })
                                .unwrap_or("");
                            div()
                                .id(("usage-day", j))
                                .flex_1()
                                .min_w(px(76.))
                                .text_center()
                                .v_flex()
                                .text_xs()
                                .child(
                                    div()
                                        .v_flex()
                                        .justify_end()
                                        .h(px(158.))
                                        .w_full()
                                        .bg(cx.theme().muted)
                                        .child(div().pb_1().child(display(i, v)))
                                        .when(v.is_some(), |d| {
                                            d.child(
                                                div().w_full().bg(rgb(COLORS[i])).with_animation(
                                                    gpui::SharedString::from(format!(
                                                        "bar-{}-{i}-{j}-{}-{ratio}-{}",
                                                        t.epoch,
                                                        v.unwrap_or_default(),
                                                        t.selection_id
                                                    )),
                                                    Animation::new(Duration::from_millis(165)),
                                                    move |bar, progress| {
                                                        bar.h(px(bar_height(ratio, progress)))
                                                    },
                                                ),
                                            )
                                        }),
                                )
                                .child(div().w_full().child(label.to_string()))
                                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        })),
                )
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaving_history_releases_usage_without_losing_the_period_or_overlapping_reads() {
        let summary = std::sync::Arc::new(Summary::default());
        let mut trends = Trends {
            busy: true,
            panel: PanelData::History(summary.clone()),
            edges: vec![1, 2],
            data: vec![HashMap::new()],
            updated: 123,
            preset: Some(30),
            ..Default::default()
        };
        let epoch = trends.epoch;
        trends.release();
        assert_eq!(std::sync::Arc::strong_count(&summary), 1);
        assert!(trends.edges.is_empty() && trends.data.is_empty());
        assert!(trends.busy && trends.epoch != epoch);
        assert_eq!(trends.updated, 0);
        assert_eq!(trends.preset, Some(30));
    }

    #[test]
    fn bars_rise_to_proportional_heights_without_inventing_zero_usage() {
        assert_eq!(bar_height(1., 0.), 0.);
        assert_eq!(bar_height(0., 1.), 0.);
        assert!(bar_height(0.5, 0.5) < bar_height(0.5, 1.));
        assert_eq!(bar_height(0.5, 1.), 65.);
    }
    #[test]
    fn only_highlight_matching_periods_ending_today() {
        let d = NaiveDate::from_ymd_opt(2025, 1, 31).unwrap();
        assert_eq!(preset(d, d, d), Some(1));
        assert_eq!(preset(d - Days::new(6), d, d), Some(7));
        assert_eq!(preset(d, d, d + Days::new(1)), None);
    }
    #[test]
    fn dates_include_last_day_and_bound_column_count() {
        let d = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        let h = boundaries(d, d).unwrap();
        assert_eq!(h.len(), 25);
        let days = boundaries(d, d + Days::new(6)).unwrap();
        assert_eq!(days.len(), 8);
        assert_eq!(h[24], days[1]);
        assert!(boundaries(d + Days::new(1), d).is_err());
        assert!(boundaries(d, d + Days::new(180)).unwrap().len() <= 61);
    }
}
