use std::{collections::VecDeque, io, ptr::null_mut, time::Duration};

use gpui::{
    App, Application, Bounds, Context, Entity, Hsla, IntoElement, Render, Subscription, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use gpui_component::{
    ActiveTheme, Icon, IconName, Root, Sizable, StyledExt, Theme, ThemeMode, TitleBar,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement,
    table::{Column, ColumnSort, Table, TableDelegate, TableEvent, TableState},
    tooltip::Tooltip,
};

use crate::{
    actions,
    i18n::{Language, language, text},
    model::{Column as ProcessColumn, DeviceKind, Group, Process, ProcessId, Sort, percent},
    panels::{
        Page,
        preferences::{Preferences, Theme as ThemePreference},
    },
    sampler::{Rate, Sampler, Snapshot},
};

mod dashboard;
mod device_groups;
mod options;
mod pages;
mod performance;
mod plots;
mod shell;
use plots::*;
use shell::*;

pub(crate) fn title() -> &'static str {
    label(
        "进程监视 (GPUI)",
        "處理程序監視 (GPUI)",
        "Process Monitor (GPUI)",
    )
}

fn label(zh: &'static str, hant: &'static str, en: &'static str) -> &'static str {
    match language() {
        Language::Simplified => zh,
        Language::Traditional => hant,
        _ => en,
    }
}

pub fn run() -> io::Result<()> {
    let preferences = Preferences::load();
    let sampler = Sampler::start(null_mut(), Page::Details, preferences)?;
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            match preferences.theme {
                ThemePreference::System => (),
                ThemePreference::Light => Theme::change(ThemeMode::Light, None, cx),
                ThemePreference::Dark => Theme::change(ThemeMode::Dark, None, cx),
            }
            cx.on_window_closed(|cx| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(920.)),
                    cx,
                ))),
                window_min_size: Some(size(px(1080.), px(680.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(title().into()),
                    ..TitleBar::title_bar_options()
                }),
                ..Default::default()
            };
            match cx.open_window(options, move |window, cx| {
                let dashboard = cx.new(|cx| Monitor::new(sampler, preferences.rate, window, cx));
                cx.new(|cx| Root::new(dashboard, window, cx))
            }) {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    crate::win::message(null_mut(), &error.to_string(), true);
                    cx.quit();
                }
            }
        });
    Ok(())
}

struct TablePane<D: TableDelegate>(Entity<TableState<D>>);
impl<D: TableDelegate> Render for TablePane<D> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Table::new(&self.0).small().stripe(false)
    }
}
fn table_pane<D: TableDelegate>(entity: &Entity<TablePane<D>>) -> gpui::AnyView {
    gpui::AnyView::from(entity.clone()).cached(gpui::StyleRefinement::default().size_full())
}
struct Monitor {
    cached_processes: Entity<TablePane<Processes>>,
    cached_rows: Entity<TablePane<pages::PageRows>>,
    page_table: Entity<TableState<pages::PageRows>>,
    page: Page,
    preferences: Preferences,
    page_data: Option<crate::ui::page_data::PageData>,
    panel: crate::panels::PanelData,
    devices: Vec<crate::model::Device>,
    sampler: Sampler,
    table: Entity<TableState<Processes>>,
    _table_events: Subscription,
    search: Entity<InputState>,
    _search_events: Subscription,
    rate: Rate,
    resume_rate: Rate,
    totals: [Option<f64>; 5],
    ui: Layout,
    plots: Plots,
    disk_rate: Option<u64>,
    network_rate: Option<u64>,
    cpu_mhz: Option<u32>,
    cpu_name: String,
    logical_count: u32,
    memory_used: u64,
    memory_total: u64,
    process_count: u32,
    gpu_memory: Option<u64>,
    gpu_name: String,
    unavailable: bool,
    #[cfg(test)]
    layout_preview: bool,
}

impl Monitor {
    fn new(sampler: Sampler, rate: Rate, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| {
            TableState::new(Processes::new(), window, cx)
                .sortable(true)
                .row_selectable(true)
                .col_resizable(true)
        });
        let page_table = cx.new(|cx| {
            TableState::new(pages::PageRows::new(Page::Services), window, cx)
                .sortable(true)
                .col_resizable(true)
        });
        let table_events = cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
            if let TableEvent::SelectRow(row) = event {
                let id = {
                    let processes = table.read(cx).delegate();
                    processes
                        .visible
                        .get(*row)
                        .and_then(|index| processes.items.get(*index))
                        .map(|process| process.id)
                };
                if let Some(id) = id {
                    table.update(cx, |table, _| table.delegate_mut().selected_id = Some(id));
                    let p = table.read(cx).delegate();
                    this.plots.selection(p.items.get(p.visible[*row]));
                    cx.notify();
                }
            }
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(label(
                "搜索名称、PID 或程序路径",
                "搜尋名稱、PID 或程式路徑",
                "Search name, PID, or path",
            ))
        });
        let search_events = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().trim().to_lowercase();
                this.table.update(cx, |table, cx| {
                    let processes = table.delegate_mut();
                    processes.query = query;
                    processes.rebuild();
                    processes.selected_id =
                        processes.visible.first().map(|i| processes.items[*i].id);
                    if processes.selected_id.is_some() {
                        table.set_selected_row(0, cx);
                    }
                    table.scroll_to_row(0, cx);
                });
                this.update_page_rows(cx);
                cx.notify();
            }
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |view, cx| {
            loop {
                executor.timer(Duration::from_millis(33)).await;
                if view.update(cx, Self::receive).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            cached_processes: cx.new(|_| TablePane(table.clone())),
            cached_rows: cx.new(|_| TablePane(page_table.clone())),
            page_table,
            page: Page::Processes,
            preferences: Preferences::load(),
            page_data: None,
            panel: crate::panels::PanelData::None,
            devices: Vec::new(),
            sampler,
            table,
            search,
            _search_events: search_events,
            rate,
            resume_rate: if rate == Rate::Paused {
                Rate::Normal
            } else {
                rate
            },
            totals: [None; 5],
            ui: Layout {
                thresholds: [90; 5],
                elevated: actions::elevation::is_elevated().unwrap_or_default(),
                ..Default::default()
            },
            plots: Plots::default(),
            disk_rate: None,
            network_rate: None,
            cpu_mhz: None,
            cpu_name: String::new(),
            logical_count: 0,
            memory_used: 0,
            memory_total: 0,
            process_count: 0,
            gpu_memory: None,
            gpu_name: String::new(),
            unavailable: false,
            #[cfg(test)]
            layout_preview: false,
            _table_events: table_events,
        }
    }

    fn receive(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if self.layout_preview {
            return;
        }
        let Some(mut snapshot) = self.sampler.snapshot() else {
            if !self.ui.still
                && self.rate != Rate::Paused
                && matches!(self.ui.tab, 0 | 1 | 5)
                && self.plots.moving(self.rate)
                && (self.ui.tab != 0 || !self.ui.compact)
            {
                cx.notify();
            }
            return;
        };
        if let Some(data) = &self.page_data {
            data.apply(
                self.page,
                self.preferences,
                &mut snapshot,
                self.sampler.local_history_revision(),
            );
        }
        self.devices.clone_from(&snapshot.devices);
        self.panel = std::mem::take(&mut snapshot.panel);
        self.totals = totals(&snapshot);
        self.disk_rate = snapshot
            .processes
            .iter()
            .filter_map(|process| process.disk)
            .reduce(u64::saturating_add);
        self.network_rate = snapshot
            .processes
            .iter()
            .filter_map(|process| process.network)
            .reduce(u64::saturating_add);
        self.cpu_mhz = snapshot.cpu_mhz;
        self.cpu_name = snapshot.cpu_name.to_string();
        self.logical_count = snapshot.logical_count;
        self.memory_used = snapshot.memory.used();
        self.memory_total = snapshot.memory.total;
        self.process_count = snapshot.process_count;
        let gpu = snapshot
            .devices
            .iter()
            .find(|device| device.kind == DeviceKind::Gpu);
        self.gpu_memory = gpu.and_then(|device| device.dedicated);
        self.gpu_name =
            gpu.map_or_else(|| text("GPU").to_owned(), |device| device.title.to_string());
        self.unavailable = snapshot.process_error;
        self.ui.capture(&snapshot);
        self.plots
            .capture(&snapshot, self.totals, self.disk_rate, self.network_rate);
        if !matches!(self.page, Page::Processes | Page::Details) {
            self.sampler.recycle(snapshot);
            self.update_page_rows(cx);
            cx.notify();
            return;
        }
        self.table.update(cx, |table, cx| {
            let processes = table.delegate_mut();
            std::mem::swap(&mut processes.items, &mut snapshot.processes);
            processes.rebuild();
            let selected = processes
                .selected_id
                .and_then(|id| {
                    processes
                        .visible
                        .iter()
                        .position(|&index| processes.items[index].id == id)
                })
                .or_else(|| (!processes.visible.is_empty()).then_some(0));
            processes.selected_id = selected.map(|row| processes.items[processes.visible[row]].id);
            if let Some(row) = selected.filter(|row| table.selected_row() != Some(*row)) {
                table.set_selected_row(row, cx);
            }
            self.plots.selection(
                selected.map(|row| &table.delegate().items[table.delegate().visible[row]]),
            );
            cx.notify();
        });
        self.sampler.recycle(snapshot);
        self.update_page_rows(cx);
        cx.notify();
    }
}

impl Monitor {
    fn details(&self, process: Option<&Process>, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(process) = process else {
            return div()
                .v_flex()
                .w(px(352.))
                .flex_shrink_0()
                .min_h_0()
                .bg(theme.background)
                .border_1()
                .border_color(theme.border)
                .rounded(px(9.))
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("选择一个进程查看详情");
        };
        let process_id = process.id;
        let details = &process.details;
        let title = process.label().to_owned();
        let exe = process.name.to_string();
        let publisher = process
            .publisher
            .as_deref()
            .or(details.publisher.as_deref())
            .unwrap_or("未知发布者")
            .to_owned();
        let state = if process.hung {
            "未响应"
        } else if process.suspended == Some(true) {
            "已挂起"
        } else {
            "正在运行"
        };
        let path = details
            .path
            .as_deref()
            .or(process.image.as_deref())
            .unwrap_or("不可用")
            .to_owned();
        let command = details
            .command
            .as_deref()
            .or(process.command.as_deref())
            .unwrap_or("不可用")
            .to_owned();
        let io = details.io;
        div()
            .v_flex()
            .w(px(352.))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .v_flex()
                            .p_3()
                            .gap_3()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .items_start()
                                    .child(process_badge(process))
                                    .child(
                                        div()
                                            .v_flex()
                                            .min_w_0()
                                            .gap_1()
                                            .flex_1()
                                            .child(
                                                div()
                                                    .text_lg()
                                                    .font_semibold()
                                                    .child(clipped("process-title", title)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .truncate()
                                                    .child(exe),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .truncate()
                                                    .child(publisher),
                                            ),
                                    )
                                    .child(
                                        Button::new("close-details")
                                            .ghost()
                                            .small()
                                            .icon(IconName::Close)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui.hide_details = true;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(self.detail_plot(0, "CPU", percentage(process.cpu), cx))
                                    .child(self.detail_plot(
                                        1,
                                        "内存",
                                        bytes(process.memory, false),
                                        cx,
                                    )),
                            )
                            .child(detail_section(
                                "进程",
                                vec![
                                    ("PID".into(), process.id.pid.to_string()),
                                    ("父进程".into(), process.parent_pid.to_string()),
                                    (
                                        "用户".into(),
                                        process.owner.as_deref().unwrap_or("—").into(),
                                    ),
                                    ("状态".into(), state.into()),
                                    ("用户 CPU".into(), percentage(process.cpu)),
                                    ("线程".into(), process.thread_count.to_string()),
                                    (
                                        "句柄".into(),
                                        process.handles.map_or_else(
                                            || "不可用".into(),
                                            |value| value.to_string(),
                                        ),
                                    ),
                                    (
                                        "优先级".into(),
                                        process.priority.map_or_else(
                                            || "不可用".into(),
                                            |value| value.to_string(),
                                        ),
                                    ),
                                ],
                                cx,
                            ))
                            .child(detail_section(
                                "内存与分配",
                                vec![
                                    (
                                        "专用工作集".into(),
                                        bytes(details.private_working_set, false),
                                    ),
                                    (
                                        "工作集".into(),
                                        bytes(process.working_set.or(process.memory), false),
                                    ),
                                    (
                                        "共享工作集".into(),
                                        bytes(details.shared_working_set, false),
                                    ),
                                    ("提交大小".into(), bytes(process.commit, false)),
                                    (
                                        "分页池 / 非分页池".into(),
                                        format!(
                                            "{} / {}",
                                            bytes(details.paged_pool, false),
                                            bytes(details.nonpaged_pool, false)
                                        ),
                                    ),
                                ],
                                cx,
                            ))
                            .child(detail_section(
                                "磁盘与 I/O",
                                vec![
                                    (
                                        "磁盘读取".into(),
                                        io.map_or_else(
                                            || "不可用".into(),
                                            |value| bytes(Some(value.read_bytes), false),
                                        ),
                                    ),
                                    (
                                        "磁盘写入".into(),
                                        io.map_or_else(
                                            || "不可用".into(),
                                            |value| bytes(Some(value.write_bytes), false),
                                        ),
                                    ),
                                    (
                                        "I/O 读取 / 写入".into(),
                                        io.map_or_else(
                                            || "不可用".into(),
                                            |value| format!("{} / {}", value.reads, value.writes),
                                        ),
                                    ),
                                    (
                                        "其他 I/O".into(),
                                        io.map_or_else(
                                            || "不可用".into(),
                                            |value| bytes(Some(value.other_bytes), false),
                                        ),
                                    ),
                                ],
                                cx,
                            ))
                            .child(detail_section(
                                "GPU 与网络",
                                vec![
                                    ("GPU 使用率".into(), percentage(process.gpu)),
                                    (
                                        "GPU 引擎".into(),
                                        process
                                            .gpu_engine
                                            .as_deref()
                                            .unwrap_or("不可用")
                                            .to_owned(),
                                    ),
                                    ("网络".into(), bytes(process.network, true)),
                                    ("共享 GPU 内存".into(), bytes(details.shared_gpu, false)),
                                ],
                                cx,
                            ))
                            .child(detail_section(
                                "程序路径",
                                vec![("映像路径".into(), path), ("命令行".into(), command)],
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .h(px(46.))
                    .flex_shrink_0()
                    .px_2()
                    .gap_2()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("process-location")
                            .small()
                            .outline()
                            .icon(IconName::Folder)
                            .label("文件位置")
                            .on_click(cx.listener(move |_, _, _, _| {
                                if let Err(error) =
                                    actions::open_file_location(null_mut(), process_id)
                                {
                                    crate::win::message(null_mut(), &error.to_string(), true);
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("end-process")
                            .small()
                            .danger()
                            .label("结束任务")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.spawn(async move |_, cx| {
                                    let result = cx
                                        .background_executor()
                                        .spawn(async move { actions::end_task(process_id) })
                                        .await;
                                    if let Err(error) = result {
                                        crate::win::message(null_mut(), &error.to_string(), true);
                                    }
                                })
                                .detach();
                            })),
                    ),
            )
    }

    fn set_group(&mut self, group: Option<Group>, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let processes = table.delegate_mut();
            processes.group_filter = group;
            processes.rebuild();
            let selected = processes
                .selected_id
                .and_then(|id| {
                    processes
                        .visible
                        .iter()
                        .position(|&index| processes.items[index].id == id)
                })
                .or_else(|| (!processes.visible.is_empty()).then_some(0));
            processes.selected_id = selected.map(|row| processes.items[processes.visible[row]].id);
            if let Some(row) = selected {
                table.set_selected_row(row, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
}

fn detail_section(title: &'static str, facts: Vec<(String, String)>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .v_flex()
        .gap_1()
        .pb_2()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(title),
        )
        .children(facts.into_iter().map(|(label, value)| {
            let label_id = gpui::SharedString::from(label.clone());
            div()
                .h_flex()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(div().w(px(198.)).text_xs().child(clipped(label_id, value)))
        }))
}

fn process_badge(process: &Process) -> impl IntoElement {
    let glyph = process.label().chars().next().unwrap_or('·').to_string();
    div()
        .size(px(36.))
        .flex_shrink_0()
        .rounded(px(8.))
        .bg(rgb(0xe8effb))
        .text_color(rgb(0x3b83d4))
        .font_semibold()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph)
}

fn totals(snapshot: &Snapshot) -> [Option<f64>; 5] {
    [
        snapshot
            .devices
            .iter()
            .find(|device| device.kind == DeviceKind::Cpu)
            .and_then(|device| device.value),
        percent(snapshot.memory.used(), snapshot.memory.total),
        snapshot.disk_busy,
        snapshot.network_busy,
        snapshot
            .devices
            .iter()
            .find(|device| device.kind == DeviceKind::Gpu)
            .and_then(|device| device.value),
    ]
}

fn percentage(usage: Option<f64>) -> String {
    usage.map_or_else(|| "—".into(), |value| format!("{value:.1}%"))
}

fn bytes(value: Option<u64>, rate: bool) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    let units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut amount = value as f64;
    let mut unit = 0;
    while amount >= 1024. && unit + 1 < units.len() {
        amount /= 1024.;
        unit += 1;
    }
    let suffix = if rate { "/s" } else { "" };
    format!("{amount:.1} {}{suffix}", units[unit])
}

struct Processes {
    columns: [Column; 7],
    items: Vec<Process>,
    visible: Vec<usize>,
    query: String,
    sort: (usize, ColumnSort),
    selected_id: Option<ProcessId>,
    group_filter: Option<Group>,
}

const PROCESS_COLUMNS: [ProcessColumn; 7] = [
    ProcessColumn::Name,
    ProcessColumn::Pid,
    ProcessColumn::Cpu,
    ProcessColumn::Memory,
    ProcessColumn::Disk,
    ProcessColumn::Network,
    ProcessColumn::Gpu,
];

impl Processes {
    fn new() -> Self {
        let column = |key, name, width| Column::new(key, name).sortable().width(px(width));
        Self {
            columns: [
                column("name", text("名称"), 270.).ascending(),
                column("pid", "PID", 75.).text_right(),
                column("cpu", "CPU", 78.).text_right(),
                column("memory", text("内存"), 112.).text_right(),
                column("disk", text("磁盘"), 112.).text_right(),
                column("network", text("网络"), 112.).text_right(),
                column("gpu", "GPU", 78.).text_right(),
            ],
            items: Vec::new(),
            visible: Vec::new(),
            query: String::new(),
            sort: (0, ColumnSort::Ascending),
            selected_id: None,
            group_filter: None,
        }
    }

    fn rebuild(&mut self) {
        self.visible.clear();
        self.visible.extend(
            self.items
                .iter()
                .enumerate()
                .filter_map(|(index, process)| {
                    let matches = self.group_filter.is_none_or(|group| process.group == group)
                        && (self.query.is_empty()
                            || process.id.pid.to_string() == self.query
                            || [
                                Some(process.label()),
                                Some(process.name.as_ref()),
                                process.image.as_deref(),
                            ]
                            .into_iter()
                            .flatten()
                            .any(|value| value.to_lowercase().contains(&self.query)));
                    matches.then_some(index)
                }),
        );
        if self.sort.1 != ColumnSort::Default {
            let sort = Sort {
                column: PROCESS_COLUMNS[self.sort.0],
                descending: self.sort.1 == ColumnSort::Descending,
                disk_percent: false,
            };
            self.visible.sort_unstable_by(|&left, &right| {
                sort.compare(&self.items[left], &self.items[right])
            });
        }
    }
}

impl TableDelegate for Processes {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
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
        self.sort = (index, sort);
        self.rebuild();
        cx.notify();
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let process = &self.items[self.visible[row]];
        let value = match column {
            0 => process.label().to_owned(),
            1 => process.id.pid.to_string(),
            2 => percentage(process.cpu),
            3 => bytes(process.memory, false),
            4 => bytes(process.disk, true),
            5 => bytes(process.network, true),
            _ => percentage(process.gpu),
        };
        let heat = match column {
            2 => process.cpu,
            6 => process.gpu,
            4 => process.disk_activity,
            _ => None,
        }
        .unwrap_or_default();
        div()
            .w_full()
            .min_w_0()
            .h_full()
            .h_flex()
            .gap_2()
            .when(column == 0, |d| {
                d.child(
                    Icon::new(IconName::PanelBottom)
                        .small()
                        .text_color(rgb(0x3483be)),
                )
            })
            .when(heat > 0.1, |d| {
                d.bg(Hsla::from(rgb(0xe7a338)).opacity((heat as f32 / 100.).sqrt().min(0.42)))
            })
            .child(clipped(("process-cell", row * 7 + column), value))
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let message = if self.query.is_empty() {
            label(
                "等待进程数据",
                "等待處理程序資料",
                "Waiting for process data",
            )
        } else {
            label(
                "没有匹配的进程",
                "沒有相符的處理程序",
                "No matching processes",
            )
        };
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child(message)
    }
}

#[cfg(test)]
#[path = "../../tests/task-manager/gpui_processes.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/task-manager/gpui_layout_preview.rs"]
mod layout_preview;
