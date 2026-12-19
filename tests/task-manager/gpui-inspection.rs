use super::*;

#[test]
fn checks_the_selected_process_before_reading_each_snapshot() {
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    assert_ne!(
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut start,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        },
        0
    );
    let id = ProcessId {
        pid: std::process::id(),
        started: win::ticks(start),
    };
    for tab in 4..=6 {
        assert!(
            read(
                ProcessId {
                    started: id.started + 1,
                    ..id
                },
                tab
            )
            .is_err()
        );
    }
    let tid = format!("TID {}", unsafe { GetCurrentThreadId() });
    assert!(
        read(id, 4)
            .unwrap()
            .iter()
            .any(|(name, value)| *name == tid && value.ends_with(" s"))
    );
    assert!(
        read(id, 5)
            .unwrap()
            .iter()
            .any(|(_, value)| value.to_ascii_lowercase().contains("ntdll.dll"))
    );
    let file = read(id, 6).unwrap();
    assert!(
        file.iter()
            .any(|(name, value)| name == "嵌入签名" && !value.is_empty())
    );
}

#[test]
fn skips_remote_or_relative_file_metadata() {
    for path in [r"\\server\share\app.exe", "relative.exe"] {
        assert_eq!(file_details(Path::new(path))[0].1, "仅支持本地磁盘");
    }
}
