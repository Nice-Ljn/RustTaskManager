use super::*;
use crate::panels::PanelData;

impl Monitor {
    pub(super) fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        if matches!(page, Page::Startup | Page::History) && self.page_data.is_none() {
            self.page_data =
                crate::ui::page_data::PageData::start(null_mut(), self.preferences).ok();
        }
        self.sampler.select_page(if page == Page::Processes {
            Page::Details
        } else {
            page
        });
        self.update_page_rows(cx);
        self.sampler.refresh();
        cx.notify();
    }

    pub(super) fn update_page_rows(&mut self, cx: &mut Context<Self>) {
        if !self.page.uses_table() && self.ui.tab != 4 {
            return;
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let rows: Vec<Vec<String>> = match (&self.page, &self.panel) {
            (Page::Processes, _) => self
                .table
                .read(cx)
                .delegate()
                .items
                .iter()
                .filter(|p| p.network.unwrap_or_default() > 0)
                .map(|p| {
                    vec![
                        p.label().into(),
                        p.id.pid.to_string(),
                        "—".into(),
                        "—".into(),
                        "—".into(),
                        "—".into(),
                        "—".into(),
                        bytes(p.network, true),
                    ]
                })
                .collect(),
            (Page::Details, _) => self
                .table
                .read(cx)
                .delegate()
                .items
                .iter()
                .map(|process| {
                    vec![
                        process.name.to_string(),
                        process.id.pid.to_string(),
                        process.owner.as_deref().unwrap_or("—").into(),
                        percentage(process.cpu),
                        bytes(process.memory, false),
                        process.thread_count.to_string(),
                        process
                            .handles
                            .map_or_else(|| "—".into(), |value| value.to_string()),
                        bytes(process.commit, false),
                        process
                            .command
                            .as_deref()
                            .or(process.details.command.as_deref())
                            .unwrap_or("—")
                            .into(),
                    ]
                })
                .collect(),
            (Page::Services, PanelData::Services(services)) => services
                .iter()
                .map(|service| {
                    vec![
                        service.description.to_string(),
                        service.name.to_string(),
                        if service.pid == 0 {
                            "—".into()
                        } else {
                            service.pid.to_string()
                        },
                        service.status().into(),
                        service.group.as_deref().unwrap_or("—").into(),
                    ]
                })
                .collect(),
            (Page::Startup, PanelData::Startup(entries)) => entries
                .iter()
                .map(|entry| {
                    vec![
                        entry.name.to_string(),
                        entry.publisher.as_deref().unwrap_or("—").into(),
                        entry.status.title().into(),
                        entry.impact_level().map_or_else(
                            || "未测量".into(),
                            |level| {
                                match level {
                                    0 => "无",
                                    1 => "低",
                                    2 => "中",
                                    _ => "高",
                                }
                                .into()
                            },
                        ),
                        entry.source().into(),
                        entry.command.to_string(),
                    ]
                })
                .collect(),
            (Page::History, PanelData::History(summary)) => summary
                .entries
                .iter()
                .map(|entry| {
                    vec![
                        entry.name.to_string(),
                        if entry.cpu_available {
                            format!("{:.1} 秒", entry.cpu as f64 / 10_000_000.)
                        } else {
                            "—".into()
                        },
                        bytes(entry.network(), false),
                        bytes(entry.received, false),
                        bytes(entry.sent, false),
                    ]
                })
                .collect(),
            (Page::Users, PanelData::Users(users)) => users
                .iter()
                .map(|user| {
                    vec![
                        user.account.to_string(),
                        user.id.to_string(),
                        user.status.into(),
                        user.count.to_string(),
                        percentage(user.cpu),
                        bytes(user.memory, false),
                        bytes(user.disk, true),
                        bytes(user.network, true),
                    ]
                })
                .collect(),
            _ => Vec::new(),
        };
        let rows = rows
            .into_iter()
            .filter(|row| {
                query.is_empty()
                    || row
                        .iter()
                        .any(|value| value.to_lowercase().contains(&query))
            })
            .collect();
        self.page_table.update(cx, |table, cx| {
            let changed = table.delegate().page != self.page;
            let delegate = table.delegate_mut();
            if delegate.page != self.page {
                *delegate = PageRows::new(self.page);
            }
            delegate.rows = rows;
            delegate.sort_rows();
            if changed {
                table.refresh(cx);
                table.scroll_to_row(0, cx);
                table.scroll_to_col(0, cx);
            }
            cx.notify();
        });
    }

    pub(super) fn render_page(&self, height: f32, cx: &Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let count = self.page_table.read(cx).delegate().rows.len();
        let i = self.ui.history;
        let message = match &self.panel {
            PanelData::Unavailable(page, code) if *page == self.page => {
                format!("无法读取数据 · Windows 错误 {code}")
            }
            _ if self.ui.tab == 4 => "当前仅提供按进程统计的网络流量，未采集连接端点".into(),
            PanelData::None if self.page != Page::Details => "正在读取数据…".into(),
            _ => format!("{}   {} 项", self.page.title(), count),
        };
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .when(self.page == Page::History, |d| {
                d.child(div().h_flex().gap_2().children((0..5).map(|j| {
                    Button::new(("history", j))
                        .small()
                        .ghost()
                        .label(format!("{}  {}", LABELS[j], self.reading(j)))
                        .when(i == j, |b| b.outline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui.history = j;
                            cx.notify();
                        }))
                })))
                .child(
                    card(cx)
                        .h(px(height * 0.5))
                        .flex_shrink_0()
                        .v_flex()
                        .p_4()
                        .gap_2()
                        .child(format!("●  {}    {}", LABELS[i], self.reading(i)))
                        .child(
                            div()
                                .flex_1()
                                .child(self.plot(format!("total{i}"), i, true, 300.)),
                        )
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .child("5 分钟")
                                .child("现在"),
                        ),
                )
            })
            .child(
                card(cx)
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.page == Page::History, |d| {
                        d.child(
                            div()
                                .h_flex()
                                .justify_between()
                                .p_2()
                                .child("应用历史记录")
                                .child(
                                    div()
                                        .w(px(250.))
                                        .child(Input::new(&self.search).small().cleanable(true)),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .child(table_pane(&self.cached_rows)),
                    )
                    .child(
                        div()
                            .px_3()
                            .h(px(30.))
                            .h_flex()
                            .border_t_1()
                            .border_color(t.border)
                            .text_color(t.muted_foreground)
                            .child(message),
                    ),
            )
            .into_any_element()
    }
}

pub(super) struct PageRows {
    page: Page,
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
    sort: Option<(usize, ColumnSort)>,
}

impl PageRows {
    pub(super) fn new(page: Page) -> Self {
        let headers: &[(&str, f32)] = match page {
            Page::Processes => &[
                ("进程", 300.),
                ("PID", 90.),
                ("协议", 110.),
                ("本地地址", 170.),
                ("本地端口", 120.),
                ("远程地址", 180.),
                ("远程端口", 120.),
                ("网络", 140.),
            ],
            Page::Details => &[
                ("映像名称", 240.),
                ("PID", 90.),
                ("用户名", 180.),
                ("CPU", 90.),
                ("内存", 130.),
                ("线程", 90.),
                ("句柄", 90.),
                ("提交大小", 130.),
                ("命令行", 500.),
            ],
            Page::Services => &[
                ("服务", 370.),
                ("名称", 225.),
                ("PID", 90.),
                ("状态", 140.),
                ("组", 370.),
            ],
            Page::Startup => &[
                ("名称", 260.),
                ("发布者", 200.),
                ("状态", 140.),
                ("启动影响", 120.),
                ("来源", 230.),
                ("命令行", 440.),
            ],
            Page::History => &[
                ("名称", 320.),
                ("CPU 时间", 160.),
                ("网络", 160.),
                ("接收", 160.),
                ("发送", 160.),
            ],
            Page::Users => &[
                ("用户", 280.),
                ("会话 ID", 100.),
                ("状态", 140.),
                ("进程", 100.),
                ("CPU", 110.),
                ("内存", 150.),
                ("磁盘", 150.),
                ("网络", 150.),
            ],
            _ => &[],
        };
        Self {
            page,
            rows: Vec::new(),
            sort: None,
            columns: headers
                .iter()
                .enumerate()
                .map(|(index, (title, width))| {
                    Column::new(format!("col-{index}"), *title)
                        .width(px(*width))
                        .sortable()
                })
                .collect(),
        }
    }

    fn sort_rows(&mut self) {
        if let Some((column, direction)) = self.sort {
            self.rows.sort_by(|left, right| {
                let order = left.get(column).cmp(&right.get(column));
                if direction == ColumnSort::Descending {
                    order.reverse()
                } else {
                    order
                }
            });
        }
    }
}

impl TableDelegate for PageRows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> &Column {
        &self.columns[index]
    }
    fn perform_sort(
        &mut self,
        index: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = (sort != ColumnSort::Default).then_some((index, sort));
        self.sort_rows();
        cx.notify();
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let value = &self.rows[row][column];
        let running = value == text("正在运行");
        let enabled = value == text("已启用");
        div()
            .w_full()
            .h_flex()
            .gap_2()
            .when(self.page == Page::Services && column == 3, |d| {
                d.child(div().size(px(7.)).rounded_full().bg(rgb(if running {
                    0x11a052
                } else {
                    0x9296a4
                })))
            })
            .when(self.page == Page::Startup && column == 2, |d| {
                d.child(
                    div()
                        .w(px(30.))
                        .h(px(16.))
                        .px(px(2.))
                        .rounded_full()
                        .h_flex()
                        .when(enabled, |d| d.justify_end())
                        .bg(rgb(if enabled { 0x0078d4 } else { 0x9095a5 }))
                        .child(div().size(px(12.)).rounded_full().bg(rgb(0xffffff))),
                )
            })
            .when(column > 0 && column != 2, |d| d.text_color(rgb(0x848999)))
            .child(clipped(
                ("data-cell", row * 16 + column),
                self.rows[row][column].clone(),
            ))
    }
}
