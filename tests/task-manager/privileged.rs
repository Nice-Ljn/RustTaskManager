use super::*;

#[test]
fn privileged_requests_only_accept_bounded_explicit_actions() {
    let id = ProcessId {
        pid: 42,
        started: 9876,
    };
    for action in [
        Action::End(vec![id]),
        Action::Priority(id, super::super::PRIORITIES[3].0),
        Action::Virtualization(id, false),
        Action::Service("A service 中文".into(), 3),
        Action::TaskManagerEntry(true),
        Action::TaskManagerEntry(false),
    ] {
        assert_eq!(Action::decode(&action.encode()).unwrap(), action);
    }
    for invalid in [
        "end:42,0",
        "end:",
        "priority:42,1:12345",
        "virtual:42,1:2",
        "service:6:61",
        "service:1:00",
        "service:1:2f",
        "service:1:xyz",
        "run:cmd.exe",
        "end:42,1:extra",
        "task-manager-entry:2",
        "task-manager-entry:1:extra",
    ] {
        assert!(Action::decode(invalid).is_err(), "{invalid}");
    }
    assert!(helper_mode(&["--page=0".into()]).is_none());
    assert_eq!(
        helper_mode(&[format!("{PREFIX}bad:run:cmd.exe").into()]),
        Some(1)
    );
}

#[test]
fn invalid_process_identity_is_rejected_without_a_uac_prompt() {
    let action = Action::Priority(
        ProcessId {
            pid: std::process::id(),
            started: 1,
        },
        super::super::PRIORITIES[3].0,
    );
    assert!(action.run(std::ptr::null_mut()).is_err());
}
