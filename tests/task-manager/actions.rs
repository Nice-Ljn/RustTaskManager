use super::*;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

#[test]
fn process_actions_validate_identity_and_restore_priority() {
    let mut child = Command::new("cmd.exe")
        .args(["/d", "/q", "/c", "set /p hold="])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .expect("start a test child");
    let pid = child.id();
    let handle = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }).unwrap();
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    assert_ne!(
        unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut start,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        },
        0
    );
    let id = ProcessId {
        pid,
        started: win::ticks(start),
    };
    let stale = ProcessId {
        started: id.started - 1,
        ..id
    };
    assert!(!debugger::registered(stale));
    assert_eq!(
        debugger::attach(stale).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );

    assert_eq!(
        end_task(ProcessId {
            started: id.started - 1,
            ..id
        })
        .unwrap_err()
        .kind(),
        io::ErrorKind::NotFound
    );
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(
        set_virtualization(
            ProcessId {
                started: id.started - 1,
                ..id
            },
            true
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::NotFound
    );
    // The native 64-bit cmd child is not eligible for legacy UAC virtualization.
    #[cfg(target_pointer_width = "64")]
    assert_eq!(
        set_virtualization(id, true).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    assert!(
        image_path(id)
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("cmd.exe")
    );

    let previous = unsafe { GetPriorityClass(handle.as_raw_handle()) };
    change_priority(id, BELOW_NORMAL_PRIORITY_CLASS).unwrap();
    assert_eq!(
        unsafe { GetPriorityClass(handle.as_raw_handle()) },
        BELOW_NORMAL_PRIORITY_CLASS
    );
    change_priority(id, previous).unwrap();
    assert_eq!(toggle_efficiency(id, None).unwrap(), Some(previous));
    assert_eq!(
        unsafe { GetPriorityClass(handle.as_raw_handle()) },
        IDLE_PRIORITY_CLASS
    );
    assert_eq!(toggle_efficiency(id, Some(previous)).unwrap(), None);
    assert_eq!(
        unsafe { GetPriorityClass(handle.as_raw_handle()) },
        previous
    );

    end_task(id).expect("end the test child");
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[test]
fn process_tree_skips_older_children_of_a_reused_parent_pid() {
    let process = |pid, started, parent_pid| Process {
        id: ProcessId { pid, started },
        parent_pid,
        ..Process::default()
    };
    let rows = [
        process(10, 50, 3),
        process(12, 20, 10),
        process(15, 60, 10),
        process(20, 80, 15),
    ];
    assert_eq!(
        process_tree(rows[0].id, &rows),
        [rows[0].id, rows[2].id, rows[3].id]
    );
}
