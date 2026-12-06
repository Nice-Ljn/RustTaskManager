use super::*;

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
    change_package_state(&fixture.0, Status::Disabled, true).unwrap();
    let reader = Key::open(HKEY_CURRENT_USER, &fixture.0, KEY_QUERY_VALUE).unwrap();
    let mut value = [0; 4];
    reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
    assert_eq!(u32::from_le_bytes(value), 2);
    assert!(change_package_state(&fixture.0, Status::Disabled, true).is_err());
    change_package_state(&fixture.0, Status::Enabled, false).unwrap();
    reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
    assert_eq!(u32::from_le_bytes(value), 1);
    for locked in [3u32, 4, 99] {
        key.write("State", REG_DWORD, &locked.to_le_bytes())
            .unwrap();
        assert!(change_package_state(&fixture.0, package_status(locked), true).is_err());
        reader.read("State", RRF_RT_REG_DWORD, &mut value).unwrap();
        assert_eq!(u32::from_le_bytes(value), locked);
    }
    reader
        .read("UserEnabledStartupOnce", RRF_RT_REG_DWORD, &mut value)
        .unwrap();
    assert_eq!(u32::from_le_bytes(value), 42);
    assert!(
        change_package_state(&format!("{}\\Absent", fixture.0), Status::Disabled, true).is_err()
    );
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
        impact: None,
        impact_error: Some(5),
    }];
    diagnostics.apply(&mut entries);
    assert_eq!(entries[0].impact_title(), "中");
    assert_eq!(entries[0].impact_error, None);
    entries[0].command = "app.exe --different".into();
    diagnostics.apply(&mut entries);
    assert!(entries[0].impact.is_none());
    assert_eq!(entries[0].impact_title(), "未测量");
    entries[0].status = Status::Disabled;
    assert_eq!(entries[0].impact_title(), "无");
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
        impact: None,
        impact_error: None,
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
    let command_key = Key::open(HKEY_CURRENT_USER, &fixture.path, KEY_QUERY_VALUE).unwrap();
    assert_eq!(
        read_command(&command_key, &fixture.name, &mut buffer).unwrap(),
        command
    );
    change_fixture(&entry, true).unwrap();
    assert_eq!(approved_status(read()), Status::Enabled);

    encoded[0] = b' ';
    key.write(&fixture.name, REG_SZ, &encoded).unwrap();
    assert_eq!(
        change_fixture(&entry, false).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}
