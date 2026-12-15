//! Manual screenshots of the production GPUI view with deterministic device fixtures.
//! Run this ignored test alone; close its window to finish the test.
use super::*;
use crate::model::{Device, DiskInfo, Memory, NetworkInfo};
use std::{sync::Arc, time::Instant};

const GIB: u64 = 1_073_741_824;

fn disk(index: usize) -> Device {
    let mut device = Device::new(
        DeviceKind::Disk,
        format!("disk{index}"),
        format!("磁盘 {index} ({}:)", char::from(b'C' + index as u8)),
    );
    device.disk = Some(Arc::new(DiskInfo {
        model: Some(["YMTC NVMe SSD", "Samsung SSD 990 PRO", "WD Blue HDD"][index % 3].into()),
        media_type: Some("SSD (NVMe)".into()),
        capacity: Some(1024 * GIB),
        formatted: Some(953 * GIB),
        system: Some(index == 0),
        pagefile: Some(index == 0),
    }));
    device.response_ms = Some(0.6);
    device
}

fn adapter(index: usize, virtual_interface: bool) -> Device {
    let name = if virtual_interface {
        match index {
            0 => "vEthernet (Default Switch)".to_string(),
            1 => "VMware Network Adapter VMnet1".to_string(),
            2 => "VMware Network Adapter VMnet8".to_string(),
            _ => format!("vEthernet (Virtual {index})"),
        }
    } else if index == 0 {
        "以太网".into()
    } else {
        format!("Wi-Fi {index}")
    };
    let description = if virtual_interface {
        "Hyper-V Virtual Ethernet Adapter"
    } else if index == 0 {
        "ASIX USB to Gigabit Ethernet Family Adapter"
    } else {
        "Intel Wi-Fi 6E AX211"
    };
    let mut device = Device::new(
        DeviceKind::Network,
        format!(
            "{}net{index}",
            if virtual_interface { "virtual-" } else { "" }
        ),
        name,
    );
    device.network = Some(Arc::new(NetworkInfo {
        link_type: if !virtual_interface && index > 0 {
            "Wi-Fi"
        } else {
            "Ethernet"
        },
        hardware_interface: !virtual_interface,
        name: device.title.clone(),
        description: description.into(),
        receive_link: Some(1_000_000_000),
        transmit_link: Some(1_000_000_000),
        ipv4: "192.0.2.10".into(),
        ipv6: "2001:db8::10".into(),
        physical_address: "02-00-00-00-00-10".into(),
    }));
    device
}

fn gpu(index: usize) -> Device {
    let mut device = Device::new(
        DeviceKind::Gpu,
        format!("gpu{index}"),
        format!(
            "GPU {index} · {}",
            if index == 0 {
                "Intel® Arc™ Graphics"
            } else {
                "NVIDIA GeForce RTX 4070"
            }
        ),
    );
    device.dedicated = Some(if index == 0 { 0 } else { 2 * GIB });
    device.shared = Some(3 * GIB);
    device.engines = vec![("3D".into(), 18.2), ("Copy".into(), 1.2)];
    device
}

fn fixture(count: usize) -> Vec<Device> {
    let mut devices = vec![
        Device::new(DeviceKind::Cpu, "cpu", "CPU"),
        Device::new(DeviceKind::Memory, "memory", "内存"),
    ];
    if count == 3 {
        devices.push(disk(0));
        return devices;
    }
    devices.truncate(count.min(2));
    if count <= 2 {
        return devices;
    }
    devices.push(gpu(0));
    let virtual_count = match count {
        0..=7 => 0,
        8 => 2,
        _ => count.saturating_sub(12).clamp(3, 6),
    };
    let regular_count = count - 3 - virtual_count;
    let mut candidates = vec![
        disk(0),
        adapter(0, false),
        Device::new(DeviceKind::Npu, "npu0", "NPU 0 · Intel® AI Boost"),
        disk(1),
        gpu(1),
        adapter(1, false),
        disk(2),
        disk(3),
        adapter(2, false),
    ];
    while candidates.len() < regular_count {
        candidates.push(adapter(candidates.len(), false));
    }
    candidates.truncate(regular_count);
    devices.extend(candidates);
    devices.extend((0..virtual_count).map(|i| adapter(i, true)));
    devices
}

fn seed(monitor: &mut Monitor, count: usize, flat: bool) {
    let mut snapshot = Snapshot {
        devices: fixture(count),
        cpu_name: "Intel® Core™ Ultra 7 155H".into(),
        cpu_mhz: Some(2860),
        logical_count: 16,
        process_count: 248,
        thread_count: 4160,
        handle_count: 98304,
        uptime: Duration::from_secs(3 * 86400 + 7 * 3600 + 6 * 60 + 24),
        memory: Memory {
            total: 32 * GIB,
            available: 8 * GIB,
            committed: 36 * GIB,
            commit_limit: 48 * GIB,
            cache: 5 * GIB,
            paged_pool: GIB,
            ..Default::default()
        },
        ..Default::default()
    };
    let start = Instant::now() - Duration::from_secs(60);
    for second in 0..=60 {
        snapshot.time = Some(start + Duration::from_secs(second));
        snapshot.logical_cpus = (0..16)
            .map(|i| 15. + ((second as f64 * 0.37 + i as f64).sin() + 1.) * 20.)
            .collect();
        snapshot.logical_kernel = vec![Some(6.8); 16];
        for (i, device) in snapshot.devices.iter_mut().enumerate() {
            let phase = second as f64 * 0.24 + i as f64 * 1.7;
            let peak = (phase.sin().max(0.)).powi(8);
            device.value = Some(match device.kind {
                DeviceKind::Cpu => 24. + 34. * peak + 6. * (phase * 2.1).sin(),
                DeviceKind::Memory => 74.7 + phase.sin() * 0.4,
                DeviceKind::Gpu => 12. + 38. * peak,
                DeviceKind::Disk => 4. + 35. * peak,
                DeviceKind::Network => 32_000. + peak * 1_000_000.,
                DeviceKind::Npu => 0.,
            });
            if matches!(device.kind, DeviceKind::Network | DeviceKind::Disk) {
                device.incoming = Some(32_000. + peak * 700_000.);
                device.outgoing = Some(8_000. + peak * 300_000.);
            }
        }
        monitor.plots.capture(
            &snapshot,
            [Some(32.4), Some(74.7), None, None, Some(18.2)],
            None,
            None,
        );
    }
    monitor.layout_preview = true;
    monitor.ui.tab = 1;
    monitor.ui.flat_grid = flat;
    monitor.ui.capture(&snapshot);
    monitor.page = Page::Performance;
    monitor.cpu_mhz = snapshot.cpu_mhz;
    monitor.cpu_name = snapshot.cpu_name.to_string();
    monitor.logical_count = snapshot.logical_count;
    monitor.memory_used = snapshot.memory.used();
    monitor.memory_total = snapshot.memory.total;
    monitor.process_count = snapshot.process_count;
    monitor.totals = [Some(32.4), Some(74.7), None, None, Some(18.2)];
    monitor.devices = snapshot.devices;
}

#[test]
#[ignore = "requires interactive Windows desktop"]
fn performance_layout_preview() {
    let count = std::env::var("RTM_LAYOUT_PREVIEW_COUNT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3_usize)
        .clamp(1, 40);
    let flat = std::env::var("RTM_LAYOUT_PREVIEW_FLAT").is_ok_and(|v| v == "1");
    let preferences = Preferences {
        rate: Rate::Paused,
        ..Preferences::default()
    };
    let sampler =
        Sampler::start(null_mut(), Page::Performance, preferences).expect("start preview sampler");
    println!("GPUI layout preview: {count} devices, flat={flat}. Close the window to finish.");
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            cx.on_window_closed(|cx| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(920.)),
                    cx,
                ))),
                window_min_size: Some(size(px(1080.), px(680.))),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(format!("性能布局预览 (GPUI) · {count} 个设备 · 示例数据").into()),
                    ..TitleBar::title_bar_options()
                }),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let dashboard = cx.new(|cx| {
                    let mut monitor = Monitor::new(sampler, Rate::Paused, window, cx);
                    seed(&mut monitor, count, flat);
                    monitor
                });
                cx.new(|cx| Root::new(dashboard, window, cx))
            })
            .expect("open GPUI layout preview");
            cx.activate(true);
        });
}
