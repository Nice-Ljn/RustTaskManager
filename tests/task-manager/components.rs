use super::*;

fn entry(name: &str) -> PROCESSENTRY32W {
    let mut entry = PROCESSENTRY32W {
        th32ProcessID: 777,
        ..Default::default()
    };
    let name = wide(name);
    entry.szExeFile[..name.len()].copy_from_slice(&name);
    entry
}

#[test]
fn only_installed_core_images_qualify_as_system_hosts() {
    let c = Classifier::new();
    let system = c.system.as_ref().unwrap();
    let host = entry("svchost.exe");
    let genuine = system.join("svchost.exe");
    assert!(c.is_system_component(&host, Some(0), genuine.to_str()));
    assert!(c.is_system_component(&host, Some(1), genuine.to_str()));
    if let Some(system_x86) = &c.system_x86 {
        assert!(c.is_system_component(&host, Some(0), system_x86.join("svchost.exe").to_str()));
    }
    assert!(!c.is_system_component(&host, Some(0), Some(r"C:\Vendor\svchost.exe")));
    let unrelated = entry("vendor-service.exe");
    assert!(!c.is_system_component(&unrelated, Some(0), Some(r"C:\Vendor\vendor-service.exe")));
    assert!(!c.is_system_component(
        &unrelated,
        Some(0),
        system.join("vendor-service.exe").to_str()
    ));
}

#[test]
fn registry_pseudo_process_requires_kernel_parent() {
    let c = Classifier::new();
    let mut registry = entry("Registry");
    registry.th32ParentProcessID = 4;
    assert!(c.is_system_component(&registry, Some(0), None));
    registry.th32ParentProcessID = 30;
    assert!(!c.is_system_component(&registry, Some(0), Some(r"C:\Temp\Registry")));
}

#[test]
fn fallback_image_query_identifies_our_live_executable_without_a_handle() {
    let query = system_information_query().unwrap();
    let image = process_image(query, std::process::id()).unwrap();
    assert_eq!(
        image.file_name(),
        std::env::current_exe().unwrap().file_name()
    );
    assert!(process_image(query, u32::MAX).is_none());
}

#[test]
fn user_utilities_do_not_become_system_processes_merely_for_being_windows_files() {
    let c = Classifier::new();
    let path = c.system.as_ref().unwrap().join("notepad.exe");
    assert!(!c.is_system_component(&entry("notepad.exe"), Some(1), path.to_str()));
    let path = c.system.as_ref().unwrap().join("dwm.exe");
    assert!(c.is_system_component(&entry("dwm.exe"), Some(1), path.to_str()));
    assert!(!c.is_system_component(&entry("dwm.exe"), Some(1), Some(r"C:\Vendor\dwm.exe")));
}

#[test]
fn system_app_directory_checks_handle_case_and_require_a_component_boundary() {
    assert_eq!(
        under_directory(
            Path::new(r"C:\WINDOWS\SystemApps\Shell\host.exe"),
            Path::new(r"c:\windows\systemapps")
        ),
        Some(PathBuf::from(r"Shell\host.exe"))
    );
    assert!(
        under_directory(
            Path::new(r"C:\Windows\SystemAppsExtra\host.exe"),
            Path::new(r"C:\Windows\SystemApps")
        )
        .is_none()
    );
    assert!(
        under_directory(
            Path::new(r"C:\Windows\SystemApps\..\vendor.exe"),
            Path::new(r"C:\Windows\SystemApps")
        )
        .is_none()
    );
}

#[test]
#[ignore = "read-only integration with the current Windows process inventory"]
fn live_process_classification() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{
        Diagnostics::ToolHelp::*, RemoteDesktop::ProcessIdToSessionId,
    };
    let classifier = Classifier::new();
    let handle =
        crate::win::owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }).unwrap();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    assert_ne!(
        unsafe { Process32FirstW(handle.as_raw_handle(), &mut entry) },
        0
    );
    let mut core = 0;
    let mut external = Vec::new();
    loop {
        let mut session = 0;
        let session = (unsafe { ProcessIdToSessionId(entry.th32ProcessID, &mut session) } != 0)
            .then_some(session);
        let name = from_wide(&entry.szExeFile);
        let system = classifier.is_system_component(&entry, session, None);
        let image = classifier
            .query
            .and_then(|query| process_image(query, entry.th32ProcessID));
        if name.eq_ignore_ascii_case("svchost.exe")
            && image
                .as_deref()
                .and_then(Path::parent)
                .is_some_and(|actual| {
                    [
                        classifier.native.as_deref(),
                        classifier.native_x86.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|expected| {
                        actual
                            .as_os_str()
                            .eq_ignore_ascii_case(expected.as_os_str())
                    })
                })
        {
            assert!(
                system,
                "installed service host should remain in Windows processes"
            );
            core += 1;
        }
        if session == Some(0)
            && image.as_ref().is_some_and(|p| {
                p.components().any(|c| {
                    c.as_os_str().eq_ignore_ascii_case("Program Files")
                        || c.as_os_str().eq_ignore_ascii_case("Program Files (x86)")
                })
            })
        {
            assert!(!system, "external service was misclassified: {name}");
            external.push(name);
        }
        if unsafe { Process32NextW(handle.as_raw_handle(), &mut entry) } == 0 {
            break;
        }
    }
    assert!(core > 0);
    eprintln!(
        "Verified {core} Windows service hosts and {} external session-0 processes: {external:?}",
        external.len()
    );
}
