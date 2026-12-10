use std::collections::HashMap;
use std::ffi::CStr;
use std::mem::{offset_of, size_of};
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeAta as BUS_TYPE_ATA, BusTypeMmc as BUS_TYPE_MMC, BusTypeNvme as BUS_TYPE_NVME,
    BusTypeSas as BUS_TYPE_SAS, BusTypeSata as BUS_TYPE_SATA, BusTypeSd as BUS_TYPE_SD,
    BusTypeUsb as BUS_TYPE_USB, CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, STORAGE_BUS_TYPE,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;

use crate::model::{Device, DeviceKind, DiskInfo};
use crate::win::{owned, wide};

mod volumes;

const INFO_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Disks {
    info: HashMap<u32, (Instant, Option<Arc<DiskInfo>>)>,
    volumes: volumes::Volumes,
}

impl Disks {
    pub(super) fn attach_info(&mut self, devices: &mut [Device], now: Instant) {
        self.volumes.refresh(now);
        for device in devices
            .iter_mut()
            .filter(|device| device.kind == DeviceKind::Disk)
        {
            let Some(number) = disk_number(&device.id) else {
                continue;
            };
            let entry = self
                .info
                .entry(number)
                .or_insert_with(|| (now, query(number, &self.volumes)));
            if now.saturating_duration_since(entry.0) >= INFO_INTERVAL {
                *entry = (now, query(number, &self.volumes));
            }
            device.disk = entry.1.clone();
        }
        self.info.retain(|&number, _| {
            devices.iter().any(|device| {
                device.kind == DeviceKind::Disk && disk_number(&device.id) == Some(number)
            })
        });
    }
}

fn disk_number(instance: &str) -> Option<u32> {
    instance.split_ascii_whitespace().next()?.parse().ok()
}

pub(super) fn title(instance: &str) -> String {
    let instance = instance.trim();
    if let Some((number, volumes)) = instance.split_once(' ') {
        crate::local_format!(
            "磁盘 {number} ({})",
            "磁碟 {number} ({})",
            "Disk {number} ({})",
            volumes.trim()
        )
    } else {
        crate::local_format!("磁盘 {instance}", "磁碟 {instance}", "Disk {instance}")
    }
}

fn query(number: u32, volumes: &volumes::Volumes) -> Option<Arc<DiskInfo>> {
    let path = wide(&format!(r"\\.\PhysicalDrive{number}"));
    let handle = owned(unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    })
    .ok()?;
    let handle = handle.as_raw_handle();
    let mut buffer = [0; 1024];
    let (model, bus) = if let Some(data) = property(handle, StorageDeviceProperty, &mut buffer) {
        let offset = read(data, offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset))
            .map(u32::from_ne_bytes)
            .unwrap_or_default() as usize;
        (
            description(data, offset),
            read(data, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType)).map(i32::from_ne_bytes),
        )
    } else {
        (None, None)
    };
    let seek = property(handle, StorageDeviceSeekPenaltyProperty, &mut buffer)
        .and_then(|data| {
            data.get(offset_of!(
                DEVICE_SEEK_PENALTY_DESCRIPTOR,
                IncursSeekPenalty
            ))
        })
        .map(|&value| value != 0);
    let media_type = disk_type(bus, seek);
    let capacity = ioctl(handle, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut buffer)
        .and_then(|data| read(data, offset_of!(DISK_GEOMETRY_EX, DiskSize)))
        .and_then(|value| u64::try_from(i64::from_ne_bytes(value)).ok())
        .filter(|&value| value > 0);
    Some(Arc::new(DiskInfo {
        model,
        media_type,
        capacity,
        formatted: volumes
            .formatted(number)
            .filter(|formatted| capacity.is_none_or(|capacity| *formatted <= capacity)),
        system: volumes.system(number),
        pagefile: volumes.pagefile(number),
    }))
}

fn disk_type(bus: Option<STORAGE_BUS_TYPE>, seek: Option<bool>) -> Option<Arc<str>> {
    let medium = seek.map(|seek| if seek { "HDD" } else { "SSD" });
    let transport = match bus {
        Some(BUS_TYPE_NVME) => Some("NVMe"),
        Some(BUS_TYPE_SATA) => Some("SATA"),
        Some(BUS_TYPE_ATA) => Some("ATA"),
        Some(BUS_TYPE_SAS) => Some("SAS"),
        Some(BUS_TYPE_USB) => Some("USB"),
        Some(BUS_TYPE_SD) => return Some("SD".into()),
        Some(BUS_TYPE_MMC) => return Some("MMC".into()),
        _ => None,
    };
    match (medium, transport) {
        (Some(medium), Some(transport)) => Some(format!("{medium} ({transport})").into()),
        (Some(name), None) | (None, Some(name)) => Some(name.into()),
        (None, None) => None,
    }
}

fn description(data: &[u8], offset: usize) -> Option<Arc<str>> {
    if offset < offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) {
        return None;
    }
    let text = CStr::from_bytes_until_nul(data.get(offset..)?).ok()?;
    let text = text.to_string_lossy();
    let value = text.trim();
    (!value.is_empty()).then(|| Arc::from(value))
}

fn read<const N: usize>(data: &[u8], offset: usize) -> Option<[u8; N]> {
    data.get(offset..offset + N)?.try_into().ok()
}

fn property(handle: HANDLE, id: STORAGE_PROPERTY_ID, buffer: &mut [u8]) -> Option<&[u8]> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: id,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    ioctl(handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), buffer)
}

fn ioctl<'a>(
    handle: HANDLE,
    code: u32,
    query: Option<&STORAGE_PROPERTY_QUERY>,
    buffer: &'a mut [u8],
) -> Option<&'a [u8]> {
    let (input, size) = query.map_or((null(), 0), |query| {
        (
            std::ptr::from_ref(query).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
        )
    });
    let mut length = 0;
    let success = unsafe {
        DeviceIoControl(
            handle,
            code,
            input,
            size,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut length,
            null_mut(),
        )
    };
    (success != 0).then_some(())?;
    buffer.get(..length as usize)
}
