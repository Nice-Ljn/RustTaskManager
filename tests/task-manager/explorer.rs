use super::*;

#[test]
fn rejects_non_shell_without_stopping_any_process() {
    assert!(
        prepare(ProcessId {
            pid: std::process::id(),
            started: 1
        })
        .is_err()
    );
}

#[test]
#[ignore = "read-only validation requires an interactive Windows Explorer desktop"]
fn live_explorer_restart_preflight() {
    let pid = desktop_shell_pid();
    assert_ne!(pid, 0);
    let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }).unwrap();
    let mut times = [FILETIME::default(); 4];
    let [start, exit, kernel, user] = &mut times;
    assert_ne!(
        unsafe { GetProcessTimes(process.as_raw_handle(), start, exit, kernel, user) },
        0
    );
    let id = ProcessId {
        pid,
        started: win::ticks(*start),
    };
    assert!(
        prepare(ProcessId {
            started: id.started + 1,
            ..id
        })
        .is_err()
    );
    prepare(id).unwrap();
}
