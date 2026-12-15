use crate::model::{Device, DeviceKind, NetworkInfo};

pub(super) fn virtual_adapter(info: &NetworkInfo) -> bool {
    // Some virtual drivers report hardware interfaces. Check driver descriptions,
    // not user-editable aliases, so renaming a physical adapter cannot move it.
    !info.hardware_interface
        || [
            "Hyper-V Virtual Ethernet Adapter",
            "VMware Virtual Ethernet Adapter",
        ]
        .iter()
        .any(|prefix| info.description.starts_with(prefix))
}

/// Groups devices for the overview and sidebar, preserving sampler order within each kind.
pub(super) fn grouped(devices: &[Device]) -> [Vec<&Device>; 3] {
    let mut groups: [Vec<&Device>; 3] = Default::default();
    for device in devices {
        let group = match device.kind {
            DeviceKind::Cpu | DeviceKind::Memory | DeviceKind::Gpu => 0,
            DeviceKind::Network if device.network.as_deref().is_some_and(virtual_adapter) => 2,
            DeviceKind::Disk | DeviceKind::Network | DeviceKind::Npu => 1,
        };
        groups[group].push(device);
    }
    for group in &mut groups[..2] {
        group.sort_by_key(|device| match device.kind {
            DeviceKind::Cpu | DeviceKind::Disk => 0,
            DeviceKind::Memory | DeviceKind::Network => 1,
            DeviceKind::Gpu | DeviceKind::Npu => 2,
        });
    }
    groups
}
