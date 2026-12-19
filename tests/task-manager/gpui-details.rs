use super::*;
#[test]
fn distinguishes_zero_missing_and_negative_changes() {
    let mut p = Process {
        cpu_time: Some(90061 * 10_000_000),
        ..Default::default()
    };
    p.details.working_set_delta = Some(-2048);
    p.details.page_faults = Some(0);
    assert!(facts(&p, 1).contains(&("累计 CPU 时间".into(), "25:01:01".into())));
    let rows = facts(&p, 2);
    for (label, v) in [
        ("工作集变化", "-2.0 KiB"),
        ("页错误", "0"),
        ("专用显存", "—"),
    ] {
        assert!(rows.contains(&(label.into(), v.into())));
    }
}
