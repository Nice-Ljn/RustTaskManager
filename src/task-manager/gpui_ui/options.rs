use super::*;
use gpui_component::switch::Switch;
impl Monitor {
    pub(super) fn options(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let tab = self.ui.tab;
        let t = cx.theme();
        let section = self.ui.section;
        let rail: &[&str] = if tab == 6 {
            &["托盘", "桌面监视器", "任务栏", "阈值", "资源概览"]
        } else {
            &["语言与外观", "数据与历史", "动画", "权限", "快捷键"]
        };
        let row = |name: &'static str| {
            card(cx)
                .h_flex()
                .h(px(72.))
                .flex_shrink_0()
                .px_4()
                .gap_3()
                .child(Icon::new(IconName::Settings2).small())
                .child(name)
                .child(div().flex_1())
        };
        let mut body = div().v_flex().gap_2().flex_1().min_w_0().child(
            div()
                .text_lg()
                .mb_1()
                .child(if tab == 8 { "关于" } else { rail[section] }),
        );
        if tab == 8 {
            body = body
                .child(
                    card(cx)
                        .p_5()
                        .h_flex()
                        .gap_4()
                        .child(Icon::new(IconName::LayoutDashboard).large())
                        .child(div().text_xl().child("Rust 任务管理器"))
                        .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                )
                .child(row("界面设计参考").child("Argus · Ray-lea"))
                .child(row("界面框架").child("GPUI / GPUI Component"))
                .child(row("平台").child("Windows"));
        } else if tab == 6 && section == 4 {
            body = body.children((0..5).map(|i| {
                row(LABELS[i])
                    .child(div().w(px(160.)).h(px(40.)).child(self.plot(
                        format!("total{i}"),
                        i,
                        false,
                        60.,
                    )))
                    .child(self.reading(i))
                    .child(
                        Switch::new(("visible", i))
                            .checked(!self.ui.hidden[i])
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                this.ui.hidden[i] = !*v;
                                if this.ui.hidden.iter().all(|v| *v) {
                                    this.ui.hidden[i] = false;
                                }
                                cx.notify();
                            })),
                    )
            }));
        } else if tab == 6 {
            let style = self.ui.preview_style[section];
            if section != 3 {
                body = body.child(
                    card(cx).v_flex().p_4().gap_3().child("样式预览").child(
                        div().h_flex().gap_2().children(
                            ["标签", "曲线", "胶囊", "数字"]
                                .into_iter()
                                .enumerate()
                                .map(|(j, name)| {
                                    card(cx)
                                        .id(("preview", j))
                                        .v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .p_2()
                                        .cursor_pointer()
                                        .when(j == style, |d| d.border_color(rgb(0x0078d4)))
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .h(px(if section == 1 { 128. } else { 44. }))
                                                .children(
                                                    (0..5)
                                                        .filter(|i| {
                                                            !self.ui.preview_hidden[section][*i]
                                                        })
                                                        .take(2)
                                                        .map(|i| {
                                                            div()
                                                                .flex_1()
                                                                .v_flex()
                                                                .items_center()
                                                                .when(j == 2, |d| {
                                                                    d.bg(t.muted).rounded_full()
                                                                })
                                                                .when(j == 0, |d| {
                                                                    d.child(LABELS[i])
                                                                })
                                                                .when(j == 1, |d| {
                                                                    d.child(
                                                                        div()
                                                                            .w_full()
                                                                            .h(px(23.))
                                                                            .child(self.plot(
                                                                                format!("total{i}"),
                                                                                i,
                                                                                false,
                                                                                60.,
                                                                            )),
                                                                    )
                                                                })
                                                                .child(percentage(self.totals[i]))
                                                        }),
                                                ),
                                        )
                                        .child(name)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui.preview_style[section] = j;
                                            cx.notify();
                                        }))
                                }),
                        ),
                    ),
                );
            }
            body = body.child(
                card(cx)
                    .v_flex()
                    .p_4()
                    .gap_3()
                    .child(if section == 3 {
                        "高占用提示"
                    } else {
                        "监视指标 · 窗口内预览"
                    })
                    .children((0..5).map(|i| {
                        div()
                            .h_flex()
                            .h(px(40.))
                            .gap_3()
                            .child(div().size(px(8.)).rounded_full().bg(rgb(COLORS[i])))
                            .child(div().w(px(220.)).child(LABELS[i]))
                            .child(self.reading(i))
                            .child(div().flex_1())
                            .when(section == 3, |d| {
                                d.children([70, 80, 90, 100].into_iter().map(|v| {
                                    Button::new(("threshold", i * 110 + v))
                                        .small()
                                        .outline()
                                        .when(self.ui.thresholds[i] == v, |b| b.primary())
                                        .label(format!("{v}%"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui.thresholds[i] = v;
                                            cx.notify();
                                        }))
                                }))
                            })
                            .when(section != 3, |d| {
                                d.child(
                                    Switch::new(("metric", i))
                                        .checked(!self.ui.preview_hidden[section][i])
                                        .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                            this.ui.preview_hidden[section][i] = !*v;
                                            cx.notify();
                                        })),
                                )
                            })
                    })),
            );
        } else if section == 0 {
            body = body
                .child(row("界面语言").child(label("简体中文", "繁體中文", "English")))
                .child(
                    row("主题").children(
                        [
                            (ThemePreference::System, "跟随系统"),
                            (ThemePreference::Light, "浅色"),
                            (ThemePreference::Dark, "深色"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (mode, title))| {
                            Button::new(("theme", i))
                                .small()
                                .outline()
                                .label(title)
                                .when(self.preferences.theme == mode, |b| b.primary())
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    Theme::change(
                                        if mode.dark() {
                                            ThemeMode::Dark
                                        } else {
                                            ThemeMode::Light
                                        },
                                        Some(w),
                                        cx,
                                    );
                                    this.preferences.theme = mode;
                                    this.save();
                                    cx.notify();
                                }))
                        }),
                    ),
                )
                .child(
                    row("进程详情").child(
                        Switch::new("detail")
                            .checked(!self.ui.hide_details)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.ui.hide_details = !*v;
                                this.sync_sampling(cx);
                                cx.notify();
                            })),
                    ),
                );
        } else if section == 3 {
            body = body.child(row("当前权限").child(if self.ui.elevated {
                "管理员权限"
            } else {
                "标准权限"
            }));
        } else if section == 4 {
            body = body
                .child(row("选择相邻行").child("↑   ↓"))
                .child(row("关闭窗口").child("Alt + F4"));
        } else if section == 1 {
            body = body
                .child(
                    row("刷新速度").children(
                        [
                            (Rate::Fast, "0.5 秒"),
                            (Rate::Normal, "1 秒"),
                            (Rate::Low, "4 秒"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (rate, title))| {
                            Button::new(("rate", i))
                                .small()
                                .outline()
                                .label(title)
                                .when(self.rate == rate, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.rate = rate;
                                    this.resume_rate = rate;
                                    this.preferences.rate = rate;
                                    this.sampler.change_rate(rate);
                                    this.save();
                                    cx.notify();
                                }))
                        }),
                    ),
                )
                .child(row("历史来源").child(if self.preferences.local_history {
                    "本地记录"
                } else {
                    "系统历史"
                }));
        } else {
            body = body.child(
                row("平滑滚动图表").child(Switch::new("motion").checked(!self.ui.still).on_click(
                    cx.listener(|this, v: &bool, _, cx| {
                        this.ui.still = !*v;
                        cx.notify();
                    }),
                )),
            );
        }
        div()
            .size_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .gap_8()
                    .size_full()
                    .max_w(px(if tab == 8 { 780. } else { 1180. }))
                    .pt_3()
                    .when(tab != 8, |d| {
                        d.child(div().w(px(190.)).v_flex().gap_1().children(
                            rail.iter().enumerate().map(|(i, name)| {
                                div()
                                    .id(("section", i))
                                    .px_3()
                                    .gap_3()
                                    .h_flex()
                                    .h(px(38.))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(t.muted))
                                    .when(section == i, |d| {
                                        d.bg(t.background).border_l_2().border_color(rgb(0x0078cc))
                                    })
                                    .child(Icon::new(IconName::Settings).small())
                                    .child(*name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui.section = i;
                                        cx.notify();
                                    }))
                            }),
                        ))
                    })
                    .child(body.overflow_y_scrollbar()),
            )
            .into_any_element()
    }
    fn save(&self) {
        if let Err(e) = self.preferences.save() {
            crate::win::message(null_mut(), &e.to_string(), true);
        }
    }
}
