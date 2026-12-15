use super::*;
use crate::win::wide;

impl Entry {
    pub(crate) fn fixture(name: &str, command: &str) -> Self {
        Self {
            source: Source::UserRun,
            key: name.into(),
            name: name.into(),
            publisher: None,
            command: command.into(),
            path: None,
            status: Status::Enabled,
            package_state: None,
            package_runtime: None,
            disabled_at: None,
            impact: None,
            impact_error: None,
            children: Arc::default(),
        }
    }
}

#[test]
fn unsupported_missing_and_unreadable_tasks_are_not_offered_for_writes() {
    let kind = Some(targets::TaskKind::FullTrust);
    assert_eq!(
        effective_package_status(2, kind, Ok(Some(0))),
        Status::DisabledByPolicy
    );
    assert_eq!(
        effective_package_status(2, kind, Ok(Some(1))),
        Status::Enabled
    );
    assert_eq!(
        effective_package_status(3, kind, Ok(None)),
        Status::DisabledByPolicy
    );
    assert_eq!(effective_package_status(2, None, Ok(None)), Status::Unknown);
    assert_eq!(
        effective_package_status(2, kind, Err(io::Error::from_raw_os_error(5))),
        Status::Unknown
    );
}

#[test]
fn startup_display_name_uses_description_without_changing_registration_identity() {
    let exe = std::env::current_exe().unwrap();
    let description = crate::win::version_string(&exe, "FileDescription").unwrap();
    assert_eq!(display_name(Some(&exe), "registry-only-name"), description);
    assert_eq!(&*display_name(None, "custom name"), "custom name");
}

#[test]
fn comparison_reports_exact_measured_values_and_leaves_out_private_commands() {
    let entry = Entry {
        source: Source::UserRun,
        key: "private-key".into(),
        name: "=name\tline".into(),
        publisher: None,
        command: "private-command --private-option".into(),
        path: None,
        status: Status::Enabled,
        package_state: None,
        package_runtime: None,
        disabled_at: None,
        impact: Some(impact::Usage {
            cpu_us: 1234,
            disk_bytes: 0,
        }),
        impact_error: None,
        children: Arc::default(),
    };
    assert!(impact_report(std::iter::empty()).is_none());
    let unknown = Entry {
        impact: None,
        ..entry.clone()
    };
    let text = impact_report([&entry, &unknown].into_iter()).unwrap();
    let rows: Vec<_> = text.lines().collect();
    assert_eq!(rows.len(), 3);
    assert!(rows[1].starts_with("'=name line\t") && rows[1].ends_with("\t1.234\t0"));
    assert!(rows[2].ends_with("\t未测量\t未测量"));
    assert!(!text.contains("private"));
}

#[test]
#[ignore = "read-only startup inventory for this Windows login; never requests elevation"]
fn live_startup_inventory() {
    let entries = enumerate();
    let states = runtime::inventory().unwrap();
    let mut packaged = 0;
    let mut timestamps = 0;
    for entry in entries
        .iter()
        .filter(|entry| entry.package_task().is_some())
    {
        let mut bytes = [0; 4];
        let key = Key::open(
            HKEY_CURRENT_USER,
            &format!("{APP_MODEL}\\{}", entry.key),
            KEY_QUERY_VALUE,
        )
        .unwrap();
        assert_eq!(key.read("State", RRF_RT_REG_DWORD, &mut bytes).unwrap(), 4);
        let raw = u32::from_le_bytes(bytes);
        assert_eq!(entry.package_state, Some(raw));
        let (family, task) = entry.package_task().unwrap();
        let kind = targets::task_kind(family, task);
        assert_eq!(
            entry.status,
            package_display_status(
                raw,
                kind,
                startup_support(kind),
                states.get(&runtime::key(family, task))
            )
        );
        assert_eq!(
            entry.package_runtime.as_ref().map(|p| p.state),
            states.get(&runtime::key(family, task)).map(|p| p.state)
        );
        if let Some(at) = entry.disabled_at {
            let mut raw_time = [0; 8];
            assert_eq!(
                key.read("LastDisabledTime", RRF_RT_REG_QWORD, &mut raw_time)
                    .unwrap(),
                8
            );
            assert_eq!(
                at / 10_000_000 - 11_644_473_600,
                u64::from_le_bytes(raw_time)
            );
            timestamps += 1;
        }
        packaged += 1;
    }
    println!(
        "startup entries={}, packaged states re-read={}, packaged disable times={timestamps}, CPU/disk measurements={}, diagnostic access denied={}",
        entries.len(),
        packaged,
        entries.iter().filter(|e| e.impact.is_some()).count(),
        entries.iter().any(|e| e.impact_error == Some(5))
    );
}

#[test]
fn packaged_startup_changes_are_isolated_and_respect_policy_and_stale_state() {
    struct Fixture(String);
    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.0).as_ptr()) };
        }
    }
    let fixture = Fixture(format!(
        "Software\\RustTaskManager\\Tests\\Package_{}",
        std::process::id()
    ));
    let key = Key::create(HKEY_CURRENT_USER, &fixture.0).unwrap();
    key.write("State", REG_DWORD, &0u32.to_le_bytes()).unwrap();
    key.write("UserEnabledStartupOnce", REG_DWORD, &42u32.to_le_bytes())
        .unwrap();
    key.write("State", REG_DWORD, &1u32.to_le_bytes()).unwrap();
    assert!(change_package_state(&fixture.0, 0, true).is_err());
    let reader = Key::open(HKEY_CURRENT_USER, &fixture.0, KEY_QUERY_VALUE).unwrap();
    assert_eq!(package_disabled_at(&reader, Status::Disabled), None);
    key.write("LastDisabledTime", REG_DWORD, &123u32.to_le_bytes())
        .unwrap();
    assert_eq!(package_disabled_at(&reader, Status::Disabled), None);
    for invalid in [0u64, u64::MAX] {
        key.write("LastDisabledTime", REG_QWORD, &invalid.to_le_bytes())
            .unwrap();
        assert_eq!(package_disabled_at(&reader, Status::Disabled), None);
    }
    key.write(
        "LastDisabledTime",
        REG_QWORD,
        &1_700_000_000u64.to_le_bytes(),
    )
    .unwrap();
    assert_eq!(
        package_disabled_at(&reader, Status::Disabled),
        Some(133_444_736_000_000_000)
    );
    assert_eq!(package_disabled_at(&reader, Status::Enabled), None);
    let mut unchanged = [0; 4];
    reader
        .read("State", RRF_RT_REG_DWORD, &mut unchanged)
        .unwrap();
    assert_eq!(u32::from_le_bytes(unchanged), 1);
    change_package_state(&fixture.0, 1, true).unwrap();
    let mut value = [0; 4];
    reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
    assert_eq!(u32::from_le_bytes(value), 2);
    assert!(change_package_state(&fixture.0, 1, true).is_err());
    change_package_state(&fixture.0, 2, false).unwrap();
    reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
    assert_eq!(u32::from_le_bytes(value), 1);
    for locked in [3u32, 4, 99] {
        key.write("State", REG_DWORD, &locked.to_le_bytes())
            .unwrap();
        assert!(change_package_state(&fixture.0, locked, true).is_err());
        reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
        assert_eq!(u32::from_le_bytes(value), locked);
    }
    reader
        .read("UserEnabledStartupOnce", RRF_RT_REG_DWORD, &mut value)
        .unwrap();
    assert_eq!(u32::from_le_bytes(value), 42);
    assert!(change_package_state(&format!("{}\\Absent", fixture.0), 0, true).is_err());
    assert!(
        Key::open(
            HKEY_CURRENT_USER,
            &format!("{}\\Absent", fixture.0),
            KEY_QUERY_VALUE
        )
        .is_err()
    );
    for key in [
        "",
        "family",
        "family\\",
        "..\\task",
        "family\\task\\other",
        "family\\task/other",
    ] {
        assert!(package_parts(key).is_err());
    }
    assert_eq!(
        package_parts("Example_publisher\\Task").unwrap(),
        ("Example_publisher", "Task")
    );
}

#[test]
fn startup_approval_preserves_supported_flags_and_records_disable_time() {
    let now = 123456789;
    for (flag, base) in [
        (None, 2),
        (Some(2), 2),
        (Some(3), 2),
        (Some(6), 6),
        (Some(7), 6),
    ] {
        let enabled = approval_bytes(flag, true, now).unwrap();
        let disabled = approval_bytes(flag, false, now).unwrap();
        assert_eq!(u32::from_le_bytes(enabled[..4].try_into().unwrap()), base);
        assert_eq!(
            u32::from_le_bytes(disabled[..4].try_into().unwrap()),
            base + 1
        );
        assert_eq!(&enabled[4..], &[0; 8]);
        assert_eq!(&disabled[4..], &now.to_le_bytes());
    }
    assert!(approval_bytes(Some(9), false, now).is_err());
    assert_eq!(approved_status(Ok(Some(9))), Status::Unknown);
}

#[test]
fn startup_path_handles_quoted_and_unqualified_commands() {
    assert_eq!(
        command_path(r#""C:\Program Files\App\tool.exe" --startup"#),
        Some(PathBuf::from(r"C:\Program Files\App\tool.exe"))
    );
    assert!(command_path("tool.exe --startup").is_none());
    assert!(command_path("").is_none());
}

#[test]
fn authorized_diagnostics_replace_access_errors_and_match_current_commands() {
    let diagnostics = impact::Diagnostics::from_xml(r#"<Root><Process PID="123"><CommandLine>app.exe --boot</CommandLine><CpuUsage Units="us">400000</CpuUsage><DiskUsage Units="bytes">200</DiskUsage></Process></Root>"#).unwrap();
    let mut entries = vec![Entry {
        source: Source::UserRun,
        key: "fixture".into(),
        name: "fixture".into(),
        publisher: None,
        command: "app.exe --boot".into(),
        path: None,
        status: Status::Enabled,
        disabled_at: None,
        package_state: None,
        package_runtime: None,
        impact: None,
        impact_error: Some(5),
        children: Arc::default(),
    }];
    diagnostics.apply(&mut entries);
    assert_eq!(entries[0].impact_level(), Some(2));
    assert_eq!(entries[0].impact_error, None);
    entries[0].command = "app.exe --different".into();
    diagnostics.apply(&mut entries);
    assert!(entries[0].impact.is_none());
    assert_eq!(entries[0].impact_level(), None);
    entries[0].status = Status::Disabled;
    assert_eq!(entries[0].impact_level(), Some(0));
}

#[test]
fn changing_startup_status_keeps_the_registered_command() {
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture {
        name: String,
        path: String,
        approval: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for path in [&self.path, &self.approval] {
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(path).as_ptr()) };
            }
        }
    }

    let test_path = format!(
        "Software\\RustTaskManager\\Tests\\Startup_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let fixture = Fixture {
        name: "StartupFixture".into(),
        path: test_path.clone(),
        approval: format!("{test_path}_Approval"),
    };
    let key = Key::create(HKEY_CURRENT_USER, &fixture.path).unwrap();
    let command = r#""C:\TaskManagerTestFixture\never-executed.exe" --test"#;
    let mut encoded: Vec<u8> = wide(command)
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    key.write(&fixture.name, REG_SZ, &encoded).unwrap();
    let mut buffer = [0u16; 128];
    let read = || {
        read_approval(
            &Key::open(HKEY_CURRENT_USER, &fixture.approval, KEY_QUERY_VALUE),
            &fixture.name,
        )
    };
    let entry = Entry {
        source: Source::UserRun,
        key: fixture.name.clone().into(),
        name: fixture.name.clone().into(),
        publisher: None,
        command: command.into(),
        path: None,
        status: Status::Enabled,
        disabled_at: None,
        package_state: None,
        package_runtime: None,
        impact: None,
        impact_error: None,
        children: Arc::default(),
    };
    let change_fixture = |entry: &Entry, enabled| {
        let exists = registered_command_matches(
            entry,
            Key::open(HKEY_CURRENT_USER, &fixture.path, KEY_QUERY_VALUE),
        );
        change_approval(entry, enabled, exists, HKEY_CURRENT_USER, &fixture.approval)
    };
    assert_eq!(approved_status(read()), Status::Enabled);
    change_fixture(&entry, false).unwrap();
    assert_eq!(approved_status(read()), Status::Disabled);
    let approval = Key::open(HKEY_CURRENT_USER, &fixture.approval, KEY_QUERY_VALUE);
    assert!(approval_details(&approval, &fixture.name).1.is_some());
    let command_key = Key::open(HKEY_CURRENT_USER, &fixture.path, KEY_QUERY_VALUE).unwrap();
    assert_eq!(
        read_command(&command_key, &fixture.name, &mut buffer).unwrap(),
        command
    );
    change_fixture(&entry, true).unwrap();
    assert_eq!(approval_details(&approval, &fixture.name).1, None);
    assert_eq!(approved_status(read()), Status::Enabled);

    encoded[0] = b' ';
    key.write(&fixture.name, REG_SZ, &encoded).unwrap();
    assert_eq!(
        change_fixture(&entry, false).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn running_matches_the_resolved_shortcut_target_arguments_and_current_session() {
    use crate::model::Process;
    let mut entry = Entry {
        source: Source::UserRun,
        key: "fixture".into(),
        name: "Fixture".into(),
        publisher: None,
        command: r#""C:\Program Files\App.exe" --mode login"#.into(),
        path: Some(r"C:\Users\Test\Startup\MyApp.lnk".into()),
        status: Status::Enabled,
        disabled_at: None,
        package_state: None,
        package_runtime: None,
        impact: None,
        impact_error: None,
        children: Arc::default(),
    };
    let mut running_process = Process {
        name: "App.exe".into(),
        image: Some(r"C:\Program Files\App.exe".into()),
        command: Some(entry.command.clone()),
        session: Some(3),
        ..Default::default()
    };
    assert_eq!(
        running(&entry, std::slice::from_ref(&running_process), Some(3)),
        Some(true)
    );
    assert_eq!(
        running(&entry, std::slice::from_ref(&running_process), Some(2)),
        Some(false)
    );
    running_process.command = Some(r#""C:\Program Files\App.exe" --mode manual"#.into());
    assert_eq!(
        running(&entry, std::slice::from_ref(&running_process), Some(3)),
        Some(false)
    );
    running_process.command = None;
    assert_eq!(running(&entry, &[running_process], Some(3)), None);
    entry.command = "cmd /d".into();
    entry.path = command_path(&entry.command);
    let resolved = entry.path.as_ref().unwrap();
    let matching = Process {
        name: "cmd.exe".into(),
        image: Some(resolved.to_string_lossy().into_owned().into()),
        command: Some(format!(r#""{}" /d"#, resolved.display()).into()),
        session: Some(1),
        ..Default::default()
    };
    assert_eq!(running(&entry, &[matching], Some(1)), Some(true));
}

#[test]
fn packaged_effective_state_can_differ_from_registration_and_preserves_policy() {
    let kind = Some(targets::TaskKind::FullTrust);
    let props = runtime::Properties {
        state: 0,
        executable: "folder/app.exe".into(),
    };
    assert_eq!(
        package_display_status(2, kind, Ok(None), Some(&props)),
        Status::Disabled
    );
    assert_eq!(
        package_display_status(2, kind, Ok(None), None),
        Status::Enabled
    );
    assert_eq!(
        package_display_status(3, kind, Ok(None), Some(&props)),
        Status::DisabledByPolicy
    );
    for (raw, expected) in [(3, Status::DisabledByPolicy), (4, Status::EnabledByPolicy)] {
        assert_eq!(
            package_display_status(raw, None, Ok(None), Some(&props)),
            expected
        );
    }
    assert_eq!(
        package_display_status(2, kind, Ok(Some(0)), Some(&props)),
        Status::DisabledByPolicy
    );
}
