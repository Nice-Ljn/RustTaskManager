use std::{
    ptr::{null, null_mut},
    sync::Arc,
};
use windows_sys::{Win32::NetworkManagement::WiFi::*, core::GUID};

pub(super) type Connection = (Arc<str>, u32);

pub(super) fn connection(guid: &GUID) -> Option<Connection> {
    let (mut version, mut client) = (0, null_mut());
    if unsafe { WlanOpenHandle(2, null(), &mut version, &mut client) } != 0 {
        return None;
    }
    let (mut length, mut data) = (0, null_mut());
    let status = unsafe {
        WlanQueryInterface(
            client,
            guid,
            wlan_intf_opcode_current_connection,
            null(),
            &mut length,
            &mut data,
            null_mut(),
        )
    };
    let result = if status == 0
        && !data.is_null()
        && length as usize >= size_of::<WLAN_CONNECTION_ATTRIBUTES>()
    {
        metadata(unsafe { &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>() })
    } else {
        None
    };
    unsafe {
        if !data.is_null() {
            WlanFreeMemory(data);
        }
        WlanCloseHandle(client, null());
    }
    result
}

pub(super) fn metadata(info: &WLAN_CONNECTION_ATTRIBUTES) -> Option<Connection> {
    if info.isState != wlan_interface_state_connected {
        return None;
    }
    let assoc = &info.wlanAssociationAttributes;
    let bytes = assoc
        .dot11Ssid
        .ucSSID
        .get(..assoc.dot11Ssid.uSSIDLength as usize)?;
    if bytes.is_empty() || assoc.wlanSignalQuality > 100 {
        return None;
    }
    let ssid = match std::str::from_utf8(bytes) {
        Ok(s) if !s.chars().any(char::is_control) => s.to_owned(),
        _ => bytes.iter().map(|b| format!("{b:02X}")).collect(),
    };
    Some((ssid.into(), assoc.wlanSignalQuality))
}
