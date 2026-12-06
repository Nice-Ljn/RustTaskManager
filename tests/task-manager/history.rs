use super::*;

#[test]
fn history_persists_counts_and_clear_is_exclusive() {
    let folder = std::env::temp_dir().join(format!(
        "rust-task-manager-history-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut writer = History::with_folder(Some(folder.clone()));
    assert_eq!(writer.mode, Mode::Saved);
    writer.record(
        "c:\\app.exe".into(),
        &"app.exe".into(),
        true,
        30,
        Some(TransferCounters {
            bytes_in: 100,
            bytes_out: 25,
        }),
    );
    writer.record(
        "c:\\service.exe".into(),
        &"service.exe".into(),
        false,
        12,
        None,
    );
    writer.flush();

    let mut reader = History::with_folder(Some(folder.clone()));
    let mut summary = Summary::default();
    reader.clear();
    reader.summarize(&mut summary, false);
    assert_eq!(reader.mode, Mode::ReadOnly);
    assert!(!reader.can_collect());
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].cpu, 30);
    assert_eq!(summary.entries[0].network(), Some(125));
    reader.summarize(&mut summary, true);
    assert_eq!(summary.entries.len(), 2);

    drop(writer);
    assert!(reader.tick(Instant::now() + INTERVAL * 2));
    assert_eq!(reader.mode, Mode::Saved);
    reader.clear();
    drop(reader);
    let writer = History::with_folder(Some(folder.clone()));
    writer.summarize(&mut summary, true);
    assert!(summary.entries.is_empty());
    drop(writer);
    fs::remove_file(folder.join("app-history-v1.tsv")).unwrap();
    fs::remove_file(folder.join("history.lock")).unwrap();
    fs::remove_dir(folder).unwrap();
}

#[test]
fn history_limits_distinct_entries_and_keeps_updating_existing_ones() {
    let mut history = History::with_folder(None);
    for index in 0..MAX_ROWS + 10 {
        history.record(Arc::from(index.to_string()), &"test".into(), true, 2, None);
    }
    history.record("0".into(), &"test".into(), true, 3, None);
    let mut summary = Summary::default();
    history.summarize(&mut summary, true);
    assert_eq!(summary.entries.len(), MAX_ROWS);
    assert!(summary.full);
    assert_eq!(
        summary
            .entries
            .iter()
            .find(|row| *row.key == *"0")
            .unwrap()
            .cpu,
        5
    );
}
