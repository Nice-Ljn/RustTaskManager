use super::*;

fn process(pid: u32, name: &str, group: Group, memory: Option<u64>) -> Process {
    Process {
        id: ProcessId { pid, started: 1 },
        name: Arc::from(name),
        group,
        memory,
        ..Default::default()
    }
}

#[test]
fn search_applies_to_collapsed_groups_and_matches_pid_or_name() {
    let processes = [
        process(17, "Example.exe", Group::App, Some(4)),
        process(25, "example-helper.exe", Group::Background, None),
        process(94, "系统.exe", Group::System, Some(100)),
    ];
    let mut rows = Vec::new();
    rebuild_rows(
        &mut rows,
        &processes,
        Sort::default(),
        "EXAMPLE",
        true,
        &[true; 3],
    );
    assert_eq!(
        rows,
        [
            Row::Group(Group::App, 1),
            Row::Process(0),
            Row::Group(Group::Background, 1),
            Row::Process(1)
        ]
    );
    rebuild_rows(
        &mut rows,
        &processes,
        Sort::default(),
        "94",
        false,
        &[false; 3],
    );
    assert_eq!(rows, [Row::Process(2)]);
    rebuild_rows(&mut rows, &processes, Sort::default(), "", true, &[true; 3]);
    assert_eq!(rows, Group::ALL.map(|group| Row::Group(group, 1)));
}

#[test]
fn metric_sort_keeps_unavailable_samples_last_in_both_directions() {
    let processes = [
        process(7, "first", Group::App, None),
        process(9, "second", Group::App, Some(104)),
        process(4, "third", Group::App, Some(0)),
    ];
    let mut sort = Sort::default();
    let mut rows = Vec::new();
    sort.click(Column::Memory);
    rebuild_rows(&mut rows, &processes, sort, "", false, &[false; 3]);
    assert_eq!(rows, [Row::Process(1), Row::Process(2), Row::Process(0)]);
    sort.click(Column::Memory);
    rebuild_rows(&mut rows, &processes, sort, "", false, &[false; 3]);
    assert_eq!(rows, [Row::Process(2), Row::Process(1), Row::Process(0)]);
}

#[test]
fn memory_composition_reconciles_the_page_lists_to_usable_ram() {
    let composition = MemoryComposition::new(1000, 40, 250, 10).unwrap();
    assert_eq!(composition.bytes(), [700, 40, 250, 10]);
    assert_eq!(MemoryComposition::new(500, 100, 400, 10), None);
    assert_eq!(MemoryComposition::new(0, 0, 0, 0), None);
    let memory = Memory {
        total: 1000,
        installed: Some(1100),
        ..Default::default()
    };
    assert_eq!(memory.hardware_reserved(), Some(100));
    assert_eq!(
        Memory {
            installed: Some(900),
            ..memory
        }
        .hardware_reserved(),
        None
    );
}

#[test]
fn reports_physical_or_commit_pressure() {
    let normal = Memory {
        total: 32 * 1024 * MIB,
        available: 4 * 1024 * MIB,
        committed: 36 * 1024 * MIB,
        commit_limit: 64 * 1024 * MIB,
        ..Default::default()
    };
    assert_eq!(normal.pressure(), Pressure::Normal);
    assert_eq!(
        Memory {
            available: 2 * 1024 * MIB,
            ..normal
        }
        .pressure(),
        Pressure::High
    );
    assert_eq!(
        Memory {
            committed: normal.commit_limit - 1024 * MIB,
            ..normal
        }
        .pressure(),
        Pressure::Critical
    );
    assert_eq!(Memory::default().pressure(), Pressure::Normal);
}

#[test]
fn cpu_utilization_uses_sample_delta_and_excludes_idle() {
    let previous = CpuTimes {
        total: 1330,
        idle: 271,
    };
    let current = CpuTimes {
        total: 1530,
        idle: 421,
    };
    assert_eq!(current.utilization(previous), Some(25.0));
    assert_eq!(current.utilization(current), None);
}

#[test]
fn history_is_bounded_and_keeps_a_time_based_window() {
    let start = Instant::now();
    let mut history = History::default();
    for index in 0..200 {
        history.push(start + Duration::from_millis(index * 500), index as f64);
    }
    let latest = start + Duration::from_millis(99_500);
    assert_eq!(history.points.iter().flatten().count(), HISTORY_LENGTH);
    assert_eq!(history.recent(latest).count(), 61);
    let later = latest + Duration::from_secs(58);
    history.push(later, f64::NAN);
    let values = history
        .recent(later)
        .map(|point| point.value)
        .collect::<Vec<_>>();
    assert_eq!(values, [195.0, 197.0, 199.0]);
}

#[test]
fn power_scores_match_the_installed_26100_reference_grid() {
    // Each pair of little-endian doubles comes from WdcCalculatePowerUsage in
    // Taskmgr.exe 10.0.26100.10248 with the inputs below, in this exact order.
    let mut digest = 0xcbf29ce484222325u64;
    let mut cases = 0;
    for cpu in [0., 0.25, 2.5, 15., 100.] {
        for disk in [0., 9., 76., 100.] {
            for accelerator in [0., 4., 100., 200.] {
                for ticks in [0, 13, 120, 399] {
                    for processors in [0, 1, 8, 64] {
                        for uptime in [0, 120] {
                            if ticks == 0 && uptime == 0 {
                                continue;
                            }
                            let p = Process {
                                cpu: Some(cpu),
                                cpu_time: Some(ticks),
                                disk_activity: Some(disk),
                                gpu: Some(accelerator / 2.),
                                npu: Some(accelerator / 2.),
                                ..Default::default()
                            };
                            let scale = power::Scale {
                                processors,
                                uptime_ticks: Some(uptime),
                            };
                            let (now, trend) = scale.calculate(&p);
                            for byte in now
                                .unwrap()
                                .to_le_bytes()
                                .into_iter()
                                .chain(trend.unwrap().to_le_bytes())
                            {
                                digest = (digest ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2240);
    assert_eq!(digest, 0xc7b5b1a523702945);
}

#[test]
fn power_uses_native_weights_integer_boot_share_and_thresholds() {
    use crate::model::power::{Scale, label};
    let scale = Scale {
        processors: 8,
        uptime_ticks: Some(1000),
    };
    let mut p = Process {
        cpu: Some(2.5),
        cpu_time: Some(2999),
        disk_activity: Some(50.0),
        gpu: Some(80.0),
        npu: Some(10.0),
        ..Default::default()
    };
    assert_eq!(scale.calculate(&p), (Some(34.0), Some(18.5)));
    p.cpu = Some(100.0);
    assert_eq!(scale.calculate(&p), (Some(100.0), Some(100.0)));
    p.cpu = None;
    assert_eq!(scale.calculate(&p), (None, None));
    p = Process {
        cpu: Some(1.0),
        cpu_time: Some(1),
        ..Default::default()
    };
    let zero = Scale {
        processors: 0,
        uptime_ticks: Some(0),
    };
    assert_eq!(zero.calculate(&p), (Some(1.0), Some(2.0)));
    p.cpu_time = Some(0);
    assert_eq!(zero.calculate(&p), (Some(1.0), Some(1.0)));
    assert_eq!(Scale::default().calculate(&p), (Some(1.0), None));
    for (score, expected) in [
        (0., "非常低"),
        (9.999, "非常低"),
        (10., "低"),
        (29.999, "低"),
        (30., "中"),
        (59.999, "中"),
        (60., "高"),
        (89.999, "高"),
        (90., "非常高"),
    ] {
        assert_eq!(label(score), expected);
    }
}
