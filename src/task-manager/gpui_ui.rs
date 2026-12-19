use std::{collections::VecDeque, io, ptr::null_mut, time::Duration};

use gpui::{
    AnyWindowHandle, App, Application, Bounds, Context, Entity, Hsla, IntoElement, Render,
    Subscription, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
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
    model::{Column as ProcessColumn, DeviceKind, Group, Process, ProcessId, Row, Sort, percent},
    panels::{
        Page,
        preferences::{Preferences, Theme as ThemePreference},
    },
    sampler::{Rate, Sampler, Snapshot},
};

mod connections;
mod dashboard;
mod details;
mod device_groups;
mod endpoints;
mod group_facts;
mod history;
mod icons;
mod inspection;
mod options;
mod pages;
mod performance;
mod plots;
mod processes;
mod shell;
mod startup;
use icons::ProcessIcons;
use plots::*;
use processes::{ProcessActivated, ProcessSelection, Processes};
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
    let sampler = Sampler::start(null_mut(), Page::Processes, preferences)?;
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            gpui_component::set_locale("zh-CN");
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
    window: AnyWindowHandle,
    table: Entity<TableState<Processes>>,
    _table_events: Subscription,
    _process_activations: Subscription,
    detail_view: details::DetailView,
    dates: Entity<gpui_component::date_picker::DatePickerState>,
    trends: history::Trends,
    connections: connections::Connections,
    startup: startup::State,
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
        cx.subscribe(&page_table, |this, table, event: &TableEvent, cx| {
            if this.page == Page::History
                && let TableEvent::SelectRow(row) = event
                && let Some(key) = table.read(cx).delegate().history_key(*row)
            {
                this.select_usage(key.to_owned(), cx);
            }
        })
        .detach();
        let table_events = cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
            if let TableEvent::SelectRow(row) = event {
                table.update(cx, |table, _| table.delegate_mut().select_row(*row));
                this.sync_sampling(cx);
                let processes = table.read(cx).delegate();
                this.plots.selection(
                    processes.selected_process(),
                    processes.selected_application(),
                );
                cx.notify();
            }
        });
        let process_activations = cx.subscribe(&table, |this, _, _: &ProcessActivated, cx| {
            this.ui.hide_details = false;
            this.sync_sampling(cx);
            cx.notify();
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(label(
                "搜索名称、PID 或程序路径",
                "搜尋名稱、PID 或程式路徑",
                "Search name, PID, or path",
            ))
        });
        let dates = cx.new(|cx| {
            gpui_component::date_picker::DatePickerState::range(window, cx).number_of_months(1)
        });
        cx.subscribe(&dates, |this, _, event, cx| {
            let gpui_component::date_picker::DatePickerEvent::Change(date) = event;
            this.pick_history(*date, cx);
        })
        .detach();
        let search_events = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().trim().to_lowercase();
                this.table.update(cx, |table, cx| {
                    let processes = table.delegate_mut();
                    processes.query = query;
                    processes.rebuild();
                    processes.select_row(0);
                    Processes::sync_selection(table, cx);
                    table.scroll_to_row(0, cx);
                });
                let processes = this.table.read(cx).delegate();
                this.plots.selection(
                    processes.selected_process(),
                    processes.selected_application(),
                );
                this.sync_sampling(cx);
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
            window: window.window_handle(),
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
            _process_activations: process_activations,
            detail_view: Default::default(),
            dates,
            trends: Default::default(),
            connections: Default::default(),
            startup: Default::default(),
        }
    }

    fn sync_sampling(&mut self, cx: &App) {
        let processes = self.table.read(cx).delegate();
        let visible = self.page == Page::Processes && self.ui.tab == 0 && !self.ui.hide_details;
        let mut targets = if visible {
            processes.selected_ids()
        } else {
            Vec::new()
        };
        targets.sort_unstable_by_key(|id| id.pid);
        self.detail_view
            .retain_for(if visible && !processes.selected_application() {
                targets.first().copied()
            } else {
                None
            });
        self.sampler.select_targets(self.page, targets);
    }

    fn receive(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        if self.layout_preview {
            return;
        }
        let evicted = self.table.update(cx, |table, cx| {
            let (changed, evicted) = table.delegate_mut().icons.drain();
            if changed {
                cx.notify();
                if self.page == Page::History {
                    self.page_table.update(cx, |_, cx| cx.notify());
                }
            }
            evicted
        });
        if !evicted.is_empty() {
            let _ = cx.update_window(self.window, |_, window, cx| {
                ProcessIcons::release_evicted(evicted, window, cx);
            });
        }
        let Some(mut snapshot) = self.sampler.snapshot() else {
            if !self.ui.still
                && self.rate != Rate::Paused
                && matches!(self.ui.tab, 0 | 1)
                && self.plots.moving(self.rate)
                && (self.ui.tab != 0 || !self.ui.compact)
            {
                cx.notify();
            }
            return;
        };
        if let Some(data) = &self.page_data
            && (self.page != Page::History || self.preferences.local_history)
        {
            data.apply(
                self.page,
                self.preferences,
                &mut snapshot,
                self.sampler.local_history_revision(),
            );
        }
        self.devices.clone_from(&snapshot.devices);
        if snapshot.panel.matches(self.page) {
            self.panel = std::mem::take(&mut snapshot.panel);
        }
        snapshot.panel = Default::default();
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
            if self.page != Page::History || self.preferences.local_history {
                self.update_page_rows(cx);
            }
            cx.notify();
            return;
        }
        self.table.update(cx, |table, cx| {
            let processes = table.delegate_mut();
            std::mem::swap(&mut processes.items, &mut snapshot.processes);
            processes.rebuild();
            Processes::sync_selection(table, cx);
            self.plots.selection(
                table.delegate().selected_process(),
                table.delegate().selected_application(),
            );
            cx.notify();
        });
        self.sampler.recycle(snapshot);
        self.sync_sampling(cx);
        self.refresh_connections(cx);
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
                                                this.sync_sampling(cx);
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
                            .child(self.detail_tabs(process, cx)),
                    ),
            )
            .child(self.process_actions(process_id, vec![process_id], cx))
    }

    fn process_actions(
        &self,
        process_id: ProcessId,
        targets: Vec<ProcessId>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let application = targets.len() > 1;
        div()
            .h_flex()
            .h(px(46.))
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("process-location")
                    .small()
                    .outline()
                    .icon(IconName::Folder)
                    .label("文件位置")
                    .on_click(cx.listener(move |_, _, _, _| {
                        if let Err(error) = actions::open_file_location(null_mut(), process_id) {
                            crate::win::message(null_mut(), &error.to_string(), true);
                        }
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("end-process")
                    .small()
                    .danger()
                    .label(if application {
                        "结束应用"
                    } else {
                        "结束任务"
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let targets = targets.clone();
                        cx.spawn(async move |_, cx| {
                            let result = cx
                                .background_executor()
                                .spawn(async move {
                                    if application {
                                        actions::end_tree(&targets)
                                    } else {
                                        actions::end_task(process_id)
                                    }
                                })
                                .await;
                            if let Err(error) = result {
                                crate::win::message(null_mut(), &error.to_string(), true);
                            }
                        })
                        .detach();
                    })),
            )
    }

    fn set_group(&mut self, group: Option<Group>, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            let processes = table.delegate_mut();
            processes.group_filter = group;
            processes.rebuild();
            Processes::sync_selection(table, cx);
            cx.notify();
        });
        let processes = self.table.read(cx).delegate();
        self.plots.selection(
            processes.selected_process(),
            processes.selected_application(),
        );
        self.sync_sampling(cx);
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
        .children(facts.into_iter().enumerate().map(|(i, (label, value))| {
            let label_id = (title, i);
            div()
                .h_flex()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(clipped((title, i + 10000), label)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(198.))
                        .text_xs()
                        .child(clipped(label_id, value)),
                )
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

#[cfg(test)]
#[path = "../../tests/task-manager/gpui_processes.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/task-manager/gpui_layout_preview.rs"]
mod layout_preview;
