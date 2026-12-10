use super::*;
use crate::model::ProcessId;
use crate::panels::sessions::User;
use data::Value;

#[test]
fn table_columns_keep_identity_and_have_independent_stable_preferences() {
    let mut view = View::default();
    view.configure(Page::Startup);
    assert_eq!(
        view.columns,
        [
            Field::Name,
            Field::Publisher,
            Field::Status,
            Field::StartupImpact
        ]
    );
    for page in Page::ALL.into_iter().filter(|page| page.uses_table()) {
        let mut bits = HashSet::new();
        let mut mask = 0;
        for (bit, _, visible) in column_options(page) {
            assert!(bit < 64 && bits.insert(bit));
            if !visible {
                mask |= 1 << bit;
            }
        }
        view.masks[page as usize] = mask;
        view.configure(page);
        assert_eq!(view.columns.len(), bits.len() + 1);
        if page == Page::Details {
            assert_eq!(view.columns.len(), 59);
            for field in [
                Field::CpuUtility,
                Field::OsContext,
                Field::DedicatedNpu,
                Field::SharedNpu,
            ] {
                assert!(view.columns.contains(&field));
            }
        }
        for i in bits {
            view.masks[page as usize] ^= 1 << i;
        }
        view.configure(page);
        assert_eq!(view.columns, [Field::Name]);
    }
    let preferences: Vec<_> = column_options(Page::Startup)
        .map(|(bit, field, _)| (bit, field))
        .collect();
    assert_eq!(
        &preferences[3..5],
        &[(4, Field::StartupDisk), (3, Field::StartupCpu)]
    );
}

#[test]
fn startup_columns_show_zero_placeholders_and_round_measured_values() {
    for (us, shown) in [
        (0, "0 毫秒"),
        (1, "1 毫秒"),
        (1000, "1 毫秒"),
        (1600, "2 毫秒"),
    ] {
        assert_eq!(Value::StartupCpu(us).to_string(), shown);
    }
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL};
    let mut separator = [0u16; 16];
    let count = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            LOCALE_SDECIMAL,
            separator.as_mut_ptr(),
            separator.len() as i32,
        )
    };
    assert!(count > 1);
    let decimal = crate::win::from_wide(&separator);
    assert_eq!(Value::StartupDisk(0).to_string(), "0 MB");
    for (bytes, shown) in [
        (1, format!("0{decimal}1 MB")),
        (1_048_576, format!("1{decimal}0 MB")),
        (1_572_864, format!("1{decimal}5 MB")),
    ] {
        assert_eq!(Value::StartupDisk(bytes).to_string(), shown);
    }
    assert!(
        Value::StartupCpu(1)
            .order(Value::StartupCpu(20), false)
            .is_lt()
    );
}

#[test]
fn history_formats_seconds_and_megabytes_and_sorts_raw_values() {
    for (ticks, shown) in [
        (0, "0:00:00"),
        (1, "0:00:01"),
        (19_999_999, "0:00:01"),
        (36_610_000_000, "1:01:01"),
    ] {
        assert_eq!(Value::HistoryTime(ticks).to_string(), shown);
    }
    assert!(
        Value::HistoryTime(1)
            .order(Value::HistoryTime(2), false)
            .is_lt()
    );
    for (bytes, shown) in [(0, "0 MB"), (1, "0.1 MB"), (1_048_576, "1.0 MB")] {
        assert_eq!(Value::HistoryBytes(bytes).to_string(), shown);
    }
    assert!(
        Value::HistoryBytes(1)
            .order(Value::HistoryBytes(2), false)
            .is_lt()
    );
    assert_eq!(Value::CpuTicks(150_000).to_string(), "0:00:00.01");
}

#[test]
fn missing_data_stays_last_when_a_column_is_sorted_descending() {
    for descending in [false, true] {
        assert!(
            Value::Impact(None)
                .order(Value::Impact(Some(3)), descending)
                .is_gt()
        );
        assert!(Value::Missing.order(Value::Integer(3), descending).is_gt());
        assert!(Value::Integer(3).order(Value::Missing, descending).is_lt());
    }
    assert!(
        Value::Impact(Some(3))
            .order(Value::Impact(Some(2)), true)
            .is_lt()
    );
    assert!(Value::Integer(10).order(Value::Integer(2), false).is_gt());
    assert!(Value::Integer(10).order(Value::Integer(2), true).is_lt());
}

#[test]
fn history_window_requires_one_live_match_in_this_session() {
    let target = Process {
        window: 1,
        session: Some(1),
        id: ProcessId { pid: 1, started: 1 },
        application: Some("package!app".into()),
        ..Process::default()
    };
    let mut candidates = vec![
        target.clone(),
        Process {
            session: Some(2),
            ..target.clone()
        },
        Process {
            window: 0,
            ..target.clone()
        },
        Process {
            id: ProcessId { pid: 2, started: 0 },
            ..target.clone()
        },
    ];
    assert!(menu::matching_window(&candidates, 1, "PACKAGE!APP").is_some());
    assert!(menu::matching_window(&candidates, 1, "package").is_none());
    candidates.push(target);
    assert!(menu::matching_window(&candidates, 1, "package!app").is_none());
}

#[test]
fn detailed_columns_render_and_search_real_values_without_inventing_missing_metrics() {
    use crate::model::{ProcessDetails, ProcessIo};
    let process = Process {
        name: "app.exe".into(),
        details: ProcessDetails {
            command: Some("app.exe --profile special-profile".into()),
            path: Some("C:\\Tools\\app.exe".into()),
            publisher: Some("Example publisher".into()),
            elevated: Some(false),
            virtualization: Some(true),
            page_faults: Some(231),
            protection: Some("无"),
            dpi_awareness: Some("每显示器"),
            dedicated_gpu: Some(8192),
            dedicated_npu: Some(4096),
            shared_npu: Some(32768),
            cpu_utility: Some(4.5),
            os_context: Some("Windows 10"),
            package: Some("example_1.0_x64__publisher".into()),
            shadow_stack: Some(true),
            dep: Some(true),
            in_job: Some(false),
            working_set_delta: Some(-4096),
            private_working_set: Some(8192),
            shared_working_set: Some(4096),
            io: Some(ProcessIo {
                reads: 9001,
                read_bytes: 4096,
                ..ProcessIo::default()
            }),
            ..ProcessDetails::default()
        },
        ..Process::default()
    };
    let record = Record::Process(&process, false);
    assert!(record.matches("special-profile", None));
    assert!(record.matches("EXAMPLE PUBLISHER", None));
    assert_eq!(record.value(Field::IoReads).to_string(), "9001");
    assert_eq!(record.value(Field::IoReadBytes).to_string(), "4.0 KiB");
    assert_eq!(record.value(Field::Elevated).to_string(), "否");
    assert_eq!(record.value(Field::Virtualization).to_string(), "已启用");
    assert_eq!(record.value(Field::PageFaultDelta).to_string(), "—");
    assert_eq!(record.value(Field::Protection).to_string(), "无");
    assert_eq!(record.value(Field::DpiAwareness).to_string(), "每显示器");
    assert_eq!(record.value(Field::DedicatedGpu).to_string(), "8.0 KiB");
    assert_eq!(record.value(Field::DedicatedNpu).to_string(), "4.0 KiB");
    assert_eq!(record.value(Field::SharedNpu).to_string(), "32.0 KiB");
    assert_eq!(record.value(Field::CpuUtility).to_string(), "4.5%");
    assert_eq!(record.value(Field::OsContext).to_string(), "Windows 10");
    assert_eq!(record.value(Field::SharedGpu).to_string(), "—");
    assert_eq!(record.value(Field::TotalGpuMemory).to_string(), "—");
    assert_eq!(
        record.value(Field::PackageName).to_string(),
        "example_1.0_x64__publisher"
    );
    assert_eq!(record.value(Field::ShadowStack).to_string(), "已启用");
    assert_eq!(record.value(Field::WorkingSetDelta).to_string(), "-4.0 KiB");
    assert_eq!(record.value(Field::Dep).to_string(), "已启用");
    assert_eq!(record.value(Field::InJob).to_string(), "否");
    assert_eq!(record.value(Field::SharedWorkingSet).to_string(), "4.0 KiB");
    assert!(
        Value::SignedBytes(-4096)
            .order(Value::SignedBytes(0), false)
            .is_lt()
    );
}

#[test]
fn user_processes_expand_under_their_session_and_search_by_pid() {
    let user = User {
        id: 2,
        account: "DOMAIN\\user".into(),
        name: "user".into(),
        session: "Console".into(),
        client: "".into(),
        status: "活动",
        count: 2,
        cpu: Some(2.0),
        memory: None,
        disk: None,
        network: None,
        logon_time: Some(1),
        connected: true,
    };
    let process = |pid, session| Process {
        id: ProcessId {
            pid,
            started: u64::from(pid),
        },
        name: format!("a{pid}.exe").into(),
        session: Some(session),
        ..Process::default()
    };
    let snapshot = Snapshot {
        panel: PanelData::Users(vec![user]),
        processes: vec![process(12, 2), process(22, 2), process(99, 3)],
        ..Snapshot::default()
    };
    let mut view = View::default();
    rebuild(&mut view, Page::Users, &snapshot, false, "");
    assert_eq!(view.rows, vec![Row::Item(0)]);
    let row = view.rows[0].record(Page::Users, &snapshot).unwrap();
    assert_eq!(row.name(), "user");
    assert_eq!(row.value(Field::Name).to_string(), "user");
    assert!(row.matches("USER", None));
    assert!(!row.matches("DOMAIN", None));
    view.expanded.insert(2);
    rebuild(&mut view, Page::Users, &snapshot, false, "");
    assert_eq!(
        view.rows,
        vec![Row::Item(0), Row::UserProcess(0), Row::UserProcess(1)]
    );
    view.expanded.clear();
    rebuild(&mut view, Page::Users, &snapshot, false, "22");
    assert_eq!(view.rows, vec![Row::Item(0), Row::UserProcess(1)]);
    rebuild(&mut view, Page::Users, &snapshot, false, "99");
    assert!(view.rows.is_empty());
}
