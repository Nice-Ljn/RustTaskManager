use super::*;

#[test]
fn volume_extents_validate_count_and_deduplicate_physical_disks() {
    let start = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    let mut data = vec![0; start + 3 * size_of::<DISK_EXTENT>()];
    data[..4].copy_from_slice(&3u32.to_ne_bytes());
    for (index, disk) in [1u32, 5, 1].into_iter().enumerate() {
        let offset = start + index * size_of::<DISK_EXTENT>();
        data[offset..offset + 4].copy_from_slice(&disk.to_ne_bytes());
    }
    assert_eq!(
        decode_extents(&data)
            .unwrap()
            .iter()
            .map(|extent| extent.disk)
            .collect::<Vec<_>>(),
        vec![1, 5]
    );
    assert!(decode_extents(&data[..data.len() - 1]).is_none());
    data[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
    assert!(decode_extents(&data).is_none());
    assert!(decode_extents(&[]).is_none());
}

#[test]
fn formatted_capacity_rejects_virtual_sizes_and_spanning_volumes() {
    let mut extents = vec![Extent {
        disk: 0,
        offset: 1024,
        length: 4096,
    }];
    assert_eq!(formatted_capacity(&extents, Some(4000)), Some((0, 4000)));
    assert_eq!(formatted_capacity(&extents, Some(i64::MAX as u64)), None);
    assert_eq!(formatted_capacity(&extents, None), None);
    extents.push(Extent {
        disk: 1,
        offset: 1024,
        length: 4096,
    });
    assert_eq!(formatted_capacity(&extents, Some(8000)), None);
}

#[test]
fn missing_volume_information_does_not_report_false_or_zero() {
    let volumes = Volumes::default();
    assert_eq!(volumes.formatted(0), None);
    assert_eq!(volumes.system(0), None);
    assert_eq!(volumes.pagefile(0), None);
}
