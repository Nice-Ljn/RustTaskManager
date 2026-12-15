use super::*;

#[test]
fn native_range_uses_reset_then_installation_within_thirty_days() {
    let install = 1_790_000_000;
    let installed = UNIX_EPOCH + u64::from(install) * SECOND;
    let now = installed + 2 * 86_400 * SECOND;
    let reset = now - SECOND / 2;
    assert_eq!(range_start(now, Some(reset), Some(install)), reset);
    assert_eq!(range_start(now, None, Some(install)), installed);
    assert_eq!(range_start(now, Some(0), Some(install)), installed);
    for candidate in [Some(now + 1), Some(now - MONTH - 1)] {
        assert_eq!(range_start(now, candidate, Some(install)), now - MONTH);
    }
    assert_eq!(range_start(now, None, None), now - MONTH);
    assert_eq!(range_start(0, None, None), 0);
}

#[test]
fn open_history_keeps_its_start_until_a_new_local_day_or_a_shared_reset() {
    let now = UNIX_EPOCH + 100 * DAY + 6 * 3600 * SECOND;
    let mut period = Period::default();
    let today = [2026, 11, 30];
    let start = period.update(now, None, None, today).since;
    assert_eq!(start, now - MONTH);
    assert_eq!(
        period.update(now + 300 * SECOND, None, None, today).since,
        start
    );
    let tomorrow = [2026, 12, 1];
    let retired = period.update(now + DAY, None, None, tomorrow).since;
    assert_eq!(retired, (start / DAY + 1) * DAY);
    let reset = now + DAY;
    let window = period.update(reset + SECOND, Some(reset), None, tomorrow);
    assert!(window.starts_at_reset);
    assert_eq!(window.since, reset);
    assert_eq!(
        period
            .update(reset + 5 * SECOND, None, None, tomorrow)
            .since,
        reset + 5 * SECOND - MONTH
    );
}

#[test]
fn reset_merges_only_the_native_timestamp_and_preserves_precision_and_contents() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    let start = 134_413_602_123_450_000u64;
    let previous = r#"{"Nested":{"AppHistoryLastResetTime":123},"Unknown":"\"}","Integer":18446744073709551615,"AppHistoryLastResetTime":1.319e17}"#;
    let input = format!("\u{feff}{previous}\r\n");
    fs::write(&path, &input).unwrap();
    assert_eq!(read_reset(&path).unwrap(), Some(131_900_000_000_000_000));
    reset_at(&path, start).unwrap();
    assert_eq!(read_reset(&path).unwrap(), Some(start));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        input.replace("1.319e17", &start.to_string())
    );
    let next = start + 10_000;
    reset_at(&path, next).unwrap();
    assert_eq!(read_reset(&path).unwrap(), Some(next));
}

#[test]
fn first_reset_creates_an_object_or_appends_to_existing_native_settings() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("TaskManager").join("settings.json");
    assert_eq!(read_reset(&path).unwrap(), None);
    reset_at(&path, 160).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        r#"{"AppHistoryLastResetTime":160}"#
    );
    for (input, expected) in [
        ("{  }\n", "{  \"AppHistoryLastResetTime\":320}\n"),
        (
            r#"{"Unrelated":{}}"#,
            r#"{"Unrelated":{},"AppHistoryLastResetTime":320}"#,
        ),
    ] {
        fs::write(&path, input).unwrap();
        reset_at(&path, 320).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    }
}

#[test]
fn invalid_or_concurrently_written_settings_are_preserved_and_reset_can_retry() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    for src in ["[1]", "{broken", ""] {
        fs::write(&path, src).unwrap();
        assert!(reset_at(&path, 160).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), src);
    }
    fs::write(&path, "{}").unwrap();
    let guard = File::options()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .unwrap();
    assert!(reset_at(&path, 160).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
    drop(guard);
    reset_at(&path, 160).unwrap();
    assert_eq!(read_reset(&path).unwrap(), Some(160));
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
#[ignore = "reads Taskmgr settings and verifies a reset on a disposable copy with the Windows JSON reader"]
fn live_system_history_reset_copy() {
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    use windows::{Data::Json::JsonObject, core::HSTRING};

    let folder = tempfile::tempdir().unwrap();
    let copy = folder.path().join("settings.json");
    let source = task_manager_settings().unwrap();
    if source.exists() {
        fs::copy(source, &copy).unwrap();
    }
    let reset = now() / 10_000 * 10_000;
    reset_at(&copy, reset).unwrap();
    let saved = fs::read_to_string(&copy).unwrap();
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
    let result = JsonObject::Parse(&HSTRING::from(saved.trim_start_matches('\u{feff}')))
        .and_then(|object| object.GetNamedNumber(&HSTRING::from(RESET_KEY)));
    unsafe { RoUninitialize() };
    let native = result.unwrap() as u64;
    assert_eq!(native, (reset as f64) as u64);
    assert_eq!(read_reset(&copy).unwrap(), Some(native));
}
