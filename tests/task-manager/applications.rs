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
fn group_power_uses_the_busiest_accelerators_and_divides_combined_ticks_once() {
    let mut children = [
        process(10, 0, "host", "A!B", true),
        process(11, 10, "worker", "A!B", false),
    ];
    for (p, gpu) in children.iter_mut().zip([20., 80.]) {
        p.power_scale = crate::model::power::Scale {
            processors: 4,
            uptime_ticks: Some(100),
        };
        p.cpu_time = Some(70);
        p.gpu = Some(gpu);
        p.disk_activity = Some(10.);
    }
    let mut apps = Applications::default();
    apps.rebuild(
        &mut Vec::new(),
        &children,
        Sort::default(),
        "",
        false,
        &[false; 3],
    );
    let group = &apps.items[0].summary;
    assert_eq!((group.power, group.power_trend), (Some(18.), Some(13.)));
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
fn process_search_matches_image_paths_and_preserves_name_pid_and_app_id() {
    let mut p = process(17, 0, "worker.exe", "Vendor.Utility!App", true);
    p.image = Some(r"C:\Program Files\Utility\RenderHost.exe".into());
    for search in [
        r"c:\program files\utility",
        r"UTILITY\RENDERHOST.EXE",
        "WORKER.EXE",
        "17",
        "VENDOR.UTILITY!APP",
    ] {
        assert!(matches(&p, search), "query: {search}");
    }
    assert!(!matches(&p, "18"));
    assert!(!matches(&p, "Other.Utility!App"));
    p.image = None;
    assert!(!matches(&p, "Program Files"));
}

#[test]
fn process_search_preserves_unicode_lowercase_matching() {
    let mut p = process(17, 0, "ÉDITEUR.EXE", "Vendor.Utility!App", true);
    p.image = Some(r"C:\Users\ÜBER\Kernel\worker.exe".into());
    for search in ["éditeur.exe", r"c:\users\über", "ÜBER", "KERNEL"] {
        assert!(matches(&p, search), "query: {search}");
    }
}

#[test]
fn image_path_search_reveals_only_matching_children_under_the_aggregate_header() {
    let mut processes = [
        process(10, 0, "browser.exe", r"C:\browser.exe", true),
        process(20, 10, "renderer.exe", r"C:\renderer.exe", false),
        process(30, 20, "worker.exe", r"C:\worker.exe", false),
    ];
    processes[0].image = Some(r"C:\Browser\browser.exe".into());
    processes[1].image = Some(r"C:\Browser\renderer.exe".into());
    processes[2].image = Some(r"D:\Helpers\Remote\worker.exe".into());
    let mut apps = Applications::default();
    let mut rows = Vec::new();
    apps.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        "",
        true,
        &[false; 3],
    );
    assert_eq!(rows, [Row::Group(Group::App, 1), Row::Application(0)]);
    assert!(apps.expanded.is_empty());
    apps.rebuild(
        &mut rows,
        &processes,
        Sort::default(),
        r"d:\HELPERS\remote",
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
    assert_eq!(apps.items[0].summary.memory, Some(30));
    assert_eq!(apps.items[0].summary.cpu, Some(3.0));
    assert!(apps.expanded.is_empty());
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

#[test]
fn independent_browser_trees_own_their_renderers_regardless_of_snapshot_order() {
    let path = r"C:\Browser\chrome.exe";
    for second_id in [path, "Chrome.Profile.B"] {
        let mut snapshot = [
            process(10, 1, "chrome.exe", path, true),
            process(20, 1, "chrome.exe", second_id, true),
            process(30, 10, "chrome.exe", path, false),
            process(40, 20, "chrome.exe", path, false),
            process(50, 40, "chrome.exe", path, false),
            process(60, 1, "chrome.exe", path, false),
        ];
        // Also exercise a grandchild enumerated before its parent.
        for _ in 0..2 {
            let mut apps = Applications::default();
            let mut rows = Vec::new();
            apps.rebuild(
                &mut rows,
                &snapshot,
                Sort::default(),
                "50",
                true,
                &[false; 3],
            );
            assert_eq!(apps.items.len(), 2);
            let mut groups = apps
                .items
                .iter()
                .map(|app| {
                    let mut pids: Vec<_> =
                        app.members.iter().map(|&i| snapshot[i].id.pid).collect();
                    pids.sort_unstable();
                    (app.summary.id.pid, app.summary.memory, pids)
                })
                .collect::<Vec<_>>();
            groups.sort_unstable();
            assert_eq!(
                groups,
                [
                    (10, Some(20), vec![10, 30]),
                    (20, Some(30), vec![20, 40, 50])
                ]
            );
            assert!(
                matches!(&rows[..], [Row::Group(Group::App, 1), Row::Application(a), Row::Child(i)]
                    if apps.items[*a].summary.id.pid == 20 && snapshot[*i].id.pid == 50)
            );
            snapshot.reverse();
        }
    }
}

#[test]
fn classic_app_ids_group_registered_members_and_separate_other_app_trees() {
    let mut records = [
        process(21, 1, "host.exe", "Vendor.Profile", true),
        process(23, 1, "host.exe", "Vendor.Profile", true),
        process(30, 1, "worker.exe", "Vendor.Profile", false),
        process(40, 21, "host.exe", "Vendor.SideApp", false),
        process(45, 40, "helper.exe", r"C:\helper.exe", false),
        process(50, 21, "host.exe", "Vendor.Profile", false),
    ];
    records[5].session = Some(2);
    let mut apps = Applications::default();
    for _ in 0..2 {
        let mut rows = Vec::new();
        apps.rebuild(&mut rows, &records, Sort::default(), "", true, &[false; 3]);
        assert_eq!(apps.items.len(), 1);
        let app = &apps.items[0];
        assert_eq!(app.summary.id.pid, 21);
        let mut pids: Vec<_> = app.members.iter().map(|&i| records[i].id.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, [21, 23, 30]);
        assert!(rows.contains(&Row::Group(Group::Background, 3)));
        records.reverse();
    }
}

#[test]
fn registered_application_expansion_survives_its_representative_exiting() {
    let mut records = vec![
        process(10, 0, "host.exe", "Vendor.Profile", true),
        process(20, 0, "host.exe", "Vendor.Profile", true),
        process(30, 20, "helper.exe", "Vendor.Profile", false),
    ];
    let mut apps = Applications::default();
    let mut rows = Vec::new();
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    let previous = apps.items[0].summary.id;
    apps.expanded.insert(previous);
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    assert_eq!(rows.len(), 4);

    records.remove(0);
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    assert_eq!(apps.items[0].summary.id, records[0].id);
    assert!(!apps.expanded.contains(&previous));
    assert!(apps.expanded.contains(&records[0].id));
    assert!(matches!(
        &rows[..],
        [Row::Application(0), Row::Child(_), Row::Child(_)]
    ));
    let mut pids: Vec<_> = rows
        .iter()
        .filter_map(|row| match *row {
            Row::Child(index) => Some(records[index].id.pid),
            _ => None,
        })
        .collect();
    pids.sort_unstable();
    assert_eq!(pids, [20, 30]);
}

#[test]
fn application_expansion_does_not_migrate_across_sessions_or_executable_paths() {
    for (key, session) in [
        ("Vendor.Profile", 2),
        (r"C:\Browser\host.exe", 1),
        ("C:/Browser/host.exe", 1),
    ] {
        let mut records = vec![
            process(10, 0, "host.exe", key, true),
            process(11, 10, "helper.exe", key, false),
            process(20, 0, "host.exe", key, true),
            process(21, 20, "helper.exe", key, false),
        ];
        for p in &mut records[2..] {
            p.session = Some(session);
        }
        let mut apps = Applications::default();
        let mut rows = Vec::new();
        apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
        assert_eq!(apps.items.len(), 2);
        let previous = records[0].id;
        apps.expanded.insert(previous);
        apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
        assert_eq!(rows.len(), 4);

        records = records.split_off(2);
        apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
        assert_eq!(rows, [Row::Application(0)], "{key}, session {session}");
        assert!(apps.expanded.is_empty(), "{key}, session {session}");
    }
}

#[test]
fn registered_application_expansion_does_not_follow_a_reused_pid() {
    let mut records = [
        process(10, 0, "host.exe", "Vendor.Profile", true),
        process(20, 10, "helper.exe", "Vendor.Profile", false),
    ];
    let mut apps = Applications::default();
    let mut rows = Vec::new();
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    let previous = records[0].id;
    apps.expanded.insert(previous);
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    assert_eq!(rows.len(), 3);

    for p in &mut records {
        p.id.started += 100;
    }
    apps.rebuild(&mut rows, &records, Sort::default(), "", false, &[false; 3]);
    assert_eq!(rows, [Row::Application(0)]);
    assert!(apps.expanded.is_empty());
}
