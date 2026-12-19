use super::*;
use crate::panels::PanelData;

impl Monitor {
    pub(super) fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.panel = PanelData::None;
            if self.page == Page::History {
                self.trends.release();
            }
            if self.page == Page::Startup
                && let Some(data) = &self.page_data
            {
                data.release_startup();
            }
        }
        // Connections and the main process list share Page::Processes.
        if self.ui.tab != 4 {
            self.connections.release();
            if !page.uses_table() {
                self.page_table.update(cx, |table, cx| {
                    table.delegate_mut().release();
                    table.clear_selection(cx);
                    cx.notify();
                });
            }
        }
        self.page = page;
        if page == Page::History {
            self.ensure_history(cx);
        }
        if (page == Page::Startup || (page == Page::History && self.preferences.local_history))
            && self.page_data.is_none()
        {
            self.page_data = crate::ui::page_data::PageData::on_demand(null_mut()).ok();
        }
        self.sync_sampling(cx);
        self.refresh_connections(cx);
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
            (Page::Processes, _) => self.connections.rows(),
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
            (Page::Startup, PanelData::Startup(entries)) => startup::rows(entries),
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
                        .take(if self.page == Page::Startup {
                            6
                        } else {
                            row.len()
                        })
                        .any(|value| value.to_lowercase().contains(&query))
            })
            .collect();
        let monitor = cx.weak_entity();
        self.page_table.update(cx, |table, cx| {
            let changed = table.delegate().page != self.page;
            let delegate = table.delegate_mut();
            if delegate.page != self.page {
                *delegate = PageRows::new(self.page);
            }
            if let (Page::Startup, PanelData::Startup(entries)) = (self.page, &self.panel) {
                delegate.startup = self.startup.controls(entries, monitor.clone());
            }
            if self.page == Page::History {
                delegate.history = history::Groups::new(
                    self.history_panel(),
                    self.ui.history,
                    &query,
                    &delegate.history,
                );
                delegate.history.processes = Some(self.table.clone());
            }
            if !changed && self.ui.tab == 4 && delegate.rows == rows && delegate.sort.is_none() {
                return;
            }
            delegate.rows = rows;
            delegate.sort_rows();
            if changed {
                table.clear_selection(cx);
                table.refresh(cx);
                table.scroll_to_row(0, cx);
                table.scroll_to_col(0, cx);
            }
            cx.notify();
        });
    }

    pub(super) fn render_page(&self, _height: f32, cx: &Context<Self>) -> gpui::AnyElement {
        let t = cx.theme();
        let count = self.page_table.read(cx).delegate().rows.len();

        let message = match self.history_panel() {
            PanelData::Unavailable(page, code) if *page == self.page => {
                format!("无法读取数据 · Windows 错误 {code}")
            }
            _ if self.ui.tab == 4 => self.connections.message(count),
            PanelData::Startup(_) if self.page == Page::Startup => self
                .startup
                .message
                .clone()
                .unwrap_or_else(|| format!("启动应用   {count} 项")),
            PanelData::History(h) if self.page == Page::History => self.history_caption(h),
            PanelData::None if self.page != Page::Details => "正在读取数据…".into(),
            _ => format!("{}   {} 项", self.page.title(), count),
        };
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .when(self.page == Page::History, |d| {
                d.child(self.history_dates(cx))
                    .child(self.history_header(cx))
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
                                .child(self.history_filters(cx))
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
    startup: startup::Controls,
    pub(super) history: history::Groups,
    columns: Vec<Column>,
    rows: Vec<Vec<String>>,
    sort: Option<(usize, ColumnSort)>,
}

impl PageRows {
    fn release(&mut self) {
        self.rows = Vec::new();
        self.history = Default::default();
        self.startup = Default::default();
    }

    pub(super) fn history_key(&self, row: usize) -> Option<&str> {
        let line = self.rows.get(row)?;
        (self.page == Page::History && line.len() == 10 && !line[9].is_empty())
            .then(|| line[9].as_str())
    }
    pub(super) fn new(page: Page) -> Self {
        let headers: &[(&str, f32)] = match page {
            Page::Processes => connections::HEADERS,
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
                ("应用 / 点击行查看用量图", 320.),
                ("CPU 时间", 160.),
                ("网络", 160.),
                ("接收", 160.),
                ("发送", 160.),
                ("按流量计费", 140.),
                ("非计费流量", 140.),
                ("通知流量", 140.),
                ("分类", 140.),
                ("应用标识 / 路径", 360.),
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
            startup: Default::default(),
            history: Default::default(),
            rows: Vec::new(),
            sort: (page == Page::History).then_some((1, ColumnSort::Descending)),
            columns: headers
                .iter()
                .enumerate()
                .map(|(index, (title, width))| {
                    let col = Column::new(format!("col-{index}"), *title)
                        .width(px(*width))
                        .sortable();
                    if page == Page::History && index == 1 {
                        col.sort(ColumnSort::Descending)
                    } else {
                        col
                    }
                })
                .collect(),
        }
    }

    pub(super) fn sort_rows(&mut self) {
        if self.page == Page::History {
            self.rows = self.history.rows(self.sort);
            return;
        }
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
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if self.page == Page::Startup && column == 2 {
            return self
                .startup
                .cell(&self.rows[row], row, cx)
                .into_any_element();
        }
        if self.page == Page::History && column == 0 {
            return self
                .history
                .cell(&self.rows[row], row, cx)
                .into_any_element();
        }
        if self.page == Page::History && (1..=7).contains(&column) {
            return self
                .history
                .bar(row, &self.rows[row], column, cx)
                .into_any_element();
        }
        let value = &self.rows[row][column];
        let running = value == text("正在运行");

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
            .when(column > 0 && column != 2, |d| d.text_color(rgb(0x848999)))
            .child(clipped(
                ("data-cell", row * 16 + column),
                self.rows[row][column].clone(),
            ))
            .into_any_element()
    }
}
#[cfg(test)]
#[test]
fn hidden_history_table_cannot_rebuild_rows_from_stale_groups() {
    let mut page = PageRows::new(Page::History);
    page.history = history::Groups::sample();
    page.sort_rows();
    assert_eq!(page.history_key(1), Some("sample.exe"));
    page.release();
    assert!(page.rows.is_empty());
    page.sort_rows();
    assert!(page.rows.is_empty());
}

#[cfg(test)]
#[test]
fn only_application_rows_select_usage() {
    let mut page = PageRows::new(Page::History);
    let mut app = vec![String::new(); 10];
    app[9] = "sample.exe".into();
    page.rows = vec![vec![String::new(); 11], app];
    assert_eq!(page.history_key(0), None);
    assert_eq!(page.history_key(1), Some("sample.exe"));
    assert_eq!(page.history_key(2), None);
    page.page = Page::Startup;
    assert_eq!(page.history_key(1), None);
}
