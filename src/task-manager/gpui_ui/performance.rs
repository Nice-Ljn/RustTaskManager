use super::*;
use crate::model::Device;
use device_groups::grouped;
use gpui_component::button::ButtonCustomVariant;
mod charts;
mod composition;
mod hardware;
mod layout;

const TOOLBAR: f32 = 50.;
const GROUP_LABEL: f32 = 34.;
const GAP: f32 = 10.;

fn rail_width(width: f32) -> f32 {
    (width * 0.18).clamp(218., 260.)
}
fn sidebar_width(width: f32) -> f32 {
    (width * 0.21).clamp(228., 304.)
}
fn graph_width(width: f32) -> f32 {
    width - rail_width(width) - sidebar_width(width) - 48.
}
fn mode_button(label: &'static str, selected: bool, cx: &App) -> Button {
    let button = Button::new(label).small().label(label);
    if !selected {
        return button.ghost();
    }
    let accent = Hsla::from(rgb(0x0078d4));
    button.custom(
        ButtonCustomVariant::new(cx)
            .foreground(
                rgb(if cx.theme().is_dark() {
                    0x94ceff
                } else {
                    0x005ca8
                })
                .into(),
            )
            .color(accent.opacity(0.12))
            .hover(accent.opacity(0.17))
            .active(accent.opacity(0.22)),
    )
}

fn index(d: &Device) -> usize {
    match d.kind {
        DeviceKind::Npu => 5,
        _ => super::dashboard::index(d),
    }
}

fn title(d: &Device) -> &str {
    d.title
        .split_once(" · ")
        .map_or(&*d.title, |(name, _)| name)
}

fn rail_label(d: &Device) -> &str {
    let name = title(d);
    match name {
        "vEthernet (Default Switch)" => "Default Switch",
        _ => name.strip_prefix("VMware Network Adapter ").unwrap_or(name),
    }
}

fn rate(v: Option<f64>) -> String {
    bytes(
        v.filter(|v| v.is_finite() && *v >= 0.).map(|v| v as u64),
        true,
    )
}

pub(super) fn reading(d: &Device) -> String {
    if d.kind == DeviceKind::Network {
        rate(d.value)
    } else {
        percentage(d.value.filter(|v| v.is_finite()))
    }
}

fn dot(d: &Device) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(8.))
        .rounded_full()
        .bg(rgb(COLORS[index(d)]))
}

impl Monitor {
    fn model_name(&self, d: &Device) -> String {
        match d.kind {
            DeviceKind::Cpu => self.cpu_name.clone(),
            DeviceKind::Memory => "物理内存".into(),
            DeviceKind::Disk => d
                .disk
                .as_ref()
                .and_then(|disk| disk.model.as_deref())
                .unwrap_or_default()
                .into(),
            DeviceKind::Network => d
                .network
                .as_ref()
                .map(|n| n.description.to_string())
                .unwrap_or_default(),
            _ => d
                .title
                .split_once(" · ")
                .map(|(_, model)| model.to_string())
                .unwrap_or_default(),
        }
    }

    fn device_note(&self, d: &Device) -> String {
        match d.kind {
            DeviceKind::Cpu => self.cpu_mhz.map_or_else(
                || "—".into(),
                |mhz| format!("{:.2} GHz", mhz as f64 / 1000.),
            ),
            DeviceKind::Memory => self.reading(1),
            DeviceKind::Disk => format!("读 {}   写 {}", rate(d.incoming), rate(d.outgoing)),
            DeviceKind::Network => format!("↓ {}   ↑ {}", rate(d.incoming), rate(d.outgoing)),
            DeviceKind::Gpu if d.dedicated.is_some_and(|v| v > 0) => {
                format!("专用显存  {}", bytes(d.dedicated, false))
            }
            DeviceKind::Gpu => format!("共享显存  {}", bytes(d.shared, false)),
            DeviceKind::Npu => format!("共享内存  {}", bytes(d.shared, false)),
        }
    }

    fn device_card(
        &self,
        device: &Device,
        compact: bool,
        height: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let dense = height < if compact { 125. } else { 205. };
        let reading_height = match (compact, dense) {
            (true, true) => 26.,
            (true, false) => 36.,
            (false, true) => 44.,
            (false, false) => 58.,
        };
        let t = cx.theme();
        let id = device.id.clone();
        let value = reading(device);
        let note = self.device_note(device);
        let (number, unit) = value
            .split_once(' ')
            .or_else(|| value.strip_suffix('%').map(|s| (s, "%")))
            .unwrap_or((&value, ""));
        let color = COLORS[index(device)];
        let key = format!("device:{id}");
        let name = title(device).replacen("VMware Network Adapter ", "VMware ", 1);
        let show_model = !compact
            && !device
                .network
                .as_deref()
                .is_some_and(device_groups::virtual_adapter);
        let full_name = match device.network.as_deref() {
            Some(info) if !show_model => format!("{} · {}", device.title, info.description),
            _ => device.title.to_string(),
        };
        card(cx)
            .id(gpui::SharedString::from(key.clone()))
            .v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(if dense { 12. } else { 16. }))
            .py(px(if dense { 7. } else { 12. }))
            .cursor_pointer()
            .hover(move |d| d.border_color(rgb(color)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ui.show_device(Some(id.clone()));
                cx.notify();
            }))
            .child(
                div()
                    .h_flex()
                    .h(px(24.))
                    .gap_2()
                    .child(dot(device))
                    .child(
                        div()
                            .id("name")
                            .max_w(if show_model { px(170.) } else { px(280.) })
                            .min_w_0()
                            .truncate()
                            .font_semibold()
                            .text_size(px(15.))
                            .child(name)
                            .tooltip(move |w, cx| Tooltip::new(full_name.clone()).build(w, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_flex()
                            .text_color(t.muted_foreground)
                            .when(show_model, |d| {
                                d.child(clipped("model", self.model_name(device)))
                            }),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .small()
                            .text_color(t.muted_foreground),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .h(px(reading_height))
                    .gap_2()
                    .when(!compact, |row| {
                        row.child(
                            div()
                                .h_flex()
                                .items_baseline()
                                .gap_1()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(if dense { 30. } else { 36. }))
                                        .font_weight(gpui::FontWeight::LIGHT)
                                        .child(number.to_string()),
                                )
                                .child(div().text_size(px(16.)).child(unit.to_string())),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_flex()
                            .when(!compact, |d| d.text_right())
                            .text_color(t.muted_foreground)
                            .child(clipped("note", note)),
                    )
                    .when(compact, |row| row.child(div().font_semibold().child(value))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mt_1()
                    .when(!compact, |d| {
                        d.border_1()
                            .border_color(Hsla::from(rgb(COLORS[index(device)])).opacity(0.15))
                    })
                    .child(self.plot(key, index(device), !compact, 60.)),
            )
    }

    fn device_grid(&self, height: f32, width: f32, cx: &Context<Self>) -> gpui::AnyElement {
        let flat = self.ui.flat_grid;
        let rows = layout::plan(&self.devices, flat, width - 24., height - TOOLBAR);
        let mut content = div().v_flex().flex_1().min_h_0().overflow_y_scrollbar();
        for (i, row) in rows.iter().enumerate() {
            let mut block = div()
                .v_flex()
                .flex_shrink_0()
                .when(i > 0, |d| d.mt(px(GAP)));
            if let Some(section) = row.section {
                block = block.child(
                    div()
                        .h_flex()
                        .h(px(GROUP_LABEL))
                        .flex_shrink_0()
                        .text_size(px(15.))
                        .font_semibold()
                        .child(section.title()),
                );
            }
            content = content.child(
                block.child(
                    div()
                        .h_flex()
                        .h(px(row.height))
                        .gap(px(GAP))
                        .flex_shrink_0()
                        .children(row.devices.iter().map(|&index| {
                            self.device_card(&self.devices[index], row.compact, row.height, cx)
                        })),
                ),
            );
        }
        div()
            .id(("device-grid", usize::from(flat)))
            .v_flex()
            .size_full()
            .child(
                div()
                    .h_flex()
                    .h(px(TOOLBAR))
                    .flex_shrink_0()
                    .gap_3()
                    .child(div().text_size(px(21.)).font_semibold().child("全部设备"))
                    .child(
                        div()
                            .flex_1()
                            .text_color(cx.theme().muted_foreground)
                            .child("最近 60 秒"),
                    )
                    .child(
                        div().h_flex().gap_1().children(
                            [("平铺", true), ("主次布局", false)].into_iter().map(
                                |(label, choice)| {
                                    mode_button(label, flat == choice, cx).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.ui.flat_grid = choice;
                                            cx.notify();
                                        },
                                    ))
                                },
                            ),
                        ),
                    ),
            )
            .child(content)
            .into_any_element()
    }
    fn device_rail(
        &self,
        device: &Device,
        height: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let t = cx.theme();
        let row_h = ((height - 68.) / self.devices.len() as f32).clamp(62., 80.);
        card(cx)
            .w(px(rail_width(width)))
            .h_full()
            .flex_shrink_0()
            .p_2()
            .child(
                div().v_flex().size_full().overflow_y_scrollbar().children(
                    grouped(&self.devices)
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(j, d)| {
                            let id = d.id.clone();
                            let full_name = d.title.clone();
                            div()
                                .id(("rail", j))
                                .h_flex()
                                .gap_2()
                                .px_2()
                                .h(px(row_h))
                                .flex_shrink_0()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|r| r.bg(t.muted))
                                .when(device.id == d.id, |r| {
                                    r.bg(Hsla::from(rgb(0x0078d4)).opacity(0.12))
                                        .border_l_2()
                                        .border_color(rgb(0x0078cc))
                                })
                                .child(
                                    div()
                                        .v_flex()
                                        .gap_1()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_2()
                                                .font_medium()
                                                .child(dot(d))
                                                .child(
                                                    div()
                                                        .id(("rail-label", j))
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(rail_label(d).to_string())
                                                        .tooltip(move |w, cx| {
                                                            Tooltip::new(full_name.to_string())
                                                                .build(w, cx)
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div().text_size(px(15.)).truncate().child(reading(d)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(if width < 1260. { 62. } else { 80. }))
                                        .h(px(40.))
                                        .flex_shrink_0()
                                        .child(self.plot(
                                            format!("device:{}", d.id),
                                            index(d),
                                            false,
                                            60.,
                                        )),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui.show_device(Some(id.clone()));
                                    cx.notify();
                                }))
                        }),
                ),
            )
    }

    pub(super) fn performance(
        &self,
        height: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        if self.devices.is_empty() {
            return div().child("正在读取设备…").into_any_element();
        }
        let Some(device) = self
            .devices
            .iter()
            .find(|d| Some(&d.id) == self.ui.device.as_ref())
        else {
            return self.device_grid(height, width, cx);
        };
        let mode = match device.kind {
            DeviceKind::Cpu if self.ui.cores > 0 => Some("逻辑处理器"),
            DeviceKind::Gpu | DeviceKind::Npu if !device.engines.is_empty() => Some("引擎"),
            DeviceKind::Disk => Some("读写速度"),
            DeviceKind::Network => Some("收发速度"),
            _ => None,
        };
        let expanded = mode.is_some() && self.ui.expanded;
        let t = cx.theme();
        div()
            .v_flex()
            .size_full()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .h(px(TOOLBAR))
                    .flex_shrink_0()
                    .child(
                        Button::new("all-devices")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .label("全部设备")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui.show_device(None);
                                cx.notify();
                            })),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .small()
                            .text_color(t.muted_foreground),
                    )
                    .child(
                        div()
                            .h_flex()
                            .max_w(px(280.))
                            .min_w_0()
                            .text_size(px(17.))
                            .font_semibold()
                            .child(clipped("device-title", title(device).into())),
                    )
                    .child(
                        div()
                            .h_flex()
                            .min_w_0()
                            .flex_1()
                            .text_color(t.muted_foreground)
                            .child(clipped("device-model", self.model_name(device))),
                    )
                    .when_some(mode, |d, mode| {
                        d.children([("概览", false), (mode, true)].into_iter().map(
                            |(label, choice)| {
                                mode_button(label, expanded == choice, cx).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.ui.expanded = choice;
                                        cx.notify();
                                    },
                                ))
                            },
                        ))
                    }),
            )
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .flex_1()
                    .min_h_0()
                    .child(self.device_rail(device, height, width, cx))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "charts:{}:{expanded}",
                                device.id
                            )))
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .child(div().v_flex().size_full().overflow_y_scrollbar().children(
                                self.device_charts(
                                    device,
                                    expanded,
                                    height - TOOLBAR,
                                    graph_width(width),
                                    cx,
                                ),
                            )),
                    )
                    .child(self.hardware_sidebar(device, width, cx)),
            )
            .into_any_element()
    }
}
