use super::*;

struct Graph {
    name: String,
    reading: String,
    key: String,
}

pub(super) fn metric_columns(kind: DeviceKind, width: f32, count: usize) -> usize {
    let min_width = match kind {
        DeviceKind::Gpu | DeviceKind::Npu => 235.,
        DeviceKind::Memory => 205.,
        _ => 165.,
    };
    let max = match kind {
        DeviceKind::Memory => 3,
        _ => 5,
    };
    ((width / min_width) as usize).clamp(1, max.min(count.max(1)))
}

impl Monitor {
    fn graph(&self, name: impl Into<String>, key: String, format: fn(f64) -> String) -> Graph {
        let reading = self.plots.current(&key).map_or_else(|| "—".into(), format);
        Graph {
            name: name.into(),
            reading,
            key,
        }
    }

    fn io_graphs(&self, d: &Device) -> Vec<Graph> {
        let (input, output) = if d.kind == DeviceKind::Disk {
            ("读取", "写入")
        } else {
            ("接收", "发送")
        };
        vec![
            self.graph(input, format!("in:{}", d.id), |v| rate(Some(v))),
            self.graph(output, format!("out:{}", d.id), |v| rate(Some(v))),
        ]
    }

    fn metrics(&self, d: &Device) -> Vec<Graph> {
        let size = |v: f64| bytes(Some(v as u64), false);
        match d.kind {
            DeviceKind::Cpu => {
                let mut rows = vec![
                    self.graph("频率", "metric:频率".into(), |v| format!("{v:.2} GHz")),
                    self.graph("内核时间", "kernel".into(), |v| percentage(Some(v))),
                ];
                rows.extend(
                    ["进程", "线程", "句柄"].map(|name| {
                        self.graph(name, format!("metric:{name}"), |v| format!("{v:.0}"))
                    }),
                );
                rows
            }
            DeviceKind::Memory => ["已提交", "可用", "缓存", "分页池", "非分页池", "压缩内存"]
                .into_iter()
                .map(|name| self.graph(name, format!("metric:{name}"), size))
                .collect(),
            DeviceKind::Disk => {
                let mut rows = self.io_graphs(d);
                rows.push(self.graph(
                    "响应时间",
                    format!("metric:响应时间:{}", d.id),
                    |v| format!("{v:.1} ms"),
                ));
                rows
            }
            DeviceKind::Network => {
                let mut rows = self.io_graphs(d);
                if d.network
                    .as_ref()
                    .is_some_and(|info| info.link_type == "Wi-Fi")
                {
                    rows.push(self.graph(
                        "信号强度",
                        format!("metric:信号强度:{}", d.id),
                        |v| percentage(Some(v)),
                    ));
                }
                rows
            }
            DeviceKind::Gpu | DeviceKind::Npu => {
                let names = if d.kind == DeviceKind::Npu {
                    ["专用内存", "共享内存"]
                } else {
                    ["专用显存", "共享显存"]
                };
                let mut rows = vec![
                    self.graph(names[0], format!("metric:专用显存:{}", d.id), size),
                    self.graph(names[1], format!("metric:共享显存:{}", d.id), size),
                ];
                let key = format!("metric:温度:{}", d.id);
                if self.plots.series.contains_key(&key) {
                    rows.push(self.graph("温度", key, |v| format!("{v:.1} °C")));
                }
                rows
            }
        }
    }

    fn breakdown(&self, d: &Device, expanded: bool) -> Vec<Graph> {
        let percent = |v| percentage(Some(v));
        match d.kind {
            DeviceKind::Cpu => (0..self.ui.cores)
                .map(|j| self.graph(format!("CPU {j}"), format!("core{j}"), percent))
                .collect(),
            DeviceKind::Gpu | DeviceKind::Npu if expanded => d
                .engines
                .iter()
                .map(|(name, _)| {
                    self.graph(name.to_string(), format!("engine:{}:{name}", d.id), percent)
                })
                .collect(),
            DeviceKind::Disk | DeviceKind::Network if expanded => self.io_graphs(d),
            _ => vec![],
        }
    }

    fn chart_rows(
        &self,
        device: &Device,
        charts: &[Graph],
        cols: usize,
        h: f32,
        cx: &App,
    ) -> Vec<gpui::AnyElement> {
        let color = Hsla::from(rgb(COLORS[index(device)]));
        charts
            .chunks(cols)
            .map(|row| {
                div()
                    .h_flex()
                    .gap_3()
                    .flex_shrink_0()
                    .h(px(h))
                    .children((0..cols).map(|j| {
                        div()
                            .v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .gap_1()
                            .pb_2()
                            .when_some(row.get(j), |cell, Graph { name, reading, key }| {
                                cell.child(
                                    div()
                                        .h_flex()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(clipped(
                                            gpui::SharedString::from(key.clone()),
                                            name.clone(),
                                        ))
                                        .child(
                                            div().flex_shrink_0().text_xs().child(reading.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .border_1()
                                        .border_color(color.opacity(0.16))
                                        .child(self.plot(key.clone(), index(device), true, 60.)),
                                )
                            })
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn main_chart(&self, device: &Device, h: f32, cx: &App) -> gpui::AnyElement {
        let label = match device.kind {
            DeviceKind::Network => "总吞吐量".to_string(),
            DeviceKind::Disk => "活动时间".into(),
            _ => format!("{} 利用率", title(device)),
        };
        let t = cx.theme();
        card(cx)
            .v_flex()
            .flex_shrink_0()
            .h(px(h))
            .px_4()
            .pb_4()
            .child(
                div()
                    .h_flex()
                    .gap_4()
                    .h(px(62.))
                    .flex_shrink_0()
                    .child(div().text_size(px(17.)).font_semibold().child(label))
                    .child(
                        div()
                            .text_size(px(32.))
                            .font_weight(gpui::FontWeight::LIGHT)
                            .child(reading(device)),
                    )
                    .child(div().flex_1())
                    .child(div().text_color(t.muted_foreground).child("最近 60 秒")),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .h_full()
                            .flex_1()
                            .border_1()
                            .border_color(Hsla::from(rgb(COLORS[index(device)])).opacity(0.17))
                            .child(self.plot(
                                format!("device:{}", device.id),
                                index(device),
                                true,
                                60.,
                            )),
                    )
                    .when(device.kind != DeviceKind::Network, |row| {
                        row.child(
                            div()
                                .v_flex()
                                .h_full()
                                .justify_between()
                                .text_right()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child("100%")
                                .child("50%")
                                .child("0%"),
                        )
                    }),
            )
            .into_any_element()
    }
    pub(super) fn device_charts(
        &self,
        device: &Device,
        expanded: bool,
        height: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let mut result = Vec::new();
        let cpu = device.kind == DeviceKind::Cpu;
        let breakdown = self.breakdown(device, expanded);
        let accelerator = matches!(device.kind, DeviceKind::Gpu | DeviceKind::Npu);
        if !expanded || breakdown.is_empty() || accelerator {
            let mut metrics = self.metrics(device);
            if accelerator && expanded {
                metrics.insert(
                    0,
                    self.graph("利用率", format!("device:{}", device.id), |v| {
                        percentage(Some(v))
                    }),
                );
            }
            let h = if cpu {
                (height - 430.).clamp(210., 460.)
            } else if device.kind == DeviceKind::Memory {
                (height - 510.).clamp(190., 420.)
            } else if accelerator {
                (height * 0.42).clamp(185., 400.)
            } else {
                (height * 0.49).clamp(220., 520.)
            };
            if !expanded || breakdown.is_empty() {
                result.push(self.main_chart(device, h, cx));
            }
            if device.kind == DeviceKind::Memory {
                result.push(composition::memory_bar(self.plots.memory, cx));
            }
            let cols = metric_columns(device.kind, width, metrics.len());
            for row in metrics.chunks(cols) {
                result.push(
                    div()
                        .h_flex()
                        .mt(px(10.))
                        .h(px(if accelerator { 148. } else { 112. }))
                        .gap(px(10.))
                        .flex_shrink_0()
                        .children(row.iter().map(|Graph { name, reading, key }| {
                            let info = device.accelerator.as_deref();
                            let limit = match name.as_str() {
                                "已提交" => Some(self.plots.memory.commit_limit),
                                "专用显存" | "专用内存" => {
                                    info.and_then(|i| i.dedicated_capacity)
                                }
                                "共享显存" | "共享内存" => {
                                    info.and_then(|i| i.shared_capacity)
                                }
                                _ => None,
                            }
                            .filter(|&n| n > 0);
                            let label = limit.map_or_else(
                                || reading.clone(),
                                |n| format!("{reading} / {}", bytes(Some(n), false)),
                            );
                            card(cx)
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .p_3()
                                .gap_2()
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .font_semibold()
                                                .flex_shrink_0()
                                                .child(name.clone()),
                                        )
                                        .child(
                                            div()
                                                .h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .text_right()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(clipped(
                                                    gpui::SharedString::from(key.clone()),
                                                    label,
                                                )),
                                        ),
                                )
                                .when_some(
                                    limit.zip(self.plots.current(key)),
                                    |cell, (capacity, used)| {
                                        let share = (used / capacity as f64).clamp(0., 1.) as f32;
                                        cell.child(
                                            div()
                                                .w_full()
                                                .h(px(5.))
                                                .rounded_full()
                                                .bg(cx.theme().muted)
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .rounded_full()
                                                        .w(gpui::relative(share))
                                                        .bg(rgb(COLORS[index(device)])),
                                                ),
                                        )
                                    },
                                )
                                .child(div().flex_1().min_h_0().child(self.plot(
                                    key.clone(),
                                    index(device),
                                    true,
                                    60.,
                                )))
                        }))
                        .into_any_element(),
                );
            }
        }
        if !breakdown.is_empty() {
            let cols = if expanded {
                match breakdown.len() {
                    1 => 1,
                    2..=6 => 2,
                    7..=12 => 3,
                    _ => 4,
                }
            } else if cpu {
                if width >= 840. {
                    8
                } else if width >= 690. {
                    6
                } else {
                    4
                }
            } else {
                2
            };
            let rows = breakdown.len().div_ceil(cols);
            let h = if expanded {
                let header = if accelerator {
                    if width < 940. { 316. } else { 158. }
                } else {
                    0.
                };
                ((height - 70. - header) / rows as f32).clamp(100., 460.)
            } else if cpu {
                80.
            } else {
                136.
            };
            let name = match device.kind {
                DeviceKind::Cpu => "逻辑处理器",
                DeviceKind::Disk => "读写速度",
                DeviceKind::Network => "收发速度",
                _ => "引擎",
            };
            result.push(
                card(cx)
                    .v_flex()
                    .flex_shrink_0()
                    .mt(px(if expanded && !accelerator { 0. } else { 10. }))
                    .px_4()
                    .pb_2()
                    .child(
                        div()
                            .h_flex()
                            .gap_3()
                            .h(px(46.))
                            .flex_shrink_0()
                            .child(div().font_semibold().text_size(px(16.)).child(name))
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(breakdown.len().to_string()),
                            )
                            .when(!expanded, |d| {
                                d.child(
                                    Button::new("expand-graphs")
                                        .small()
                                        .ghost()
                                        .label("展开查看")
                                        .icon(IconName::ChevronRight)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui.expanded = true;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .children(self.chart_rows(device, &breakdown, cols, h, cx))
                    .into_any_element(),
            );
        }
        result
    }
}
