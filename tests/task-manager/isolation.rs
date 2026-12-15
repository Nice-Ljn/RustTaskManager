use super::*;

#[test]
fn isolation_uses_silo_then_container_and_only_checks_capability_for_containers() {
    assert_eq!(classify(true, true, || unreachable!()), Isolation::Silo);
    assert_eq!(classify(false, false, || unreachable!()).label(), "");
    assert_eq!(classify(false, true, || false), Isolation::AppContainer);
    assert_eq!(
        classify(false, true, || true),
        Isolation::AgenticAppContainer
    );
    assert_eq!(
        Isolation::AgenticAppContainer.label(),
        Isolation::AppContainer.label()
    );
}

#[test]
fn reads_windows_isolation_flags_for_this_desktop_process() {
    assert_eq!(
        read(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() }),
        Some(Isolation::None)
    );
    assert_eq!(read(null_mut()), None);
    assert!(agentic_sid().is_some());
}
