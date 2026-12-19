use super::*;

fn tcp(port: u16) -> Endpoint {
    Endpoint {
        pid: 42,
        local: ([127, 0, 0, 1], port).into(),
        remote: Some(([192, 0, 2, 1], 443).into()),
        status: "已建立",
    }
}

#[test]
fn leaving_connections_drops_rows_and_invalidates_the_outstanding_request() {
    let mut view = Connections::default();
    view.apply(
        [Ok(vec![tcp(8100)]), Err(5), Ok(vec![]), Ok(vec![])],
        &Owners::new(),
    );
    let epoch = view.epoch;
    view.busy = true;
    view.release();
    assert!(view.entries.is_empty() && view.errors.is_empty());
    assert!(view.busy && view.epoch != epoch);
    assert!(!view.loaded);
}

#[test]
fn idle_endpoints_keep_order_when_state_and_table_order_change() {
    let mut view = Connections::default();
    let mut owners = Owners::from([(42, ("浏览器".into(), Some(1536)))]);
    view.apply(
        [
            Ok(vec![tcp(8000), tcp(8001)]),
            Ok(vec![]),
            Ok(vec![]),
            Ok(vec![]),
        ],
        &owners,
    );
    owners.get_mut(&42).unwrap().1 = Some(0);
    let mut closing = tcp(8000);
    closing.status = "CLOSE_WAIT";
    view.apply(
        [
            Ok(vec![tcp(8100), tcp(8001), closing]),
            Ok(vec![]),
            Ok(vec![]),
            Ok(vec![]),
        ],
        &owners,
    );
    let rows = view.rows();
    assert_eq!(
        rows[0],
        [
            "浏览器",
            "42",
            "TCP IPv4",
            "127.0.0.1",
            "8000",
            "192.0.2.1",
            "443",
            "CLOSE_WAIT",
            "0.0 B/s"
        ]
    );
    assert_eq!(rows[1][4], "8001");
    assert_eq!(rows[2][4], "8100");
    assert_eq!(rows[0].len(), HEADERS.len());
}

#[test]
fn retains_only_failed_tables_and_clears_the_error_on_recovery() {
    let mut view = Connections::default();
    let owners = Owners::from([(42, ("应用".into(), None))]);
    let udp = Endpoint {
        remote: None,
        status: "已绑定",
        ..tcp(53)
    };
    view.apply(
        [Ok(vec![tcp(8100)]), Ok(vec![]), Ok(vec![udp]), Ok(vec![])],
        &owners,
    );
    view.apply([Ok(vec![]), Ok(vec![]), Err(5), Ok(vec![])], &Owners::new());
    let rows = view.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0],
        [
            "应用",
            "42",
            "UDP IPv4",
            "127.0.0.1",
            "53",
            "无固定对端",
            "不适用",
            "已绑定",
            "不可用"
        ]
    );
    assert!(view.message(1).contains("UDP IPv4 (5)"));
    view.apply([Ok(vec![]), Ok(vec![]), Ok(vec![]), Ok(vec![])], &owners);
    assert!(view.rows().is_empty());
    assert!(!view.message(0).contains("失败"));
}
