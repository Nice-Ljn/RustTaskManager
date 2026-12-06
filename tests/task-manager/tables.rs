use super::*;
use crate::model::ProcessId;
use crate::panels::sessions::User;
use data::Value;

#[test]
fn missing_data_stays_last_when_a_column_is_sorted_descending() {
    for descending in [false, true] {
        assert!(Value::Missing.order(Value::Integer(3), descending).is_gt());
        assert!(Value::Integer(3).order(Value::Missing, descending).is_lt());
    }
    assert!(Value::Integer(10).order(Value::Integer(2), false).is_gt());
    assert!(Value::Integer(10).order(Value::Integer(2), true).is_lt());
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
    assert_eq!(record.value(Field::SharedGpu).to_string(), "—");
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
    rebuild(&mut view, Page::Users, &snapshot);
    assert_eq!(view.rows, vec![Row::Item(0)]);
    view.expanded.insert(2);
    rebuild(&mut view, Page::Users, &snapshot);
    assert_eq!(
        view.rows,
        vec![Row::Item(0), Row::UserProcess(0), Row::UserProcess(1)]
    );
    view.expanded.clear();
    view.search[Page::Users as usize] = String::from("22");
    rebuild(&mut view, Page::Users, &snapshot);
    assert_eq!(view.rows, vec![Row::Item(0), Row::UserProcess(1)]);
    view.search[Page::Users as usize] = String::from("99");
    rebuild(&mut view, Page::Users, &snapshot);
    assert!(view.rows.is_empty());
}
