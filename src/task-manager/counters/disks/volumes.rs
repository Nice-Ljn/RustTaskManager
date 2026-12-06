use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Ioctl::{DISK_EXTENT, VOLUME_DISK_EXTENTS};
use windows_sys::Win32::System::ProcessStatus::{ENUM_PAGE_FILE_INFORMATION, EnumPageFilesW};
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_CDROM;

use crate::win::{from_wide, owned, owned_wide, wide};

#[derive(Default)]
pub(super) struct Volumes {
    refreshed: Option<Instant>,
    formatted: HashMap<u32, Option<u64>>,
    complete: bool,
    system: Option<HashSet<u32>>,
    pagefiles: Option<HashSet<u32>>,
}

impl Volumes {
    pub(super) fn refresh(&mut self, now: Instant) {
        if self
            .refreshed
            .is_some_and(|last| now.saturating_duration_since(last) < super::INFO_INTERVAL)
        {
            return;
        }
        self.refreshed = Some(now);
        self.formatted.clear();
        self.complete = false;
        let mut windows = [0; 32768];
        let count = unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
        self.system = (count > 0 && (count as usize) < windows.len())
            .then(|| path_disks(&from_wide(&windows)))
            .flatten();
        let mut files = Vec::<String>::new();
        self.pagefiles =
            (unsafe { EnumPageFilesW(Some(pagefile), (&mut files as *mut Vec<String>).cast()) }
                != 0)
                .then(|| {
                    files.iter().try_fold(HashSet::new(), |mut disks, path| {
                        disks.extend(path_disks(path)?);
                        Some(disks)
                    })
                })
                .flatten();

        let mut name = [0; 1024];
        let handle = unsafe { FindFirstVolumeW(name.as_mut_ptr(), name.len() as u32) };
        if handle == INVALID_HANDLE_VALUE {
            return;
        }
        let mut mapped = true;
        let mut seen = HashSet::new();
        loop {
            let volume = from_wide(&name);
            if let Some(extents) = volume_extents(&volume) {
                let mut total = 0;
                let known = unsafe {
                    GetDiskFreeSpaceExW(name.as_ptr(), null_mut(), &mut total, null_mut())
                } != 0;
                if let Some((disk, capacity)) = formatted_capacity(&extents, known.then_some(total))
                    && seen.insert(extents.clone())
                {
                    let sum = self.formatted.entry(disk).or_insert(Some(0));
                    *sum = sum.and_then(|sum| sum.checked_add(capacity));
                } else if !known || extents.iter().any(|extent| extent.disk != extents[0].disk) {
                    for extent in extents {
                        self.formatted.insert(extent.disk, None);
                    }
                }
            } else if unsafe { GetDriveTypeW(name.as_ptr()) } != DRIVE_CDROM {
                // An unmapped volume might belong to any disk: do not report a partial sum.
                mapped = false;
            }
            if unsafe { FindNextVolumeW(handle, name.as_mut_ptr(), name.len() as u32) } == 0 {
                self.complete = unsafe { GetLastError() } == ERROR_NO_MORE_FILES && mapped;
                break;
            }
        }
        unsafe { FindVolumeClose(handle) };
    }

    pub(super) fn formatted(&self, disk: u32) -> Option<u64> {
        self.complete
            .then(|| self.formatted.get(&disk).copied().flatten())
            .flatten()
    }

    pub(super) fn system(&self, disk: u32) -> Option<bool> {
        self.system.as_ref().map(|disks| disks.contains(&disk))
    }

    pub(super) fn pagefile(&self, disk: u32) -> Option<bool> {
        self.pagefiles.as_ref().map(|disks| disks.contains(&disk))
    }
}

unsafe extern "system" fn pagefile(
    context: *mut c_void,
    _: *mut ENUM_PAGE_FILE_INFORMATION,
    name: *const u16,
) -> i32 {
    let files = unsafe { &mut *context.cast::<Vec<String>>() };
    files.push(unsafe { owned_wide(name) });
    1
}

fn path_disks(path: &str) -> Option<HashSet<u32>> {
    let path = path.strip_prefix(r"\??\").unwrap_or(path);
    let mut mount = [0; 32768];
    let mut volume = [0; 1024];
    if unsafe { GetVolumePathNameW(wide(path).as_ptr(), mount.as_mut_ptr(), mount.len() as u32) }
        == 0
        || unsafe {
            GetVolumeNameForVolumeMountPointW(
                mount.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
            )
        } == 0
    {
        return None;
    }
    volume_disks(&from_wide(&volume))
}

fn volume_disks(volume: &str) -> Option<HashSet<u32>> {
    volume_extents(volume).map(|extents| extents.iter().map(|extent| extent.disk).collect())
}

fn volume_extents(volume: &str) -> Option<Vec<Extent>> {
    let path = wide(volume.trim_end_matches('\\'));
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
    // Bounded allocation handles ordinary and spanning/dynamic volumes without trusting a count from the driver.
    let mut buffer = vec![0; 65536];
    let data = super::ioctl(
        handle.as_raw_handle(),
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        None,
        &mut buffer,
    )?;
    decode_extents(data)
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
struct Extent {
    disk: u32,
    offset: u64,
    length: u64,
}

fn formatted_capacity(extents: &[Extent], capacity: Option<u64>) -> Option<(u32, u64)> {
    let first = extents.first()?;
    let available = extents.iter().try_fold(0u64, |sum, extent| {
        (extent.disk == first.disk)
            .then(|| sum.checked_add(extent.length))
            .flatten()
    })?;
    let capacity = capacity?;
    // Virtual/snapshot filesystems may advertise a sentinel or logical size that
    // exceeds the backing extents. They are not extra physical formatted space.
    (capacity <= available).then_some((first.disk, capacity))
}

fn decode_extents(data: &[u8]) -> Option<Vec<Extent>> {
    let count = u32::from_ne_bytes(super::read(data, 0)?) as usize;
    let start = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let length = count
        .checked_mul(size_of::<DISK_EXTENT>())?
        .checked_add(start)?;
    if count == 0 || length > data.len() {
        return None;
    }
    let mut extents = (0..count)
        .map(|index| {
            let offset = start + index * size_of::<DISK_EXTENT>();
            let disk = u32::from_ne_bytes(super::read(data, offset)?);
            let start = i64::from_ne_bytes(super::read(
                data,
                offset + offset_of!(DISK_EXTENT, StartingOffset),
            )?);
            let length = i64::from_ne_bytes(super::read(
                data,
                offset + offset_of!(DISK_EXTENT, ExtentLength),
            )?);
            let offset = u64::try_from(start).ok()?;
            let length = u64::try_from(length).ok()?;
            offset.checked_add(length)?;
            Some(Extent {
                disk,
                offset,
                length,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    extents.sort_unstable();
    extents.dedup();
    Some(extents)
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/volumes.rs"]
mod tests;
