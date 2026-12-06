use super::*;
use std::net::{Ipv4Addr, UdpSocket};
use std::os::windows::io::AsRawHandle;
use std::time::Duration;

use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

#[test]
fn network_rate_uses_both_directions_and_the_actual_interval() {
    let previous = TransferCounters {
        bytes_in: 100,
        bytes_out: 200,
    };
    let current = TransferCounters {
        bytes_in: 2600,
        bytes_out: 1700,
    };
    assert_eq!(
        current.rate_since(previous, Duration::from_secs(2)),
        Some(2000)
    );
    assert_eq!(current.rate_since(current, Duration::from_secs(2)), Some(0));
    assert_eq!(current.rate_since(previous, Duration::ZERO), None);
    assert_eq!(previous.rate_since(current, Duration::from_secs(2)), None);
}

#[test]
fn limited_process_handle_reads_loopback_bytes_without_etw() {
    let Some(query) = NetworkQuery::load() else {
        eprintln!("This Windows build does not expose process network counters.");
        return;
    };
    let process = crate::win::owned(unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, std::process::id())
    })
    .expect("open the test process with limited query rights");
    let receiver = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    receiver
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = receiver.local_addr().unwrap();
    let initial = query.read(process.as_raw_handle()).unwrap();
    let payload = [22; 1024];
    let mut buffer = [0; 1024];
    for _ in 0..4 {
        assert_eq!(sender.send_to(&payload, address).unwrap(), payload.len());
        assert_eq!(receiver.recv(&mut buffer).unwrap(), payload.len());
    }
    let current = query.read(process.as_raw_handle()).unwrap();
    assert!(current.bytes_in >= initial.bytes_in + 4096);
    assert!(current.bytes_out >= initial.bytes_out + 4096);
}
