use super::AppWindows;

#[test]
fn focus_does_not_replace_a_live_representative_but_closing_it_does() {
    let mut windows = AppWindows::default();
    for (sequence, expected) in [
        (vec![11, 12], Some(11)),
        (vec![12, 11], Some(11)),
        (vec![12], Some(12)),
        (vec![], None),
        (vec![13, 12], Some(13)),
    ] {
        windows.begin();
        for window in sequence {
            windows.record(42, window);
        }
        assert_eq!(windows.current.get(&42).copied(), expected);
    }
}
