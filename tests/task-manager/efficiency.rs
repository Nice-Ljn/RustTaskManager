use super::*;
use serde_json::json;

#[test]
fn exclusions_match_executable_and_each_supplied_condition() {
    let rules = Rules::parse(&json!([
        {"processName":"EDITOR.EXE","commandLine":"--Profile","packageName":"Example.Pack"},
        {"processName":"broker.exe","packageName":"SYSTEM.SHELL"},
        "old.exe -k Network <Company.App>",
        "legacy.exe <Only.Package>",
        "simple.exe --guard",
        "Taskmgr.exe"
    ]))
    .unwrap();
    let matches = |name, cmd: &str, pkg: &str| {
        rules.denies(name, false, || Some(cmd.into()), || Some(pkg.into()))
    };
    assert!(matches(
        "Editor.Exe",
        "start --PROFILE X",
        "Example.Package_1.1"
    ));
    assert!(!matches("other-editor.exe", "--profile", "example.pack"));
    assert!(!matches("editor.exe", "--other", "example.pack"));
    assert!(!matches("editor.exe", "--profile", ""));
    assert!(matches("broker.exe", "", "System.Shell_123"));
    assert!(!matches("broker.exe", "", "other.shell"));
    assert!(matches("OLD.EXE", "old -K NETWORK -p", "company.APP_123"));
    assert!(matches("legacy.exe", "", "only.package_1"));
    assert!(matches("simple.exe", "simple --guard", ""));
    assert!(!rules.denies("broker.exe", false, || panic!(), || None));
    assert!(rules.denies("renamed-manager.exe", true, || panic!(), || panic!()));
    assert!(!rules.denies("renamed-manager.exe", false, || panic!(), || panic!()));
    assert!(Rules::parse(&json!([{"commandLine":"-x"}])).is_none());
    assert!(Rules::parse(&json!([{"processName":"a","packageName":false}])).is_none());
    assert_eq!(BASELINE.0.len(), 77);
}

#[test]
fn settings_reload_preserves_last_complete_list_and_accepts_an_empty_list() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    let mut cache = Cache::default();
    assert!(Arc::ptr_eq(&BASELINE, &cache.read(&path, true)));
    fs::write(&path, "\u{feff}{\"EfficiencyModeDenyList\":[\"one.exe\"]}").unwrap();
    let saved = cache.read(&path, true);
    assert_eq!(saved.0[0].process, "one.exe");
    fs::remove_file(&path).unwrap();
    assert!(Arc::ptr_eq(&saved, &cache.read(&path, true)));
    for invalid in [
        "{",
        r#"{"EfficiencyModeDenyList":null}"#,
        r#"{"EfficiencyModeDenyList":[{}]}"#,
    ] {
        fs::write(&path, invalid).unwrap();
        assert!(Arc::ptr_eq(&saved, &cache.read(&path, true)));
    }
    fs::write(&path, r#"{"EfficiencyModeDenyList":[]}"#).unwrap();
    assert!(cache.read(&path, true).0.is_empty());
    fs::write(&path, "{}").unwrap();
    assert!(Arc::ptr_eq(&BASELINE, &cache.read(&path, true)));
}

#[test]
fn denied_child_keeps_priority_and_throttling_and_allowed_child_can_toggle() {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};

    let mut child = Command::new("cmd.exe")
        .args(["/d", "/q", "/c", "set /p RTM_EFFICIENCY_TEST="])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    let handle = child.as_raw_handle();
    let mut times = [FILETIME::default(); 4];
    let [start, exit, kernel, user] = &mut times;
    assert_ne!(
        unsafe { GetProcessTimes(handle, start, exit, kernel, user) },
        0
    );
    let id = ProcessId {
        pid: child.id(),
        started: win::ticks(*start),
    };
    let scheduling = || {
        let mut power = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        assert_ne!(
            unsafe {
                GetProcessInformation(
                    handle,
                    ProcessPowerThrottling,
                    (&mut power as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
                    size_of_val(&power) as u32,
                )
            },
            0
        );
        (
            unsafe { GetPriorityClass(handle) },
            power.ControlMask,
            power.StateMask,
        )
    };
    let initial = scheduling();
    let deny = Rules::parse(&json!(["CMD.EXE rtm_efficiency_test"])).unwrap();
    assert_eq!(
        eligible_process(id, &deny).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        toggle_with_rules(id, None, &deny).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(scheduling(), initial);
    let allow = Rules::parse(&json!(["cmd.exe --different-invocation"])).unwrap();
    assert!(eligible_process(id, &allow).is_ok());
    let stale = ProcessId {
        started: id.started - 1,
        ..id
    };
    assert_eq!(
        toggle_with_rules(stale, None, &allow).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    let previous = toggle_with_rules(id, None, &allow).unwrap();
    assert_eq!(previous, Some(initial.0));
    assert_eq!(scheduling().0, IDLE_PRIORITY_CLASS);
    assert_ne!(scheduling().2 & PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0);
    assert_eq!(toggle_with_rules(id, previous, &allow).unwrap(), None);
    assert_eq!(scheduling(), (initial.0, 0, 0));
    drop(child.stdin.take());
    child.wait().unwrap();
}

#[test]
#[ignore = "reads the current user's native Task Manager efficiency settings"]
fn live_efficiency_rules() {
    let text = fs::read_to_string(win::task_manager_settings().unwrap()).unwrap();
    let local: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
    let source = Rules::parse(&local["EfficiencyModeDenyList"]).unwrap();
    let loaded = current(true);
    assert_eq!(loaded.0, source.0);
    for rule in &source.0 {
        assert!(loaded.denies(
            &rule.process,
            false,
            || Some(rule.command.as_str().into()),
            || Some(rule.package.as_str().into())
        ));
    }
    println!(
        "{} local efficiency exclusions; matches the 26100.10248 baseline: {}",
        source.0.len(),
        source.0 == BASELINE.0
    );
}
