use super::*;
use crate::model::Memory;
use gpui::relative;

type Segment = (&'static str, u64, u32);
fn segments(memory: Memory) -> Vec<Segment> {
    if memory.total == 0 || memory.available > memory.total {
        return vec![];
    }
    if let Some(parts) = memory.composition {
        [
            ("使用中", COLORS[1]),
            ("已修改", 0xe59214),
            ("备用", 0x529cdc),
            ("空闲", 0xbac6dd),
        ]
        .into_iter()
        .zip(parts.bytes())
        .map(|((name, color), n)| (name, n, color))
        .collect()
    } else {
        vec![
            ("已用", memory.used(), COLORS[1]),
            ("可用", memory.available, 0x529cdc),
        ]
    }
}

pub(super) fn memory_bar(memory: Memory, cx: &App) -> gpui::AnyElement {
    let parts = segments(memory);
    let total = memory.total;
    let caption = match parts.len() {
        4 => format!("物理内存  {}", bytes(Some(total), false)),
        2 => format!("物理内存  {}  ·  详细分类不可用", bytes(Some(total), false)),
        _ => "暂时无法读取物理内存".to_string(),
    };
    card(cx)
        .v_flex()
        .mt_2()
        .flex_shrink_0()
        .p_3()
        .gap_2()
        .child(
            div()
                .h_flex()
                .justify_between()
                .child(div().font_semibold().child("内存组合"))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(caption),
                ),
        )
        .child(
            div()
                .h_flex()
                .w_full()
                .h(px(26.))
                .rounded_sm()
                .overflow_hidden()
                .children(parts.iter().map(|&(name, n, color)| {
                    let share = n as f64 / total as f64;
                    let note = format!("{name}   {}   {:.2}%", bytes(Some(n), false), share * 100.);
                    div()
                        .id(name)
                        .h_full()
                        .w(relative(share as f32))
                        .bg(rgb(color))
                        .tooltip(move |w, cx| Tooltip::new(note.clone()).build(w, cx))
                })),
        )
        .child(
            div()
                .h_flex()
                .gap_2()
                .children(parts.into_iter().map(|(name, n, color)| {
                    div()
                        .h_flex()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .size(px(8.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(color)),
                        )
                        .child(
                            div()
                                .v_flex()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(name),
                                )
                                .child(div().font_medium().child(bytes(Some(n), false))),
                        )
                })),
        )
        .into_any_element()
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/gpui-memory-composition.rs"]
mod tests;
