//! Pure overview planning: row membership is stable while size follows the viewport.

use super::super::device_groups::virtual_adapter;
use crate::model::{Device, DeviceKind};

const GAP: f32 = 10.;
const SECTION_HEIGHT: f32 = 34.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Accelerators,
    Storage,
    Network,
    Virtual,
}

impl Section {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Accelerators => "加速设备",
            Self::Storage => "存储",
            Self::Network => "网络",
            Self::Virtual => "虚拟网络适配器",
        }
    }
}

#[derive(Debug)]
pub(super) struct Row {
    pub devices: Vec<usize>,
    pub compact: bool,
    pub section: Option<Section>,
    pub height: f32,
}

#[derive(Clone, Copy)]
enum Priority {
    Primary,
    Secondary,
    Compact,
}

impl Priority {
    fn minimum(self) -> f32 {
        match self {
            Self::Primary => 160.,
            Self::Secondary => 150.,
            Self::Compact => 100.,
        }
    }

    fn maximum(self) -> f32 {
        match self {
            Self::Primary => 420.,
            Self::Secondary => 350.,
            Self::Compact => 160.,
        }
    }

    fn weight(self, three_devices: bool) -> f32 {
        match self {
            Self::Primary if three_devices => 1.13,
            Self::Primary => 1.45,
            Self::Secondary => 1.,
            Self::Compact => 0.4,
        }
    }
}

fn is_virtual(device: &Device) -> bool {
    device.kind == DeviceKind::Network && device.network.as_deref().is_some_and(virtual_adapter)
}

fn ordered(devices: &[Device]) -> Vec<usize> {
    let mut order: Vec<_> = (0..devices.len()).collect();
    // Same stable grouping as the device rail; aliases and changing readings do not sort rows.
    order.sort_by_key(|&i| match devices[i].kind {
        DeviceKind::Cpu => (0, 0),
        DeviceKind::Memory => (0, 1),
        DeviceKind::Gpu => (0, 2),
        DeviceKind::Disk => (1, 0),
        DeviceKind::Network if is_virtual(&devices[i]) => (2, 0),
        DeviceKind::Network => (1, 1),
        DeviceKind::Npu => (1, 2),
    });
    order
}

fn sizes(mut count: usize, columns: usize) -> Vec<usize> {
    let mut result = Vec::new();
    while count > 0 {
        // Avoid a full row of three followed by one unusually wide final card.
        let n = if columns == 3 && count == 4 {
            2
        } else {
            columns.min(count)
        };
        result.push(n);
        count -= n;
    }
    result
}

fn append(
    rows: &mut Vec<Row>,
    priorities: &mut Vec<Priority>,
    devices: &[usize],
    columns: usize,
    priority: Priority,
    section: Option<Section>,
) {
    let mut start = 0;
    for n in sizes(devices.len(), columns) {
        rows.push(Row {
            devices: devices[start..start + n].to_vec(),
            compact: matches!(priority, Priority::Compact),
            section: if start == 0 { section } else { None },
            height: priority.minimum(),
        });
        priorities.push(priority);
        start += n;
    }
}

fn fit_heights(rows: &mut [Row], priorities: &[Priority], height: f32, three_devices: bool) {
    let overhead = GAP * rows.len().saturating_sub(1) as f32
        + SECTION_HEIGHT * rows.iter().filter(|row| row.section.is_some()).count() as f32;
    let used: f32 = rows.iter().map(|row| row.height).sum();
    let mut extra = (height - overhead - used).max(0.);
    // Distribute unused space, then redistribute any amount stopped by a row
    // cap. This bounds single-device charts without shrinking dense inventories.
    for _ in 0..=rows.len() {
        if extra < 0.01 {
            break;
        }
        let weight: f32 = rows
            .iter()
            .zip(priorities)
            .filter(|(row, p)| row.height < p.maximum() - 0.01)
            .map(|(_, p)| p.weight(three_devices))
            .sum();
        if weight <= 0. {
            break;
        }
        let mut consumed = 0.;
        for (row, p) in rows.iter_mut().zip(priorities) {
            let room = p.maximum() - row.height;
            if room > 0.01 {
                let growth = (extra * p.weight(three_devices) / weight).min(room);
                row.height += growth;
                consumed += growth;
            }
        }
        extra = (extra - consumed).max(0.);
    }
    for row in rows {
        row.height = row.height.floor();
    }
}

/// Return rows of original device indices. Height excludes the overview toolbar.
/// More devices add scrollable rows instead of making their charts unreadable.
pub(super) fn plan(devices: &[Device], flat: bool, width: f32, height: f32) -> Vec<Row> {
    let columns = if width < 620. {
        1
    } else if width < 1000. {
        2
    } else {
        3
    };
    let order = ordered(devices);
    let mut rows = Vec::new();
    let mut priorities = Vec::new();
    let three_devices = !flat && devices.len() == 3;
    if flat {
        append(
            &mut rows,
            &mut priorities,
            &order,
            columns,
            Priority::Secondary,
            None,
        );
    } else if three_devices {
        let hero = order
            .iter()
            .copied()
            .find(|&i| devices[i].kind == DeviceKind::Cpu)
            .unwrap_or(order[0]);
        append(
            &mut rows,
            &mut priorities,
            &[hero],
            1,
            Priority::Primary,
            None,
        );
        let rest: Vec<_> = order.iter().copied().filter(|&i| i != hero).collect();
        append(
            &mut rows,
            &mut priorities,
            &rest,
            columns.min(2),
            Priority::Secondary,
            None,
        );
    } else if devices.len() <= 4 {
        let small_columns = if devices.len() == 4 {
            columns.min(2)
        } else {
            columns
        };
        append(
            &mut rows,
            &mut priorities,
            &order,
            small_columns,
            Priority::Primary,
            None,
        );
    } else {
        let primary: Vec<_> = [DeviceKind::Cpu, DeviceKind::Memory, DeviceKind::Gpu]
            .into_iter()
            .filter_map(|kind| order.iter().copied().find(|&i| devices[i].kind == kind))
            .collect();
        append(
            &mut rows,
            &mut priorities,
            &primary,
            columns,
            Priority::Primary,
            None,
        );
        let rest: Vec<_> = order
            .iter()
            .copied()
            .filter(|i| !primary.contains(i) && !is_virtual(&devices[*i]))
            .collect();
        if devices.len() >= 16 {
            for section in [Section::Accelerators, Section::Storage, Section::Network] {
                let group: Vec<_> = rest
                    .iter()
                    .copied()
                    .filter(|&i| match section {
                        Section::Storage => devices[i].kind == DeviceKind::Disk,
                        Section::Network => devices[i].kind == DeviceKind::Network,
                        Section::Accelerators => {
                            !matches!(devices[i].kind, DeviceKind::Disk | DeviceKind::Network)
                        }
                        Section::Virtual => false,
                    })
                    .collect();
                append(
                    &mut rows,
                    &mut priorities,
                    &group,
                    columns,
                    Priority::Secondary,
                    Some(section),
                );
            }
        } else {
            append(
                &mut rows,
                &mut priorities,
                &rest,
                columns,
                Priority::Secondary,
                None,
            );
        }
        let virtuals: Vec<_> = order
            .iter()
            .copied()
            .filter(|&i| is_virtual(&devices[i]))
            .collect();
        append(
            &mut rows,
            &mut priorities,
            &virtuals,
            columns,
            Priority::Compact,
            Some(Section::Virtual),
        );
    }
    fit_heights(&mut rows, &priorities, height, three_devices);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NetworkInfo;
    use std::sync::Arc;

    fn device(kind: DeviceKind, n: usize) -> Device {
        Device::new(kind, format!("device-{n}"), format!("Device {n}"))
    }

    fn virtual_network(n: usize) -> Device {
        let mut d = device(DeviceKind::Network, n);
        d.network = Some(Arc::new(NetworkInfo {
            link_type: "Ethernet",
            hardware_interface: false,
            name: "vEthernet".into(),
            description: "Hyper-V Virtual Ethernet Adapter".into(),
            receive_link: None,
            transmit_link: None,
            ipv4: "".into(),
            ipv6: "".into(),
            physical_address: "".into(),
        }));
        d
    }

    fn fixture(n: usize, virtual_count: usize) -> Vec<Device> {
        let mut devices = Vec::new();
        for i in 0..n {
            devices.push(if i >= n - virtual_count {
                virtual_network(i)
            } else {
                device(
                    match i {
                        0 => DeviceKind::Cpu,
                        1 => DeviceKind::Memory,
                        2 => DeviceKind::Gpu,
                        _ => DeviceKind::Disk,
                    },
                    i,
                )
            });
        }
        devices
    }

    fn total_height(rows: &[Row]) -> f32 {
        rows.iter()
            .map(|r| {
                r.height
                    + if r.section.is_some() {
                        SECTION_HEIGHT
                    } else {
                        0.
                    }
            })
            .sum::<f32>()
            + GAP * rows.len().saturating_sub(1) as f32
    }

    #[test]
    fn every_inventory_is_covered_once_at_every_width() {
        for count in 0..=40 {
            let devices = fixture(count, count.saturating_sub(8).min(6));
            for flat in [false, true] {
                for width in [450., 800., 1080., 1440.] {
                    let rows = plan(&devices, flat, width, 750.);
                    let mut indices: Vec<_> = rows
                        .iter()
                        .flat_map(|row| row.devices.iter().copied())
                        .collect();
                    indices.sort_unstable();
                    assert_eq!(
                        indices,
                        (0..count).collect::<Vec<_>>(),
                        "count {count}, width {width}, flat {flat}"
                    );
                    let max = if width < 620. {
                        1
                    } else if width < 1000. {
                        2
                    } else {
                        3
                    };
                    assert!(rows.iter().all(|r| !r.devices.is_empty()
                        && r.devices.len() <= max
                        && r.height.is_finite()
                        && r.height >= 100.));
                }
            }
        }
    }

    #[test]
    fn accepted_design_layouts_keep_balanced_last_rows() {
        for (count, virtuals, expected) in [
            (3, 0, vec![1, 2]),
            (4, 0, vec![2, 2]),
            (5, 0, vec![3, 2]),
            (6, 0, vec![3, 3]),
            (7, 0, vec![3, 2, 2]),
            (8, 2, vec![3, 3, 2]),
            (9, 3, vec![3, 3, 3]),
            (10, 3, vec![3, 2, 2, 3]),
            (11, 3, vec![3, 3, 2, 3]),
            (12, 3, vec![3, 3, 3, 3]),
            (13, 3, vec![3, 3, 2, 2, 3]),
        ] {
            let rows = plan(&fixture(count, virtuals), false, 1440., 750.);
            assert_eq!(
                rows.iter().map(|r| r.devices.len()).collect::<Vec<_>>(),
                expected
            );
        }
        for n in 2..=40 {
            let rows = sizes(n, 3);
            assert_eq!(rows.iter().sum::<usize>(), n);
            assert_ne!(*rows.last().unwrap(), 1, "one leftover in {n}");
        }
    }

    #[test]
    fn three_devices_use_a_cpu_hero_without_a_gpu() {
        let devices = [
            device(DeviceKind::Disk, 0),
            device(DeviceKind::Memory, 1),
            device(DeviceKind::Cpu, 2),
        ];
        for width in [800., 1440.] {
            let rows = plan(&devices, false, width, 712.);
            assert_eq!(rows[0].devices, vec![2]);
            assert_eq!(rows[1].devices, vec![1, 0]);
            let ratio = rows[0].height / (rows[0].height + rows[1].height);
            assert!((0.50..0.56).contains(&ratio));
            assert!(total_height(&rows) <= 712.);
        }
        let rows = plan(&devices, false, 450., 712.);
        assert!(rows.iter().all(|r| r.devices.len() == 1));
    }

    #[test]
    fn nine_devices_fit_small_and_large_windows_and_more_devices_scroll() {
        for height in [510., 750.] {
            let devices = fixture(9, 3);
            for flat in [false, true] {
                let rows = plan(&devices, flat, 1080., height);
                assert!(total_height(&rows) <= height);
            }
        }
        let rows = plan(&fixture(30, 6), false, 1080., 510.);
        assert!(total_height(&rows) > 510.);
        assert!(
            rows.iter()
                .all(|r| r.height >= if r.compact { 100. } else { 150. })
        );
        let rows = plan(&fixture(1, 0), false, 1440., 1500.);
        assert_eq!(rows[0].height, 420.);
    }

    #[test]
    fn values_and_width_never_change_device_order_or_group_membership() {
        let mut devices = fixture(18, 4);
        devices[4].kind = DeviceKind::Gpu;
        devices[9].kind = DeviceKind::Network;
        devices[10].kind = DeviceKind::Npu;
        let ids = |rows: Vec<Row>| {
            rows.into_iter()
                .flat_map(|row| row.devices)
                .collect::<Vec<_>>()
        };
        let before = ids(plan(&devices, false, 1440., 750.));
        for device in &mut devices {
            device.value = Some(97.);
            device.title = "Renamed".into();
        }
        assert_eq!(before, ids(plan(&devices, false, 800., 510.)));
        let rows = plan(&devices, false, 1440., 750.);
        assert_eq!(rows[0].devices, vec![0, 1, 2]);
        assert!(
            rows.iter()
                .any(|r| r.section == Some(Section::Accelerators) && r.devices.contains(&4))
        );
        for row in rows.iter().filter(|r| r.compact) {
            assert!(row.devices.iter().all(|&i| is_virtual(&devices[i])));
        }
        assert_eq!(
            rows.iter()
                .filter(|r| r.section == Some(Section::Virtual))
                .count(),
            1
        );
        assert!(rows.iter().any(|r| r.section == Some(Section::Storage)));
        assert!(rows.iter().any(|r| r.section == Some(Section::Network)));
    }
}
