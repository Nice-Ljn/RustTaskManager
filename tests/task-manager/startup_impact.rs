use super::*;
#[test]
fn indistinguishable_registrations_do_not_each_receive_the_same_measurement() {
    use crate::panels::startup::Source;
    let xml = format!(
        "<StartupInfo>{}</StartupInfo>",
        process(10, 0, "t", "", "app.exe --boot", 42)
    );
    let diagnostics = Diagnostics::from_xml(&xml).unwrap();
    let make = |source, key: &str, command: &str| Entry {
        source,
        key: key.into(),
        name: key.into(),
        publisher: None,
        command: command.into(),
        path: None,
        status: Status::Enabled,
        impact: None,
        impact_error: Some(5),
    };
    let mut entries = [
        make(Source::UserRun, "one", "app.exe --boot"),
        make(Source::MachineRun, "two", r#""APP.EXE" --boot"#),
    ];
    diagnostics.apply(&mut entries);
    assert!(
        entries
            .iter()
            .all(|e| e.impact.is_none() && e.impact_error.is_none())
    );
    entries[1].command = "app.exe --other".into();
    diagnostics.apply(&mut entries);
    assert_eq!(entries[0].impact.unwrap().cpu_us, 42);
    assert_eq!(entries[1].impact, None);
}

#[test]
fn impact_threshold_boundaries() {
    for (cpu_us, disk_bytes, title) in [
        (0, 0, "低"),
        (299999, 307199, "低"),
        (300000, 0, "中"),
        (0, 307200, "中"),
        (1000000, 3145728, "中"),
        (1000001, 0, "高"),
        (0, 3145729, "高"),
    ] {
        assert_eq!(Usage { cpu_us, disk_bytes }.title(), title);
    }
}
fn process(
    pid: u32,
    parent: u32,
    start: &str,
    parent_start: &str,
    command: &str,
    cpu: u64,
) -> String {
    format!(
        r#"<Process PID="{pid}"><StartTime>{start}</StartTime><ParentPID>{parent}</ParentPID><ParentStartTime>{parent_start}</ParentStartTime><CommandLine><![CDATA[{command}]]></CommandLine><CpuUsage Units="us">{cpu}</CpuUsage><DiskUsage Units="bytes">100</DiskUsage></Process>"#
    )
}
#[test]
fn impact_aggregates_children_without_reused_pids_or_double_counting() {
    let xml = format!(
        "<StartupInfo>{}{}{}{}</StartupInfo>",
        process(1, 0, "boot-1", "", "app.exe --boot", 200000),
        process(2, 1, "boot-2", "boot-1", "worker", 100000),
        process(3, 1, "boot-3", "old-instance", "other", 9000000),
        process(4, 2, "boot-4", "boot-2", "app.exe --boot", 10)
    );
    let records = parse(&xml).unwrap();
    assert_eq!(
        measure("APP.EXE --boot", &records),
        Some(Usage {
            cpu_us: 300010,
            disk_bytes: 300
        })
    );
    assert_eq!(measure("app.exe --other", &records), None);
    assert_eq!(measure("app.exe", &records), None);
}
#[test]
fn impact_rejects_bad_units_entities_and_incomplete_xml() {
    let valid = format!("<Root>{}</Root>", process(10, 0, "time", "", "app", 1));
    let error = parse(&valid.replace("Units=\"us\"", "Units=\"ticks\""))
        .err()
        .unwrap();
    assert!(error.to_string().contains("CpuUsage"));
    assert!(error.to_string().contains("ticks"));
    assert!(parse(&valid.replace("PID=\"10\"", "PID=\"bad\"")).is_err());
    assert!(parse("<!DOCTYPE test [<!ENTITY x SYSTEM 'file:///x'>]><Root/>").is_err());
    assert!(parse("<Root><Process PID=\"1\">").is_err());
    let escaped = valid.replace("<![CDATA[app]]>", "A&amp;B&#32;C");
    assert_eq!(parse(&escaped).unwrap()[0].command, "A&B C");
    let absent = valid.replace("<CpuUsage Units=\"us\">1</CpuUsage>", "");
    assert_eq!(measure("app", &parse(&absent).unwrap()), None);
}

#[test]
fn diagnostic_decoding_accepts_windows_unicode_encodings() {
    let xml = format!(
        "<?xml version=\"1.0\"?><StartupInfo>{}</StartupInfo>",
        process(10, 0, "time", "", "应用.exe", 3)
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
        assert_eq!(parse(&decoded).unwrap()[0].cpu, Some(3));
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
fn process_id_elements_and_known_cpu_units_are_supported() {
    let xml = format!(
        "<StartupInfo>{}</StartupInfo>",
        process(10, 0, "time", "", "app.exe", 3)
    )
    .replace("<Process PID=\"10\">", "<Process><PID>10</PID>");
    assert_eq!(parse(&xml).unwrap()[0].pid, 10);
    assert_eq!(
        parse(&xml.replace("Units=\"us\"", "Units=\"ms\"")).unwrap()[0].cpu,
        Some(3000)
    );
    assert_eq!(
        parse(&xml.replace("Units=\"us\"", "Units=\"s\"")).unwrap()[0].cpu,
        Some(3_000_000)
    );
    let overflow = xml
        .replace("Units=\"us\"", "Units=\"s\"")
        .replace(">3</CpuUsage>", &format!(">{}</CpuUsage>", u64::MAX));
    assert!(parse(&overflow).is_err());
}

#[test]
fn diagnostic_fields_keep_their_scope_and_errors_omit_commands() {
    let xml = format!(
        "<StartupInfo>{}</StartupInfo>",
        process(10, 0, "time", "", "private-token", 42)
    )
    .replace(
        "</Process>",
        "<Other><CpuUsage Units=\"ms\">999</CpuUsage></Other><FutureField/></Process>",
    );
    let records = parse(&xml).unwrap();
    assert_eq!(records[0].cpu, Some(42));
    assert_eq!(records[0].disk, Some(100));
    let message = parse(&xml.replace("Units=\"us\"", "Units=\"unknown\""))
        .err()
        .unwrap()
        .to_string();
    assert!(message.contains("CpuUsage") && message.contains("字节"));
    assert!(!message.contains("private-token"));
    assert!(parse("<Root/>").is_err());
}

#[test]
fn windows_idle_process_does_not_abort_startup_measurements() {
    let idle = process(0, 0, "time", "", "", 10);
    let app = process(42, 0, "later", "", "app.exe", 400000);
    let records = parse(&format!("<StartupInfo>{idle}{app}</StartupInfo>")).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].pid, 42);
    assert_eq!(measure("app.exe", &records).unwrap().title(), "中");
    let malformed = app.replace(" PID=\"42\"", "");
    assert!(parse(&format!("<StartupInfo>{malformed}</StartupInfo>")).is_err());
}

#[test]
fn command_identity_normalizes_quoting_but_preserves_argument_case() {
    assert_eq!(
        arguments(r#""C:\App.exe" --boot "two words""#),
        arguments(r#"c:\app.exe --boot "two words""#)
    );
    assert_ne!(arguments("app.exe --USER"), arguments("app.exe --user"));
    assert!(arguments("   ").is_none());
}

#[test]
fn command_identity_expands_environment_variables_only_for_the_executable() {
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
