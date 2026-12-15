use super::*;

fn entry(source: Source, cmd: &str) -> Entry {
    Entry {
        source,
        key: cmd.into(),
        name: cmd.into(),
        publisher: None,
        command: cmd.into(),
        path: None,
        status: Status::Enabled,
        disabled_at: None,
        package_state: None,
        package_runtime: None,
        impact: None,
        impact_error: Some(5),
        children: Arc::default(),
    }
}

fn process(
    pid: u32,
    parent: u32,
    start: u32,
    parent_start: u32,
    command: &str,
    cpu: u64,
) -> String {
    format!(
        r#"<Process PID="{pid}"><StartTime>2026/12/02:23:17:16.{start:07}</StartTime><ParentPID>{parent}</ParentPID><ParentStartTime>2026/12/02:23:17:16.{parent_start:07}</ParentStartTime><CommandLine><![CDATA[{command}]]></CommandLine><CpuUsage Units="us">{cpu}</CpuUsage><DiskUsage Units="bytes">100</DiskUsage></Process>"#
    )
}

fn diagnostic(records: &[String]) -> Diagnostics {
    Diagnostics::from_xml(&format!("<StartupData>{}</StartupData>", records.concat())).unwrap()
}

#[test]
fn impact_threshold_boundaries() {
    for (cpu_us, disk_bytes, title) in [
        (0, 0, "低"),
        (299_999, 306_184, "低"),
        (300_000, 0, "中"),
        (0, 306_185, "中"),
        (1_000_000, 3_145_728, "中"),
        (1_000_001, 0, "高"),
        (0, 3_145_729, "高"),
    ] {
        assert_eq!(Usage { cpu_us, disk_bytes }.title(), title);
    }
}

#[test]
fn newest_readable_rotation_slot_wins_even_before_this_logon_and_first_wins_ties() {
    use std::time::{Duration, UNIX_EPOCH};
    let directory = tempfile::tempdir().unwrap();
    let sid = "S-1-5-21-9876";
    let write = |s: &str, slot, time| {
        let path = directory.path().join(format!("{s}_StartupInfo{slot}.xml"));
        std::fs::write(&path, format!("slot-{slot}")).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(time))
            .unwrap();
        path
    };
    assert_eq!(
        read_latest(directory.path(), sid).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    write(sid, 1, 10);
    let newest = write(sid, 2, 60);
    write(sid, 5, 60);
    write(sid, 6, 90);
    write("S-1-5-21-1", 4, 100);
    assert_eq!(read_latest(directory.path(), sid).unwrap(), "slot-2");
    use std::os::windows::fs::OpenOptionsExt;
    let _busy = File::options()
        .read(true)
        .share_mode(0)
        .open(&newest)
        .unwrap();
    assert_eq!(read_latest(directory.path(), sid).unwrap(), "slot-5");
}

#[test]
fn missing_and_empty_startup_files_leave_the_inventory_unmeasured() {
    let mut entries = [
        entry(Source::UserRun, "enabled"),
        entry(Source::UserRun, "disabled"),
    ];
    entries[1].status = Status::Disabled;
    for xml in [
        None,
        Some("<StartupData/>"),
        Some("<StartupData><Process PID=\"0\"/></StartupData>"),
    ] {
        let data = Diagnostics::from_file(xml).unwrap();
        assert_eq!(data.counts(), (0, 0));
        assert!(!data.usable());
        data.apply(&mut entries);
        assert!(
            entries
                .iter()
                .all(|e| e.impact.is_none() && e.impact_error.is_none())
        );
        assert_eq!(entries[0].impact_level(), None);
        assert_eq!(entries[1].impact_level(), Some(0));
    }
    assert!(Diagnostics::from_file(Some("")).is_err());
    assert!(Diagnostics::from_file(Some("<Root/>")).is_err());
}

#[test]
fn empty_command_cdata_invalidates_the_whole_sample_even_on_the_idle_process() {
    let idle = process(0, 0, 1, 1, "", 16_420);
    let app = process(42, 0, 2, 0, "app.exe", 400_000);
    let mut entries = [
        entry(Source::UserRun, "app.exe"),
        entry(Source::UserRun, "off.exe"),
    ];
    entries[1].status = Status::Disabled;
    for records in [[idle.clone(), app.clone()], [app.clone(), idle.clone()]] {
        let data = diagnostic(&records);
        assert_eq!(data.counts(), (1, 1));
        assert!(!data.usable());
        data.apply(&mut entries);
        assert!(
            entries
                .iter()
                .all(|e| e.impact.is_none() && e.impact_error.is_none())
        );
        assert_eq!(entries[0].impact_level(), None);
        assert_eq!(entries[1].impact_level(), Some(0));
    }
    // No text node is emitted for a self-closing field. PID 0 alone does not invalidate anything.
    let data = diagnostic(&[idle.replace("<![CDATA[]]>", ""), app]);
    assert!(data.usable());
    data.apply(&mut entries);
    assert_eq!(entries[0].impact.unwrap().cpu_us, 400_000);
    assert_eq!(entries[0].impact_level(), Some(2));
}

#[test]
fn first_unclaimed_matching_tree_is_charged_in_windows_registration_order() {
    let data = diagnostic(&[
        process(1, 0, 1, 0, "app.exe --Boot", 200_000),
        process(2, 1, 2, 1, "worker.exe", 100_000),
        process(3, 1, 3, 9, "wrong-parent.exe", 9_000_000),
        process(4, 2, 4, 2, "app.exe --BOOT", 10),
        process(5, 0, 5, 0, "app.exe --boot", 8),
    ]);
    let mut entries = [
        entry(Source::UserRun, "app.exe --boot"),
        entry(Source::MachineRun, "worker.exe"),
        entry(Source::CommonFolder, "app.exe --boot"),
        entry(Source::UserFolder, "\"APP.EXE\" --boot"),
        entry(Source::UserRun, "app.exe --different"),
    ];
    data.apply(&mut entries);
    assert_eq!(
        entries[3].impact,
        Some(Usage {
            cpu_us: 300_010,
            disk_bytes: 300
        })
    );
    assert_eq!(entries[2].impact.unwrap().cpu_us, 8);
    let children = &entries[3].children;
    assert_eq!(
        children.iter().map(|row| row.id.pid).collect::<Vec<_>>(),
        [1, 2, 4]
    );
    assert_eq!(children[1].usage.cpu_us, 100_000);
    assert_eq!(&*children[1].image.name, "worker.exe");
    assert!(entries[2].children.is_empty());
    assert!(
        entries[0].impact.is_none() && entries[1].impact.is_none() && entries[4].impact.is_none()
    );
    assert!(entries.iter().all(|e| e.impact_error.is_none()));
    data.apply(&mut entries[..2]);
    assert_eq!(entries[1].impact.unwrap().cpu_us, 100_010);
    assert_eq!(entries[0].impact.unwrap().cpu_us, 200_000);
}

#[test]
fn zero_measurement_is_distinct_from_a_placeholder_and_survives_disabling_after_boot() {
    let data = diagnostic(&[
        process(42, 0, 1, 0, "app.exe", 0).replace(">100</DiskUsage>", ">0</DiskUsage>")
    ]);
    let mut entries = [
        entry(Source::MachineRun, "app.exe"),
        entry(Source::UserRun, "absent.exe"),
    ];
    entries[0].status = Status::Disabled;
    data.apply(&mut entries);
    assert_eq!(entries[0].impact, Some(Usage::default()));
    assert_eq!(entries[0].impact_level(), Some(1));
    assert_eq!(entries[1].impact_level(), None);
}

#[test]
fn packaged_impact_uses_the_runtime_command_verbatim() {
    use crate::panels::startup::runtime::Properties;
    let data = diagnostic(&[process(1, 0, 1, 0, "app.exe", 55)]);
    let mut entries = [entry(Source::Package, "app.exe")];
    entries[0].package_runtime = Some(Properties {
        state: 2,
        executable: "app.exe".into(),
    });
    data.apply(&mut entries);
    assert!(entries[0].impact.is_none());
    entries[0].package_runtime.as_mut().unwrap().executable = "\"app.exe\"".into();
    data.apply(&mut entries);
    assert_eq!(entries[0].impact.unwrap().cpu_us, 55);
}

#[test]
fn impact_commands_preserve_parameter_text_and_enforce_the_native_utf16_limit() {
    assert_eq!(
        Command::parse("app.exe --USER"),
        Command::parse("\"APP.EXE\" --user")
    );
    assert_ne!(
        Command::parse("app.exe --a b"),
        Command::parse("app.exe --a  b")
    );
    assert_ne!(
        Command::parse("app.exe value"),
        Command::parse("app.exe \"value\"")
    );
    assert_eq!(
        Command::parse("%SystemRoot%\\System32\\notepad.exe"),
        Command::parse(&format!(
            "{}\\System32\\notepad.exe",
            std::env::var("SystemRoot").unwrap()
        ))
    );
    assert!(Command::parse(&format!("app.exe {}", "x".repeat(1013))).is_some());
    assert!(Command::parse(&format!("app.exe {}", "x".repeat(1014))).is_none());
    let data = diagnostic(&[process(
        1,
        0,
        1,
        0,
        &format!("app.exe {}", "🔧".repeat(507)),
        10,
    )]);
    assert!(!data.usable());
}

#[test]
fn diagnostic_fields_keep_scope_units_and_private_commands_out_of_errors() {
    let valid = format!("<Root>{}</Root>", process(10, 0, 1, 0, "private-value", 42)).replace(
        "</Process>",
        "<Other><CpuUsage Units=\"us\">999</CpuUsage></Other></Process>",
    );
    let data = xml::parse(&valid).unwrap();
    assert_eq!(data.records[0].cpu, Some(42));
    assert_eq!(data.records[0].disk, Some(100));
    let unsupported = xml::parse(&valid.replace("Units=\"us\"", "Units=\"ms\"")).unwrap();
    assert_eq!(unsupported.counts(), (1, 0));
    assert_eq!(unsupported.records[0].cpu, None);
    let message = xml::parse(&valid.replace(">42</CpuUsage>", ">invalid</CpuUsage>"))
        .err()
        .unwrap()
        .to_string();
    assert!(
        message.contains("CpuUsage")
            && message.contains("字节")
            && !message.contains("private-value")
    );
    assert!(xml::parse(&valid.replace("PID=\"10\"", "PID=\"bad\"")).is_err());
    assert!(xml::parse("<!DOCTYPE test [<!ENTITY x SYSTEM 'file:///x'>]><Root/>").is_err());
    assert!(xml::parse("<Root><Process PID=\"1\">").is_err());
    assert!(xml::parse("<Root/>").is_err());
    let escaped = valid.replace("<![CDATA[private-value]]>", "A&amp;B&#32;C");
    assert_eq!(
        xml::parse(&escaped).unwrap().records[0].command,
        Command::parse("A&B C")
    );
    let bad_date = valid.replace("2026/12/02", "2026/02/31");
    assert!(!xml::parse(&bad_date).unwrap().usable());
}

#[test]
fn displayed_diagnostics_reuse_the_sampler_list_not_the_registration_name() {
    let xml = format!(
        "<Root>{}</Root>",
        process(8, 0, 1, 0, "app.exe --boot", 450)
    );
    let mut display = DisplayDiagnostics::new(Diagnostics::from_xml(&xml).unwrap());
    let entry = Entry {
        source: crate::panels::startup::Source::UserRun,
        key: "name".into(),
        name: "name".into(),
        publisher: None,
        command: "app.exe --boot".into(),
        path: None,
        status: Status::Enabled,
        disabled_at: None,
        package_state: None,
        package_runtime: None,
        impact: None,
        impact_error: Some(5),
        children: Arc::default(),
    };
    let raw: Arc<[Entry]> = Arc::from([entry]);
    let mut first = raw.clone();
    display.apply(&mut first);
    assert_eq!(first[0].impact.unwrap().cpu_us, 450);
    assert_eq!(raw[0].impact_error, Some(5));
    let mut repeat = raw.clone();
    display.apply(&mut repeat);
    assert!(Arc::ptr_eq(&first, &repeat));
    let mut next = raw.clone();
    Arc::make_mut(&mut next)[0].command = "app.exe --other".into();
    display.apply(&mut next);
    assert!(next[0].impact.is_none() && next[0].impact_error.is_none());
    assert!(!Arc::ptr_eq(&next, &repeat));
    display.leave_page();
    assert_eq!(Arc::strong_count(&next), 1);
    let mut back = raw.clone();
    display.apply(&mut back);
    assert_eq!(back[0].impact, first[0].impact);
    assert!(!Arc::ptr_eq(&back, &first));
}

#[test]
fn diagnostic_decoding_accepts_windows_unicode_encodings() {
    let xml = format!(
        "<?xml version=\"1.0\"?><StartupInfo>{}</StartupInfo>",
        process(10, 0, 1, 0, "应用.exe", 3)
    );
    let mut encodings = vec![xml.as_bytes().to_vec()];
    encodings.push([&[0xef, 0xbb, 0xbf][..], xml.as_bytes()].concat());
    for little in [true, false] {
        let bytes: Vec<_> = xml
            .encode_utf16()
            .flat_map(|word| {
                if little {
                    word.to_le_bytes()
                } else {
                    word.to_be_bytes()
                }
            })
            .collect();
        encodings.push(bytes.clone());
        let marker = if little { [0xff, 0xfe] } else { [0xfe, 0xff] };
        encodings.push([&marker[..], &bytes].concat());
    }
    for bytes in encodings {
        let decoded = xml::decode(&bytes).unwrap();
        assert_eq!(decoded, xml);
        assert_eq!(xml::parse(&decoded).unwrap().records[0].cpu, Some(3));
    }
    assert!(
        xml::decode(&[0xff, 0xfe, 0])
            .unwrap_err()
            .to_string()
            .contains("UTF-16")
    );
    assert!(xml::decode(&[0xff]).is_err());
    assert!(xml::decode(&[]).is_err());
}

#[test]
fn running_status_normalizes_quoting_but_preserves_argument_case() {
    assert_eq!(
        arguments(r#""C:\App.exe" --boot "two words""#),
        arguments(r#"c:\app.exe --boot "two words""#)
    );
    assert_ne!(arguments("app.exe --USER"), arguments("app.exe --user"));
    assert!(arguments("   ").is_none());
}

#[test]
fn running_status_expands_environment_in_executable_and_arguments() {
    let root = std::env::var("SystemRoot").unwrap();
    let expanded = format!("{root}/System32/notepad.exe --User");
    assert_eq!(
        arguments("%SystemRoot%/System32/notepad.exe --User"),
        arguments(&expanded)
    );
    assert_ne!(
        arguments("%SystemRoot%/System32/notepad.exe --User"),
        arguments("%SystemRoot%/System32/notepad.exe --user")
    );
    let temp = std::env::var("TEMP").unwrap();
    assert_eq!(
        arguments("app.exe %TEMP%/startup --User"),
        arguments(&format!("app.exe {temp}/startup --User"))
    );
}
