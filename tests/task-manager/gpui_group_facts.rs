use super::*;

fn fact<'a>(sections: &'a [Section], key: &str) -> &'a str {
    sections
        .iter()
        .flat_map(|(_, rows)| rows)
        .find(|(name, _)| name == key)
        .unwrap()
        .1
        .as_str()
}

#[test]
fn group_uses_all_members_for_totals_and_preserves_individual_usage() {
    let representative = Process {
        id: ProcessId {
            pid: 10,
            started: 1,
        },
        name: "app.exe".into(),
        thread_count: 3,
        handles: Some(7),
        efficient: Some(false),
        cpu: Some(2.),
        ..Default::default()
    };
    let helper = Process {
        id: ProcessId {
            pid: 12,
            started: 2,
        },
        name: "helper.exe".into(),
        thread_count: 5,
        handles: Some(10),
        efficient: Some(true),
        cpu: Some(10.),
        memory: Some(1024),
        ..Default::default()
    };
    let summary = Process {
        cpu: Some(12.),
        cpu_time: Some(90_061 * 10_000_000),
        ..representative.clone()
    };
    let rows = sections(&summary, &[&helper, &representative]);
    assert_eq!(fact(&rows, "线程数"), "8");
    assert_eq!(fact(&rows, "句柄数"), "17");
    assert_eq!(fact(&rows, "效率模式"), "1");
    assert_eq!(fact(&rows, "CPU 时间"), "25:01:01");
    assert_eq!(fact(&rows, "PID"), "10");
    assert_eq!(fact(&rows, "PID 12"), "helper.exe · 10.0% · 1.0 KiB");
    assert!(fact(&rows, "PID 10").contains("2.0%"));
}

#[test]
fn group_distinguishes_missing_values_from_real_zero_and_overflow() {
    let member = Process {
        commit: Some(u64::MAX),
        handles: Some(30),
        suspended: Some(false),
        ..Default::default()
    };
    let other = Process {
        commit: Some(1),
        suspended: Some(false),
        ..Default::default()
    };
    let rows = sections(&member, &[&member, &other]);
    assert_eq!(fact(&rows, "提交大小"), "—");
    assert_eq!(fact(&rows, "句柄数"), "—");
    assert_eq!(fact(&rows, "已挂起"), "0");
    assert_eq!(fact(&rows, "I/O 读取"), "—");
}
