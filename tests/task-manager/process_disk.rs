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
    (entry, id)
}

#[test]
fn process_snapshot_reads_disk_totals_after_the_threads() {
    let (entry, id) = test_record();
    let mut counters = HashMap::new();
    parse_snapshot(&entry, &mut counters, &mut HashMap::new()).unwrap();
    assert_eq!(counters.len(), 1);
    assert_eq!(counters[&id].bytes_in, 12_288);
    assert_eq!(counters[&id].bytes_out, 24_576);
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
    parse_snapshot(&entry, &mut counters, &mut HashMap::new()).unwrap();
    assert!(counters.is_empty());

    entry[..4].copy_from_slice(&8u32.to_le_bytes());
    assert!(parse_snapshot(&entry, &mut counters, &mut HashMap::new()).is_none());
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
