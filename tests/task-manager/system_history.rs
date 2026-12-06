use super::*;
fn field(id: u32, kind: u32, value: u64) -> Field {
    Field {
        id,
        kind,
        value,
        extra: 0,
    }
}
fn row() -> Entry {
    Entry {
        key: "test".into(),
        name: "test".into(),
        cpu: 0,
        received: None,
        sent: None,
        metered: None,
        unmetered: None,
        cpu_available: false,
        local: true,
    }
}
#[test]
fn srum_fields_preserve_missing_values_and_convert_cycles() {
    let mut row = row();
    accumulate(
        &mut row,
        1,
        &[field(0, 1, 3_000_000_000), field(1, 1, 1_500_000_000)],
        Some(3000),
    )
    .unwrap();
    assert_eq!(row.cpu, 15_000_000);
    assert!(row.cpu_available);
    assert_eq!(row.network(), None);
    accumulate(
        &mut row,
        0,
        &[field(2, 0, 1), field(3, 1, 200), field(4, 1, 300)],
        None,
    )
    .unwrap();
    accumulate(
        &mut row,
        0,
        &[field(2, 0, 0), field(3, 1, 50), field(4, 1, 60)],
        None,
    )
    .unwrap();
    assert_eq!(
        (row.sent, row.received, row.metered, row.unmetered),
        (Some(250), Some(360), Some(500), Some(110))
    );
    assert!(
        accumulate(
            &mut row,
            1,
            &[field(0, 2, 123), field(1, 1, 10)],
            Some(3000)
        )
        .is_err()
    );
    assert!(accumulate(&mut row, 0, &[], None).is_err());
}
#[test]
fn srum_zero_frequency_is_unknown_and_totals_saturate() {
    let mut row = row();
    let cpu = [field(0, 1, u64::MAX), field(1, 1, 1)];
    accumulate(&mut row, 1, &cpu, Some(0)).unwrap();
    assert!(!row.cpu_available);
    accumulate(&mut row, 1, &cpu, Some(1)).unwrap();
    assert_eq!(row.cpu, u64::MAX);
    assert_eq!(size_of::<RecordSet>(), 16);
    assert_eq!(size_of::<Record>(), 64);
    assert_eq!(size_of::<Field>(), 24);
}
#[test]
#[ignore = "read-only Windows SRUM service integration; requires system history"]
fn live_system_history() {
    let data = query(false, Some(3000));
    assert_eq!(
        data.error, None,
        "SRUM service must be available for this integration test"
    );
    assert!(!data.entries.is_empty());
    eprintln!("SRUM current-user applications: {}", data.entries.len());
}
