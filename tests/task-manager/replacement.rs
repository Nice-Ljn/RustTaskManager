use super::*;

struct Fixture {
    path: String,
    key: Registration,
}
impl Fixture {
    fn new(name: &str) -> Self {
        let path = format!(
            r"Software\RustTaskManager\Tests\Replacement-{}-{name}",
            std::process::id()
        );
        let key = Registration::open(HKEY_CURRENT_USER, &path, true)
            .unwrap()
            .unwrap();
        Self { path, key }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert!(
            self.path
                .starts_with(r"Software\RustTaskManager\Tests\Replacement-")
        );
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.path).as_ptr()) };
    }
}

#[test]
fn default_is_off_and_owned_registration_round_trips_without_deleting_other_values() {
    let f = Fixture::new("round-trip");
    f.key.write("Unrelated", "keep").unwrap();
    assert_eq!(f.key.status().unwrap(), Status::Disabled);
    let command = command(Path::new(r"C:\Test Folder\Rust 工具\rust-task-manager.exe")).unwrap();
    f.key.change(true, &command).unwrap();
    assert_eq!(f.key.status().unwrap(), Status::Enabled);
    assert_eq!(f.key.text("Debugger").unwrap(), Some(command.clone()));
    f.key.change(true, &command).unwrap();
    f.key.change(false, &command).unwrap();
    assert_eq!(f.key.status().unwrap(), Status::Disabled);
    assert_eq!(f.key.text("Unrelated").unwrap().as_deref(), Some("keep"));
    assert_eq!(f.key.text(OWNER).unwrap(), None);
}

#[test]
fn another_replacement_is_not_overwritten_or_removed() {
    let f = Fixture::new("conflict");
    f.key.write("Debugger", r"C:\Other\manager.exe").unwrap();
    let command = command(Path::new(r"C:\Our\manager.exe")).unwrap();
    assert_eq!(f.key.status().unwrap(), Status::Conflict);
    assert!(f.key.change(true, &command).is_err());
    assert!(f.key.change(false, &command).is_err());
    assert_eq!(
        f.key.text("Debugger").unwrap().as_deref(),
        Some(r"C:\Other\manager.exe")
    );
    f.key.remove("Debugger").unwrap();
    f.key.change(true, &command).unwrap();
    f.key
        .write("Debugger", r"C:\Other\new-manager.exe")
        .unwrap();
    assert!(f.key.change(false, &command).is_err());
    assert_eq!(
        f.key.text("Debugger").unwrap().as_deref(),
        Some(r"C:\Other\new-manager.exe")
    );
}

#[test]
fn moved_program_can_remove_its_owned_entry_and_then_register_the_new_path() {
    let f = Fixture::new("move");
    let before = command(Path::new(r"C:\Old\manager.exe")).unwrap();
    let after = command(Path::new(r"D:\New\manager.exe")).unwrap();
    f.key.change(true, &before).unwrap();
    assert!(f.key.change(true, &after).is_err());
    f.key.change(false, &after).unwrap();
    f.key.change(true, &after).unwrap();
    assert_eq!(f.key.text("Debugger").unwrap(), Some(after));
}

#[test]
fn debugger_arguments_accept_only_the_system_task_manager_target() {
    let target = system_targets().into_iter().next().unwrap();
    assert!(
        entry_mode(&[
            ENTRY.into(),
            target.into_os_string(),
            "--privileged-action=not-forwarded".into()
        ])
        .unwrap()
    );
    assert!(!entry_mode(&["--page=7".into()]).unwrap());
    assert!(entry_mode(&[ENTRY.into(), "Taskmgr.exe".into(), "/1".into()]).unwrap());
    assert!(entry_mode(&[ENTRY.into(), "taskmgr".into()]).unwrap());
    assert!(entry_mode(&[ENTRY.into()]).is_err());
    assert!(entry_mode(&[ENTRY.into(), r"C:\Other\taskmgr.exe".into()]).is_err());
    assert!(entry_mode(&[ENTRY.into(), "cmd.exe".into()]).is_err());
    assert!(command(Path::new(r"C:\Replacement\Taskmgr.exe")).is_err());
    assert!(command(Path::new("relative.exe")).is_err());
}

#[test]
fn preexisting_filter_configuration_is_preserved() {
    let f = Fixture::new("filter");
    let value = 1u32;
    assert_eq!(
        unsafe {
            RegSetValueExW(
                f.key.0,
                wide("UseFilter").as_ptr(),
                0,
                REG_DWORD,
                (&value as *const u32).cast(),
                4,
            )
        },
        0
    );
    assert_eq!(f.key.status().unwrap(), Status::Conflict);
    assert!(
        f.key
            .change(true, &command(Path::new(r"C:\Our\manager.exe")).unwrap())
            .is_err()
    );
    assert_eq!(f.key.text("Debugger").unwrap(), None);
    assert!(f.key.filtered().unwrap());
}
