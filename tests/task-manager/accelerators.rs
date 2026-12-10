use super::*;
use std::ptr::null_mut;

fn adapter(kind: DeviceKind, luid: u32, physical_count: u32, is_hardware: bool) -> AdapterInfo {
    AdapterInfo {
        luid: (0, luid),
        kind,
        is_hardware,
        physical_count,
        name: Some("Adapter model".into()),
        details: Arc::new(AcceleratorInfo::default()),
    }
}

#[test]
fn engine_counter_identifies_the_physical_adapter_and_engine() {
    let name = "pid_10512_luid_0x00000002_0x00014AC2_phys_1_eng_3_engtype_VideoDecode";
    assert_eq!(
        engine_instance(name),
        Some((10512, (2, 0x14ac2, 1), 3, "VideoDecode"))
    );
    assert!(engine_instance("pid_10512_luid_0_phys_1_eng_3").is_none());
}

#[test]
fn process_gpu_memory_sums_adapters_without_including_npu_or_unknown_devices() {
    let mut accelerators = Accelerators::new(null_mut(), [null_mut(); 2], [null_mut(); 2]);
    accelerators.set_inventory(
        vec![
            adapter(DeviceKind::Gpu, 5, 2, true),
            adapter(DeviceKind::Npu, 9, 1, true),
        ],
        MAX_DEVICES,
    );
    let mut samples = Samples::default();
    for (instance, bytes) in [
        ("pid_42_luid_0x0_0x5_phys_0", 1024.0),
        ("pid_42_luid_0x0_0x5_phys_1", 2048.0),
        ("pid_42_luid_0x0_0x9_phys_0", 8192.0),
        ("pid_42_luid_0x0_0x99_phys_0", 8192.0),
        ("pid_bad_luid_0x0_0x5_phys_0", 8192.0),
    ] {
        accelerators.process_memory_sample(&mut samples, 0, instance, bytes);
    }
    assert_eq!(samples.gpu_memory[0], HashMap::from([(42, 3072)]));
    assert!(samples.gpu_memory[1].is_empty());
    assert_eq!(samples.npu_memory[0], HashMap::from([(42, 8192)]));
    assert!(samples.npu_memory[1].is_empty());
    accelerators.process_memory_sample(&mut samples, 1, "pid_42_luid_0x0_0x5_phys_0", 0.0);
    assert_eq!(samples.gpu_memory[1], HashMap::from([(42, 0)]));
}

#[test]
fn inventory_counts_physical_devices_and_numbers_each_hardware_type_separately() {
    let mut accelerators = Accelerators::new(null_mut(), [null_mut(); 2], [null_mut(); 2]);
    accelerators.set_inventory(
        vec![
            adapter(DeviceKind::Gpu, 12, 3, false),
            adapter(DeviceKind::Gpu, 9, 1, true),
            adapter(DeviceKind::Gpu, 5, 2, true),
            adapter(DeviceKind::Npu, 7, 1, true),
            adapter(DeviceKind::Gpu, 5, 2, true),
        ],
        MAX_DEVICES,
    );
    let mut devices = Vec::new();
    let list = accelerators.append_devices(&mut devices);
    assert_eq!(accelerators.count(), 4);
    assert_eq!(
        list.iter().map(|device| &*device.title).collect::<Vec<_>>(),
        [
            "GPU 0 · Adapter model",
            "GPU 1 · Adapter model",
            "GPU 2 · Adapter model",
            "NPU 0 · Adapter model",
        ]
    );
    assert_eq!(&*list[1].id, "luid_0x00000000_0x00000005_phys_1");
    assert!(list.iter().all(|device| device.value.is_none()));
}

#[test]
fn counter_samples_cannot_create_devices_or_mix_npu_activity_into_gpu_usage() {
    let mut accelerators = Accelerators::new(null_mut(), [null_mut(); 2], [null_mut(); 2]);
    accelerators.set_inventory(
        vec![
            adapter(DeviceKind::Gpu, 0x11a, 1, true),
            adapter(DeviceKind::Gpu, 0x21a, 1, false),
            adapter(DeviceKind::Npu, 0x31a, 1, true),
        ],
        MAX_DEVICES,
    );
    let mut devices = Vec::new();
    let devices = accelerators.append_devices(&mut devices);
    let mut samples = Samples::default();
    for (name, usage) in [
        ("pid_47_luid_0x0_0x21a_phys_0_eng_0_engtype_3D", 98.0),
        ("pid_47_luid_0x0_0x11a_phys_1_eng_0_engtype_3D", 93.0),
        ("pid_47_luid_0x0_0x31a_phys_0_eng_0_engtype_Compute", 85.0),
    ] {
        accelerators.engine_sample(devices, &mut samples, name, usage);
    }
    assert!(samples.npu_supported);
    let (npu, engine) = &samples.npu_utilization[&47];
    assert_eq!((*npu, engine.as_ref()), (85.0, "NPU 0 - Compute"));
    assert!(!samples.gpu_supported);
    assert!(samples.gpu_utilization.is_empty());
    assert_eq!(devices[0].value, None);
    assert_eq!(devices[1].value, Some(85.0));

    accelerators.engine_sample(
        devices,
        &mut samples,
        "pid_47_luid_0x00000000_0x0000011A_phys_0_eng_0_engtype_3D",
        23.0,
    );
    accelerators.engine_sample(
        devices,
        &mut samples,
        "pid_48_luid_0x0_0x11a_phys_0_eng_0_engtype_3D",
        12.0,
    );
    accelerators.memory_sample(devices, 1, "luid_0x0_0x31A_phys_0", 8192.0);
    accelerators.memory_sample(devices, 0, "luid_0x0_0x21a_phys_0", 16384.0);
    accelerators.finish_engines(devices);

    assert!(samples.gpu_supported);
    let (gpu, engine) = &samples.gpu_utilization[&47];
    assert_eq!((*gpu, engine.as_ref()), (23.0, "GPU 0 - 3D"));
    assert_eq!(devices[0].value, Some(35.0));
    assert_eq!(devices[0].dedicated, None);
    assert_eq!(devices[1].value, Some(85.0));
    assert_eq!(devices[1].shared, Some(8192));
    assert_eq!(devices[1].engines, [("Compute [0]".into(), 85.0)]);
    assert_eq!(devices.len(), 2);
}
