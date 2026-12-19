use super::*;
use crate::model::{ProcessId, Row};

#[test]
fn expanded_charts_survive_refresh_but_reset_on_device_switch_or_removal() {
    let mut layout = Layout::default();
    let mut snapshot = Snapshot {
        devices: vec![
            crate::model::Device::new(DeviceKind::Cpu, "cpu", "CPU"),
            crate::model::Device::new(DeviceKind::Gpu, "gpu0", "GPU 0"),
        ],
        ..Default::default()
    };
    layout.show_device(Some("cpu".into()));
    layout.expanded = true;
    snapshot.devices.reverse();
    layout.capture(&snapshot);
    assert_eq!(layout.device.as_deref(), Some("cpu"));
    assert!(layout.expanded);

    layout.show_device(Some("gpu0".into()));
    assert_eq!(layout.device.as_deref(), Some("gpu0"));
    assert!(!layout.expanded);
    layout.expanded = true;
    snapshot.devices.remove(0);
    layout.capture(&snapshot);
    assert!(layout.device.is_none());
    assert!(!layout.expanded);
}

#[test]
fn performance_readings_distinguish_rates_percentages_and_missing_data() {
    for (kind, sample, expected) in [
        (DeviceKind::Network, Some(1536.), "1.5 KiB/s"),
        (DeviceKind::Network, Some(0.), "0.0 B/s"),
        (DeviceKind::Network, Some(-1.), "—"),
        (DeviceKind::Network, None, "—"),
        (DeviceKind::Cpu, Some(42.5), "42.5%"),
        (DeviceKind::Disk, Some(0.), "0.0%"),
        (DeviceKind::Memory, None, "—"),
        (DeviceKind::Gpu, Some(f64::NAN), "—"),
    ] {
        let mut device = crate::model::Device::new(kind, "id", "device");
        device.value = sample;
        assert_eq!(
            performance::reading(&device),
            expected,
            "{kind:?} {sample:?}"
        );
    }
}

#[test]
fn chart_history_keeps_device_and_engine_samples_separate_and_bounded() {
    let mut plots = Plots::default();
    let start = std::time::Instant::now();
    let mut gpu = crate::model::Device::new(DeviceKind::Gpu, "gpu0", "GPU 0");
    gpu.engines = vec![("3D".into(), 19.), ("Copy".into(), 2.)];
    let mut snapshot = Snapshot {
        devices: vec![gpu],
        logical_cpus: vec![12., 73.],
        ..Default::default()
    };
    for second in 0..400 {
        snapshot.time = Some(start + Duration::from_secs(second));
        plots.capture(&snapshot, [None; 5], None, Some(1024));
    }
    assert_eq!(plots.series["engine:gpu0:3D"].back().unwrap().1, 19.);
    assert_eq!(plots.series["engine:gpu0:Copy"].back().unwrap().1, 2.);
    assert_eq!(plots.series["core1"].back().unwrap().1, 73.);
    assert!(plots.series["core0"].len() <= 302);
    assert_eq!(plots.series["total3"].back().unwrap().1, 1024.);
    let count = plots.series["core0"].len();
    plots.capture(&snapshot, [None; 5], None, None);
    assert_eq!(plots.series["core0"].len(), count);
}

#[test]
fn cpu_history_skips_unavailable_samples_and_preserves_real_zeroes() {
    let mut plots = Plots::default();
    let start = std::time::Instant::now();
    let mut snapshot = Snapshot {
        time: Some(start),
        cpu_mhz: Some(3250),
        logical_kernel: vec![None, Some(10.), Some(f64::NAN), Some(30.)],
        process_count: 42,
        thread_count: 120,
        handle_count: 900,
        ..Default::default()
    };
    plots.capture(&snapshot, [None; 5], None, None);
    assert_eq!(plots.series["metric:进程"][0].1, 42.);
    assert_eq!(plots.series["metric:线程"][0].1, 120.);
    assert_eq!(plots.series["metric:句柄"][0].1, 900.);

    snapshot.time = Some(start + Duration::from_secs(1));
    snapshot.cpu_mhz = None;
    snapshot.logical_kernel = vec![None, Some(f64::INFINITY)];
    plots.capture(&snapshot, [None; 5], None, None);
    assert_eq!(plots.current("kernel"), None);
    assert_eq!(plots.current("metric:频率"), None);

    let resumed = start + Duration::from_secs(2);
    snapshot.time = Some(resumed);
    snapshot.cpu_mhz = Some(2500);
    snapshot.logical_kernel = vec![Some(0.), None];
    plots.capture(&snapshot, [None; 5], None, None);
    assert_eq!(plots.series["kernel"], [(start, 20.), (resumed, 0.)]);
    assert_eq!(plots.current("kernel"), Some(0.));
    assert_eq!(plots.series["metric:频率"], [(start, 3.25), (resumed, 2.5)]);
}

#[test]
fn supplemental_history_tracks_devices_by_id_after_reordering() {
    let mut plots = Plots::default();
    let start = std::time::Instant::now();
    let mut disk = crate::model::Device::new(DeviceKind::Disk, "disk0", "Disk 0");
    disk.response_ms = Some(2.5);
    let mut gpu = crate::model::Device::new(DeviceKind::Gpu, "gpu0", "GPU 0");
    gpu.temperature = Some(45.);
    gpu.dedicated = Some(1024);
    gpu.shared = Some(256);
    let mut snapshot = Snapshot {
        time: Some(start),
        devices: vec![disk, gpu],
        ..Default::default()
    };
    snapshot.memory.committed = 8192;
    snapshot.memory.available = 4096;
    plots.capture(&snapshot, [None; 5], None, None);

    let next = start + Duration::from_secs(1);
    snapshot.time = Some(next);
    snapshot.devices.reverse();
    snapshot.devices[0].temperature = None;
    snapshot.devices[0].shared = Some(512);
    snapshot.devices[1].response_ms = Some(0.5);
    plots.capture(&snapshot, [None; 5], None, None);
    assert_eq!(plots.series["metric:已提交"][0].1, 8192.);
    assert_eq!(plots.series["metric:可用"][0].1, 4096.);
    assert_eq!(plots.series["metric:温度:gpu0"], [(start, 45.)]);
    assert_eq!(plots.current("metric:温度:gpu0"), None);
    assert_eq!(plots.series["metric:专用显存:gpu0"][0].1, 1024.);
    assert_eq!(
        plots.series["metric:共享显存:gpu0"],
        [(start, 256.), (next, 512.)]
    );
    assert_eq!(
        plots.series["metric:响应时间:disk0"],
        [(start, 2.5), (next, 0.5)]
    );
}

#[test]
fn selected_charts_reset_when_windows_reuses_a_pid() {
    let mut plots = Plots::default();
    let mut snapshot = Snapshot {
        time: Some(std::time::Instant::now()),
        ..Default::default()
    };
    let mut process = Process {
        id: ProcessId { pid: 3, started: 5 },
        cpu: Some(13.),
        ..Default::default()
    };
    for n in 0..3 {
        snapshot.time = snapshot.time.map(|time| time + Duration::from_secs(1));
        plots.capture(&snapshot, [None; 5], None, None);
        if n == 2 {
            process.id.started += 1;
            process.cpu = Some(8.);
        }
        plots.selection(Some(&process), false);
        assert_eq!(plots.series["selected0"].len(), if n == 1 { 2 } else { 1 });
    }
    assert_eq!(plots.series["selected0"][0].1, 8.);
}

#[test]
fn selected_charts_reset_between_an_application_and_its_representative_child() {
    let mut plots = Plots::default();
    let start = std::time::Instant::now();
    let summary = Process {
        id: ProcessId {
            pid: 10,
            started: 5,
        },
        cpu: Some(13.),
        memory: Some(900),
        ..Default::default()
    };
    let representative = Process {
        cpu: Some(4.),
        memory: Some(400),
        ..summary.clone()
    };
    for second in 0..2 {
        let snapshot = Snapshot {
            time: Some(start + Duration::from_secs(second)),
            ..Default::default()
        };
        plots.capture(&snapshot, [None; 5], None, None);
        plots.selection(Some(&summary), true);
    }
    assert_eq!(plots.series["selected0"].len(), 2);
    let snapshot = Snapshot {
        time: Some(start + Duration::from_secs(2)),
        ..Default::default()
    };
    plots.capture(&snapshot, [None; 5], None, None);
    plots.selection(Some(&representative), false);
    assert_eq!(plots.series["selected0"].len(), 1);
    assert_eq!(plots.series["selected0"][0].1, 4.);
    assert_eq!(plots.series["selected1"].len(), 1);
    assert_eq!(plots.series["selected1"][0].1, 400.);

    plots.selection(Some(&summary), true);
    assert_eq!(plots.series["selected0"].len(), 1);
    assert_eq!(plots.series["selected0"][0].1, 13.);
    assert_eq!(plots.series["selected1"][0].1, 900.);
}

#[test]
fn filters_by_name_path_and_pid_then_sorts_updated_rows() {
    let mut table = Processes::new();
    table.items = vec![
        Process {
            id: ProcessId {
                pid: 90,
                started: 0,
            },
            name: "One".into(),
            group: Group::App,
            cpu: Some(2.),
            ..Default::default()
        },
        Process {
            id: ProcessId { pid: 9, started: 0 },
            name: "Tool".into(),
            group: Group::System,
            image: Some("C:/One/Tool.exe".into()),
            cpu: Some(8.),
            ..Default::default()
        },
        Process {
            id: ProcessId {
                pid: 80,
                started: 0,
            },
            name: "Worker".into(),
            group: Group::Background,
            cpu: Some(5.),
            ..Default::default()
        },
    ];
    table.query = "one".into();
    table.sort = (2, ColumnSort::Descending);
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(1), Row::Process(0)]);
    table.items[0].cpu = Some(12.);
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(0), Row::Process(1)]);
    table.query = "9".into();
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(1)]);
    table.group_filter = Some(Group::System);
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(1)]);
    table.group_filter = Some(Group::App);
    table.rebuild();
    assert!(table.visible.is_empty());
    table.query.clear();
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(0)]);
    table.group_filter = Some(Group::Background);
    table.rebuild();
    assert_eq!(table.visible, [Row::Process(2)]);
    table.group_filter = None;
    table.rebuild();
    assert_eq!(
        table.visible,
        [Row::Process(0), Row::Process(1), Row::Process(2)]
    );
}

fn application_table() -> Processes {
    let process = |pid, parent_pid, name: &str, group, cpu, memory| Process {
        id: ProcessId {
            pid,
            started: u64::from(pid),
        },
        parent_pid,
        name: name.into(),
        group,
        session: Some(1),
        cpu: Some(cpu),
        memory: Some(memory),
        ..Default::default()
    };
    let mut table = Processes::new();
    table.items = vec![
        process(10, 0, "Browser", Group::App, 2., 100),
        process(20, 10, "Renderer", Group::Background, 9., 200),
        process(30, 20, "Worker", Group::Background, 1., 300),
        process(40, 0, "Editor", Group::App, 8., 400),
        process(50, 0, "Agent", Group::Background, 4., 500),
        process(60, 0, "System", Group::System, 3., 600),
    ];
    table.items[1].image = Some("C:/Apps/Browser/bin/renderer.exe".into());
    table.group_filter = Some(Group::App);
    table
}

fn visible_process_row(table: &Processes, pid: u32, child: bool) -> usize {
    (0..table.visible.len())
        .find(|&row| {
            matches!(table.visible[row], Row::Child(_)) == child
                && table.process_at(row).is_some_and(|p| p.id.pid == pid)
        })
        .expect("fixture process should be visible with the requested row type")
}

#[test]
fn application_filter_retains_background_helpers_and_grandchildren() {
    let mut table = application_table();
    table.rebuild();
    assert_eq!(table.visible.len(), 2);
    let root = visible_process_row(&table, 10, false);
    assert!(matches!(table.visible[root], Row::Application(_)));
    assert_eq!(table.process_at(root).unwrap().cpu, Some(12.));
    assert_eq!(table.process_at(root).unwrap().memory, Some(600));

    table.toggle_application(table.items[0].id);
    let mut members: Vec<_> = table
        .visible
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, Row::Child(_)))
        .map(|(row, _)| table.process_at(row).unwrap().id.pid)
        .collect();
    members.sort_unstable();
    assert_eq!(members, [10, 20, 30]);
    assert_eq!(table.visible.len(), 5);
    for pid in [20, 30] {
        let row = visible_process_row(&table, pid, true);
        assert_eq!(table.process_at(row).unwrap().group, Group::Background);
    }
    assert!(table.process_at(table.visible.len()).is_none());
}

#[test]
fn resource_sort_keeps_children_below_their_application_total() {
    let mut table = application_table();
    table.sort = (2, ColumnSort::Descending);
    table.rebuild();
    table.toggle_application(table.items[0].id);
    assert!(matches!(table.visible[0], Row::Application(_)));
    assert_eq!(table.process_at(0).unwrap().cpu, Some(12.));
    let pids: Vec<_> = (0..table.visible.len())
        .map(|row| table.process_at(row).unwrap().id.pid)
        .collect();
    assert_eq!(pids, [10, 20, 10, 30, 40]);
    assert!(
        table.visible[1..4]
            .iter()
            .all(|row| matches!(row, Row::Child(_)))
    );

    table.items[3].cpu = Some(20.);
    table.rebuild();
    let pids: Vec<_> = (0..table.visible.len())
        .map(|row| table.process_at(row).unwrap().id.pid)
        .collect();
    assert_eq!(pids, [40, 10, 20, 10, 30]);
    assert!(
        table.visible[2..]
            .iter()
            .all(|row| matches!(row, Row::Child(_)))
    );
}

#[test]
fn child_search_reveals_matches_without_changing_saved_expansion() {
    let mut table = application_table();
    table.rebuild();
    let root_id = table.items[0].id;
    for query in ["renderer", "20", "c:/apps/browser/bin"] {
        table.query = query.into();
        table.rebuild();
        assert_eq!(table.visible.len(), 2, "{query}");
        assert!(matches!(table.visible[0], Row::Application(_)));
        assert!(matches!(table.visible[1], Row::Child(_)));
        assert_eq!(table.process_at(0).unwrap().memory, Some(600));
        assert_eq!(table.process_at(1).unwrap().id.pid, 20);
        table.select_row(0);
        let mut selected_pids: Vec<_> = table.selected_ids().iter().map(|id| id.pid).collect();
        selected_pids.sort_unstable();
        assert_eq!(selected_pids, [10, 20, 30]);
        table.select_row(1);
        assert_eq!(table.selected_ids(), [table.items[1].id]);
        table.toggle_application(root_id);
        assert!(!table.applications.expanded.contains(&root_id));
        assert_eq!(table.visible.len(), 2);
    }
    table.query.clear();
    table.rebuild();
    assert_eq!(table.visible.len(), 2);
    assert!(
        table
            .visible
            .iter()
            .all(|row| !matches!(row, Row::Child(_)))
    );
}

#[test]
fn refresh_distinguishes_application_summary_from_its_representative_child() {
    let mut table = application_table();
    table.rebuild();
    let root_id = table.items[0].id;
    table.toggle_application(root_id);
    let child = visible_process_row(&table, 10, true);
    table.select_row(child);
    assert_eq!(table.selected_process().unwrap().cpu, Some(2.));

    table.items.reverse();
    table.rebuild();
    let selected = table.selected_row().unwrap();
    assert!(matches!(table.visible[selected], Row::Child(_)));
    assert_eq!(table.selected_process().unwrap().id, root_id);
    assert_eq!(table.selected_process().unwrap().cpu, Some(2.));
    assert!(table.applications.expanded.contains(&root_id));

    let root = visible_process_row(&table, 10, false);
    table.select_row(root);
    table.items.rotate_left(2);
    table.rebuild();
    assert!(matches!(
        table.visible[table.selected_row().unwrap()],
        Row::Application(_)
    ));
    assert_eq!(table.selected_process().unwrap().cpu, Some(12.));
}

#[test]
fn refreshed_child_selection_returns_to_its_application_when_collapsed() {
    let mut table = application_table();
    table.rebuild();
    let root_id = table.items[0].id;
    table.toggle_application(root_id);
    let child = visible_process_row(&table, 20, true);
    let child_id = table.process_at(child).unwrap().id;
    table.select_row(child);
    table.items.rotate_right(2);
    table.sort = (3, ColumnSort::Descending);
    table.rebuild();
    assert_eq!(table.selected_process().unwrap().id, child_id);
    assert!(matches!(
        table.visible[table.selected_row().unwrap()],
        Row::Child(_)
    ));

    table.toggle_application(root_id);
    assert_eq!(table.selected_process().unwrap().id, root_id);
    assert_eq!(table.selected_process().unwrap().memory, Some(600));
    assert!(matches!(
        table.visible[table.selected_row().unwrap()],
        Row::Application(_)
    ));
}

#[test]
fn registered_application_keeps_expansion_and_selection_when_its_representative_exits() {
    let mut table = application_table();
    table
        .items
        .retain(|process| [10, 20, 40, 50].contains(&process.id.pid));
    for process in &mut table.items {
        if process.id.pid == 50 {
            process.name = "Aardvark".into();
            process.group = Group::App;
        } else {
            process.application = Some("Vendor!Browser".into());
        }
    }
    table.rebuild();
    let old_id = table.items.iter().find(|p| p.id.pid == 10).unwrap().id;
    table.toggle_application(old_id);
    let root = visible_process_row(&table, 10, false);
    assert_ne!(
        root, 0,
        "an unrelated application must sort before this group"
    );
    table.select_row(root);
    table.items.retain(|process| process.id != old_id);
    table.rebuild();

    let new_id = table.items.iter().find(|p| p.id.pid == 40).unwrap().id;
    assert_eq!(table.selected_process().unwrap().id, new_id);
    assert_eq!(table.selected_process().unwrap().cpu, Some(17.));
    assert!(matches!(
        table.visible[table.selected_row().unwrap()],
        Row::Application(_)
    ));
    assert!(table.applications.expanded.contains(&new_id));
    assert!(!table.applications.expanded.contains(&old_id));
    let mut selected_pids: Vec<_> = table.selected_ids().iter().map(|id| id.pid).collect();
    selected_pids.sort_unstable();
    assert_eq!(selected_pids, [20, 40]);
    assert_eq!(
        table
            .visible
            .iter()
            .filter(|row| matches!(row, Row::Child(_)))
            .count(),
        2
    );
}

#[test]
fn reused_parent_pid_and_other_sessions_do_not_absorb_unrelated_helpers() {
    for reused_pid in [false, true] {
        let mut table = application_table();
        if reused_pid {
            table.items[0].id.started = 1000;
        } else {
            table.items[1].session = Some(2);
        }
        table.rebuild();
        let root = visible_process_row(&table, 10, false);
        assert!(matches!(table.visible[root], Row::Process(_)));
        assert_eq!(table.process_at(root).unwrap().memory, Some(100));
        table.group_filter = None;
        table.rebuild();
        assert_eq!(table.visible.len(), 6);
        assert!(
            table
                .visible
                .iter()
                .all(|row| matches!(row, Row::Process(_)))
        );
    }
}

#[test]
fn changing_filter_to_no_matching_rows_clears_selection() {
    let mut table = application_table();
    table.query = "renderer".into();
    table.rebuild();
    let child = visible_process_row(&table, 20, true);
    table.select_row(child);
    assert_eq!(table.selected_process().unwrap().id.pid, 20);
    table.group_filter = Some(Group::System);
    table.rebuild();
    assert!(table.visible.is_empty());
    assert!(table.selected_row().is_none());
    assert!(table.selected_process().is_none());
    assert!(table.selected_ids().is_empty());
}

#[test]
fn performance_groups_keep_all_devices_in_stable_order_and_ignore_adapter_aliases() {
    use crate::model::{Device, NetworkInfo};

    let adapter = |id: &str, hardware_interface: bool, description: &str| {
        let mut device = Device::new(DeviceKind::Network, id, "VMware Network Adapter VMnet1");
        device.network = Some(
            NetworkInfo {
                link_type: "Ethernet",
                hardware_interface,
                name: device.title.clone(),
                description: description.into(),
                receive_link: None,
                transmit_link: None,
                ipv4: "".into(),
                ipv6: "".into(),
                physical_address: "".into(),
            }
            .into(),
        );
        device
    };
    let devices = [
        Device::new(DeviceKind::Gpu, "gpu2", "GPU 2"),
        adapter("vpn", false, "VPN"),
        Device::new(DeviceKind::Npu, "npu", "NPU"),
        adapter("asix", true, "ASIX USB to Gigabit Ethernet Family Adapter"),
        Device::new(DeviceKind::Memory, "memory", "Memory"),
        adapter("vmnet", true, "VMware Virtual Ethernet Adapter for VMnet1"),
        Device::new(DeviceKind::Gpu, "gpu0", "GPU 0"),
        Device::new(DeviceKind::Disk, "disk", "Disk"),
        Device::new(DeviceKind::Cpu, "cpu", "CPU"),
        Device::new(DeviceKind::Network, "unknown", "Network"),
    ];
    let [primary, secondary, virtuals] = device_groups::grouped(&devices)
        .map(|group| group.into_iter().map(|d| d.id.as_ref()).collect::<Vec<_>>());
    assert_eq!(primary, ["cpu", "memory", "gpu2", "gpu0"]);
    assert_eq!(secondary, ["disk", "asix", "unknown", "npu"]);
    assert_eq!(virtuals, ["vpn", "vmnet"]);
}
