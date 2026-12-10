use super::*;

#[test]
fn disk_cell_preserves_zero_and_keeps_nonzero_activity_visible() {
    for (value, label) in [
        (0.0, "0%"),
        (0.001, "0.1%"),
        (0.24, "0.2%"),
        (0.26, "0.3%"),
        (100.0, "100.0%"),
    ] {
        assert_eq!(DiskPercent(value).to_string(), label);
    }
}

#[test]
fn disk_sort_uses_the_metric_displayed_in_the_column() {
    let a = Process {
        disk: Some(80),
        disk_activity: Some(1.0),
        ..Default::default()
    };
    let b = Process {
        disk: Some(30),
        disk_activity: Some(2.0),
        ..Default::default()
    };
    let mut sort = Sort {
        column: Column::Disk,
        descending: true,
        disk_percent: false,
    };
    assert!(sort.compare(&a, &b).is_lt());
    sort.disk_percent = true;
    assert!(sort.compare(&a, &b).is_gt());
    assert!(sort.compare(&a, &Process::default()).is_lt());
}

#[test]
fn process_network_percentage_is_independent_of_other_processes() {
    assert_eq!(
        network_percent(Some(1_250_000), Some(100_000_000))
            .unwrap()
            .0,
        10.0
    );
    assert_eq!(
        network_percent(Some(65_536), Some(1_000_000_000))
            .unwrap()
            .to_string(),
        "0.1%"
    );
    assert_eq!(
        network_percent(Some(0), Some(1_000_000_000)).unwrap().0,
        0.0
    );
    assert_eq!(network_percent(Some(u64::MAX), Some(1)).unwrap().0, 100.0);
    assert!(network_percent(None, Some(1_000_000_000)).is_none());
    assert!(network_percent(Some(0), None).is_none());
    assert!(network_percent(Some(1), Some(u64::MAX)).is_none());
}
