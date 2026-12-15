use super::*;

#[test]
fn system_disk_adjustment_uses_only_positive_physical_io_above_filesystem_bytes() {
    let rates = [Some(36.0), Some(64.0)];
    assert_eq!(system_disk_extra(rates, Some(70)), 30);
    assert_eq!(system_disk_extra(rates, Some(120)), 0);
    assert_eq!(system_disk_extra(rates, None), 100);
    assert_eq!(system_disk_extra([None, Some(64.0)], Some(70)), 0);
}

#[test]
fn process_counter_pid_parser_checks_decimal_and_overflow() {
    assert_eq!(decimal_pid(&[b'9' as u16, b'7' as u16]), Some(97));
    assert_eq!(decimal_pid(&[b'9' as u16; 10]), None);
    assert_eq!(decimal_pid(&[0x4e2d]), None);
}

#[test]
#[ignore = "local Windows PDH integration with one disposable 8 MiB write"]
fn live_io_headers() {
    use std::{
        io::{Seek, Write},
        os::windows::fs::OpenOptionsExt,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH,
    };
    const BLOCK_SIZE: usize = 65536;
    let storage = vec![0x55; 2 * BLOCK_SIZE];
    let offset = storage.as_ptr().align_offset(BLOCK_SIZE);
    let block = &storage[offset..offset + BLOCK_SIZE];
    let mut counters = Counters::open();
    let mut independent = null_mut();
    assert_eq!(
        unsafe {
            PdhAddEnglishCounterW(
                counters.query,
                wide(r"\PhysicalDisk(_Total)\% Idle Time").as_ptr(),
                0,
                &mut independent,
            )
        },
        0
    );
    let mut samples = Samples::default();
    let mut devices = Vec::new();
    let path = std::env::temp_dir().join(format!("rtm-io-check-{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH)
        .open(path)
        .unwrap();
    // A test executable already in the file cache can start with zero disk bytes.
    // Establish a measured baseline before checking the next collection interval.
    file.write_all(block).unwrap();
    file.rewind().unwrap();
    counters.collect(&mut devices, &mut samples, Instant::now());
    let mut query = crate::process_disk::DiskQuery::load().unwrap();
    assert!(query.capture());
    let me = query.identity(std::process::id()).unwrap();
    let (before, then) = query.sample(me).unwrap();
    assert!(before.bytes_out >= block.len() as u64);
    for _ in 0..128 {
        file.write_all(block).unwrap();
    }
    file.sync_all().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    devices.clear();
    counters.collect(&mut devices, &mut samples, Instant::now());
    assert!(query.capture());
    let (after, now) = query.sample(me).unwrap();
    let bytes =
        crate::process_disk::activity_bytes(before, after, now.duration_since(then)).unwrap();
    assert!(after.bytes_out - before.bytes_out >= 8 * 1024 * 1024);
    assert!(bytes > 0);
    assert!(
        counters.last_filesystem.is_some(),
        "filesystem disk counter"
    );
    let extra = samples.system_disk_extra;
    let mut reference = PDH_FMT_COUNTERVALUE::default();
    assert_eq!(
        unsafe {
            PdhGetFormattedCounterValue(
                independent,
                PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
                null_mut(),
                &mut reference,
            )
        },
        0
    );
    assert!(matches!(
        reference.CStatus,
        PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
    ));
    let busy = (100.0 - unsafe { reference.Anonymous.doubleValue }).clamp(0.0, 100.0);
    let actual = samples.disk_busy.unwrap();
    let per_disk: Vec<_> = devices
        .iter()
        .filter(|d| d.kind == DeviceKind::Disk)
        .filter_map(|d| d.value)
        .collect();
    assert!(!per_disk.is_empty());
    let mean = per_disk.iter().sum::<f64>() / per_disk.len() as f64;
    assert!((actual - mean).abs() < 0.01);
    if per_disk.len() == 1 {
        assert!((actual - busy).abs() < 0.01, "{actual} vs {busy}");
    }
    println!(
        "8 MiB write; disk busy {actual:.3}%, independent PDH total {busy:.3}%, test PID {bytes} bytes/cycle-second, additional System bytes {extra}"
    );
}

#[test]
#[ignore = "read-only Windows performance inventory for NUMA and available accelerator / WLAN providers"]
fn live_performance_inventory() {
    let mut counters = Counters::open();
    let mut samples = Samples::default();
    let mut devices = Vec::new();
    for _ in 0..2 {
        devices.clear();
        counters.collect(&mut devices, &mut samples, Instant::now());
        if samples.numa.is_empty() {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    assert!(
        !samples.numa.is_empty(),
        "Windows did not publish per-node CPU totals"
    );
    assert!(samples.numa.iter().all(|(_, v)| (0.0..=100.0).contains(v)));
    println!(
        "NUMA nodes {}, NPU adapters {}, Wi-Fi adapters with available connection details {}",
        samples.numa.len(),
        devices.iter().filter(|d| d.kind == DeviceKind::Npu).count(),
        devices.iter().filter(|d| d.wifi.is_some()).count()
    );
    if let Ok(value) = std::env::var("RTM_NPU_TEST_PID") {
        let pid = value.parse::<u32>().expect("the NPU workload PID");
        let deadline = Instant::now() + std::time::Duration::from_secs(12);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(650));
            devices.clear();
            counters.collect(&mut devices, &mut samples, Instant::now());
            if let Some((usage, engine)) = samples.npu_utilization.get(&pid) {
                assert!((0.0..=100.0).contains(usage) && *usage > 0.0);
                assert!(engine.starts_with("NPU "));
                println!("Confirmed workload PID {pid}: {usage:.1}% on {engine}");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no NPU engine reading for the active fixture PID"
            );
        }
    }
}
#[test]
fn processor_interrupt_accounting_bounds_the_counter_delta_to_the_interval() {
    let before = (10, 20, 300);
    assert_eq!(interrupt_delta((30, 40, 400), before), Some(20));
    assert_eq!(interrupt_delta((110, 50, 400), before), Some(100));
    assert_eq!(interrupt_delta((5, 40, 400), before), None);
}

#[test]
#[ignore = "samples the live Windows processor utility and per-process CPU timers"]
fn live_process_utility() {
    let mut query = crate::process_disk::DiskQuery::load().unwrap();
    let mut counters = Counters::open();
    let mut samples = Samples::default();
    let mut devices = Vec::new();
    counters.collect(&mut devices, &mut samples, Instant::now());
    assert!(query.capture());
    let id = query.identity(std::process::id()).unwrap();
    let start = Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(300) {
        std::hint::spin_loop();
    }
    std::thread::sleep(std::time::Duration::from_millis(800));
    devices.clear();
    counters.collect(&mut devices, &mut samples, Instant::now());
    assert!(query.capture());
    let measured = query
        .utility(id, samples.cpu_utility, samples.interrupt_ticks)
        .unwrap();
    println!(
        "Own CPU utility {measured:.3}%, system {:.3}%",
        samples.cpu_utility.unwrap()
    );
    assert!(measured > 0.0 && measured <= samples.cpu_utility.unwrap());
    let count = unsafe { windows_sys::Win32::System::Threading::GetActiveProcessorCount(u16::MAX) };
    let cycles = query.cycle_percent(id, count).unwrap();
    assert!(
        cycles > 0.0 && cycles <= 100.0,
        "own process cycles {cycles}"
    );
}
