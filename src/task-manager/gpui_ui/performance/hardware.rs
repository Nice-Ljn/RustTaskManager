use super::*;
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

fn stats(
    device: &Device,
    memory: crate::model::Memory,
    ui: &Layout,
    logical: u32,
) -> Vec<(&'static str, String)> {
    match device.kind {
        DeviceKind::Cpu => {
            let topology = ui.cpu_topology;
            let number = |v: Option<u32>| v.map_or_else(|| "—".into(), |n| n.to_string());
            vec![
                (
                    "基准速度",
                    ui.cpu_base_mhz
                        .map_or_else(|| "—".into(), |n| format!("{:.2} GHz", n as f64 / 1000.)),
                ),
                ("插槽", number(topology.map(|t| t.sockets))),
                ("物理核心", number(topology.map(|t| t.cores))),
                ("逻辑处理器", logical.to_string()),
                (
                    "虚拟化",
                    available(topology.map(|t| {
                        if t.virtualization {
                            "已启用"
                        } else {
                            "已禁用"
                        }
                    })),
                ),
                ("L1 缓存", bytes(topology.and_then(|t| t.caches[0]), false)),
                ("L2 缓存", bytes(topology.and_then(|t| t.caches[1]), false)),
                ("L3 缓存", bytes(topology.and_then(|t| t.caches[2]), false)),
            ]
        }
        DeviceKind::Memory => {
            let modules = memory.modules.unwrap_or_default();
            vec![
                ("已安装", bytes(memory.installed, false)),
                (
                    "内存速度",
                    modules
                        .speed
                        .map_or_else(|| "—".into(), |v| format!("{v} MT/s")),
                ),
                (
                    "已用插槽",
                    modules
                        .slots
                        .map_or_else(|| "—".into(), |(used, total)| format!("{used} / {total}")),
                ),
                ("外形规格", available(modules.form_factor)),
                ("硬件保留", bytes(memory.hardware_reserved(), false)),
            ]
        }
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
            }
            rows
        }
        DeviceKind::Gpu | DeviceKind::Npu => {
            let info = device.accelerator.as_deref();
            let mut rows = vec![
                (
                    "专用容量",
                    bytes(info.and_then(|i| i.dedicated_capacity), false),
                ),
                (
                    "共享上限",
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

impl Monitor {
    pub(super) fn hardware_sidebar(
        &self,
        device: &Device,
        width: f32,
        cx: &App,
    ) -> impl IntoElement {
        let rows = stats(device, self.plots.memory, &self.ui, self.logical_count);
        let theme = cx.theme();
        let model = self.model_name(device);
        card(cx)
            .id(gpui::SharedString::from(format!("hardware:{}", device.id)))
            .v_flex()
            .w(px(sidebar_width(width)))
            .flex_shrink_0()
            .h_full()
            .child(
                div()
                    .h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(dot(device))
                    .child(div().font_semibold().text_size(px(16.)).child("硬件信息")),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px_3()
                    .when(!model.is_empty(), |bar| {
                        bar.child(
                            div()
                                .flex_shrink_0()
                                .py_3()
                                .font_semibold()
                                .text_size(px(15.))
                                .child(model),
                        )
                    })
                    .children(rows.into_iter().map(|(name, value)| {
                        let long = matches!(
                            name,
                            "物理位置"
                                | "IPv6 地址"
                                | "IPv4 地址"
                                | "物理地址"
                                | "SSID"
                                | "Direct3D 功能级别"
                        );
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .py_2()
                            .gap_1()
                            .border_t_1()
                            .border_color(theme.border)
                            .when(long, |d| d.v_flex())
                            .when(!long, |d| d.h_flex())
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .min_w_0()
                                    .when(!long, |d| d.flex_1().text_right())
                                    .when(long, |d| d.w_full())
                                    .font_medium()
                                    .child(clipped(name, value)),
                            )
                    })),
            )
    }
}
#[cfg(test)]
#[path = "../../../../tests/task-manager/gpui-hardware.rs"]
mod tests;
