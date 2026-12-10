use super::*;

fn thread(pid: u32, tid: u32) -> WAITCHAIN_NODE_INFO {
    let mut node = WAITCHAIN_NODE_INFO {
        ObjectType: WctThreadType,
        ..Default::default()
    };
    node.Anonymous.ThreadObject.ProcessId = pid;
    node.Anonymous.ThreadObject.ThreadId = tid;
    node
}

#[test]
fn wait_chain_only_links_known_blockers_and_discards_mismatched_source_threads() {
    let source = ProcessId {
        pid: 10,
        started: 100,
    };
    let blocker = ProcessId {
        pid: 20,
        started: 200,
    };
    let identities = HashMap::from([(blocker.pid, (blocker, Arc::from("blocked.exe")))]);
    let mut report = Report {
        source,
        rows: Vec::new(),
        status: String::new(),
    };
    let nodes = [
        thread(10, 11),
        WAITCHAIN_NODE_INFO::default(),
        thread(20, 21),
        thread(30, 31),
    ];
    assert!(!report.add_chain(12, &nodes, false, &identities));
    assert!(!report.add_chain(11, &[thread(40, 11)], false, &identities));
    assert!(report.add_chain(11, &nodes[..1], false, &identities));
    assert!(report.rows.is_empty());
    assert!(report.add_chain(11, &nodes, true, &identities));
    assert_eq!(report.rows.len(), 3);
    assert!(report.rows[0].label.contains("循环等待"));
    assert_eq!(report.rows[0].target, None);
    assert_eq!(report.rows[1].target, Some(blocker));
    assert!(report.rows[1].label.contains("blocked.exe"));
    assert_eq!(report.rows[2].target, None);
    assert!(report.rows[2].label.contains("PID 30"));
}
