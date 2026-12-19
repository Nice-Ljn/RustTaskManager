use super::*;

#[test]
fn timeline_excludes_its_end_and_assigns_boundary_records_only_once() {
    let edges = [100, 200, 400];
    for (seconds, expected) in [
        (99, None),
        (100, Some(0)),
        (199, Some(0)),
        (200, Some(1)),
        (399, Some(1)),
        (400, None),
    ] {
        let st = date((11_644_473_600 + seconds) * 10_000_000);
        assert_eq!(bucket_index(&st, &edges).unwrap(), expected);
    }
    assert!(bucket_index(&SYSTEMTIME::default(), &edges).is_err());
}

#[test]
fn timeline_rejects_invalid_dates_before_contacting_windows() {
    for edges in [&[][..], &[10], &[10, 10], &[20, 10], &[0, u64::MAX]] {
        assert_eq!(
            timeline(false, edges).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

fn field(id: u32, kind: u32, value: u64) -> Field {
    Field {
        id,
        kind,
        value,
        extra: 0,
    }
}
#[test]
fn cpu_combines_all_app_records_before_converting_to_100ns() {
    let mut usage = Usage::default();
    let mut hosts = [CostBytes::default(); 2];
    for _ in 0..3 {
        usage
            .accumulate(1, &[field(0, 1, 100), field(1, 1, 100)], &mut hosts)
            .unwrap();
    }
    let row = usage.finish("app".into(), Some(3000), false);
    assert_eq!(row.cpu, 2);
    assert!(row.cpu_available);
    assert_eq!(row.tile_bytes, None);
    let mut usage = Usage::default();
    usage
        .accumulate(
            1,
            &[field(0, 1, 3_000_000_000), field(1, 1, 1_500_000_000)],
            &mut hosts,
        )
        .unwrap();
    assert_eq!(usage.finish("app".into(), Some(3000), true).cpu, 15_000_000);
    assert!(
        !Usage::default()
            .finish("app".into(), Some(0), true)
            .cpu_available
    );
    assert!(
        Usage::default()
            .accumulate(1, &[field(0, 2, 123), field(1, 1, 10)], &mut hosts)
            .is_err()
    );
    assert_eq!(size_of::<RecordSet>(), 16);
    assert_eq!(size_of::<Record>(), 64);
    assert_eq!(size_of::<Field>(), 24);
}

#[test]
fn sparse_cpu_fields_and_overflow_follow_record_order() {
    let mut app = Usage::default();
    let mut hosts = [CostBytes::default(); 2];
    app.accumulate(1, &[field(1, 1, 200)], &mut hosts).unwrap();
    app.accumulate(1, &[field(1, 1, 100), field(0, 1, u64::MAX)], &mut hosts)
        .unwrap();
    assert_eq!(app.finish("app".into(), Some(3000), true).cpu, 1);
}

#[test]
fn recognized_notification_payloads_count_as_downloads_and_balance_the_measured_host() {
    let mut hosts = [CostBytes::default(); 2];
    let mut app = Usage::new("app");
    let mut other = Usage::default();
    for kind in [0, 1, 2, 3, 4, 0x80, 99] {
        other
            .accumulate(
                2,
                &[field(2, 0, 1), field(0, 0, kind), field(1, 0, 120)],
                &mut hosts,
            )
            .unwrap();
    }
    app.accumulate(
        0,
        &[field(2, 0, 0), field(3, 1, 50), field(4, 1, 60)],
        &mut hosts,
    )
    .unwrap();
    app.merge(other);
    let row = app.finish("app".into(), Some(3000), true);
    assert_eq!(
        (
            row.tile_bytes,
            row.sent,
            row.received,
            row.metered,
            row.unmetered
        ),
        (Some(480), Some(50), Some(540), Some(480), Some(110))
    );
    assert_eq!(row.network(), Some(590));
    assert_eq!(row.cpu, 0);
    let root = crate::win::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Windows).unwrap();
    let keys = [
        root.join("explorer.exe"),
        root.join(r"System32\svchost.exe"),
        root.join(r"Other\explorer.exe"),
    ];
    let mut records = HashMap::new();
    for path in &keys {
        let mut row = Usage::default();
        row.accumulate(
            0,
            &[field(2, 0, 1), field(3, 1, 10), field(4, 1, 600)],
            &mut hosts,
        )
        .unwrap();
        records.insert(path.to_string_lossy().to_lowercase(), row);
    }
    usage::deduct_notification_traffic(&mut records, hosts);
    for (path, expected) in keys.into_iter().zip([240, 480, 600]) {
        let key = path.to_string_lossy().to_lowercase();
        let row = records.remove(&key).unwrap().finish(key, None, true);
        assert_eq!(row.received, Some(expected));
        assert_eq!(row.metered, Some(expected + 10));
        assert_eq!(row.sent, Some(10));
    }
}

#[test]
fn notification_host_total_can_differ_from_the_sum_of_displayed_directions() {
    let mut hosts = [CostBytes::default(); 2];
    let mut consumer = Usage::default();
    consumer
        .accumulate(
            2,
            &[field(0, 0, 1), field(1, 0, 100), field(2, 0, 0)],
            &mut hosts,
        )
        .unwrap();
    let mut host = Usage::default();
    host.accumulate(
        0,
        &[field(3, 1, 200), field(4, 1, 30), field(2, 0, 0)],
        &mut hosts,
    )
    .unwrap();
    let key = crate::win::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Windows)
        .unwrap()
        .join("explorer.exe")
        .to_string_lossy()
        .to_lowercase();
    let mut rows = HashMap::from([(key.clone(), host)]);
    usage::deduct_notification_traffic(&mut rows, hosts);
    let result = rows.remove(&key).unwrap().finish(key, None, true);
    assert_eq!(
        (result.network(), result.received, result.sent),
        (Some(130), Some(0), Some(200))
    );
}

#[test]
fn unsupported_cpu_clock_and_notification_provider_do_not_fabricate_metrics() {
    let mut app = Usage::default();
    let mut hosts = [CostBytes::default(); 2];
    assert!(app.accumulate(0, &[], &mut hosts).is_err());
    assert!(
        app.accumulate(2, &[field(0, 0, 1), field(1, 1, 120)], &mut hosts)
            .is_err()
    );
    let unknown = app.finish("app".into(), None, false);
    assert!(!unknown.cpu_available);
    assert_eq!(unknown.tile_bytes, None);
}
#[test]
fn reset_keeps_known_apps_visible_with_new_measurements_only() {
    let mut before = Usage::new("Example");
    before.local = true;
    let fields = [field(0, 1, 3_000_000_000), field(1, 1, 0)];
    before
        .accumulate(1, &fields, &mut [CostBytes::default(); 2])
        .unwrap();
    let previous = [before.finish("app".into(), Some(3000), true)];
    let mut fresh = HashMap::new();
    retain_reset_rows(&mut fresh, &previous);
    let zero = fresh
        .remove("app")
        .unwrap()
        .finish("app".into(), Some(3000), true);
    assert_eq!(zero.cpu, 0);
    assert_eq!(zero.network(), Some(0));
    assert!(zero.local());
    let mut measured = Usage::new("Example");
    measured
        .accumulate(1, &fields, &mut [CostBytes::default(); 2])
        .unwrap();
    fresh.insert("app".into(), measured);
    retain_reset_rows(&mut fresh, &previous);
    assert_eq!(
        fresh
            .remove("app")
            .unwrap()
            .finish("app".into(), Some(3000), true)
            .cpu,
        10_000_000
    );
}

#[test]
#[ignore = "read-only Windows SRUM service integration; requires system history"]
fn live_system_history() {
    let mhz = usage::processor_mhz(None).expect("read Windows processor group MaxMhz");
    let data = query(
        false,
        Some(mhz),
        &[],
        &mut window::Period::default(),
        &|_| {},
    );
    assert_eq!(
        data.error, None,
        "SRUM service must be available for this integration test"
    );
    assert!(!data.entries.is_empty());
    assert!(data.entries.iter().any(|r| r.cpu_available && r.cpu > 0));
    eprintln!(
        "SRUM current-user applications: {}, processor MaxMhz: {mhz}, since: {}",
        data.entries.len(),
        data.since
    );
}
