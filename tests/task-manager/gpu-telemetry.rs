use super::*;

#[test]
fn temperature_preserves_units_and_unknown_sensor_readings() {
    assert_eq!(decode_temperature(427), Some(42.7));
    assert_eq!(decode_temperature(0), None);
    assert_eq!(decode_temperature(u32::MAX), None);
}

#[test]
#[ignore = "read-only integration requires a hardware GPU and its display driver"]
fn live_gpu_telemetry() {
    let inventory = super::super::dxcore::Inventory::open().unwrap();
    let adapters = inventory
        .adapters()
        .filter(|a| a.is_hardware && a.kind == crate::model::DeviceKind::Gpu)
        .collect::<Vec<_>>();
    assert!(!adapters.is_empty());
    for info in adapters {
        let adapter = Adapter::open(info.luid.0, info.luid.1).unwrap();
        let level = feature_level(info.luid.0, info.luid.1);
        assert!(level.is_some());
        eprintln!(
            "{:?}: feature={level:?}, date={:?}, location={:?}, temperature={:?}",
            info.name,
            adapter.driver_date(0),
            adapter.location(),
            adapter.temperature(0)
        );
    }
}
