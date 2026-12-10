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
fn power_trend_uses_elapsed_time_and_resets_after_missing_samples() {
    use crate::model::power::{Trend, label, score};
    let now = Instant::now();
    let mut trend = Trend::default();
    assert_eq!(score(None, Some(50.0), None), None);
    assert_eq!(score(Some(2.0), Some(4.0), Some(80.0)), Some(80.0));
    assert_eq!(label(80.0), "非常高");
    assert_eq!(trend.record(now, Some(0.0)), Some(0.0));
    let gradual = trend
        .record(now + Duration::from_secs(30), Some(80.0))
        .unwrap();
    assert!((10.0..30.0).contains(&gradual));
    assert_eq!(trend.record(now + Duration::from_secs(31), None), None);
    assert_eq!(
        trend.record(now + Duration::from_secs(32), Some(5.0)),
        Some(5.0)
    );
}
