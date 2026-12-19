use super::*;

#[test]
fn tcp_filters_by_pid_decodes_ports_and_omits_remote_for_listeners() {
    let local = u32::from_ne_bytes([127, 0, 0, 1]);
    let remote = u32::from_ne_bytes([192, 0, 2, 11]);
    let port = 8000u16.to_be() as u32;
    let peer = 443u16.to_be() as u32;
    let mut table = vec![3];
    table.extend([5, local, port, remote, peer, 13]);
    table.extend([5, local, port, remote, peer, 42]);
    table.extend([2, local, port, remote, peer, 42]);
    let rows = describe(&table, "TCP IPv4", true, AF_INET, 42).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].1, "已建立 127.0.0.1:8000 → 192.0.2.11:443");
    assert_eq!(rows[2].1, "监听 127.0.0.1:8000");
    table.pop();
    assert!(describe(&table, "TCP IPv4", true, AF_INET, 42).is_err());
}

#[test]
fn udp_v6_keeps_scope_and_reports_truncation() {
    let mut table = vec![LIMIT as u32 + 1];
    for _ in 0..=LIMIT {
        table.extend([
            0xfe80_0000u32.to_be(),
            0,
            0,
            1u32.to_be(),
            7u32.to_be(),
            53u16.to_be() as u32,
            21,
        ]);
    }
    let rows = describe(&table, "UDP IPv6", false, AF_INET6, 21).unwrap();
    assert_eq!(rows.len(), LIMIT + 1);
    assert!(rows[0].1.contains("省略 1 项"));
    assert_eq!(rows[1].1, "[fe80::1%7]:53");
}

#[test]
fn rejects_unverified_process_identity() {
    let rows = inspect(ProcessId {
        pid: std::process::id(),
        started: 0,
    });
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "网络端点");
}
