use super::{Page, ProcessId, needs_details};

#[test]
fn sidebar_tracks_only_current_members_and_rejects_reused_pids() {
    let parent = ProcessId { pid: 1, started: 2 };
    let child = ProcessId { pid: 3, started: 4 };
    let reused = ProcessId {
        started: 5,
        ..child
    };
    let group = [parent, child];
    assert!(needs_details(Page::Processes, &group, child));
    assert!(!needs_details(Page::Processes, &group, reused));
    assert!(!needs_details(Page::Processes, &[parent], child));
    assert!(!needs_details(Page::Processes, &[], parent));
    assert!(!needs_details(Page::History, &group, parent));
    assert!(needs_details(Page::Details, &[], child));
}
