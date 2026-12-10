use super::*;

#[test]
fn domain_accounts_use_the_requested_display_format() {
    assert_eq!(display("alex", "WORK", "PC", false), "alex");
    assert_eq!(display("alex", "WORK", "PC", true), r"WORK\alex");
    assert_eq!(display("alex", "", "PC", true), "alex");
}

#[test]
fn local_accounts_use_available_names_and_internet_principals() {
    assert_eq!(local_display("alex", None, None), "alex");
    assert_eq!(local_display("alex", Some(""), Some("")), "alex");
    assert_eq!(
        local_display("alex", None, Some("Alex Smith")),
        "Alex Smith (alex)"
    );
    assert_eq!(
        local_display("alex", Some("alex@example.test"), None),
        "alex@example.test"
    );
    assert_eq!(
        local_display("alex", Some("alex@example.test"), Some("Alex Smith")),
        "Alex Smith (alex@example.test)"
    );
}
