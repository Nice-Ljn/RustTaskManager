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
    fn application_details(
        &self,
        process: &Process,
        members: Vec<&Process>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let count = members.len();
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
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .items_start()
                                    .child(process_badge(process))
                                    .child(
                                        div()
                                            .v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .child(div().text_lg().font_semibold().child(clipped(
                                                "application-title",
                                                process.label().to_owned(),
                                            )))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(format!("{count} 个进程")),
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
                            .children(
                                group_facts::sections(process, &members)
                                    .into_iter()
                                    .map(|(title, rows)| detail_section(title, rows, cx)),
                            ),
                    ),
            )
            .child(self.process_actions(process.id, members.iter().map(|p| p.id).collect(), cx))
    }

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
        let selected = table.selected_process();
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
                        if table.selected_application() {
                            d.child(self.application_details(
                                selected.expect("selected application has a summary"),
                                table.selected_members(),
                                cx,
                            ))
                        } else {
                            d.child(self.details(selected, cx))
                        }
                    }),
            )
            .into_any_element()
    }
    fn group_filters(&self, active: Option<Group>, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        [
            (None, "全部"),
            (Some(Group::App), "应用"),
            (Some(Group::Background), "后台进程"),
            (Some(Group::System), "系统进程"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (group, name))| {
            Button::new(("filter", i))
                .small()
                .label(name)
                .when(active == group, |b| b.primary())
                .on_click(cx.listener(move |this, _, _, cx| this.set_group(group, cx)))
                .into_any_element()
        })
        .collect()
    }
}
