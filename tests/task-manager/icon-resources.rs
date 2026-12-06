use super::*;

#[test]
fn historical_package_versions_resolve_to_the_same_family() {
    let family = "Example.Future_8wekyb3d8bbwe";
    for version in ["1.0.0.0", "2.3.4.5"] {
        assert_eq!(
            package_family(&format!("Example.Future_{version}_x64__8wekyb3d8bbwe")).as_deref(),
            Some(family)
        );
    }
    assert!(package_family("not a package").is_none());
}

#[test]
fn icon_locations_keep_commas_in_filenames_and_signed_resource_ids() {
    let path = r"C:\Example, Inc\icon,blue.ico";
    assert_eq!(resource_location(path), (path, 0));
    assert_eq!(resource_location(&format!("@\"{path}\",-12")), (path, -12));
}

#[test]
fn windows_services_artwork_loads_without_application_fallback() {
    assert!(load_source(&Source::Service, 144).is_some());
}

#[test]
#[ignore = "read-only integration with installed packages and recent Windows SRUM records"]
fn live_system_history_logos() {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.unwrap();
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let mut history = crate::panels::history::Summary::default();
    crate::panels::system_history::Cache::default().summarize(&mut history, false, None);
    assert_eq!(history.error, None);
    let mut packages = 0;
    let mut files = 0;
    for row in history.entries {
        let packaged = package_family(&row.key).is_some();
        if !packaged && (files > 0 || shell_identity(&row.key).is_none()) {
            continue;
        }
        if load_source(&Source::Identity(row.key), 144).is_some() {
            if packaged {
                packages += 1;
            } else {
                files += 1;
            }
        }
    }
    eprintln!(
        "Decoded logos for {packages} package history records; file icon found: {}",
        files > 0
    );
    assert!(packages > 0 && files > 0);
}

#[test]
fn shortcut_artwork_uses_explicit_icon_even_when_target_is_missing() {
    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };
    unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    let path =
        std::env::temp_dir().join(format!("task-manager-artwork-{}.lnk", std::process::id()));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            unsafe { CoUninitialize() };
        }
    }
    let _cleanup = Cleanup(path.clone());
    let exe = std::env::current_exe().unwrap();
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
    unsafe {
        link.SetPath(PCWSTR(wide(r"C:\MissingTarget\never-run.exe").as_ptr()))
            .unwrap();
        link.SetIconLocation(PCWSTR(wide(&exe.to_string_lossy()).as_ptr()), 0)
            .unwrap();
        let file: IPersistFile = link.cast().unwrap();
        file.Save(PCWSTR(wide(&path.to_string_lossy()).as_ptr()), true)
            .unwrap();
    }
    assert!(file_icon(&path.to_string_lossy(), 24).is_some());
    assert!(file_icon(r"C:\MissingTarget\never-run.exe", 24).is_none());
}

#[test]
fn history_identity_distinguishes_packages_and_files() {
    assert_eq!(
        shell_identity("FutureVendor.Product_hash!App"),
        Some("shell:AppsFolder\\FutureVendor.Product_hash!App".into())
    );
    assert_eq!(
        shell_identity(r"C:\Program Files\New Vendor\tool.exe"),
        Some(r"C:\Program Files\New Vendor\tool.exe".into())
    );
    assert_eq!(
        shell_identity(r"\??\C:\new.exe"),
        Some(r"C:\new.exe".into())
    );
    assert_eq!(
        strip_device(
            r"\Device\HarddiskVolume17\new.exe",
            r"\device\harddiskvolume17"
        ),
        Some(r"\new.exe")
    );
    assert!(
        strip_device(
            r"\Device\HarddiskVolume170\new.exe",
            r"\Device\HarddiskVolume17"
        )
        .is_none()
    );
    assert!(shell_identity("unknown.exe").is_none());
    assert!(shell_identity("bad\nidentity").is_none());
}

#[test]
fn late_installed_application_replaces_cached_missing_icon() {
    let folder = std::env::temp_dir().join(format!("task-manager-icons-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("previously-unknown-application.exe");
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(folder);
    let source = Source::File(path.to_string_lossy().as_ref().into());
    let key = ResourceKey {
        source: source.clone(),
        dpi: 144,
    };
    let mut cache = Resources::default();
    let request = |cache: &mut Resources| {
        cache.get(source.clone(), 144, null_mut());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cache.pending.is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
            cache.drain();
        }
        assert!(cache.pending.is_empty());
    };
    request(&mut cache);
    assert!(cache.entries[&key].icon.is_none());
    std::fs::copy(std::env::current_exe().unwrap(), &path).unwrap();
    cache.entries.get_mut(&key).unwrap().read = Instant::now() - REFRESH;
    request(&mut cache);
    assert!(
        cache.entries[&key].icon.is_some(),
        "a new file is discovered after a cached miss expires"
    );
    cache.stop();
}
