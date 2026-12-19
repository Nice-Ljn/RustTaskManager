use super::*;

const TTL: Duration = Duration::from_secs(60);

#[test]
fn on_demand_loaders_do_not_prefetch_and_discard_late_startup_results() {
    let data = PageData::on_demand(std::ptr::null_mut()).unwrap();
    assert!(data.history.slot.lock().unwrap().key.is_none());
    let revision = {
        let mut slot = data.startup.slot.lock().unwrap();
        assert!(slot.key.is_none());
        assert!(slot.request((), TTL));
        slot.revision
    };
    data.release_startup();
    let mut slot = data.startup.slot.lock().unwrap();
    assert!(!slot.publish(
        revision,
        StartupList {
            entries: Arc::from([]),
            firmware_post_ms: None
        },
        true
    ));
    assert!(slot.request((), TTL));
}

#[test]
fn history_preview_is_replaced_once_and_complete_rows_stay_during_refresh() {
    let mut slot = Slot::default();
    assert!(slot.request(false, TTL));
    let initial = slot.revision;
    assert!(!slot.request(false, TTL));
    assert!(slot.publish(initial, "installed names", false));
    assert_eq!(slot.value, Some("installed names"));
    assert!(slot.publish(initial, "complete usage", true));
    assert!(!slot.request(false, TTL));
    slot.invalidate(false);
    assert!(slot.request(false, TTL));
    assert!(!slot.publish(slot.revision, "installed names", false));
    assert_eq!(slot.value, Some("complete usage"));
    assert!(slot.publish(slot.revision, "new usage", true));
    assert_eq!(slot.value, Some("new usage"));
    assert!(!slot.publish(initial, "late result", true));
    // An expired cache behaves the same on the first visit after the interval.
    assert!(slot.request(false, Duration::ZERO));
    assert_eq!(slot.value, Some("new usage"));
}

#[test]
fn changing_scope_or_resetting_drops_rows_and_rejects_in_flight_results() {
    let mut slot = Slot::default();
    assert!(slot.request(false, TTL));
    let current_user = slot.revision;
    assert!(slot.publish(current_user, 4, false));
    assert!(slot.request(true, TTL));
    assert_eq!(slot.value, None);
    assert!(!slot.publish(current_user, 5, true));
    let all_users = slot.revision;
    assert!(slot.publish(all_users, 7, true));
    assert!(slot.request(true, Duration::ZERO));
    let before_reset = slot.revision;
    slot.invalidate(true);
    assert_eq!(slot.value, None);
    assert!(slot.request(true, TTL));
    assert!(!slot.publish(before_reset, 8, true));
    assert!(slot.publish(slot.revision, 0, true));
    assert_eq!(slot.value, Some(0));
    assert!(
        !slot.request(true, TTL),
        "a confirmed empty result is still fresh"
    );
}

#[test]
fn local_samples_match_scope_and_reset_and_system_queries_follow_preferences() {
    let window = std::ptr::null_mut();
    let (queried, requests) = mpsc::channel();
    let data = PageData {
        history: Loader::start(
            "test-history-scope",
            window,
            Page::History,
            TTL,
            move |all, _| {
                queried.send(all).unwrap();
                Arc::default()
            },
        )
        .unwrap(),
        startup: Loader::start("test-idle-startup", window, Page::Startup, TTL, |(), _| {
            StartupList {
                entries: Arc::from([]),
                firmware_post_ms: None,
            }
        })
        .unwrap(),
        session: None,
    };
    let prefs = Preferences {
        local_history: true,
        all_history: false,
        ..Default::default()
    };
    data.prepare_history(prefs);
    data.refresh(Page::History, prefs, false);
    assert!(data.history.slot.lock().unwrap().key.is_none());
    let local = Arc::default();
    let mut snapshot = Snapshot {
        local_history: Some(crate::sampler::LocalHistory {
            all: false,
            revision: 1,
            data: Arc::clone(&local),
        }),
        ..Default::default()
    };
    data.apply(Page::History, prefs, &mut snapshot, 1);
    assert!(matches!(&snapshot.panel, PanelData::History(h) if Arc::ptr_eq(h, &local)));
    data.apply(Page::History, prefs, &mut snapshot, 2);
    assert!(matches!(snapshot.panel, PanelData::None));
    let all = Preferences {
        all_history: true,
        ..prefs
    };
    data.apply(Page::History, all, &mut snapshot, 1);
    assert!(matches!(snapshot.panel, PanelData::None));
    data.prepare_history(Preferences {
        local_history: false,
        ..all
    });
    assert!(requests.recv_timeout(Duration::from_secs(4)).unwrap());
}

#[test]
fn a_slow_history_query_does_not_hold_up_the_startup_list() {
    let (started, reading) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let (done, ready) = mpsc::channel();
    let window = std::ptr::null_mut();
    let history = Loader::start(
        "test-history",
        window,
        Page::History,
        TTL,
        move |(), preview| {
            preview(1);
            started.send(()).unwrap();
            let _ = blocked.recv_timeout(Duration::from_secs(8));
            2
        },
    )
    .unwrap();
    let startup = Loader::start("test-startup", window, Page::Startup, TTL, move |(), _| {
        done.send(()).unwrap();
        3
    })
    .unwrap();
    assert_eq!(history.get(()), None);
    reading.recv_timeout(Duration::from_secs(4)).unwrap();
    assert_eq!(history.get(()), Some(1));
    assert_eq!(startup.get(()), None);
    ready.recv_timeout(Duration::from_secs(4)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while startup.get(()) != Some(3) {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    assert_eq!(history.get(()), Some(1));
    release.send(()).unwrap();
}
