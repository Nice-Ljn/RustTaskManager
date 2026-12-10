use super::*;
use crate::{
    model::{DeviceKind, NetworkTotals},
    panels::preferences::Preferences,
};
use std::{
    ptr::{null, null_mut},
    sync::Arc,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

#[test]
fn network_detail_window_tracks_the_selected_adapter_and_clears_on_disconnect() {
    let instance = unsafe { GetModuleHandleW(null()) };
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    assert_ne!(unsafe { InitCommonControlsEx(&controls) }, 0);
    let app = App::new(instance, Preferences::default());
    let mut device = Device::new(DeviceKind::Network, "selected", "Adapter 1");
    device.network_totals = Some(Arc::new(NetworkTotals {
        bytes: [12345, 9876],
        unicast: [12, 3],
        non_unicast: [1, 2],
        discarded: [3, 4],
        errors: [5, 6],
        mtu: 1500,
    }));
    let key = super::super::key(&device);
    app.state.borrow_mut().snapshot.devices.push(device);
    let state = State {
        app: &app,
        key: &key,
        previous: Cell::default(),
    };
    let layout = template();
    let window = unsafe {
        CreateDialogIndirectParamW(
            instance,
            layout.as_ptr().cast(),
            null_mut(),
            Some(dialog),
            &state as *const _ as LPARAM,
        )
    };
    assert!(!window.is_null());
    let list = unsafe { GetDlgItem(window, LIST) };
    let get = |row, col| {
        let mut text = [0; 256];
        let mut item = LVITEMW {
            iSubItem: col,
            pszText: text.as_mut_ptr(),
            cchTextMax: text.len() as i32,
            ..Default::default()
        };
        send(list, LVM_GETITEMTEXTW, row, &mut item as *mut _ as LPARAM);
        win::from_wide(&text)
    };
    let count = send(list, LVM_GETITEMCOUNT, 0, 0);
    assert!((0..count as usize).any(|i| get(i, 0) == "接收字节" && get(i, 1) == "12345"));
    app.state.borrow_mut().snapshot.devices =
        vec![Device::new(DeviceKind::Network, "other", "Adapter 2")];
    app.state.borrow_mut().snapshot.time = Some(Instant::now());
    send(window, WM_TIMER, 1, 0);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(get(0, 1), "适配器已断开");
    unsafe { DestroyWindow(window) };
}
