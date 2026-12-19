use super::*;

type Section = (&'static str, Vec<(String, String)>);

pub(super) fn sections(summary: &Process, members: &[&Process]) -> Vec<Section> {
    // The application summary only aggregates the columns used by the table.
    // Missing observations must not turn into a lower, apparently complete total.
    let sum = |metric: fn(&Process) -> Option<u64>| {
        members
            .iter()
            .try_fold(0u64, |total, p| total.checked_add(metric(p)?))
    };
    let number = |value: Option<u64>| value.map_or_else(|| "—".into(), |n| n.to_string());
    let label = |value: Option<&str>| value.unwrap_or("—").to_owned();
    let cpu_time = summary.cpu_time.map_or_else(
        || "—".into(),
        |ticks| {
            let seconds = ticks / 10_000_000;
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        },
    );
    let mut resources = vec![
        ("进程数".into(), members.len().to_string()),
        ("CPU".into(), percentage(summary.cpu)),
        ("内存".into(), bytes(summary.memory, false)),
        ("磁盘".into(), bytes(summary.disk, true)),
        ("网络".into(), bytes(summary.network, true)),
        (
            "线程数".into(),
            number(sum(|p| Some(p.thread_count.into()))),
        ),
        ("句柄数".into(), number(sum(|p| p.handles.map(u64::from)))),
        ("提交大小".into(), bytes(sum(|p| p.commit), false)),
        ("GPU 最高使用率".into(), percentage(summary.gpu)),
        ("GPU 引擎".into(), label(summary.gpu_engine.as_deref())),
        (
            "专用显存".into(),
            bytes(sum(|p| p.details.dedicated_gpu), false),
        ),
    ];
    if summary.npu.is_some() {
        resources.extend([
            ("NPU 最高使用率".into(), percentage(summary.npu)),
            ("NPU 引擎".into(), label(summary.npu_engine.as_deref())),
        ]);
    }
    let member_rows = members
        .iter()
        .map(|p| {
            let state = if p.hung {
                " · 未响应"
            } else if p.suspended == Some(true) {
                " · 挂起"
            } else {
                ""
            };
            (
                format!("PID {}{state}", p.id.pid),
                format!(
                    "{} · {} · {}",
                    p.name,
                    percentage(p.cpu),
                    bytes(p.memory, false)
                ),
            )
        })
        .collect();
    vec![
        ("应用资源汇总", resources),
        ("成员进程 · 名称 / CPU / 内存", member_rows),
        (
            "成员状态",
            vec![
                (
                    "未响应".into(),
                    members.iter().filter(|p| p.hung).count().to_string(),
                ),
                ("已挂起".into(), number(sum(|p| p.suspended.map(u64::from)))),
                (
                    "效率模式".into(),
                    number(sum(|p| p.efficient.map(u64::from))),
                ),
                (
                    "已提升权限".into(),
                    number(sum(|p| p.details.elevated.map(u64::from))),
                ),
            ],
        ),
        (
            "当前成员累计用量",
            vec![
                ("CPU 时间".into(), cpu_time),
                (
                    "I/O 读取".into(),
                    bytes(sum(|p| p.details.io.map(|io| io.read_bytes)), false),
                ),
                (
                    "I/O 写入".into(),
                    bytes(sum(|p| p.details.io.map(|io| io.write_bytes)), false),
                ),
                ("页错误".into(), number(sum(|p| p.details.page_faults))),
            ],
        ),
        (
            "代表进程",
            vec![
                ("PID".into(), summary.id.pid.to_string()),
                ("映像名称".into(), summary.name.to_string()),
                (
                    "发布者".into(),
                    label(
                        summary
                            .publisher
                            .as_deref()
                            .or(summary.details.publisher.as_deref()),
                    ),
                ),
                ("用户".into(), label(summary.owner.as_deref())),
                ("架构".into(), label(summary.architecture)),
                (
                    "映像路径".into(),
                    label(summary.details.path.as_deref().or(summary.image.as_deref())),
                ),
            ],
        ),
    ]
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui_group_facts.rs"]
mod tests;
