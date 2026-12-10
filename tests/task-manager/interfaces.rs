use super::*;

#[test]
fn primary_route_requires_an_unambiguous_connected_default() {
    let select = |rows: &[(u16, u64, u64)]| primary_route(rows.iter().copied());
    assert_eq!(select(&[]), None);
    assert_eq!(
        select(&[(AF_INET, 25, 4), (AF_INET, 5, 2), (AF_INET6, 45, 2)]),
        Some(2)
    );
    assert_eq!(select(&[(AF_INET, 5, 2), (AF_INET6, 1, 3)]), None);
    assert_eq!(
        select(&[(AF_INET, 5, 2), (AF_INET, 5, 3), (AF_INET, 5, 3)]),
        None
    );
    assert_eq!(
        select(&[(AF_INET, 5, 2), (AF_INET, 5, 3), (AF_INET, 4, 1)]),
        Some(1)
    );
    assert_eq!(select(&[(AF_INET6, 5, 3), (AF_INET6, 5, 3)]), Some(3));
}

#[test]
fn link_load_uses_directional_speed_not_a_process_share() {
    // 1.25 MB/s in and out on full-duplex 100/10 Mb/s links: 10% RX, 100% TX.
    let load = |rx, tx| link_utilization(rx, Some(100_000_000), tx, Some(10_000_000));
    assert_eq!(load(Some(1_250_000.0), Some(125_000.0)), Some(10.0));
    assert_eq!(load(Some(1_250_000.0), Some(1_250_000.0)), Some(100.0));
    assert_eq!(load(Some(0.0), Some(0.0)), Some(0.0));
    assert_eq!(load(None, Some(0.0)), None);
    assert_eq!(
        link_utilization(Some(0.0), Some(u64::MAX), Some(0.0), Some(10)),
        None
    );
}

#[test]
fn ip_addresses_preserve_network_byte_order_and_ipv6_scope() {
    use windows_sys::Win32::Networking::WinSock::*;
    let mut address = SOCKADDR_INET::default();
    address.Ipv4.sin_family = AF_INET;
    address.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes([192, 0, 2, 7]);
    assert_eq!(address_text(&address).as_deref(), Some("192.0.2.7"));
    address = SOCKADDR_INET::default();
    address.Ipv6.sin6_family = AF_INET6;
    address.Ipv6.sin6_addr.u.Byte = std::net::Ipv6Addr::LOCALHOST.octets();
    address.Ipv6.Anonymous.sin6_scope_id = 4;
    assert_eq!(address_text(&address).as_deref(), Some("::1%4"));
}

#[test]
fn network_rate_uses_each_interface_counter_and_handles_resets() {
    assert_eq!(rate(1500, 1000, 2.0), Some(250.0));
    assert_eq!(rate(1000, 1000, 0.5), Some(0.0));
    assert_eq!(rate(100, 1000, 1.0), None);
    assert_eq!(rate(1500, 1000, 0.0), None);
}

#[test]
fn sidebar_uses_active_interfaces_and_driver_reported_link_type() {
    let mut row = MIB_IF_ROW2 {
        OperStatus: IfOperStatusUp,
        Type: IF_TYPE_ETHERNET_CSMACD,
        ..Default::default()
    };
    assert!(visible(&row));
    assert_eq!(link_type(&row), "以太网");
    row.PhysicalMediumType = MEDIUM_802_11;
    assert_eq!(link_type(&row), "Wi-Fi");
    row.InterfaceAndOperStatusFlags._bitfield = FILTER_INTERFACE;
    assert!(!visible(&row));
    row.InterfaceAndOperStatusFlags._bitfield = 0;
    row.Type = IF_TYPE_SOFTWARE_LOOPBACK;
    assert!(!visible(&row));
}

#[test]
fn wifi_connection_uses_reported_ssid_length_and_signal_quality() {
    use windows_sys::Win32::NetworkManagement::WiFi::*;
    let mut info = WLAN_CONNECTION_ATTRIBUTES {
        isState: wlan_interface_state_connected,
        ..Default::default()
    };
    info.wlanAssociationAttributes.dot11Ssid.ucSSID[..3].copy_from_slice(b"Lab");
    info.wlanAssociationAttributes.dot11Ssid.uSSIDLength = 3;
    info.wlanAssociationAttributes.wlanSignalQuality = 78;
    assert_eq!(wifi::metadata(&info), Some(("Lab".into(), 78)));
    info.wlanAssociationAttributes.dot11Ssid.ucSSID[0] = 0xff;
    assert_eq!(wifi::metadata(&info), Some(("FF6162".into(), 78)));
    info.wlanAssociationAttributes.dot11Ssid.uSSIDLength = 33;
    assert!(wifi::metadata(&info).is_none());
    info.isState = wlan_interface_state_disconnected;
    assert!(wifi::metadata(&info).is_none());
}
