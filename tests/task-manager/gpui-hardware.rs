use super::*;
use crate::model::{AcceleratorInfo, CpuTopology, Memory};
#[test]
fn device_specs_distinguish_capacity_usage_and_missing_data() {
    let mut gpu = Device::new(DeviceKind::Gpu, "gpu", "GPU");
    gpu.dedicated = Some(4096);
    gpu.accelerator = Some(
        AcceleratorInfo {
            dedicated_capacity: Some(8 << 30),
            ..Default::default()
        }
        .into(),
    );
    let rows = stats(&gpu, Memory::default(), &Layout::default(), 0);
    assert!(rows.contains(&("专用容量", "8.0 GiB".into())));
    assert!(rows.contains(&("共享上限", "—".into())));
    let cpu = Device::new(DeviceKind::Cpu, "cpu", "CPU");
    let layout = Layout {
        cpu_topology: Some(CpuTopology {
            cores: 8,
            ..Default::default()
        }),
        cpu_base_mhz: Some(3200),
        ..Default::default()
    };
    let rows = stats(&cpu, Memory::default(), &layout, 16);
    assert!(rows.contains(&("物理核心", "8".into())));
    assert!(rows.contains(&("逻辑处理器", "16".into())));
    assert!(rows.contains(&("基准速度", "3.20 GHz".into())));
}
#[test]
fn chart_width_excludes_both_rails() {
    let narrow = graph_width(1080.);
    assert!(narrow > 540.);
    assert_eq!(charts::metric_columns(DeviceKind::Gpu, narrow, 4), 2);
    assert_eq!(
        charts::metric_columns(DeviceKind::Gpu, graph_width(1920.), 4),
        4
    );
}
