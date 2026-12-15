mod wifi;
use std::collections::HashMap;
use std::ptr::{addr_of, null_mut};
use std::sync::Arc;
use std::time::Instant;

use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::{
    IfOperStatusUp, NdisPhysicalMediumBluetooth as MEDIUM_BLUETOOTH,
    NdisPhysicalMediumNative802_11 as MEDIUM_802_11, NdisPhysicalMediumWirelessLan as MEDIUM_WLAN,
    NdisPhysicalMediumWirelessWan as MEDIUM_WWAN,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

use crate::model::{Device, DeviceKind, NetworkInfo, NetworkTotals};
use crate::win::from_wide;

// FilterInterface is the second bit of InterfaceAndOperStatusFlags.
const FILTER_INTERFACE: u8 = 1 << 1;
const HARDWARE_INTERFACE: u8 = 1;
const ENDPOINT_INTERFACE: u8 = 1 << 7;

#[derive(Default)]
pub(super) struct Interfaces {
    active: HashMap<u64, Adapter>,
    generation: u64,
}

struct Adapter {
    id: Arc<str>,
    info: Arc<NetworkInfo>,
    last: Option<(Instant, u64, u64)>,
    wifi: Option<(Instant, Option<wifi::Connection>)>,
    generation: u64,
}

impl Interfaces {
    pub(super) fn collect(
        &mut self,
        devices: &mut Vec<Device>,
        limit: usize,
        now: Instant,
    ) -> (Option<f64>, Option<u64>) {
        let mut table = null_mut();
        if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
            return (None, None);
        }
        let table = Table(table);
        let connected = connected_interfaces();
        let primary = connected.as_ref().and_then(primary_interface);
        let mut utilization = None;
        let mut capacity = None;
        let addresses = addresses();
        self.generation = self.generation.wrapping_add(1);
        for row in table.rows().iter().filter(|row| visible(row)) {
            if devices.len() >= limit {
                break;
            }
            let luid = unsafe { row.InterfaceLuid.Value };
            let user_interface = connected.as_ref().map_or_else(
                || {
                    row.InterfaceAndOperStatusFlags._bitfield
                        & (HARDWARE_INTERFACE | ENDPOINT_INTERFACE)
                        != 0
                },
                |interfaces| interfaces.has_link(luid),
            );
            if !user_interface {
                continue;
            }
            let name = from_wide(&row.Alias);
            let description = from_wide(&row.Description);
            let receive_link = link_speed(row.ReceiveLinkSpeed);
            let transmit_link = link_speed(row.TransmitLinkSpeed);
            if primary == Some(luid) {
                // Process counters provide combined bytes, not per-interface
                // directions. Do not invent a common capacity for asymmetric links.
                capacity = receive_link
                    .zip(transmit_link)
                    .filter(|(rx, tx)| rx == tx)
                    .map(|(rx, _)| rx);
            }
            let link_type = link_type(row);
            let hardware_interface =
                row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0;
            let (ipv4, ipv6) = addresses.get(&luid).cloned().unwrap_or_default();
            let physical_address = row
                .PhysicalAddress
                .get(..row.PhysicalAddressLength as usize)
                .unwrap_or_default()
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join("-");
            let info = || {
                Arc::new(NetworkInfo {
                    link_type,
                    hardware_interface,
                    name: if name.is_empty() {
                        Arc::from(description.as_str())
                    } else {
                        Arc::from(name.as_str())
                    },
                    description: Arc::from(description.as_str()),
                    receive_link,
                    transmit_link,
                    ipv4: Arc::from(ipv4.as_str()),
                    ipv6: Arc::from(ipv6.as_str()),
                    physical_address: Arc::from(physical_address.as_str()),
                })
            };
            let adapter = self.active.entry(luid).or_insert_with(|| Adapter {
                id: Arc::from(format!("{luid:016x}")),
                info: info(),
                wifi: None,
                last: None,
                generation: self.generation,
            });
            if adapter.info.name.as_ref() != if name.is_empty() { &description } else { &name }
                || adapter.info.description.as_ref() != description
                || adapter.info.link_type != link_type
                || adapter.info.hardware_interface != hardware_interface
                || adapter.info.receive_link != receive_link
                || adapter.info.transmit_link != transmit_link
                || adapter.info.ipv4.as_ref() != ipv4
                || adapter.info.ipv6.as_ref() != ipv6
                || adapter.info.physical_address.as_ref() != physical_address
            {
                adapter.info = info();
            }
            let mut device = Device::new(
                DeviceKind::Network,
                adapter.id.clone(),
                adapter.info.name.clone(),
            );
            if link_type == "Wi-Fi" {
                if adapter
                    .wifi
                    .as_ref()
                    .is_none_or(|(at, _)| now.saturating_duration_since(*at).as_secs() >= 5)
                {
                    adapter.wifi = Some((now, wifi::connection(&row.InterfaceGuid)));
                }
                device.wifi = adapter.wifi.as_ref().and_then(|(_, value)| value.clone());
            }
            device.network = Some(adapter.info.clone());
            device.network_totals = Some(Arc::new(NetworkTotals {
                bytes: [row.InOctets, row.OutOctets],
                unicast: [row.InUcastPkts, row.OutUcastPkts],
                non_unicast: [row.InNUcastPkts, row.OutNUcastPkts],
                discarded: [row.InDiscards, row.OutDiscards],
                errors: [row.InErrors, row.OutErrors],
                mtu: row.Mtu,
            }));
            if let Some((previous, incoming, outgoing)) =
                adapter.last.replace((now, row.InOctets, row.OutOctets))
            {
                let elapsed = now.saturating_duration_since(previous).as_secs_f64();
                device.incoming = rate(row.InOctets, incoming, elapsed);
                device.outgoing = rate(row.OutOctets, outgoing, elapsed);
                device.value = device.incoming.zip(device.outgoing).map(|(rx, tx)| rx + tx);
                if primary == Some(luid) {
                    utilization = link_utilization(
                        device.incoming,
                        receive_link,
                        device.outgoing,
                        transmit_link,
                    );
                }
            }
            adapter.generation = self.generation;
            devices.push(device);
        }
        self.active
            .retain(|_, adapter| adapter.generation == self.generation);
        (utilization, capacity)
    }
}

fn visible(row: &MIB_IF_ROW2) -> bool {
    row.OperStatus == IfOperStatusUp
        && row.InterfaceAndOperStatusFlags._bitfield & FILTER_INTERFACE == 0
        && !matches!(row.Type, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL)
}

fn link_speed(bits: u64) -> Option<u64> {
    (bits > 0 && bits != u64::MAX).then_some(bits)
}

fn link_type(row: &MIB_IF_ROW2) -> &'static str {
    match row.PhysicalMediumType {
        MEDIUM_802_11 | MEDIUM_WLAN => "Wi-Fi",
        MEDIUM_WWAN => crate::i18n::text("移动网络"),
        MEDIUM_BLUETOOTH => crate::i18n::text("蓝牙"),
        _ => match row.Type {
            IF_TYPE_IEEE80211 => "Wi-Fi",
            IF_TYPE_ETHERNET_CSMACD => crate::i18n::text("以太网"),
            IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => crate::i18n::text("移动网络"),
            _ => crate::i18n::text("网络"),
        },
    }
}

fn rate(current: u64, previous: u64, elapsed: f64) -> Option<f64> {
    (elapsed > 0.0).then_some(())?;
    Some(current.checked_sub(previous)? as f64 / elapsed)
}

fn link_utilization(
    rx: Option<f64>,
    rx_bps: Option<u64>,
    tx: Option<f64>,
    tx_bps: Option<u64>,
) -> Option<f64> {
    let direction = |bytes: Option<f64>, bits: Option<u64>| {
        let bytes = bytes.filter(|v| v.is_finite() && *v >= 0.0)?;
        Some(bytes * 800.0 / link_speed(bits?)? as f64)
    };
    Some(
        direction(rx, rx_bps)?
            .max(direction(tx, tx_bps)?)
            .min(100.0),
    )
}

fn primary_interface(interfaces: &Table<MIB_IPINTERFACE_TABLE>) -> Option<u64> {
    let mut ptr = null_mut();
    if unsafe { GetIpForwardTable2(AF_UNSPEC, &mut ptr) } != 0 || ptr.is_null() {
        return None;
    }
    let routes = Table(ptr);
    let rows = unsafe {
        std::slice::from_raw_parts(
            addr_of!((*routes.0).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*routes.0).NumEntries as usize,
        )
    };
    primary_route(rows.iter().filter_map(|r| {
        if r.DestinationPrefix.PrefixLength != 0 || r.Loopback || r.ValidLifetime == 0 {
            return None;
        }
        let luid = unsafe { r.InterfaceLuid.Value };
        let family = unsafe { r.DestinationPrefix.Prefix.si_family };
        let interface = interfaces.rows().iter().find(|i| {
            i.Family == family && i.Connected && unsafe { i.InterfaceLuid.Value } == luid
        })?;
        Some((
            family,
            u64::from(r.Metric) + u64::from(interface.Metric),
            luid,
        ))
    }))
}

// IPv4 and IPv6 metrics are only comparable within their own family.
// A tie or different winners leave the primary adapter unknown.
fn primary_route(rows: impl Iterator<Item = (u16, u64, u64)>) -> Option<u64> {
    let mut best = [None::<(u64, Option<u64>)>; 2];
    for (family, cost, luid) in rows {
        let slot = match family {
            AF_INET => &mut best[0],
            AF_INET6 => &mut best[1],
            _ => continue,
        };
        match *slot {
            Some((min, _)) if cost > min => {}
            Some((min, winner)) if cost == min && winner != Some(luid) => *slot = Some((min, None)),
            Some((min, _)) if cost == min => {}
            _ => *slot = Some((cost, Some(luid))),
        }
    }
    match best {
        [Some((_, a)), Some((_, b))] if a == b => a,
        [Some((_, a)), None] | [None, Some((_, a))] => a,
        _ => None,
    }
}

fn connected_interfaces() -> Option<Table<MIB_IPINTERFACE_TABLE>> {
    let mut table = null_mut();
    // The IP table excludes internal switch ports and WAN miniports without
    // a connected IPv4 or IPv6 interface, while retaining virtual adapters.
    if unsafe { GetIpInterfaceTable(AF_UNSPEC, &mut table) } != 0 || table.is_null() {
        return None;
    }
    Some(Table(table))
}

fn addresses() -> HashMap<u64, (String, String)> {
    let mut table = null_mut();
    let mut result: HashMap<u64, (String, String)> = HashMap::new();
    if unsafe { GetUnicastIpAddressTable(AF_UNSPEC, &mut table) } != 0 || table.is_null() {
        return result;
    }
    let table = Table(table);
    let rows = unsafe {
        std::slice::from_raw_parts(
            addr_of!((*table.0).Table).cast::<MIB_UNICASTIPADDRESS_ROW>(),
            (*table.0).NumEntries as usize,
        )
    };
    for row in rows {
        let Some(address) = address_text(&row.Address) else {
            continue;
        };
        let entry = result
            .entry(unsafe { row.InterfaceLuid.Value })
            .or_default();
        let text = if unsafe { row.Address.si_family } == AF_INET {
            &mut entry.0
        } else {
            &mut entry.1
        };
        if !text.is_empty() {
            text.push_str(", ");
        }
        text.push_str(&address);
    }
    result
}

fn address_text(
    address: &windows_sys::Win32::Networking::WinSock::SOCKADDR_INET,
) -> Option<String> {
    // The family selects the active union member. Addresses are stored in network byte order.
    unsafe {
        match address.si_family {
            AF_INET => Some(
                std::net::Ipv4Addr::from(address.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes())
                    .to_string(),
            ),
            AF_INET6 => {
                let ip = std::net::Ipv6Addr::from(address.Ipv6.sin6_addr.u.Byte);
                let scope = address.Ipv6.Anonymous.sin6_scope_id;
                Some(if scope == 0 {
                    ip.to_string()
                } else {
                    format!("{ip}%{scope}")
                })
            }
            _ => None,
        }
    }
}

struct Table<T>(*mut T);

impl Table<MIB_IF_TABLE2> {
    fn rows(&self) -> &[MIB_IF_ROW2] {
        // GetIfTable2 allocates NumEntries aligned records after the header.
        unsafe {
            std::slice::from_raw_parts(
                addr_of!((*self.0).Table).cast::<MIB_IF_ROW2>(),
                (*self.0).NumEntries as usize,
            )
        }
    }
}

impl Table<MIB_IPINTERFACE_TABLE> {
    fn rows(&self) -> &[MIB_IPINTERFACE_ROW] {
        // GetIpInterfaceTable allocates NumEntries aligned records after the header.
        unsafe {
            std::slice::from_raw_parts(
                addr_of!((*self.0).Table).cast::<MIB_IPINTERFACE_ROW>(),
                (*self.0).NumEntries as usize,
            )
        }
    }
    fn has_link(&self, luid: u64) -> bool {
        self.rows()
            .iter()
            .any(|row| row.Connected && unsafe { row.InterfaceLuid.Value } == luid)
    }
}

impl<T> Drop for Table<T> {
    fn drop(&mut self) {
        unsafe { FreeMibTable(self.0.cast()) };
    }
}
#[cfg(test)]
#[path = "../../../tests/task-manager/interfaces.rs"]
mod tests;
