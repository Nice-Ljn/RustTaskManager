use super::*;

#[test]
fn preferences_round_trip_every_page_and_rate() {
    for page in Page::ALL {
        for rate in Rate::ALL {
            let preferences = Preferences {
                start_page: page,
                rate,
                grouped: false,
                topmost: true,
                acrylic: false,
                all_history: true,
                local_history: true,
                minimize_on_use: true,
                hide_when_minimized: true,
                confirm_efficiency: true,
                full_account_name: true,
                history_all_processes: true,
                kernel_dump: KernelDumpOptions::from_bits(14).unwrap(),
                theme: Theme::Dark,
            };
            assert_eq!(Preferences::decode(&preferences.encode()), preferences);
        }
    }
    assert_eq!(
        Preferences::decode(&[0, 7, 3, 15, 2]),
        Preferences::default()
    );
    assert_eq!(
        Preferences::decode(&[1, 255, 255, 5, 255]),
        Preferences {
            full_account_name: true,
            history_all_processes: true,
            ..Preferences::default()
        }
    );
}

#[test]
fn legacy_preferences_keep_the_existing_scope_and_all_processes_visible() {
    let p = Preferences::decode(&[
        1,
        Page::Users as u8,
        Rate::Paused as u8,
        0xff,
        Theme::Dark as u8,
    ]);
    assert!(p.full_account_name && p.history_all_processes && p.all_history && p.local_history);
    assert_eq!(
        (p.start_page, p.rate, p.theme),
        (Page::Users, Rate::Paused, Theme::Dark)
    );
    assert_eq!(p.kernel_dump.bits(), 1);
    assert_eq!(Preferences::decode(&p.encode()), p);
    let fresh = Preferences::default();
    assert!(!fresh.full_account_name && !fresh.history_all_processes && !fresh.all_history);
    assert_eq!(fresh.kernel_dump.bits(), 1);
}

#[test]
fn all_display_and_dump_switches_round_trip_independently() {
    for display in 0..4 {
        for dump in 0..16 {
            let data = [2, 0, 1, 5, 1, display, dump];
            let p = Preferences::decode(&data);
            assert_eq!(p.full_account_name, display & 1 != 0);
            assert_eq!(p.history_all_processes, display & 2 != 0);
            assert_eq!(p.kernel_dump.bits(), dump);
            assert_eq!(p.encode(), data);
        }
    }
    for invalid in [&[][..], &[2, 0, 1, 5, 1][..], &[1, 0, 1, 5, 1, 3, 15][..]] {
        assert_eq!(Preferences::decode(invalid), Preferences::default());
    }
    let bad_dump = Preferences::decode(&[2, 0, 1, 5, 1, 2, 16]);
    assert!(bad_dump.history_all_processes);
    assert_eq!(bad_dump.kernel_dump, KernelDumpOptions::default());
}

#[test]
fn resetting_personal_preferences_removes_all_column_masks_and_history_cutoffs_only() {
    let path = format!(
        r"Software\RustTaskManager\Tests\PersonalReset-{}",
        std::process::id()
    );
    let writer = Key::create(HKEY_CURRENT_USER, &path).unwrap();
    let pages = [
        Page::Processes,
        Page::Details,
        Page::Startup,
        Page::Services,
        Page::Users,
        Page::History,
    ];
    for page in pages {
        writer
            .write(column_key(page), REG_QWORD, &73u64.to_le_bytes())
            .unwrap();
    }
    for name in [cutoff_key(false), cutoff_key(true)] {
        writer.write(name, REG_QWORD, &1u64.to_le_bytes()).unwrap();
    }
    let view_keys = [
        "Grid0V1",
        "Sort5V1",
        "ResourceUnitsV1",
        "WindowPlacementV1",
        "SummaryWindowPlacementV1",
        "SidebarGraphsV1",
        "SidebarSummaryV1",
    ];
    for name in view_keys {
        writer.write(name, REG_BINARY, &[1]).unwrap();
    }
    writer.write("Preferences", REG_BINARY, &[0; 5]).unwrap();
    writer
        .write("Unrelated", REG_DWORD, &17u32.to_le_bytes())
        .unwrap();
    reset_in(&writer).unwrap();
    reset_in(&writer).unwrap();
    let reader = Key::open(HKEY_CURRENT_USER, &path, KEY_QUERY_VALUE | KEY_WOW64_64KEY).unwrap();
    for name in pages
        .map(column_key)
        .into_iter()
        .chain([cutoff_key(false), cutoff_key(true), "Preferences"])
        .chain(view_keys)
    {
        assert_eq!(
            reader
                .read(name, RRF_RT_ANY, &mut [0; 8])
                .unwrap_err()
                .raw_os_error(),
            Some(2)
        );
    }
    let mut retained = [0; 4];
    reader
        .read("Unrelated", RRF_RT_REG_DWORD, &mut retained)
        .unwrap();
    assert_eq!(u32::from_le_bytes(retained), 17);
    drop((reader, writer));
    unsafe {
        RegDeleteKeyW(HKEY_CURRENT_USER, crate::win::wide(&path).as_ptr());
    }
}
