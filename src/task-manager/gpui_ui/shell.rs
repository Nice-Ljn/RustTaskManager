use super::*;
#[derive(Default)]
pub(super) struct Layout {
    pub tab: usize,
    pub elevated: bool,
    pub preview_style: [usize; 4],
    pub preview_hidden: [[bool; 5]; 4],
    pub thresholds: [usize; 5],
    pub still: bool,
    pub hide_details: bool,
    pub hidden: [bool; 5],
    pub device: Option<std::sync::Arc<str>>,
    pub expanded: bool,
    pub flat_grid: bool,
    pub history: usize,
    pub cpu_topology: Option<crate::model::CpuTopology>,
    pub cpu_base_mhz: Option<u32>,
    pub section: usize,
    pub threads: usize,
    pub handles: u32,
    pub cache: u64,
    pub pool: u64,
    pub uptime: String,
    pub cores: usize,
    pub status: String,
    pub queries: [String; 11],
    pub compact: bool,
}
impl Layout {
    pub fn show_device(&mut self, id: Option<std::sync::Arc<str>>) {
        self.device = id;
        self.expanded = false;
    }

    pub fn capture(&mut self, s: &Snapshot) {
        self.cpu_topology = s.cpu_topology;
        self.cpu_base_mhz = s.cpu_base_mhz;
        if self
            .device
            .as_ref()
            .is_some_and(|id| !s.devices.iter().any(|d| d.id == *id))
        {
            self.show_device(None);
        }
        self.threads = s.thread_count;
        self.handles = s.handle_count;
        self.cache = s.memory.cache;
        self.pool = s.memory.paged_pool;
        let t = s.uptime.as_secs();
        self.uptime = format!(
            "{} 天 {:02}:{:02}:{:02}",
            t / 86400,
            t / 3600 % 24,
            t / 60 % 60,
            t % 60
        );
        self.cores = s.logical_cpus.len();
        self.status = format!(
            "线程  {}      句柄  {}      缓存  {}      分页池  {}      已运行  {}",
            self.threads,
            self.handles,
            bytes(Some(self.cache), false),
            bytes(Some(self.pool), false),
            self.uptime
        );
    }
}
pub(super) fn clipped(id: impl Into<gpui::ElementId>, value: String) -> impl IntoElement {
    div()
        .id(id)
        .min_w_0()
        .flex_1()
        .truncate()
        .child(value.clone())
        .tooltip(move |w, cx| Tooltip::new(value.clone()).build(w, cx))
}
pub(super) fn card(cx: &App) -> gpui::Div {
    div()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(9.))
        .overflow_hidden()
}
const TABS: [(&str, Page); 11] = [
    ("进程", Page::Processes),
    ("性能", Page::Performance),
    ("服务", Page::Services),
    ("启动", Page::Startup),
    ("连接", Page::Processes),
    ("历史", Page::History),
    ("组件", Page::Settings),
    ("设置", Page::Settings),
    ("关于", Page::Settings),
    ("用户", Page::Users),
    ("详细信息", Page::Details),
];
impl Monitor {
    pub(super) fn navigate(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.ui.queries[self.ui.tab] = self.search.read(cx).value().to_string();
        self.ui.tab = i;
        self.ui.section = 0;
        let page = TABS[i].1;
        if page == Page::Performance {
            self.ui.show_device(None);
        }
        self.search.update(cx, |input, cx| {
            input.set_placeholder(
                match i {
                    2 => "搜索服务名称、描述或 PID",
                    3 => "搜索名称、发布者或命令",
                    4 => "搜索进程、PID、协议、地址或端口",
                    5 => "搜索应用名称或标识",
                    9 => "搜索用户",
                    _ => "搜索名称、PID、路径或服务",
                },
                w,
                cx,
            );
            input.set_value(self.ui.queries[i].clone(), w, cx);
        });
        self.switch_page(page, cx);
    }
    fn header(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let tab = self.ui.tab;
        div()
            .v_flex()
            .flex_shrink_0()
            .child(
                TitleBar::new()
                    .h(px(46.))
                    .bg(gpui::transparent_black())
                    .border_0()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .w(px(240.))
                            .pl_2()
                            .child(
                                div()
                                    .rounded(px(5.))
                                    .p_1()
                                    .bg(rgb(0x242832))
                                    .text_color(rgb(0xe4f5ff))
                                    .child(Icon::new(IconName::LayoutDashboard).small()),
                            )
                            .child("任务管理器"),
                    )
                    .child(div().w(px(390.)).when(
                        self.page.searchable() && self.page != Page::History,
                        |d| {
                            d.child(
                                Input::new(&self.search)
                                    .small()
                                    .prefix(Icon::new(IconName::Search))
                                    .cleanable(true),
                            )
                        },
                    ))
                    .child(div().w(px(106.))),
            )
            .child(
                div()
                    .h_flex()
                    .h(px(42.))
                    .px_3()
                    .gap_1()
                    .children(TABS.iter().enumerate().map(|(i, (name, _))| {
                        div()
                            .id(("tab", i))
                            .v_flex()
                            .items_center()
                            .justify_center()
                            .h_full()
                            .px_3()
                            .gap_1()
                            .cursor_pointer()
                            .rounded_md()
                            .hover(|d| d.bg(t.muted))
                            .text_color(if tab == i {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .child(*name)
                            .child(
                                div()
                                    .h(px(3.))
                                    .w(px(18.))
                                    .rounded_full()
                                    .when(tab == i, |d| d.bg(rgb(0x0078cc))),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| this.navigate(i, w, cx)))
                    }))
                    .child(div().flex_1())
                    .when(tab == 0, |d| {
                        d.child(
                            Button::new("band")
                                .small()
                                .outline()
                                .icon(IconName::LayoutDashboard)
                                .tooltip("显示或隐藏资源图")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui.compact = !this.ui.compact;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("details")
                                .small()
                                .outline()
                                .icon(IconName::PanelRight)
                                .tooltip("进程详情")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui.hide_details = !this.ui.hide_details;
                                    this.sync_sampling(cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(tab == 2 || tab == 3, |d| {
                        d.child(
                            Button::new("manage")
                                .small()
                                .outline()
                                .label(if tab == 2 {
                                    "打开服务"
                                } else {
                                    "管理启动项"
                                })
                                .on_click(cx.listener(move |_, _, _, _| {
                                    let result = if tab == 2 {
                                        actions::services_console(null_mut())
                                    } else {
                                        actions::startup_settings(null_mut())
                                    };
                                    if let Err(e) = result {
                                        crate::win::message(null_mut(), &e.to_string(), true);
                                    }
                                })),
                        )
                    })
                    .child(
                        Button::new("refresh")
                            .small()
                            .outline()
                            .icon(IconName::Redo)
                            .tooltip("刷新")
                            .on_click(cx.listener(|this, _, _, _| this.sampler.refresh())),
                    )
                    .child(
                        Button::new("more")
                            .small()
                            .outline()
                            .icon(IconName::Ellipsis)
                            .tooltip("更多设置")
                            .on_click(cx.listener(|this, _, w, cx| this.navigate(7, w, cx))),
                    ),
            )
    }
}
impl Render for Monitor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let paused = self.rate == Rate::Paused;
        let height = f32::from(w.viewport_size().height) - 120.;
        let body = match self.ui.tab {
            0 => self.home(cx),
            1 => self.performance(height, f32::from(w.viewport_size().width), cx),
            6..=8 => self.options(cx),
            _ => self.render_page(height, cx),
        };
        div()
            .v_flex()
            .size_full()
            .overflow_hidden()
            .text_size(px(13.))
            .text_color(t.foreground)
            .bg(if t.is_dark() {
                rgb(0x1c1d21)
            } else {
                rgb(0xf3f3f4)
            })
            .child(self.header(cx))
            .child(div().w_full().h(px(height)).px_3().min_h_0().child(body))
            .child(
                div()
                    .h_flex()
                    .px_4()
                    .gap_4()
                    .h(px(32.))
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(format!("v{}", env!("CARGO_PKG_VERSION")))
                    .child(div().flex_1().truncate().child(self.ui.status.clone()))
                    .child(
                        Button::new("rate")
                            .small()
                            .ghost()
                            .label(match self.rate {
                                Rate::Paused => "已暂停   ▶",
                                Rate::Normal => "●   每 1 秒刷新    Ⅱ",
                                Rate::Low => "●   每 4 秒刷新    Ⅱ",
                                Rate::Fast => "●   每 0.5 秒刷新    Ⅱ",
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.rate = if paused {
                                    this.resume_rate
                                } else {
                                    Rate::Paused
                                };
                                this.sampler.change_rate(this.rate);
                                cx.notify();
                            })),
                    )
                    .child(if self.ui.elevated {
                        "管理员权限"
                    } else {
                        "标准权限"
                    }),
            )
    }
}
