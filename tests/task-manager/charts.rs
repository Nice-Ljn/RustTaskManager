use super::*;

#[test]
fn kernel_histories_average_all_cpus_and_skip_missing_samples() {
    use crate::sampler::Snapshot;
    let time = Instant::now();
    let mut snapshot = Snapshot {
        time: Some(time),
        logical_cpus: vec![80.0, 60.0],
        logical_kernel: vec![Some(20.0), Some(40.0)],
        ..Snapshot::default()
    };
    let mut view = super::super::View::default();
    view.record(&snapshot);
    assert_eq!(view.kernel.recent(time).last().unwrap().value, 30.0);
    snapshot.time = Some(time + std::time::Duration::from_secs(1));
    snapshot.logical_kernel = vec![None, Some(10.0)];
    view.record(&snapshot);
    assert_eq!(view.kernel.recent(snapshot.time.unwrap()).count(), 1);
    assert_eq!(
        view.core_kernels[0].recent(snapshot.time.unwrap()).count(),
        1
    );
    assert_eq!(
        view.core_kernels[1]
            .recent(snapshot.time.unwrap())
            .last()
            .unwrap()
            .value,
        10.0
    );
}

#[test]
fn engine_histories_keep_independent_series_when_busy_engine_order_changes() {
    use crate::model::Device;
    use crate::sampler::Snapshot;
    let time = Instant::now();
    let mut gpu = Device::new(DeviceKind::Gpu, "gpu-test", "GPU");
    gpu.engines = vec![("Copy [1]".into(), 20.0), ("Copy [2]".into(), 70.0)];
    let mut snapshot = Snapshot {
        time: Some(time),
        devices: vec![gpu],
        ..Snapshot::default()
    };
    let mut view = super::super::View::default();
    view.record(&snapshot);
    snapshot.time = Some(time + std::time::Duration::from_secs(1));
    snapshot.devices[0].engines = vec![("Copy [2]".into(), 10.0), ("Copy [1]".into(), 40.0)];
    view.record(&snapshot);
    let history = &view.histories[&key(&snapshot.devices[0])];
    assert_eq!(
        history.engines["Copy [1]"]
            .recent(snapshot.time.unwrap())
            .last()
            .unwrap()
            .value,
        40.0
    );
    assert_eq!(
        history.engines["Copy [2]"]
            .recent(snapshot.time.unwrap())
            .last()
            .unwrap()
            .value,
        10.0
    );
    snapshot.devices.clear();
    view.record(&snapshot);
    assert!(view.histories.is_empty());
}

#[test]
fn composition_uses_the_available_width_in_memory_list_order() {
    assert_eq!(
        composition_edges([60, 5, 25, 10], 173),
        [0, 103, 112, 155, 173]
    );
    assert_eq!(composition_edges([3, 0, 1, 0], 20), [0, 15, 15, 20, 20]);
    assert_eq!(composition_edges([0; 4], 20), [0; 5]);
    assert_eq!(composition_edges([u64::MAX; 4], 100), [0, 25, 50, 75, 100]);
}

#[test]
fn transfer_rate_scale_covers_both_directions_in_the_visible_window() {
    use std::time::Duration;

    let time = Instant::now();
    let mut history = Timelines::default();
    history
        .incoming
        .push(time - HISTORY_SPAN - Duration::from_secs(1), 999_999.0);
    history.incoming.push(time, 220.0);
    history.outgoing.push(time, 530.0);
    assert_eq!(peak(&history, time, 125.0), 1024.0);
    assert_eq!(peak(&Timelines::default(), time, 1024.0), 1024.0);

    let (activity, transfer) = split(
        RECT {
            top: 4,
            bottom: 190,
            right: 350,
            ..Default::default()
        },
        12,
    );
    assert!(activity.bottom + 12 == transfer.top);
    assert_eq!(
        activity.bottom - activity.top,
        transfer.bottom - transfer.top
    );
}
