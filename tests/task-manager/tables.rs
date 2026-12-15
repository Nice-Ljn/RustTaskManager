use super::*;
use crate::model::ProcessId;
use crate::panels::sessions::User;
use data::Value;

#[test]
fn table_columns_keep_identity_and_have_independent_stable_preferences() {
    let mut view = View::default();
    view.configure(Page::Details);
    assert_eq!(
        view.columns,
        [
            Field::Name,
            Field::Pid,
            Field::Status,
            Field::Owner,
            Field::Cpu,
            Field::PrivateMemory,
            Field::Architecture,
            Field::Description
        ]
    );
    // Previously persisted zero masks still hide Description.
    view.masks[Page::Details as usize] = 0;
    view.configure(Page::Details);
    assert!(!view.columns.contains(&Field::Description));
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
            assert_eq!(view.columns.len(), 65);
            assert!(
                view.columns
                    .iter()
                    .zip(data::WINDOWS_DETAILS)
                    .all(|(field, (native, width))| field == native && field.width(page) == *width)
            );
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
        efficient: Some(true),
        isolation: Some(crate::model::Isolation::AgenticAppContainer),
        architecture: Some("ARM64"),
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
            shadow_stack: Some("仅限兼容模块"),
            dep: Some(true),
            in_job: Some(false),
            xfg: Some("已启用(审核模式)"),
            enterprise: Some("个人".into()),
            job_id: Some(731),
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
    assert_eq!(record.value(Field::ShadowStack).to_string(), "仅限兼容模块");
    assert_eq!(record.value(Field::WorkingSetDelta).to_string(), "-4.0 KiB");
    assert_eq!(record.value(Field::Dep).to_string(), "已启用");
    assert_eq!(record.value(Field::InJob).to_string(), "否");
    for (field, value) in [
        (Field::JobId, "731"),
        (Field::PowerThrottling, "已启用"),
        (Field::ExtendedControlFlowGuard, "已启用(审核模式)"),
        (Field::EnterpriseContext, "个人"),
        (Field::Platform, "64 位"),
        (Field::Isolation, "AppContainer"),
    ] {
        assert_eq!(record.value(field).to_string(), value);
    }
    assert_eq!(record.value(Field::SharedWorkingSet).to_string(), "4.0 KiB");
    assert!(
        Value::SignedBytes(-4096)
            .order(Value::SignedBytes(0), false)
            .is_lt()
    );
}

#[test]
fn details_formats_native_units_without_losing_large_counts_or_affecting_other_pages() {
    fn text(field: Field, value: Value<'_>) -> String {
        let mut buffer = String::new();
        detail_values::write(&mut buffer, field, value).unwrap();
        buffer
    }
    assert_eq!(text(Field::Cpu, Value::Percent(0.2)), "00 ");
    assert_eq!(text(Field::Npu, Value::Percent(8.9)), "09 ");
    assert_eq!(text(Field::CpuUtility, Value::Percent(105.4)), "105%");
    assert_eq!(text(Field::Cycles, Value::Percent(8.9)), "9");
    assert_eq!(text(Field::Handles, Value::Integer(0)), "-");
    assert_eq!(text(Field::PrivateMemory, Value::Bytes(8191)), "7 K");
    assert_eq!(
        text(Field::WorkingSetDelta, Value::SignedBytes(-4096)),
        "-4 K"
    );
    let total = 9_007_199_254_740_993;
    let bytes = text(Field::IoReadBytes, Value::Bytes(total));
    assert_eq!(
        bytes
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>(),
        total.to_string()
    );
    assert_eq!(
        text(Field::CpuTime, Value::CpuTicks(0)),
        text(Field::CpuTime, Value::CpuTicks(9_999_999))
    );
    assert!(text(Field::CpuTime, Value::CpuTicks(25 * 3600 * 10_000_000)).starts_with("25"));
    assert_eq!(Value::Bytes(4096).to_string(), "4.0 KiB");
}

#[test]
fn user_processes_expand_under_their_session_and_search_by_pid() {
    let mut user = User {
        id: 2,
        account: "DOMAIN\\user".into(),
        name: "user".into(),
        session: "Console".into(),
        client: "".into(),
        status: "活动",
        count: 0,
        cpu: Some(2.0),
        memory: None,
        disk: None,
        network: None,
        gpu: Default::default(),
        npu: Default::default(),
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
    let mut processes = vec![process(12, 2), process(22, 2), process(99, 3)];
    processes[0].gpu = Some(45.0);
    processes[0].gpu_engine = Some("GPU 1 - Copy".into());
    processes[0].npu = Some(0.0);
    processes[1].gpu = Some(40.0);
    processes[1].gpu_engine = Some("GPU 0 - 3D".into());
    processes[1].npu = Some(12.0);
    processes[1].npu_engine = Some("NPU 0 - Compute".into());
    processes[2].gpu = Some(95.0);
    processes[2].gpu_engine = Some("GPU 2 - 3D".into());
    user.collect_usage(&processes);
    let snapshot = Snapshot {
        panel: PanelData::Users(vec![user]),
        processes,
        ..Snapshot::default()
    };
    let mut view = View::default();
    rebuild(&mut view, Page::Users, &snapshot, false, "");
    assert_eq!(view.rows, vec![Row::Item(0)]);
    let row = view.rows[0].record(Page::Users, &snapshot).unwrap();
    assert_eq!(row.name(), "user");
    assert_eq!(row.value(Field::Gpu).to_string(), "45.0%");
    assert_eq!(row.value(Field::GpuEngine).to_string(), "GPU 1 - Copy");
    assert_eq!(row.value(Field::Npu).to_string(), "12.0%");
    assert_eq!(row.value(Field::NpuEngine).to_string(), "NPU 0 - Compute");
    assert_eq!(row.value(Field::Name).to_string(), "user");
    assert!(row.matches("USER", None));
    assert!(!row.matches("DOMAIN", None));
    view.expanded.insert(2);
    rebuild(&mut view, Page::Users, &snapshot, false, "");
    assert_eq!(
        view.rows,
        vec![Row::Item(0), Row::UserProcess(0), Row::UserProcess(1)]
    );
    assert_eq!(
        view.rows[1]
            .record(Page::Users, &snapshot)
            .unwrap()
            .value(Field::Npu)
            .to_string(),
        "0.0%"
    );
    view.sort[Page::Users as usize] = Sort {
        field: Field::Npu,
        descending: true,
    };
    rebuild(&mut view, Page::Users, &snapshot, false, "");
    assert_eq!(
        view.rows,
        [Row::Item(0), Row::UserProcess(1), Row::UserProcess(0)]
    );
    let preferences = column_options(Page::Users)
        .map(|(bit, field, _)| (bit, field))
        .collect::<Vec<_>>();
    assert_eq!(
        &preferences[7..],
        &[
            (7, Field::Client),
            (8, Field::Gpu),
            (9, Field::GpuEngine),
            (10, Field::Npu),
            (11, Field::NpuEngine)
        ]
    );
    view.expanded.clear();
    rebuild(&mut view, Page::Users, &snapshot, false, "22");
    assert_eq!(view.rows, vec![Row::Item(0), Row::UserProcess(1)]);
    rebuild(&mut view, Page::Users, &snapshot, false, "99");
    assert!(view.rows.is_empty());
}

#[test]
fn startup_window_expands_boot_rows_and_preserves_the_target_across_sort_filter_and_refresh() {
    use crate::panels::{
        preferences::Preferences,
        startup::{Entry, impact::Diagnostics},
    };
    use crate::ui::{create_window, tests::Window};
    let app = Box::new(App::new(
        unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()) },
        Preferences::default(),
    ));
    let _window = Window(create_window(&app).unwrap());
    let c = app.controls.get().unwrap();
    let mut entries = vec![
        Entry::fixture("Registration", "sample.exe"),
        Entry::fixture("Other", "other.exe"),
    ];
    let xml = r#"<StartupData>
        <Process PID="10"><CommandLine>sample.exe</CommandLine><CpuUsage Units="us">700000</CpuUsage></Process>
        <Process PID="11"><ParentPID>10</ParentPID><CommandLine>worker.exe --fixture</CommandLine><CpuUsage Units="us">200000</CpuUsage></Process>
        </StartupData>"#;
    Diagnostics::from_xml(xml).unwrap().apply(&mut entries);
    let totals = entries[0].impact.unwrap();
    assert_eq!(totals.cpu_us, 900_000);
    app.state.borrow_mut().snapshot.panel = PanelData::Startup(entries.clone().into());
    app.switch_page(Page::Startup);
    let count = || send(c.table, LVM_GETITEMCOUNT, 0, 0);
    let key = |value| {
        let event = NMLVKEYDOWN {
            wVKey: value,
            ..Default::default()
        };
        notify(&app, LVN_KEYDOWN, &event as *const _ as LPARAM);
    };
    let menu_labels = || {
        menu::menu_entries(&app, Page::Startup, selection(&app).as_ref())
            .into_iter()
            .map(|e| e.1)
            .collect::<Vec<_>>()
    };
    assert_eq!(count(), 2);
    processes::select(c.table, 1, false);
    assert!(menu_labels().contains(&"展开"));
    key(VK_RIGHT);
    assert_eq!(count(), 4);
    assert!(menu_labels().contains(&"折叠"));
    processes::select(c.table, 3, false);
    let selected = selection(&app).unwrap();
    assert!(matches!(&selected, Target::StartupProcess(_, child) if child.id.pid == 11));
    assert!(
        !menu_labels()
            .iter()
            .any(|label| matches!(*label, "启用" | "禁用"))
    );
    assert!(primary_label(&app).is_none());
    entries.reverse();
    app.state.borrow_mut().snapshot.panel = PanelData::Startup(entries.into());
    app.state.borrow_mut().tables.sort[Page::Startup as usize] = Sort {
        field: Field::StartupCpu,
        descending: false,
    };
    refresh(&app, Some(&selected), false);
    assert!(
        matches!(selection(&app), Some(Target::StartupProcess(_, ref child)) if child.id.pid == 11)
    );
    key(VK_LEFT);
    assert!(
        matches!(selection(&app), Some(Target::Startup(ref entry)) if &*entry.key == "Registration")
    );
    key(VK_LEFT);
    assert_eq!(count(), 2);
    crate::win::set_text(c.search, "--fixture");
    assert_eq!(count(), 2);
    processes::select(c.table, 0, false);
    key(VK_LEFT);
    assert_eq!(count(), 1);
    let mut rect = RECT {
        left: LVIR_ICON as i32,
        ..Default::default()
    };
    assert_ne!(
        send(c.table, LVM_GETITEMRECT, 0, &mut rect as *mut _ as LPARAM),
        0
    );
    let click = NMITEMACTIVATE {
        hdr: NMHDR {
            hwndFrom: c.table,
            ..Default::default()
        },
        iItem: 0,
        ptAction: POINT {
            x: rect.left + 5,
            y: rect.top + 5,
        },
        ..Default::default()
    };
    notify(&app, NM_CLICK, &click as *const _ as LPARAM);
    assert_eq!(count(), 2);
    assert!(matches!(
        app.state.borrow().tables.rows[1],
        Row::StartupProcess(..)
    ));
}

#[test]
fn history_row_menu_enables_properties_only_for_an_existing_target() {
    use crate::panels::{
        history::{History, Summary},
        preferences::Preferences,
    };
    let app = App::new(std::ptr::null_mut(), Preferences::default());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("row.exe");
    std::fs::write(&path, []).unwrap();
    let mut history = History::open();
    history.record(
        path.to_str().unwrap().into(),
        &"Example".into(),
        true,
        1,
        None,
    );
    let mut summary = Summary::default();
    history.summarize(&mut summary, false);
    let record = Record::History(&summary.entries[0], summary.mode);
    let target = record.target(&Snapshot::default());
    let menu_state = |label| {
        menu::menu_entries(&app, Page::History, Some(&target))
            .into_iter()
            .find(|e| e.1 == label)
            .unwrap()
            .2
            & MF_GRAYED
    };
    assert_eq!(menu_state("属性"), 0);
    assert_eq!(menu_state("联机搜索"), 0);
    std::fs::remove_file(path).unwrap();
    assert_eq!(menu_state("属性"), MF_GRAYED);
    assert_eq!(menu_state("联机搜索"), 0);
}
