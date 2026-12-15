use super::*;

#[test]
fn shell_mru_returns_successful_commands_in_recent_order_without_the_shell_suffix() {
    let path = wide(&format!(
        r"Software\RustTaskManager\Tests\RunHistory-{}",
        std::process::id()
    ));
    let list = List::open(path.as_ptr()).unwrap();
    for command in [
        r#"first "quoted argument""#,
        "second",
        r#"first "quoted argument""#,
    ] {
        list.insert(command);
    }
    drop(list);
    assert_eq!(
        read_existing(path.as_ptr()),
        [r#"first "quoted argument""#, "second"]
    );
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) };
}
