use super::*;
#[test]
fn package_artwork_uses_the_application_containing_the_startup_task() {
    let xml = r#"<Package><Applications><Application Id="First"><Extensions><Extension Category="windows.startupTask"><StartupTask TaskId="A"/></Extension></Extensions></Application><Application Id="Second"><Extensions><Extension Category="windows.startupTask"><StartupTask TaskId="B"/></Extension></Extensions></Application></Applications></Package>"#;
    assert_eq!(manifest_application(xml, "B"), Some("Second".into()));
    assert_eq!(manifest_application(xml, "A"), Some("First".into()));
    assert_eq!(manifest_application(xml, "Missing"), None);
}
#[test]
fn package_manifest_matches_task_and_inherits_application_executable() {
    let xml = r#"<Package xmlns:uap="urn:test"><Applications><Application Executable="app.exe"><Extensions><uap:Extension Category="windows.startupTask"><uap:StartupTask TaskId="Boot"/></uap:Extension><uap:Extension Category="windows.startupTask" Executable="helper.exe" Arguments="--start &amp; --quiet"><uap:StartupTask TaskId="Other"/></uap:Extension></Extensions></Application></Applications></Package>"#;
    assert_eq!(
        manifest_target(xml, "Boot"),
        Some(("app.exe".into(), "".into()))
    );
    assert_eq!(
        manifest_target(xml, "Other"),
        Some(("helper.exe".into(), "--start & --quiet".into()))
    );
    assert!(manifest_target(xml, "Absent").is_none());
    assert!(
        manifest_target(&xml.replace("windows.startupTask", "windows.other"), "Boot").is_none()
    );
}
#[test]
fn shortcut_target_and_arguments_round_trip_without_launching() {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    assert!(hr.is_ok());
    let _com = Com(true);
    let path = std::env::temp_dir().join(format!(
        "RustTaskManagerShortcut_{}.lnk",
        std::process::id()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(path.clone());
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
    unsafe {
        link.SetPath(PCWSTR(
            wide(r"C:\TaskManagerFixture\not-launched.exe").as_ptr(),
        ))
        .unwrap();
        link.SetArguments(PCWSTR(wide("--boot \"two words\"").as_ptr()))
            .unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(PCWSTR(wide(&path.to_string_lossy()).as_ptr()), true)
            .unwrap();
    }
    let target = shortcut(&path).unwrap();
    assert_eq!(
        target.path,
        PathBuf::from(r"C:\TaskManagerFixture\not-launched.exe")
    );
    assert_eq!(
        target.command,
        r#""C:\TaskManagerFixture\not-launched.exe" --boot "two words""#
    );
}
