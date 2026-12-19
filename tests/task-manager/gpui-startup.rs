use super::*;

#[test]
fn pending_changes_only_dim_requested_registrations_and_finish_in_order() {
    let mut state = State::default();
    let one = Entry::fixture("first", "shared.exe");
    let mut two = Entry::fixture("second", "shared.exe");
    two.name = one.name.clone();
    two.status = Status::Disabled;
    assert!(state.enqueue(one.clone(), false));
    assert!(!state.enqueue(one.clone(), false));
    assert_eq!(state.pending_ids(), vec![one.id()]);
    assert!(state.enqueue(two.clone(), true));
    assert_eq!(state.pending_ids(), vec![one.id(), two.id()]);
    state.pending.pop_front();
    assert_eq!(state.pending_ids(), vec![two.id()]);
}

#[test]
fn sorted_filtered_duplicate_names_still_toggle_the_real_registration() {
    let first = Entry::fixture("first", "shared.exe");
    let mut second = Entry::fixture("second", "shared.exe");
    second.name = first.name.clone();
    second.status = Status::Disabled;
    let controls = Controls {
        entries: vec![first, second.clone()].into(),
        ..Default::default()
    };
    let mut display = rows(&controls.entries);
    display.reverse();
    display.truncate(1);
    let selected = controls.entry(&display[0]).unwrap();
    assert!(selected.same_item(&second));
    let (fresh, message) = change_and_verify(
        selected,
        true,
        |entry, on| {
            assert_eq!(&*entry.key, "second");
            assert!(on);
            Ok(true)
        },
        || {
            second.status = Status::Enabled;
            vec![second].into()
        },
    );
    assert_eq!(fresh[0].status, Status::Enabled);
    assert!(message.ends_with(Status::Enabled.title()));
}

#[test]
fn cancelled_failed_and_unretained_changes_never_report_success() {
    let item = Entry::fixture("demo", "demo.exe");
    for (outcome, expected) in [
        (Ok(false), "已取消"),
        (Err(io::Error::from_raw_os_error(5)), "更改失败"),
        (Ok(true), "未保留"),
    ] {
        let (fresh, message) =
            change_and_verify(&item, false, |_, _| outcome, || vec![item.clone()].into());
        assert_eq!(fresh[0].status, Status::Enabled);
        assert!(message.contains(expected));
    }
    for status in [
        Status::DisabledByPolicy,
        Status::EnabledByPolicy,
        Status::Unknown,
    ] {
        assert!(editable(status).is_none());
    }
}
