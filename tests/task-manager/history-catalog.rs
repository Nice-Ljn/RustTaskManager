use super::*;
use crate::panels::system_history::{CostBytes, Field};

#[test]
fn timeline_resolves_installed_package_names_only_for_recorded_apps() {
    let mut catalog = Catalog::default();
    catalog.register("family!app", "full", "Example");
    catalog.register("unused!app", "other", "Other");
    let mut rows = HashMap::new();
    catalog.map_recorded(&mut rows);
    assert!(rows.is_empty());
    rows.insert("family!app".into(), Usage::from_record("family!app", 2));
    catalog.map_recorded(&mut rows);
    assert_eq!(rows.len(), 1);
    assert_eq!(&*rows["full"].name, "Example");
}

#[test]
fn installed_names_arrive_with_unknown_usage_until_srum_returns() {
    let mut catalog = Catalog::default();
    let package = "Example.App_2.0.0.0_x64__8wekyb3d8bbwe";
    catalog.register("Example.App_8wekyb3d8bbwe!App", package, "Example");
    let pending = catalog.pending_entries();
    assert_eq!(pending.len(), 1);
    let app = &pending[0];
    assert_eq!(&*app.name, "Example");
    assert!(app.visible_without_desktop_processes() && app.local());
    assert!(!app.cpu_available);
    assert!(
        [
            app.network(),
            app.sent,
            app.received,
            app.metered,
            app.unmetered,
            app.tile_bytes
        ]
        .iter()
        .all(Option::is_none)
    );
    let mut rows = HashMap::new();
    catalog.apply(&mut rows);
    let final_entry =
        rows.remove(app.key.as_ref())
            .unwrap()
            .finish(app.key.to_string(), Some(3000), true);
    assert_eq!(app.name, final_entry.name);
    assert!(final_entry.cpu_available && final_entry.network() == Some(0));
}

#[test]
fn packaged_history_uses_installed_families_and_retains_uninstalled_usage_in_all_processes() {
    let current = "Example.App_2.0.0.0_x64__8wekyb3d8bbwe";
    let previous = "Example.App_1.0.0.0_x64__8wekyb3d8bbwe";
    let idle = "Example.Idle_1.0.0.0_x64__8wekyb3d8bbwe";
    let removed = "Example.Gone_1.0.0.0_x64__8wekyb3d8bbwe";
    let settings = "windows.immersivecontrolpanel_1.0.0.0_x64__cw5n1h2txyewy";
    let mut catalog = Catalog::default();
    catalog.register("Example.App_8wekyb3d8bbwe!Main", current, "Example");
    catalog.register(
        "Example.App_8wekyb3d8bbwe!Another",
        current,
        "Another application",
    );
    catalog.register("Example.Idle_8wekyb3d8bbwe!App", idle, "Idle");
    catalog.register(SETTINGS_APP, settings, "Settings");
    let mut rows = HashMap::new();
    for (kind, id) in [
        (2, previous),
        (2, current),
        (2, removed),
        (1, "User_Service_01"),
        (0, r"C:\Example\Example.exe"),
    ] {
        let mut usage = Usage::from_record(id, kind);
        usage
            .accumulate(
                1,
                &[Field {
                    id: 0,
                    kind: 1,
                    value: 3_000_000_000,
                    extra: 0,
                }],
                &mut [CostBytes::default(); 2],
            )
            .unwrap();
        rows.insert(id.to_lowercase(), usage);
    }
    catalog.apply(&mut rows);
    let get = |id: &str| id.to_lowercase();
    let entries: HashMap<_, _> = rows
        .into_iter()
        .map(|(key, u)| (key.clone(), u.finish(key, Some(3000), true)))
        .collect();
    assert_eq!(entries.len(), 6);
    assert!(!entries.contains_key(&get(previous)));
    let merged = &entries[&get(current)];
    assert_eq!((&*merged.name, merged.cpu), ("Example", 20_000_000));
    assert!(merged.visible_without_desktop_processes());
    assert!(!merged.local());
    let zero = &entries[&get(idle)];
    assert!(zero.visible_without_desktop_processes() && zero.local());
    assert_eq!(zero.cpu, 0);
    for id in [
        removed,
        settings,
        "User_Service_01",
        r"C:\Example\Example.exe",
    ] {
        assert!(
            !entries[&get(id)].visible_without_desktop_processes(),
            "{id}"
        );
    }
    assert_eq!(entries[&get(removed)].cpu, 10_000_000);
}

#[test]
fn edge_is_visible_with_cpu_or_network_and_hidden_after_usage_is_reset() {
    let mut usage = Usage::new("Microsoft Edge");
    usage.kind = SystemAppKind::Edge;
    let mut row = usage.finish("edge".into(), Some(3000), true);
    assert!(!row.visible_without_desktop_processes());
    row.cpu = 1;
    assert!(row.visible_without_desktop_processes());
    row.cpu = 0;
    row.system_network_total = Some(1);
    assert!(row.visible_without_desktop_processes());
    let mut rows = HashMap::new();
    crate::panels::system_history::retain_reset_rows(&mut rows, &[row]);
    let reset = rows
        .remove("edge")
        .unwrap()
        .finish("edge".into(), Some(3000), true);
    assert_eq!(reset.system_kind, Some(SystemAppKind::Edge));
    assert!(!reset.visible_without_desktop_processes());
}
