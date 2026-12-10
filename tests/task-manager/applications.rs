use super::*;

#[test]
fn searching_secondary_window_titles_does_not_duplicate_process_resources() {
    let p = Process {
        id: ProcessId {
            pid: 17,
            started: 10,
        },
        group: Group::App,
        windows: vec![(1, "Editor".into()), (2, "Second Document".into())],
        memory: Some(123),
        ..Default::default()
    };
    let mut apps = Applications::default();
    let mut rows = Vec::new();
    apps.rebuild(
        &mut rows,
        &[p],
        Sort::default(),
        "second",
        false,
        &[false; 3],
    );
    assert_eq!(rows, [Row::Process(0)]);
    assert_eq!(apps.items[0].summary.memory, Some(123));
}

fn process(pid: u32, parent: u32, name: &str, key: &str, window: bool) -> Process {
    Process {
        id: ProcessId {
            pid,
            started: u64::from(pid),
        },
        name: name.into(),
        application: Some(key.into()),
        group: if window {
            Group::App
        } else {
            Group::Background
        },
        parent_pid: parent,
        session: Some(1),
        cpu: Some(1.0),
        memory: Some(10),
        ..Process::default()
    }
}

#[test]
fn same_host_different_registered_apps_keep_their_names_and_members() {
    let mut a = process(10, 0, "host.exe", "Vendor!A", true);
    a.display_name = Some("示例设置".into());
    let b = process(11, 10, "host.exe", "Vendor!B", true);
    let child = process(12, 11, "worker.exe", "Vendor!A", false);
    let independent = process(13, 10, "host.exe", "Other!X", false);
    let records = [a, b, child, independent];
    let mut apps = Applications::default();
    let mut rows = vec![];
    apps.rebuild(
        &mut rows,
        &records,
        Sort::default(),
        "示例",
        false,
        &[false; 3],
    );
    assert_eq!(apps.items.len(), 2);
    assert!(apps.items[0].members.contains(&2));
    assert_eq!(apps.items[0].summary.label(), "示例设置");
    assert_eq!(rows, [Row::Application(0), Row::Child(0)]);
    assert!(apps.items.iter().all(|app| !app.members.contains(&3)));
    assert!(matches(&records[0], "HOST.EXE"));
}

#[test]
fn application_totals_include_helpers_and_search_reveals_a_collapsed_child() {
    let processes = vec![
        process(10, 0, "browser.exe", "C:\\browser.exe", true),
        process(20, 10, "renderer.exe", "C:\\renderer.exe", false),
        process(30, 20, "worker.exe", "C:\\worker.exe", false),
    ];
    let mut applications = Applications::default();
    let mut rows = Vec::new();
    applications.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        true,
        &[false; 3],
    );
    assert_eq!(rows, [Row::Group(Group::App, 1), Row::Application(0)]);
    assert_eq!(applications.items[0].members.len(), 3);
    assert_eq!(applications.items[0].summary.memory, Some(30));
    assert_eq!(applications.items[0].summary.cpu, Some(3.0));
    applications.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "30",
        true,
        &[true; 3],
    );
    assert_eq!(
        rows,
        [
            Row::Group(Group::App, 1),
            Row::Application(0),
            Row::Child(2)
        ]
    );
    applications.expanded.insert(processes[0].id);
    applications.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        false,
        &[false; 3],
    );
    assert_eq!(rows.len(), 4);
}

#[test]
fn grouping_respects_pid_reuse_sessions_and_shell_launched_apps() {
    let mut processes = vec![
        process(20, 0, "explorer.exe", "C:\\explorer.exe", true),
        process(30, 20, "helper.exe", "C:\\helper.exe", false),
        process(10, 20, "older.exe", "C:\\older.exe", false),
        process(40, 20, "explorer.exe", "C:\\explorer.exe", false),
    ];
    processes[3].session = Some(2);
    let mut applications = Applications::default();
    let mut rows = Vec::new();
    applications.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        false,
        &[false; 3],
    );
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| matches!(row, Row::Process(_))));
    processes[0].name = "browser.exe".into();
    applications.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        false,
        &[false; 3],
    );
    assert_eq!(applications.items[0].members, [0, 1]);
}

#[test]
fn unavailable_child_metrics_remain_unavailable_in_group_totals() {
    let mut processes = vec![
        process(10, 0, "app.exe", "app", true),
        process(20, 10, "app.exe", "app", false),
    ];
    processes[1].memory = None;
    let mut applications = Applications::default();
    applications.rebuild(
        &mut Vec::new(),
        &processes,
        Sort::default(),
        "",
        true,
        &[false; 3],
    );
    assert_eq!(applications.items[0].summary.memory, None);
}

#[test]
fn category_counts_follow_top_level_rows_through_expand_collapse_and_search() {
    let processes = [
        process(10, 0, "browser.exe", "browser", true),
        process(20, 10, "browser.exe", "browser", false),
        process(30, 0, "editor.exe", "editor", true),
        process(40, 0, "background.exe", "background", false),
    ];
    let mut apps = Applications::default();
    let mut rows = vec![];
    for expanded in [false, true] {
        if expanded {
            apps.expanded.insert(processes[0].id);
        }
        apps.rebuild(
            &mut rows,
            &processes,
            Sort::default(),
            "",
            true,
            &[false; 3],
        );
        assert_eq!(rows.first(), Some(&Row::Group(Group::App, 2)));
        assert!(rows.contains(&Row::Group(Group::Background, 1)));
        assert_eq!(apps.items[0].members.len(), 2);
        assert_eq!(apps.items[0].summary.memory, Some(20));
    }
    apps.rebuild(&mut rows, &processes, Sort::default(), "", true, &[true; 3]);
    assert_eq!(
        rows,
        [Row::Group(Group::App, 2), Row::Group(Group::Background, 1)]
    );
    apps.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "20",
        true,
        &[true; 3],
    );
    assert_eq!(
        rows,
        [
            Row::Group(Group::App, 1),
            Row::Application(0),
            Row::Child(1)
        ]
    );
    apps.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        false,
        &[false; 3],
    );
    assert!(rows.iter().all(|r| !matches!(r, Row::Group(..))));
}

#[test]
fn publisher_search_matches_a_whole_app_and_keeps_unknown_publishers_missing() {
    let mut p = process(10, 0, "new-app.exe", "app", true);
    p.publisher = Some("Future Publisher".into());
    assert!(matches(&p, "FUTURE PUBLISHER"));
    p.publisher = None;
    assert!(!matches(&p, "FUTURE PUBLISHER"));
}

#[test]
fn helpers_do_not_cross_an_unrelated_packaged_parent() {
    let app = process(10, 0, "launcher.exe", "launcher", true);
    let other = process(20, 10, "host.exe", "another_pkg!App", false);
    let helper = process(30, 20, "child.exe", "child", false);
    for processes in [
        [app.clone(), other.clone(), helper.clone()],
        [helper, app, other],
    ] {
        let mut apps = Applications::default();
        apps.rebuild(
            &mut Vec::new(),
            &processes,
            Sort::default(),
            "",
            true,
            &[false; 3],
        );
        assert_eq!(apps.items[0].members.len(), 1);
    }
}

#[test]
fn system_components_and_their_descendants_do_not_merge_into_an_app() {
    let mut host = process(20, 10, "system-host.exe", "host", false);
    host.group = Group::System;
    let processes = [
        process(10, 0, "app.exe", "app", true),
        host,
        process(30, 20, "helper.exe", "helper", false),
    ];
    let mut apps = Applications::default();
    let mut rows = vec![];
    apps.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        true,
        &[false; 3],
    );
    assert_eq!(apps.items[0].members, [0]);
    assert!(rows.contains(&Row::Group(Group::Background, 1)));
    assert!(rows.contains(&Row::Group(Group::System, 1)));
}
