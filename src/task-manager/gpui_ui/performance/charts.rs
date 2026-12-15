use super::*;

struct Graph {
    name: String,
    reading: String,
    key: String,
}

fn available(value: Option<&str>) -> String {
    value.filter(|s| !s.trim().is_empty()).unwrap_or("—").into()
}

fn link_speed(bits: Option<u64>) -> String {
    match bits {
        Some(n) if n >= 1_000_000_000 => format!("{:.1} Gbps", n as f64 / 1e9),
        Some(n) if n >= 1_000_000 => format!("{:.1} Mbps", n as f64 / 1e6),
        Some(n) => format!("{:.1} Kbps", n as f64 / 1e3),
        None => "—".into(),
    }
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
            DeviceKind::Memory => ["已提交", "可用", "缓存", "分页池"]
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
            DeviceKind::Network => self.io_graphs(d),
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

    fn stats(&self, device: &Device) -> Vec<(&'static str, String)> {
        match device.kind {
            DeviceKind::Cpu => vec![
                ("逻辑处理器", self.logical_count.to_string()),
                ("进程", self.process_count.to_string()),
                ("线程", self.ui.threads.to_string()),
                ("正常运行时间", available(Some(&self.ui.uptime))),
            ],
            DeviceKind::Memory => vec![
                ("使用中", bytes(Some(self.memory_used), false)),
                ("总计", bytes(Some(self.memory_total), false)),
            ],
            DeviceKind::Disk => {
                let info = device.disk.as_deref();
                let yes_no = |flag| match flag {
                    Some(true) => "是".to_string(),
                    Some(false) => "否".to_string(),
                    None => "—".to_string(),
                };
                vec![
                    (
                        "磁盘类型",
                        available(info.and_then(|i| i.media_type.as_deref())),
                    ),
                    ("容量", bytes(info.and_then(|i| i.capacity), false)),
                    ("已格式化", bytes(info.and_then(|i| i.formatted), false)),
                    ("系统磁盘", yes_no(info.and_then(|i| i.system))),
                    ("页面文件", yes_no(info.and_then(|i| i.pagefile))),
                ]
            }
            DeviceKind::Network => {
                let info = device.network.as_deref();
                let mut rows = vec![
                    ("连接类型", available(info.map(|i| i.link_type))),
                    (
                        "接收链路速率",
                        link_speed(info.and_then(|i| i.receive_link)),
                    ),
                    (
                        "发送链路速率",
                        link_speed(info.and_then(|i| i.transmit_link)),
                    ),
                    (
                        "物理地址",
                        available(info.map(|i| i.physical_address.as_ref())),
                    ),
                    ("IPv4 地址", available(info.map(|i| i.ipv4.as_ref()))),
                    ("IPv6 地址", available(info.map(|i| i.ipv6.as_ref()))),
                ];
                if info.is_some_and(|i| i.link_type == "Wi-Fi") {
                    rows.push((
                        "SSID",
                        available(device.wifi.as_ref().map(|(ssid, _)| ssid.as_ref())),
                    ));
                    rows.push((
                        "信号强度",
                        device
                            .wifi
                            .as_ref()
                            .map_or_else(|| "—".into(), |(_, quality)| format!("{quality}%")),
                    ));
                }
                rows
            }
            DeviceKind::Gpu | DeviceKind::Npu => {
                let info = device.accelerator.as_deref();
                let mut rows = vec![
                    (
                        "专用内存容量",
                        bytes(info.and_then(|i| i.dedicated_capacity), false),
                    ),
                    (
                        "共享内存容量",
                        bytes(info.and_then(|i| i.shared_capacity), false),
                    ),
                    (
                        "驱动版本",
                        available(info.and_then(|i| i.driver_version.as_deref())),
                    ),
                    (
                        "驱动日期",
                        available(info.and_then(|i| i.driver_date.as_deref())),
                    ),
                    (
                        "驱动模型",
                        available(info.and_then(|i| i.driver_model.as_deref())),
                    ),
                    (
                        "物理位置",
                        available(info.and_then(|i| i.location.as_deref())),
                    ),
                ];
                if device.kind == DeviceKind::Gpu {
                    rows.push((
                        "Direct3D 功能级别",
                        available(info.and_then(|i| i.feature_level.as_deref())),
                    ));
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
            DeviceKind::Gpu | DeviceKind::Npu => d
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
        if !expanded || breakdown.is_empty() {
            let metrics = self.metrics(device);
            let h = if cpu {
                (height - 430.).clamp(210., 460.)
            } else {
                (height * 0.49).clamp(220., 520.)
            };
            result.push(self.main_chart(device, h, cx));
            let cols = if device.kind == DeviceKind::Memory {
                2
            } else {
                metrics.len().max(1)
            };
            for row in metrics.chunks(cols) {
                result.push(
                    div()
                        .h_flex()
                        .mt(px(10.))
                        .h(px(if cpu { 112. } else { 124. }))
                        .gap(px(10.))
                        .flex_shrink_0()
                        .children(row.iter().map(|Graph { name, reading, key }| {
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
                                                    reading.clone(),
                                                )),
                                        ),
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
                if width >= 1260. { 8 } else { 6 }
            } else {
                2
            };
            let rows = breakdown.len().div_ceil(cols);
            let h = if expanded {
                ((height - 70.) / rows as f32).clamp(100., 460.)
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
                    .mt(px(if expanded { 0. } else { 10. }))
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
        if expanded || !cpu {
            let stats = self.stats(device);
            for row in stats.chunks(4) {
                result.push(
                    div()
                        .h_flex()
                        .mt_3()
                        .px_3()
                        .gap_3()
                        .flex_shrink_0()
                        .children(row.iter().map(|(name, value)| {
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_color(cx.theme().muted_foreground).child(*name))
                                .child(
                                    div()
                                        .h_flex()
                                        .text_size(px(16.))
                                        .child(clipped(*name, value.clone())),
                                )
                        }))
                        .into_any_element(),
                );
            }
        }
        result
    }
}
