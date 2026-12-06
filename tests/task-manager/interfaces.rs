use super::*;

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
