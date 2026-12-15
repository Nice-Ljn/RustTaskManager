use super::*;

#[test]
fn each_engine_menu_uses_only_its_own_heading_even_at_scaled_dpi() {
    for dpi in [96, 144, 192] {
        let bounds = RECT {
            left: 7,
            top: 10,
            right: 707,
            bottom: 350,
        };
        for count in 1..=4 {
            for i in 0..count {
                let cell = engine_cell(bounds, count, i, dpi);
                let x = cell.left + 5;
                assert_eq!(
                    engine_at_heading(bounds, count, dpi, POINT { x, y: cell.top + 3 }),
                    Some(i)
                );
                assert_eq!(
                    engine_at_heading(
                        bounds,
                        count,
                        dpi,
                        POINT {
                            x,
                            y: cell.top + scale(21, dpi)
                        }
                    ),
                    None
                );
            }
        }
        assert_eq!(
            engine_at_heading(bounds, 0, dpi, POINT { x: 9, y: 12 }),
            None
        );
    }
}

#[test]
fn refresh_rates_keep_sixty_intervals_and_independent_engine_choices() {
    use crate::{
        model::Device,
        sampler::{Rate, Snapshot},
    };
    use std::{sync::Arc, time::Duration};
    for (rate, span) in [(Rate::Fast, 30), (Rate::Normal, 60), (Rate::Low, 240)] {
        let gpu = Device::new(DeviceKind::Gpu, "gpu-a", "GPU");
        let k = key(&gpu);
        let mut s = Snapshot {
            devices: vec![gpu],
            ..Snapshot::default()
        };
        let mut v = super::super::View {
            graph_rate: rate,
            ..Default::default()
        };
        let selected: [Option<Arc<str>>; 4] = [Some("3D".into()), None, Some("Copy".into()), None];
        v.engine_slots.insert(k.clone(), selected.clone());
        let start = Instant::now();
        let step = rate.interval();
        for index in 0..=65 {
            s.time = Some(start + index * step);
            s.devices[0].value = Some(f64::from(index));
            v.record(&s);
        }
        let visible: Vec<_> = v.histories[&k]
            .usage
            .within(s.time.unwrap(), 60 * step)
            .collect();
        assert_eq!(visible.len(), 61);
        assert_eq!(
            visible.last().unwrap().time - visible[0].time,
            Duration::from_secs(span)
        );
        assert_eq!(v.engine_slots[&k], selected);
        s.devices.clear();
        v.record(&s);
        assert!(v.engine_slots.is_empty());
    }
}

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
fn miniature_draws_the_sampled_activity_and_both_network_directions() {
    let now = Instant::now();
    let span = std::time::Duration::from_secs(8);
    let mut history = Timelines::default();
    for time in [now - span, now] {
        history.usage.push(time, 50.0);
        history.incoming.push(time, 96.0);
        history.outgoing.push(time, 32.0);
    }
    let colors = DeviceColors {
        line: 0x123456,
        fill: 0x345678,
        secondary: 0x456789,
    };
    let area = RECT {
        left: 1,
        top: 1,
        right: 29,
        bottom: 19,
    };
    let dc = unsafe { CreateCompatibleDC(null_mut()) };
    let bitmap = unsafe { CreateBitmap(32, 22, 1, 32, std::ptr::null()) };
    assert!(!dc.is_null() && !bitmap.is_null());
    let old = unsafe { SelectObject(dc, bitmap) };
    miniature(dc, area, DeviceKind::Cpu, &history, now, span, colors);
    let cpu = unsafe { [GetPixel(dc, 10, 10), GetPixel(dc, 10, 14)] };
    miniature(dc, area, DeviceKind::Network, &history, now, span, colors);
    let network = unsafe { [GetPixel(dc, 10, 6), GetPixel(dc, 10, 14)] };
    unsafe {
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
    assert_eq!(cpu, [colors.line, colors.fill]);
    assert_eq!(network, [colors.line, colors.secondary]);
}

#[test]
fn transfer_rate_scale_covers_both_directions_in_the_visible_window() {
    use crate::model::HISTORY_SPAN;
    use std::time::Duration;

    let time = Instant::now();
    let mut history = Timelines::default();
    history
        .incoming
        .push(time - HISTORY_SPAN - Duration::from_secs(1), 999_999.0);
    history.incoming.push(time, 220.0);
    history.outgoing.push(time, 530.0);
    assert_eq!(peak(&history, time, HISTORY_SPAN, 125.0), 1024.0);
    assert_eq!(
        peak(&Timelines::default(), time, HISTORY_SPAN, 1024.0),
        1024.0
    );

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

#[test]
fn numa_histories_follow_node_ids_across_reordered_or_removed_samples() {
    use crate::sampler::Snapshot;
    let time = Instant::now();
    let mut snapshot = Snapshot {
        time: Some(time),
        numa: vec![(2, 12.0), (0, 56.0)],
        numa_kernel: vec![(0, 4.0), (2, 6.0)],
        ..Default::default()
    };
    let mut view = super::super::View::default();
    view.record(&snapshot);
    assert_eq!(view.nodes[&2].0.recent(time).last().unwrap().value, 12.0);
    assert_eq!(view.nodes[&0].1.recent(time).last().unwrap().value, 4.0);
    snapshot.numa = vec![(0, 24.0)];
    snapshot.time = Some(time + std::time::Duration::from_secs(1));
    view.record(&snapshot);
    assert!(!view.nodes.contains_key(&2));
    assert_eq!(
        view.nodes[&0]
            .0
            .recent(snapshot.time.unwrap())
            .last()
            .unwrap()
            .value,
        24.0
    );
}
