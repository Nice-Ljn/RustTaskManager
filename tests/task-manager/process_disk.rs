use super::*;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH,
};
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

#[test]
fn disk_activity_uses_bytes_and_accounts_for_system_io_once() {
    let mut history = ActivityHistory::default();
    let weights = [Some(100), Some(300), Some(0), None];
    let sample = history
        .record(
            Some(50.0),
            &weights,
            Some(ActivitySource::ProcessCounters { system_extra: 100 }),
        )
        .unwrap();
    let read = |pid, bytes| sample.percent(&mut ProcessShares::default(), pid, bytes);
    assert_eq!(read(12, weights[0]), Some(10.0));
    assert_eq!(read(34, weights[1]), Some(30.0));
    assert_eq!(read(4, weights[2]), Some(10.0));
    assert_eq!(read(4, None), None);
    assert_eq!(read(8, weights[2]), Some(0.0));
}

#[test]
fn disk_activity_multiplies_independent_six_sample_means() {
    let mut history = ActivityHistory::default();
    let mut shares = ProcessShares::default();
    let source = || Some(ActivitySource::ProcessCounters { system_extra: 0 });
    let mut sample = |busy, read, others| {
        history
            .record(Some(busy), &[Some(read), Some(others)], source())
            .unwrap()
            .percent(&mut shares, 17, Some(read))
            .unwrap()
    };
    assert_eq!(sample(20.0, 100, 0), 20.0);
    // The other process moves ten times as many bytes during the second interval.
    // Each refresh has equal weight, irrespective of its amount of traffic.
    assert_eq!(sample(80.0, 0, 1000), 25.0);
    for _ in 0..4 {
        sample(50.0, 0, 0);
    }
    assert!((sample(80.0, 0, 1000)).abs() < 1e-12);
}

#[test]
fn disk_activity_handles_missing_samples_resets_and_unattributed_events() {
    let mut history = ActivityHistory::default();
    let mut shares = ProcessShares::default();
    let source = || Some(ActivitySource::ProcessCounters { system_extra: 0 });
    let filled = history.record(Some(90.0), &[Some(10)], source()).unwrap();
    assert_eq!(filled.percent(&mut shares, 2, Some(10)), Some(90.0));
    for busy in [None, Some(f64::NAN), Some(105.0)] {
        assert!(history.record(busy, &[Some(10)], source()).is_none());
    }
    assert!(history.record(Some(50.0), &[None], source()).is_none());
    assert!(history.record(Some(50.0), &[Some(10)], None).is_none());
    let baseline = history.record(Some(75.0), &[Some(20)], source()).unwrap();
    assert_eq!(baseline.percent(&mut shares, 2, Some(20)), Some(75.0));
    let traced = history
        .record(
            Some(80.0),
            &[Some(20)],
            Some(ActivitySource::Trace { all_bytes: 80 }),
        )
        .unwrap();
    assert_eq!(traced.percent(&mut shares, 2, Some(20)), Some(20.0));
    let idle = history.record(Some(0.0), &[Some(0)], source()).unwrap();
    assert_eq!(idle.percent(&mut shares, 2, Some(0)), Some(0.0));
    assert_eq!(idle.percent(&mut shares, 2, None), None);
}

#[test]
fn disk_activity_uses_the_native_collection_interval_and_a_valid_baseline() {
    let before = TransferCounters {
        bytes_in: 10,
        bytes_out: 20,
    };
    let after = TransferCounters {
        bytes_in: 20,
        bytes_out: 50,
    };
    for (ms, expected) in [(500, 40), (1000, 40), (1499, 40), (1500, 20), (4000, 10)] {
        assert_eq!(
            activity_bytes(before, after, Duration::from_millis(ms)),
            Some(expected)
        );
    }
    assert_eq!(
        activity_bytes(TransferCounters::default(), after, Duration::from_secs(1)),
        Some(0)
    );
    assert_eq!(activity_bytes(after, before, Duration::from_secs(1)), None);
    assert_eq!(activity_bytes(before, after, Duration::ZERO), None);
}

#[test]
fn suspension_requires_every_thread_to_wait_for_suspension() {
    let mut entry = vec![0u8; PROCESS_HEADER_BYTES + 2 * THREAD_RECORD_BYTES];
    entry[4..8].copy_from_slice(&2u32.to_le_bytes());
    for i in 0..2 {
        let base = PROCESS_HEADER_BYTES + i * THREAD_RECORD_BYTES;
        entry[base + 0x44..base + 0x48].copy_from_slice(&5u32.to_le_bytes());
        entry[base + 0x48..base + 0x4c].copy_from_slice(&12u32.to_le_bytes());
    }
    assert_eq!(thread_suspension(&entry), Some(true));
    entry[PROCESS_HEADER_BYTES + 0x48..PROCESS_HEADER_BYTES + 0x4c]
        .copy_from_slice(&5u32.to_le_bytes());
    assert_eq!(thread_suspension(&entry), Some(true));
    entry[PROCESS_HEADER_BYTES + 0x44..PROCESS_HEADER_BYTES + 0x48]
        .copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(thread_suspension(&entry), Some(false));
    assert_eq!(thread_suspension(&entry[..PROCESS_HEADER_BYTES + 10]), None);
    entry[4..8].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(thread_suspension(&entry), None);
}

fn test_record() -> (Vec<u8>, ProcessId) {
    let disk = PROCESS_HEADER_BYTES + 2 * THREAD_RECORD_BYTES;
    let name = disk + DISK_COUNTER_BYTES;
    let mut entry = vec![0u8; name + 4];
    let id = ProcessId {
        pid: 49,
        started: 1_000_000,
    };
    entry[4..8].copy_from_slice(&2u32.to_le_bytes());
    entry[0x20..0x28].copy_from_slice(&id.started.to_le_bytes());
    entry[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
    let name_pointer = (entry.as_ptr() as u64) + name as u64;
    entry[0x40..0x48].copy_from_slice(&name_pointer.to_le_bytes());
    entry[0x50..0x58].copy_from_slice(&u64::from(id.pid).to_le_bytes());
    entry[disk..disk + 8].copy_from_slice(&12_288u64.to_le_bytes());
    entry[disk + 8..disk + 16].copy_from_slice(&24_576u64.to_le_bytes());
    entry[disk + 16..disk + 24].copy_from_slice(&3u64.to_le_bytes());
    entry[disk + 24..disk + 32].copy_from_slice(&8u64.to_le_bytes());
    entry[disk + 32..disk + 40].copy_from_slice(&19u64.to_le_bytes());
    (entry, id)
}

#[test]
fn job_id_requires_the_full_numeric_field_before_the_image_name() {
    let (mut bytes, _) = test_record();
    let extension = PROCESS_HEADER_BYTES + 2 * THREAD_RECORD_BYTES;
    assert_eq!(disk_counters(&bytes).unwrap().1.job_id, None);
    bytes.resize(extension + 0x164 + 4, 0);
    bytes[extension + 0x160..extension + 0x164].copy_from_slice(&70001u32.to_le_bytes());
    for (end, expected) in [(0x163, None), (0x164, Some(70001))] {
        let name = bytes.as_ptr() as u64 + (extension + end) as u64;
        bytes[0x40..0x48].copy_from_slice(&name.to_le_bytes());
        assert_eq!(disk_counters(&bytes).unwrap().1.job_id, expected);
    }
}

#[test]
fn cpu_utility_uses_kernel_and_user_time_and_keeps_turbo_values() {
    let (mut entry, id) = test_record();
    entry[0x18..0x20].copy_from_slice(&1_000_000u64.to_le_bytes());
    entry[0x28..0x30].copy_from_slice(&150u64.to_le_bytes());
    entry[0x30..0x38].copy_from_slice(&60u64.to_le_bytes());
    let mut query = DiskQuery::load().unwrap();
    parse_snapshot(
        &entry,
        &mut query.counters,
        &mut query.suspended,
        &mut query.cpu_times,
    )
    .unwrap();
    assert_eq!(query.cpu_times[&id].ticks, 210);
    assert_eq!(query.cpu_times[&id].cycles, 1_000_000);
    entry[8..16].copy_from_slice(&8192i64.to_le_bytes());
    entry[0x90..0x98].copy_from_slice(&12288u64.to_le_bytes());
    let (_, counters) = disk_counters(&entry).unwrap();
    query.counters.insert(id, counters);
    query.sampled_at = Some(Instant::now());
    assert_eq!(query.working_sets(id), Some((12288, 8192)));
    entry[8..16].copy_from_slice(&(-1i64).to_le_bytes());
    assert_eq!(disk_counters(&entry).unwrap().1.private_working_set, None);
    assert!(query.utility(id, Some(125.0), Some(10)).is_none());
    query.previous_cpu_times.insert(
        id,
        CpuAccounting {
            ticks: 110,
            cycles: 750_000,
        },
    );
    assert_eq!(query.cycle_percent(id, 4), None);
    query.cycle_span = Some(500_000);
    assert_eq!(query.cycle_percent(id, 4), Some(12.5));
    assert_eq!(query.cycle_percent(id, 0), None);
    query.busy_time = 190;
    assert_eq!(query.utility(id, Some(125.0), Some(10)), Some(62.5));
    assert_eq!(query.utility(id, None, Some(10)), None);
    assert_eq!(query.utility(id, Some(125.0), None), None);
    query
        .previous_cpu_times
        .insert(id, CpuAccounting::default());
    assert_eq!(query.utility(id, Some(125.0), Some(10)), None);
}

#[test]
fn process_snapshot_reads_disk_totals_after_the_threads() {
    let (entry, id) = test_record();
    let mut counters = HashMap::new();
    parse_snapshot(
        &entry,
        &mut counters,
        &mut HashMap::new(),
        &mut HashMap::new(),
    )
    .unwrap();
    assert_eq!(counters.len(), 1);
    assert_eq!(counters[&id].disk.bytes_in, 12_288);
    assert_eq!(counters[&id].disk.bytes_out, 24_576);
    let mut query = DiskQuery::load().unwrap();
    query.counters = counters;
    assert!(query.identity(id.pid).is_none());
    query.sampled_at = Some(Instant::now());
    assert_eq!(query.identity(id.pid), Some(id));
    assert_eq!(query.identity(u32::MAX), None);
}

#[test]
fn disk_parser_skips_records_without_the_extension() {
    let (mut entry, _) = test_record();
    let name_pointer =
        entry.as_ptr() as u64 + (PROCESS_HEADER_BYTES + 2 * THREAD_RECORD_BYTES) as u64;
    entry[0x40..0x48].copy_from_slice(&name_pointer.to_le_bytes());
    let mut counters = HashMap::new();
    parse_snapshot(
        &entry,
        &mut counters,
        &mut HashMap::new(),
        &mut HashMap::new(),
    )
    .unwrap();
    assert!(counters.is_empty());

    entry[..4].copy_from_slice(&8u32.to_le_bytes());
    assert!(
        parse_snapshot(
            &entry,
            &mut counters,
            &mut HashMap::new(),
            &mut HashMap::new()
        )
        .is_none()
    );
}

#[test]
fn snapshot_pages_are_decommitted_between_queries() {
    let mut buffer = SnapshotReservation::new().unwrap();
    let address = buffer.0.as_ptr();
    let state = || {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        assert_ne!(
            unsafe {
                VirtualQuery(
                    address.cast(),
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            },
            0
        );
        info.State
    };
    assert_eq!(state(), MEM_RESERVE);
    {
        let pages = buffer.commit(MIN_BUFFER_BYTES).unwrap();
        assert_eq!(pages.address(), address);
        assert_eq!(state(), MEM_COMMIT);
    }
    assert_eq!(state(), MEM_RESERVE);
}

#[test]
fn live_process_snapshot_counts_direct_disk_reads_and_writes() {
    let Some(mut query) = DiskQuery::load() else {
        return;
    };
    if !query.capture() {
        eprintln!("This Windows build does not expose the expected disk counter layout.");
        return;
    }
    let pid = std::process::id();
    let id = *query.counters.keys().find(|id| id.pid == pid).unwrap();
    let before = query.sample(id).unwrap().0;
    let mut in_job = 0;
    unsafe {
        assert_ne!(
            windows_sys::Win32::System::JobObjects::IsProcessInJob(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                std::ptr::null_mut(),
                &mut in_job
            ),
            0
        );
    }
    assert_eq!(query.job_id(id).map(|job| job != 0), Some(in_job != 0));
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp_file = std::env::temp_dir().join(format!("rust-task-manager-io-{pid}-{suffix}.tmp"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_DELETE_ON_CLOSE)
        .open(temp_file)
        .unwrap();

    const BLOCK_SIZE: usize = 64 * 1024;
    // Unbuffered I/O requires the data buffer to be sector-aligned.
    let mut buffer = SnapshotReservation::new().unwrap();
    let pages = buffer.commit(BLOCK_SIZE).unwrap();
    let bytes = unsafe { slice::from_raw_parts_mut(pages.address(), BLOCK_SIZE) };
    bytes.fill(0xab);
    file.write_all(bytes).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_exact(bytes).unwrap();
    assert!(query.capture());
    let after = query.sample(id).unwrap().0;
    assert!(after.bytes_in >= before.bytes_in + BLOCK_SIZE as u64);
    assert!(after.bytes_out >= before.bytes_out + BLOCK_SIZE as u64);
}
