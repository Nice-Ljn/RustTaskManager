use super::*;

#[test]
fn service_host_group_uses_windows_argument_quoting() {
    assert_eq!(
        host_group(r#""C:\Windows\System32\svchost.exe" -k "LocalServiceNetworkRestricted" -p"#)
            .as_deref(),
        Some("LocalServiceNetworkRestricted")
    );
    assert_eq!(
        host_group("svchost.exe -K netsvcs").as_deref(),
        Some("netsvcs")
    );
    assert!(host_group("svchost.exe -k").is_none());
    assert!(host_group("other.exe -k unrelated").is_none());
}

#[test]
fn service_host_labels_follow_active_services_and_reject_reused_pids() {
    let service = |s: &str| HostedService {
        name: s.into(),
        display: s.into(),
        can_stop: false,
    };
    let names = HostNames {
        entries: HashMap::from([
            (10, Arc::from([service("Local Service")])),
            (20, Arc::from([service("A"), service("B")])),
        ]),
        captured: 100,
        ..Default::default()
    };
    let id = crate::model::ProcessId {
        pid: 10,
        started: 99,
    };
    assert_eq!(
        names.label(id, None).as_deref(),
        Some("服务主机: Local Service")
    );
    assert!(
        names
            .label(crate::model::ProcessId { started: 101, ..id }, None)
            .is_none()
    );
    assert_eq!(
        names
            .label(
                crate::model::ProcessId { pid: 20, ..id },
                Some("svchost.exe -k netsvcs")
            )
            .as_deref(),
        Some("服务主机: netsvcs (2)")
    );
}
