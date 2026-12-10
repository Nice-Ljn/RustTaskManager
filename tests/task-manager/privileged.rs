use super::*;

#[test]
fn privileged_requests_only_accept_bounded_explicit_actions() {
    let id = ProcessId {
        pid: 42,
        started: 9876,
    };
    for action in [
        Action::End(vec![id]),
        Action::Dump(id, 42),
        Action::Affinity(id, 0, 1),
        Action::Priority(id, super::super::PRIORITIES[3].0),
        Action::Virtualization(id, false),
        Action::Service("A service 中文".into(), 3),
        Action::TaskManagerEntry(true),
        Action::TaskManagerEntry(false),
    ] {
        assert_eq!(Action::decode(&action.encode()).unwrap(), action);
    }
    for (tag, mode) in [
        ("full", super::super::KernelDump::Full),
        ("stacks", super::super::KernelDump::Stacks),
    ] {
        assert_eq!(
            Action::decode(&format!("kernel-dump:{tag}:64")).unwrap(),
            Action::KernelDump(mode, KernelDumpOptions::default(), 64, None)
        );
        for bits in 0..16 {
            let action = Action::KernelDump(
                mode,
                KernelDumpOptions::from_bits(bits).unwrap(),
                64,
                Some(128),
            );
            assert_eq!(Action::decode(&action.encode()).unwrap(), action);
        }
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
        "dump:42:1:74657374",
        "dump-file:42,1:0",
        "kernel-dump:stacks:0",
        "kernel-dump:full:C:\\fake",
        "kernel-dump:arbitrary:64",
        "kernel-dump:full:0:1",
        "kernel-dump:stacks:64:16",
        "kernel-dump:stacks:64:-1",
        "kernel-dump:full:64:256",
        "kernel-dump:full:64:",
        "kernel-dump:full:64:1:extra",
        "dump-file:42,1:42:extra",
        "affinity:42:1:0:0",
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
