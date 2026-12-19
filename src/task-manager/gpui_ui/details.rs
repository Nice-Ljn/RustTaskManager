use super::*;
type Facts = Vec<(String, String)>;
const TABS: [&str; 7] = ["概览", "性能", "内存", "网络", "线程", "模块", "安全"];
#[derive(Default)]
pub(super) struct DetailView {
    id: Option<ProcessId>,
    tab: usize,
    serial: u64,
    rows: Option<Facts>,
}
impl DetailView {
    pub(super) fn retain_for(&mut self, id: Option<ProcessId>) {
        if self.id.is_some() && self.id != id {
            *self = Self {
                serial: self.serial.wrapping_add(1),
                ..Default::default()
            };
        }
    }
}
impl Monitor {
    fn show_detail_tab(&mut self, id: ProcessId, tab: usize, cx: &mut Context<Self>) {
        let serial = self.detail_view.serial.wrapping_add(1);
        self.detail_view = DetailView {
            id: Some(id),
            tab,
            serial,
            rows: None,
        };
        cx.notify();
        if tab < 3 {
            return;
        }
        cx.spawn(async move |view, cx| {
            let rows = cx
                .background_executor()
                .spawn(async move {
                    if tab == 3 {
                        endpoints::inspect(id)
                    } else {
                        inspection::inspect(id, tab)
                    }
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.detail_view.serial == serial {
                    this.detail_view.rows = Some(rows);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn detail_tabs(&self, p: &Process, cx: &Context<Self>) -> impl IntoElement {
        let id = p.id;
        let tab = if self.detail_view.id == Some(id) {
            self.detail_view.tab
        } else {
            0
        };
        let mut rows = facts(p, tab);
        if tab >= 3 {
            rows.extend(
                self.detail_view
                    .rows
                    .clone()
                    .unwrap_or_else(|| vec![("正在读取…".into(), String::new())]),
            );
        }
        div()
            .v_flex()
            .gap_2()
            .child(div().h_flex().gap_1().children(TABS.iter().enumerate().map(
                |(index, &name)| {
                    Button::new(("details-tab", index))
                        .small()
                        .ghost()
                        .px_1()
                        .flex_1()
                        .when(tab == index, |b| b.primary())
                        .label(name)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_detail_tab(id, index, cx)),
                        )
                },
            )))
            .when(tab >= 3, |d| {
                d.child(
                    Button::new("reload-details")
                        .small()
                        .outline()
                        .label("刷新快照")
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_detail_tab(id, tab, cx)),
                        ),
                )
            })
            .child(detail_section(TABS[tab], rows, cx))
    }
}
fn value(v: Option<impl ToString>) -> String {
    v.map_or_else(|| "—".into(), |v| v.to_string())
}
fn flag(v: Option<bool>) -> String {
    value(v.map(|v| if v { "是" } else { "否" }))
}
fn elapsed(ticks: u64) -> String {
    let s = ticks / 10_000_000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
fn facts(p: &Process, tab: usize) -> Facts {
    let d = &p.details;
    let mut rows = vec![];
    let mut add = |name: &str, v: String| rows.push((name.to_owned(), v));
    match tab {
        0 => {
            add("PID", p.id.pid.to_string());
            add("父进程 PID", p.parent_pid.to_string());
            add(
                "状态",
                if p.hung {
                    "未响应"
                } else if p.suspended == Some(true) {
                    "已挂起"
                } else {
                    "正在运行"
                }
                .into(),
            );
            add("用户", value(p.owner.as_deref()));
            add("架构", value(p.architecture));
            add("会话 ID", value(p.session));
            let start = (p.id.started != 0).then_some(p.id.started);
            add("启动时间", value(start.and_then(crate::ui::local_filetime)));
            let mut now = Default::default();
            unsafe {
                windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut now)
            };
            add(
                "运行时长",
                value(
                    start
                        .and_then(|t| crate::win::ticks(now).checked_sub(t))
                        .map(elapsed),
                ),
            );
            add("线程", p.thread_count.to_string());
            add("句柄", value(p.handles));
            add("优先级", value(p.priority));
            add("映像路径", value(d.path.as_deref().or(p.image.as_deref())));
            add(
                "命令行",
                value(d.command.as_deref().or(p.command.as_deref())),
            );
            add("描述", value(d.description.as_deref()));
            add("包名", value(d.package.as_deref()));
            add("应用 ID", value(p.application.as_deref()));
            add("DPI 感知", value(d.dpi_awareness));
            add("系统兼容性", value(d.os_context));
            for (_, name) in &p.windows {
                add("窗口", name.clone());
            }
            for s in p.services.iter() {
                add("服务", format!("{} ({})", s.display, s.name));
            }
        }
        1 => {
            add("CPU 使用率", percentage(p.cpu));
            add("累计 CPU 时间", value(p.cpu_time.map(elapsed)));
            add("CPU 效用", percentage(d.cpu_utility));
            add("累计周期", value(d.cycles));
            add("周期变化", value(d.cycle_delta));
            add("周期占比", percentage(d.cycle_percent));
            add("效率模式", flag(p.efficient));
            add("能耗影响", value(p.power.map(crate::model::power::label)));
            add(
                "能耗趋势",
                value(p.power_trend.map(crate::model::power::label)),
            );
            add("磁盘速率", bytes(p.disk, true));
            add("磁盘活动", percentage(p.disk_activity));
            add("I/O 累计读取", bytes(d.io.map(|io| io.read_bytes), false));
            add("I/O 累计写入", bytes(d.io.map(|io| io.write_bytes), false));
            add("其他 I/O", bytes(d.io.map(|io| io.other_bytes), false));
            add(
                "读 / 写 / 其他次数",
                value(d.io.map(|io| format!("{} / {} / {}", io.reads, io.writes, io.other))),
            );
            add("GPU 使用率", percentage(p.gpu));
            add("GPU 引擎", value(p.gpu_engine.as_deref()));
            add("NPU 使用率", percentage(p.npu));
            add("NPU 引擎", value(p.npu_engine.as_deref()));
        }
        2 => {
            for (name, n) in [
                ("专用工作集", d.private_working_set),
                ("工作集", p.working_set.or(d.working_set)),
                ("峰值工作集", d.peak_working_set),
                ("共享工作集", d.shared_working_set),
                ("提交大小", p.commit),
                ("共享提交", d.shared_commit),
                ("分页池", d.paged_pool),
                ("非分页池", d.nonpaged_pool),
                ("专用显存", d.dedicated_gpu),
                ("共享显存", d.shared_gpu),
                ("专用 NPU 内存", d.dedicated_npu),
                ("共享 NPU 内存", d.shared_npu),
            ] {
                add(name, bytes(n, false));
            }
            add(
                "工作集变化",
                value(d.working_set_delta.map(|n| {
                    format!(
                        "{}{}",
                        if n < 0 { "-" } else { "+" },
                        bytes(Some(n.unsigned_abs()), false)
                    )
                })),
            );
            add("页错误", value(d.page_faults));
            add("页错误增量", value(d.page_fault_delta));
            add("GDI 对象", value(d.gdi_objects));
            add("USER 对象", value(d.user_objects));
        }
        3 => add("实时网络速率", bytes(p.network, true)),
        6 => {
            add("已提升权限", flag(d.elevated));
            add(
                "隔离",
                value(p.isolation.map(|v| match v.label() {
                    "" => "无",
                    s => s,
                })),
            );
            add("虚拟化", flag(d.virtualization));
            add("保护级别", value(d.protection));
            add("DEP", flag(d.dep));
            add("XFG", value(d.xfg));
            add("影子栈", value(d.shadow_stack));
            add("作业对象", flag(d.in_job));
            add("作业 ID", value(d.job_id));
            add("企业上下文", value(d.enterprise.as_deref()));
        }
        _ => {}
    }
    rows
}
#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-details.rs"]
mod tests;
