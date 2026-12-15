use super::*;
use crate::model::Device;
pub(super) fn index(d: &Device) -> usize {
    match d.kind {
        DeviceKind::Cpu => 0,
        DeviceKind::Memory => 1,
        DeviceKind::Disk => 2,
        DeviceKind::Network => 3,
        _ => 4,
    }
}
impl Monitor {
    pub(super) fn reading(&self, i: usize) -> String {
        match i {
            1 => format!(
                "{:.1} / {:.1} GB",
                self.memory_used as f64 / 1073741824.,
                self.memory_total as f64 / 1073741824.
            ),
            2 => bytes(self.disk_rate, true),
            3 => bytes(self.network_rate, true),
            _ => percentage(self.totals[i]),
        }
    }
    pub(super) fn detail_plot(
        &self,
        i: usize,
        name: &'static str,
        value: String,
        cx: &App,
    ) -> impl IntoElement {
        card(cx)
            .flex_1()
            .min_w_0()
            .h(px(78.))
            .relative()
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(px(46.))
                    .child(self.plot(format!("selected{i}"), i, false, 60.)),
            )
            .child(
                div()
                    .v_flex()
                    .p_2()
                    .child(name)
                    .child(div().text_base().child(value)),
            )
    }
    pub(super) fn home(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let table = self.table.read(cx).delegate();
        let selected = table
            .selected_id
            .and_then(|id| table.items.iter().find(|p| p.id == id));
        let t = cx.theme();
        div()
            .v_flex()
            .size_full()
            .gap_2()
            .when(!self.ui.compact, |d| {
                d.child(card(cx).h_flex().h(px(136.)).flex_shrink_0().children(
                    (0..5).filter(|i| !self.ui.hidden[*i]).map(|i| {
                        let full = match i {
                            0 => self.cpu_name.clone(),
                            4 => self.gpu_name.clone(),
                            _ => LABELS[i].into(),
                        };
                        let sub = match i {
                            0 => self.cpu_mhz.map_or_else(
                                || "—".into(),
                                |v| format!("{:.2} GHz", v as f32 / 1000.),
                            ),
                            4 => bytes(self.gpu_memory, false),
                            _ => percentage(self.totals[i]),
                        };
                        let value = self.reading(i);
                        let (n, unit) = value
                            .split_once(' ')
                            .or_else(|| value.strip_suffix('%').map(|v| (v, "%")))
                            .unwrap_or((&value, ""));
                        div()
                            .id(("vital", i))
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .relative()
                            .overflow_hidden()
                            .border_r_1()
                            .border_color(t.border)
                            .cursor_pointer()
                            .hover(|d| d.bg(t.muted))
                            .tooltip(move |w, cx| Tooltip::new(full.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let id = this
                                    .devices
                                    .iter()
                                    .find(|d| index(d) == i)
                                    .map(|d| d.id.clone());
                                this.navigate(1, w, cx);
                                this.ui.show_device(id);
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .w_full()
                                    .h(px(57.))
                                    .child(self.plot(format!("total{i}"), i, false, 60.)),
                            )
                            .child(
                                div()
                                    .v_flex()
                                    .p_3()
                                    .gap_1()
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .size(px(6.))
                                                    .rounded_full()
                                                    .bg(rgb(COLORS[i])),
                                            )
                                            .child(LABELS[i])
                                            .when(
                                                self.totals[i].is_some_and(|v| {
                                                    v >= self.ui.thresholds[i] as f64
                                                }),
                                                |d| d.text_color(rgb(0xda5328)).child("高占用"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .gap_1()
                                            .items_baseline()
                                            .child(
                                                div()
                                                    .text_size(px(34.))
                                                    .font_weight(gpui::FontWeight::LIGHT)
                                                    .child(n.to_string()),
                                            )
                                            .child(unit.to_string()),
                                    )
                                    .child(
                                        div().text_xs().text_color(t.muted_foreground).child(sub),
                                    ),
                            )
                    }),
                ))
            })
            .child(
                card(cx)
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_flex()
                                    .h(px(38.))
                                    .flex_shrink_0()
                                    .px_2()
                                    .gap_1()
                                    .children(self.group_filters(table.group_filter, cx))
                                    .when(self.unavailable, |d| d.child("无法读取进程")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .child(table_pane(&self.cached_processes)),
                            ),
                    )
                    .when(!self.ui.hide_details, |d| {
                        d.child(self.details(selected, cx))
                    }),
            )
            .into_any_element()
    }
    fn group_filters(&self, active: Option<Group>, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        let t = cx.theme();
        [
            (None, "全部"),
            (Some(Group::App), "应用"),
            (Some(Group::Background), "后台进程"),
            (Some(Group::System), "系统进程"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (group, name))| {
            div()
                .id(("filter", i))
                .h_flex()
                .h(px(28.))
                .px_3()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(t.muted))
                .when(active == group, |d| {
                    d.bg(Hsla::from(rgb(0x0078d4)).opacity(0.13))
                        .text_color(if t.is_dark() {
                            rgb(0x62bcff)
                        } else {
                            rgb(0x006aba)
                        })
                        .font_medium()
                })
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.set_group(group, cx)))
                .into_any_element()
        })
        .collect()
    }
}
