use super::*;
use crate::model::Group;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_DOWN, VK_RETURN, VK_UP};

pub(super) struct Window(pub(super) HWND);

struct TestPreferences;

impl Drop for TestPreferences {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyW};
        let path = win::wide(crate::panels::preferences::settings_path());
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

#[track_caller]
pub(super) fn wait_for(timeout: Duration, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    let mut message = MSG::default();
    while Instant::now() < deadline {
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe { DispatchMessageW(&message) };
        }
        if ready() {
            return;
        }
        thread::sleep(Duration::from_millis(15));
    }
    panic!("the sampled data did not arrive within {timeout:?}");
}

#[test]
fn windows_update_filter_sort_and_switch_pages_using_live_samples() {
    let _preferences = TestPreferences;
    crate::panels::preferences::reset().unwrap();
    let app = Box::new(App::new(
        unsafe { GetModuleHandleW(null()) },
        Preferences::default(),
    ));
    let window = Window(create_window(&app).expect("create the native window"));
    assert_eq!(win::window_text(window.0), TITLE);

    // Give the test window a visible Win32 style outside the display area.
    let mut bounds = RECT::default();
    assert_ne!(unsafe { GetWindowRect(window.0, &mut bounds) }, 0);
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let x = left - (bounds.right - bounds.left) - 32;
    assert_ne!(
        unsafe {
            SetWindowPos(
                window.0,
                null_mut(),
                x,
                bounds.top,
                0,
                0,
                SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        },
        0
    );
    app.start_sampler(window.0).unwrap();
    let c = app.controls.get().unwrap();
    let visible = |control| unsafe { IsWindowVisible(control) != 0 };
    assert_eq!(
        send(c.navigation, LB_GETCOUNT, 0, 0),
        Page::ALL.len() as isize
    );
    assert_eq!(win::window_text(c.heading), "进程");
    assert!(visible(c.search) && visible(c.list));
    assert!(!visible(c.end) && !visible(c.devices));
    wait_for(Duration::from_secs(20), || {
        send(c.list, LVM_GETITEMCOUNT, 0, 0) > 1 && app.state.borrow().snapshot.memory.total > 0
    });
    let first = app.state.borrow().snapshot.time;
    {
        // Two real child windows within a hidden parent let us verify z-order
        // and show states without maximizing a window on the user's desktop.
        let create = |parent, style| {
            Window(unsafe {
                CreateWindowExW(
                    0,
                    w!("STATIC"),
                    w!("Test"),
                    style,
                    0,
                    0,
                    120,
                    80,
                    parent,
                    null_mut(),
                    app.instance,
                    null(),
                )
            })
        };
        let container = create(null_mut(), WS_POPUP);
        let first = create(
            container.0,
            WS_CHILD | WS_VISIBLE | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
        );
        let second = create(
            container.0,
            WS_CHILD | WS_VISIBLE | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
        );
        assert!(!first.0.is_null() && !second.0.is_null());
        let id = app
            .state
            .borrow()
            .snapshot
            .processes
            .iter()
            .find(|p| p.id.pid == std::process::id())
            .unwrap()
            .id;
        for (hwnd, action) in [
            (first.0, actions::WindowAction::Front),
            (second.0, actions::WindowAction::Front),
        ] {
            actions::window_action(id, hwnd, action).unwrap();
            assert_eq!(unsafe { GetTopWindow(container.0) }, hwnd);
        }
        actions::window_action(id, first.0, actions::WindowAction::Minimize).unwrap();
        wait_for(Duration::from_secs(2), || unsafe { IsIconic(first.0) } != 0);
        assert_eq!(unsafe { IsIconic(second.0) }, 0);
        actions::window_action(id, first.0, actions::WindowAction::Maximize).unwrap();
        wait_for(Duration::from_secs(2), || unsafe { IsZoomed(first.0) } != 0);
        assert_eq!(unsafe { IsZoomed(second.0) }, 0);
        assert!(
            actions::window_action(
                ProcessId { started: 0, ..id },
                second.0,
                actions::WindowAction::Minimize
            )
            .is_err()
        );
    }
    app.command(REFRESH, 0);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.time != first
    });

    // The actual report control returns widths in physical pixels. Save once at
    // 96 DPI, then restore on scaled displays without overwriting the saved DIP width.
    let widths = Window(unsafe {
        CreateWindowExW(
            0,
            WC_LISTVIEWW,
            null(),
            WS_CHILD | LVS_REPORT,
            0,
            0,
            500,
            120,
            window.0,
            null_mut(),
            app.instance,
            null(),
        )
    });
    assert!(!widths.0.is_null());
    for i in 0..2 {
        let column = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx: 80,
            ..Default::default()
        };
        send(
            widths.0,
            LVM_INSERTCOLUMNW,
            i,
            &column as *const _ as LPARAM,
        );
    }
    let mut grid = layout_settings::Grid::default();
    grid.apply(widths.0, Page::Settings, [4, 9].into_iter(), 96);
    send(widths.0, LVM_SETCOLUMNWIDTH, 1, 214);
    grid.save(96);
    for (dpi, expected) in [(144, 321), (192, 428), (96, 214)] {
        grid.apply(widths.0, Page::Settings, [4, 9].into_iter(), dpi);
        assert_eq!(send(widths.0, LVM_GETCOLUMNWIDTH, 1, 0), expected);
        grid.save(dpi);
    }
    drop(widths);
    let header = send(c.list, LVM_GETHEADER, 0, 0) as HWND;
    let mut bounds = RECT::default();
    assert_ne!(unsafe { GetClientRect(header, &mut bounds) }, 0);
    assert_eq!(bounds.bottom, scale(processes::HEADER_HEIGHT, app.dpi()));

    assert_eq!(send(header, HDM_GETITEMCOUNT, 0, 0), 9);
    app.command(435, 0); // NPU, through the header menu command.
    assert_eq!(send(header, HDM_GETITEMCOUNT, 0, 0), 10);
    assert!(
        processes::View::default()
            .columns
            .contains(&crate::model::Column::Npu)
    );
    app.command(435, 0);
    assert_eq!(send(header, HDM_GETITEMCOUNT, 0, 0), 9);
    let item_count = send(c.list, LVM_GETITEMCOUNT, 0, 0);
    let group_selection = LVITEMW {
        state: LVIS_SELECTED | LVIS_FOCUSED,
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        ..Default::default()
    };
    send(
        c.list,
        LVM_SETITEMSTATE,
        0,
        (&group_selection as *const LVITEMW) as LPARAM,
    );
    let mut click = NMITEMACTIVATE {
        hdr: NMHDR {
            hwndFrom: c.list,
            idFrom: LIST as usize,
            code: NM_CLICK,
        },
        iItem: 0,
        ptAction: POINT {
            x: scale(18, app.dpi()),
            y: bounds.bottom + scale(8, app.dpi()),
        },
        ..Default::default()
    };
    send(
        window.0,
        WM_NOTIFY,
        LIST as usize,
        (&click as *const NMITEMACTIVATE) as LPARAM,
    );
    let collapsed = send(c.list, LVM_GETITEMCOUNT, 0, 0);
    assert!(collapsed < item_count);
    assert_eq!(
        send(c.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as LPARAM),
        0
    );
    assert!(!visible(c.end));
    click.hdr.code = NM_DBLCLK;
    send(
        window.0,
        WM_NOTIFY,
        LIST as usize,
        (&click as *const NMITEMACTIVATE) as LPARAM,
    );
    assert_eq!(send(c.list, LVM_GETITEMCOUNT, 0, 0), collapsed);
    let key = NMLVKEYDOWN {
        hdr: NMHDR {
            hwndFrom: c.list,
            idFrom: LIST as usize,
            code: LVN_KEYDOWN,
        },
        wVKey: VK_RETURN,
        ..Default::default()
    };
    send(
        window.0,
        WM_NOTIFY,
        LIST as usize,
        (&key as *const NMLVKEYDOWN) as LPARAM,
    );
    assert_eq!(send(c.list, LVM_GETITEMCOUNT, 0, 0), item_count);

    let host = app
        .state
        .borrow()
        .snapshot
        .processes
        .iter()
        .find(|p| !p.services.is_empty())
        .cloned();
    if let Some(host) = host {
        win::set_text(c.search, &host.id.pid.to_string());
        let name = host.services[0].display.as_ref();
        let name_at = |index: usize| {
            let mut text = [0u16; 512];
            let mut item = LVITEMW {
                iSubItem: 0,
                pszText: text.as_mut_ptr(),
                cchTextMax: text.len() as i32,
                ..Default::default()
            };
            send(
                c.list,
                LVM_GETITEMTEXTW,
                index,
                &mut item as *mut _ as LPARAM,
            );
            win::from_wide(&text).trim().to_owned()
        };
        let service = (0..send(c.list, LVM_GETITEMCOUNT, 0, 0) as usize)
            .find(|&i| name_at(i) == name)
            .unwrap();
        processes::select(c.list, service, true);
        let before = app.state.borrow().snapshot.time;
        app.command(REFRESH, 0);
        wait_for(Duration::from_secs(20), || {
            app.state.borrow().snapshot.time != before
        });
        assert_eq!(name_at(processes::selected_index(c.list).unwrap()), name);
        win::set_text(c.search, "");
    }
    let shell = actions::desktop_shell_pid();
    if shell != 0 {
        win::set_text(c.search, &shell.to_string());
        let found = (0..send(c.list, LVM_GETITEMCOUNT, 0, 0)).any(|i| {
            processes::select(c.list, i as usize, true);
            processes::selection(&app).is_some_and(|p| p.id.pid == shell && p.desktop_shell)
        });
        assert!(found);
        app.button_state();
        assert_eq!(win::window_text(c.end), "重新启动");
    }
    win::set_text(c.search, &std::process::id().to_string());
    assert!(send(c.list, LVM_GETITEMCOUNT, 0, 0) >= 2);
    let item = LVITEMW {
        state: LVIS_SELECTED,
        stateMask: LVIS_SELECTED,
        ..Default::default()
    };
    send(
        c.list,
        LVM_SETITEMSTATE,
        0,
        (&item as *const LVITEMW) as LPARAM,
    );
    assert!(!visible(c.end), "group rows cannot be ended");
    let own_id = app
        .state
        .borrow()
        .snapshot
        .processes
        .iter()
        .find(|p| p.id.pid == std::process::id())
        .unwrap()
        .id;
    processes::refresh(&app, Some(own_id), true);
    let own_process = processes::selection(&app).expect("find this process by PID");
    assert!(visible(c.end));
    assert_eq!(own_process.id.pid, std::process::id());
    assert_eq!(own_process.group, Group::App);
    assert_eq!(own_process.window, window.0 as isize);
    let mut label = RECT {
        left: LVIR_LABEL as i32,
        ..Default::default()
    };
    assert_ne!(
        send(
            c.list,
            LVM_GETITEMRECT,
            processes::selected_index(c.list).unwrap(),
            (&mut label as *mut RECT) as LPARAM
        ),
        0
    );
    assert!(
        label.left >= scale(51, app.dpi()) && label.bottom - label.top >= scale(33, app.dpi()),
        "process rows need space for the expander, icon, and vertical padding"
    );
    icons::tests::verify_list_repaints_transparent_icon(&app, &own_process);
    let state = app.state.borrow();
    let disk_counters = state.snapshot.disk_via_process_counters;
    let network_counters = state.snapshot.network_via_process_counters;
    drop(state);
    if disk_counters {
        assert!(own_process.disk.is_some());
    }
    if network_counters {
        assert!(own_process.network.is_some());
        assert!(!win::window_text(c.status).contains("进程磁盘和网络"));
    }
    if disk_counters && network_counters {
        assert!(!win::window_text(c.status).contains("需要系统跟踪权限"));
    }

    let sort = NMLISTVIEW {
        hdr: NMHDR {
            hwndFrom: c.list,
            idFrom: LIST as usize,
            code: LVN_COLUMNCLICK,
        },
        iSubItem: 4,
        ..Default::default()
    };
    send(
        window.0,
        WM_NOTIFY,
        LIST as usize,
        (&sort as *const NMLISTVIEW) as LPARAM,
    );
    assert_eq!(
        processes::selection(&app).unwrap().id.pid,
        std::process::id()
    );

    send(c.navigation, WM_KEYDOWN, VK_DOWN as usize, 0);
    assert_eq!(send(c.navigation, LB_GETCURSEL, 0, 0), 1);
    assert_eq!(win::window_text(c.heading), "性能");
    assert!(visible(c.devices) && visible(c.graph));
    assert!(!visible(c.search) && !visible(c.end));
    assert!(send(c.devices, LB_GETCOUNT, 0, 0) >= 2);
    let cpu = win::window_text(c.details);
    assert!(cpu.contains("逻辑处理器") && cpu.contains("插槽") && cpu.contains("内核"));
    assert!(cpu.contains("L1 缓存") && cpu.contains("L2 缓存") && cpu.contains("虚拟化"));
    assert_eq!(
        send(c.devices, LB_GETITEMHEIGHT, 0, 0),
        scale(performance::DEVICE_ROW_HEIGHT, app.dpi()) as isize,
    );
    send(c.devices, LB_SETCURSEL, 1, 0);
    send(
        window.0,
        WM_COMMAND,
        usize::from(DEVICES) | (LBN_SELCHANGE as usize) << 16,
        c.devices as LPARAM,
    );
    app.command(DEVICES, LBN_DBLCLK as u16);
    assert!(visible(c.devices));
    for hidden in [
        c.graph,
        c.navigation,
        c.details,
        c.run,
        c.heading,
        c.device_title,
    ] {
        assert!(!visible(hidden));
    }
    assert_eq!(send(c.devices, LB_GETCURSEL, 0, 0), 1);
    app.command(SIDEBAR_GRAPHS, 0);
    assert_eq!(
        crate::panels::preferences::read_view("SidebarGraphsV1"),
        [0]
    );
    app.command(SIDEBAR_GRAPHS, 0);
    let full_position = crate::panels::preferences::read_view("WindowPlacementV1");
    let dpi = app.dpi();
    unsafe {
        SetWindowPos(
            window.0,
            null_mut(),
            0,
            0,
            scale(320, dpi),
            scale(180, dpi),
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    assert!(app.client().right < scale(MIN_CLIENT.0, dpi));
    app.command(SIDEBAR_SUMMARY, 0);
    assert!(app.client().right >= scale(MIN_CLIENT.0, dpi));
    assert!(app.client().bottom >= scale(MIN_CLIENT.1, dpi));
    assert_eq!(
        crate::panels::preferences::read_view("WindowPlacementV1"),
        full_position
    );
    assert_ne!(
        crate::panels::preferences::read_view("SummaryWindowPlacementV1"),
        full_position
    );
    assert!(visible(c.devices) && visible(c.graph) && visible(c.navigation));
    app.command(SUMMARY, 0);
    assert!(visible(c.graph) && !visible(c.devices) && !visible(c.navigation));
    app.command(SUMMARY, 0);
    let memory = win::window_text(c.details);
    assert!(memory.contains("已压缩"));
    assert!(memory.contains("已提交") && memory.contains("提交上限"));
    assert_eq!(
        win::window_text(c.device_title).lines().next(),
        Some("内存")
    );
    assert!(memory.contains("内存组合") && memory.contains("硬件保留的内存"));
    assert!(memory.contains("已使用的插槽") && memory.contains("外形规格"));
    {
        let state = app.state.borrow();
        if let Some(composition) = state.snapshot.memory.composition {
            assert_eq!(
                composition.bytes().iter().sum::<u64>(),
                state.snapshot.memory.total
            );
            assert!(
                memory.contains("已修改") && memory.contains("备用") && memory.contains("空闲")
            );
        }
    }

    let dpi = app.dpi();
    let mut size = RECT {
        right: scale(MIN_CLIENT.0, dpi),
        bottom: scale(MIN_CLIENT.1, dpi),
        ..Default::default()
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut size, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
        assert_ne!(
            SetWindowPos(
                window.0,
                null_mut(),
                0,
                0,
                size.right - size.left,
                size.bottom - size.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            ),
            0
        );
    }
    let bounds_of = |control| {
        let mut rect = RECT::default();
        assert_ne!(unsafe { GetWindowRect(control, &mut rect) }, 0);
        rect
    };
    let devices = bounds_of(c.devices);
    let plot = bounds_of(c.graph);
    let metrics = bounds_of(c.details);
    assert!(bounds_of(c.navigation).right < devices.left && devices.right < plot.left);
    assert!(plot.bottom - plot.top >= scale(120, dpi));
    assert!(plot.bottom < metrics.top && metrics.bottom < bounds_of(c.status).top);

    send(c.navigation, WM_KEYDOWN, VK_UP as usize, 0);
    assert_eq!(send(c.navigation, LB_GETCURSEL, 0, 0), 0);
    assert!(visible(c.end) && visible(c.list));
    assert!(!visible(c.graph));
    let mut list_client = RECT::default();
    assert_ne!(unsafe { GetClientRect(c.list, &mut list_client) }, 0);
    let through_memory: isize = (0..=4)
        .map(|index| send(c.list, LVM_GETCOLUMNWIDTH, index, 0))
        .sum();
    assert!(through_memory <= list_client.right as isize);
    let mut row = RECT::default();
    assert_ne!(
        send(
            c.list,
            LVM_GETITEMRECT,
            1,
            (&mut row as *mut RECT) as LPARAM
        ),
        0
    );
    assert!(row.bottom - row.top >= scale(26, dpi));
    win::set_text(c.search, "不存在的进程校验");
    assert_eq!(win::window_text(c.search), "不存在的进程校验");
    assert_eq!(send(c.list, LVM_GETITEMCOUNT, 0, 0), 0);
    assert!(!visible(c.end));
    send(c.navigation, WM_KEYDOWN, VK_DOWN as usize, 0);
    assert_eq!(send(c.devices, LB_GETCURSEL, 0, 0), 1);
    assert_eq!(win::window_text(c.details), memory);
    let disk = app
        .state
        .borrow()
        .snapshot
        .devices
        .iter()
        .position(|device| device.kind == crate::model::DeviceKind::Disk);
    if let Some(index) = disk {
        send(c.devices, LB_SETCURSEL, index, 0);
        send(
            window.0,
            WM_COMMAND,
            usize::from(DEVICES) | (LBN_SELCHANGE as usize) << 16,
            c.devices as LPARAM,
        );
        let details = win::window_text(c.details);
        for label in [
            "活动时间",
            "平均响应时间",
            "读取速度",
            "写入速度",
            "容量",
            "类型",
        ] {
            assert!(details.contains(label));
        }
        assert!(bounds_of(c.graph).bottom < bounds_of(c.details).top);
    }
    let gpu = app
        .state
        .borrow()
        .snapshot
        .devices
        .iter()
        .position(|d| d.kind == crate::model::DeviceKind::Gpu);
    if let Some(index) = gpu {
        send(c.devices, LB_SETCURSEL, index, 0);
        send(
            window.0,
            WM_COMMAND,
            usize::from(DEVICES) | (LBN_SELCHANGE as usize) << 16,
            c.devices as LPARAM,
        );
        let graph = bounds_of(c.graph);
        assert!(
            graph.bottom - graph.top >= scale(120, dpi),
            "graph height {}, DPI {}, metric height {}",
            graph.bottom - graph.top,
            dpi,
            bounds_of(c.details).bottom - bounds_of(c.details).top
        );
        assert!(graph.bottom < bounds_of(c.details).top);
        let details = win::window_text(c.details);
        for field in ["驱动程序日期", "Direct3D 功能级别", "物理位置", "温度"] {
            assert!(details.contains(field));
        }
    }

    let go_to = |page: Page| {
        send(c.navigation, LB_SETCURSEL, page as usize, 0);
        send(
            window.0,
            WM_COMMAND,
            usize::from(NAVIGATION) | (LBN_SELCHANGE as usize) << 16,
            c.navigation as LPARAM,
        );
        assert_eq!(win::window_text(c.heading), page.title());
        assert_eq!(visible(c.table), page.uses_table());
        assert_eq!(visible(c.search), page.searchable());
    };
    go_to(Page::History);
    assert_eq!(win::window_text(c.search), "不存在的进程校验");
    win::set_text(c.search, "");
    // The old process list must pick up a search edit made on another page
    // even if no new sample can arrive.
    app.set_list_frozen(true);
    let own_pid = std::process::id().to_string();
    win::set_text(c.search, &own_pid);
    go_to(Page::Processes);
    assert_eq!(win::window_text(c.search), own_pid);
    assert!(send(c.list, LVM_GETITEMCOUNT, 0, 0) <= 3);
    win::set_text(c.search, "");
    let frozen_time = app.state.borrow().snapshot.time;
    app.set_list_frozen(true);
    app.command(REFRESH, 0);
    wait_for(Duration::from_secs(10), || {
        app.pending_list.borrow().is_some()
    });
    assert_eq!(app.state.borrow().snapshot.time, frozen_time);
    app.set_list_frozen(false);
    assert_ne!(app.state.borrow().snapshot.time, frozen_time);
    assert!(app.pending_list.borrow().is_none());
    go_to(Page::History);
    wait_for(
        Duration::from_secs(20),
        || matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if !h.loading_usage),
    );
    assert!(win::window_text(c.status).contains("当前用户"));
    assert!(win::window_text(c.status).contains("Windows 系统历史"));
    assert!(visible(c.end));
    let can_reset = matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if h.error.is_none() && !h.entries.is_empty());
    assert_eq!(unsafe { IsWindowEnabled(c.end) }, i32::from(can_reset));
    let (filtered, all) = {
        let state = app.state.borrow();
        let crate::panels::PanelData::History(h) = &state.snapshot.panel else {
            unreachable!()
        };
        (
            h.entries
                .iter()
                .filter(|r| r.visible_without_desktop_processes())
                .count(),
            h.entries.len(),
        )
    };
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0) as usize, filtered);
    app.command(169, 0);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0) as usize, all);
    assert!(!app.state.borrow().preferences.all_history);
    win::set_text(c.search, "不存在的历史项校验");
    app.command(169, 0);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), 0);
    win::set_text(c.search, "");
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0) as usize, filtered);
    app.command(165, 0);
    wait_for(
        Duration::from_secs(20),
        || matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if h.mode != crate::panels::history::Mode::System),
    );
    assert!(app.state.borrow().preferences.local_history);
    let local_count = send(c.table, LVM_GETITEMCOUNT, 0, 0);
    app.command(169, 0);
    assert!(!app.state.borrow().preferences.history_all_processes);
    app.change_preferences(|p| p.history_all_processes = true);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), local_count);
    app.change_preferences(|p| p.history_all_processes = false);
    app.command(165, 0);
    wait_for(
        Duration::from_secs(20),
        || matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if h.mode == crate::panels::history::Mode::System && !h.loading_usage),
    );
    let cached_history_rows = send(c.table, LVM_GETITEMCOUNT, 0, 0);

    go_to(Page::Startup);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.panel.matches(Page::Startup)
    });
    assert!(win::window_text(c.status).contains("启动项"));
    let startup_rows = send(c.table, LVM_GETITEMCOUNT, 0, 0);
    go_to(Page::Performance);
    go_to(Page::History);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), cached_history_rows);
    assert!(
        matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if !h.loading_usage)
    );
    app.command(REFRESH, 0);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), cached_history_rows);
    go_to(Page::Startup);
    assert!(app.state.borrow().snapshot.panel.matches(Page::Startup));
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), startup_rows);
    app.command(REFRESH, 0);
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), startup_rows);
    go_to(Page::Users);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.panel.matches(Page::Users)
    });
    assert!(win::window_text(c.status).contains("用户会话"));
    if let crate::panels::PanelData::Users(users) = &app.state.borrow().snapshot.panel
        && let Some(current) = crate::panels::sessions::current_session()
        && let Some(user) = users.iter().find(|user| user.id == current)
    {
        assert!(!crate::panels::sessions::can_switch_account(user));
        let mut stale = user.clone();
        stale.logon_time = None;
        assert_eq!(
            crate::panels::sessions::switch_account(&stale)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound,
        );
    }
    app.change_preferences(|p| p.rate = Rate::Paused);
    let before = app.state.borrow().snapshot.time;
    app.change_preferences(|p| p.full_account_name = true);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.time != before
    });
    app.change_preferences(|p| {
        p.full_account_name = false;
        p.rate = Rate::Normal;
    });
    if send(c.table, LVM_GETITEMCOUNT, 0, 0) > 0 {
        processes::select(c.table, 0, false);
        let count = send(c.table, LVM_GETITEMCOUNT, 0, 0);
        let key = NMLVKEYDOWN {
            hdr: NMHDR {
                hwndFrom: c.table,
                idFrom: TABLE as usize,
                code: LVN_KEYDOWN,
            },
            wVKey: VK_RETURN,
            ..Default::default()
        };
        send(
            window.0,
            WM_NOTIFY,
            TABLE as usize,
            &key as *const _ as LPARAM,
        );
        assert!(send(c.table, LVM_GETITEMCOUNT, 0, 0) >= count);
    }

    go_to(Page::Details);
    win::set_text(c.search, &std::process::id().to_string());
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), 1);
    processes::select(c.table, 0, true);
    wait_for(Duration::from_secs(20), || {
        tables::selected_process(&app)
            .is_some_and(|row| row.owner.is_some() && row.handles.is_some())
    });
    let idle = app
        .state
        .borrow()
        .snapshot
        .processes
        .iter()
        .find(|p| p.id.pid == 0)
        .cloned()
        .unwrap();
    assert_eq!(&*idle.name, "System Idle Process");
    assert!(idle.thread_count > 0);
    let details = tables::selected_process(&app).unwrap();
    assert_eq!(details.id.pid, std::process::id());
    assert!(
        details
            .details
            .command
            .as_deref()
            .is_some_and(|text| text.contains("rust_task_manager"))
    );
    assert!(details.details.io.is_some() && details.details.cycles.is_some());
    assert_eq!(details.details.dep, Some(true));
    let detail_header = send(c.table, LVM_GETHEADER, 0, 0) as HWND;
    let before = send(detail_header, HDM_GETITEMCOUNT, 0, 0);
    app.command(212, 0); // Command line, through the same command dispatched by the column menu.
    let after = send(detail_header, HDM_GETITEMCOUNT, 0, 0);
    assert_eq!(before.abs_diff(after), 1);
    app.command(212, 0);
    assert_eq!(send(detail_header, HDM_GETITEMCOUNT, 0, 0), before);
    for (command, expected) in [
        (248, "CPU 实用工具"),
        (249, "操作系统上下文"),
        (250, "专用 NPU 内存"),
        (251, "共享 NPU 内存"),
        (252, "隔离"),
        (253, "电源节流"),
        (254, "扩展控制流保护"),
        (255, "平台"),
        (262, "企业上下文"),
        (263, "作业对象 ID"),
    ] {
        app.command(command, 0);
        assert_eq!(send(detail_header, HDM_GETITEMCOUNT, 0, 0), before + 1);
        let mut text = [0u16; 128];
        let mut column = LVCOLUMNW {
            mask: LVCF_TEXT,
            pszText: text.as_mut_ptr(),
            cchTextMax: text.len() as i32,
            ..Default::default()
        };
        assert!(
            (0..=before as usize).any(|i| {
                send(c.table, LVM_GETCOLUMNW, i, &mut column as *mut _ as LPARAM) != 0
                    && win::from_wide(&text) == expected
            }),
            "{expected} should appear in the native Details order"
        );
        app.command(command, 0);
    }
    assert!(
        details.thread_count > 0 && details.priority.is_some() && details.architecture.is_some()
    );
    assert!(visible(c.end));

    go_to(Page::Services);
    assert_eq!(win::window_text(c.search), std::process::id().to_string());
    win::set_text(c.search, "");
    wait_for(Duration::from_secs(20), || {
        send(c.table, LVM_GETITEMCOUNT, 0, 0) > 0
    });
    win::set_text(c.search, "不存在的服务校验");
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), 0);

    go_to(Page::Settings);
    let reset = unsafe { GetDlgItem(window.0, 313) };
    assert!(visible(reset));
    let control = |id| unsafe { GetDlgItem(window.0, id) };
    assert_eq!(
        unsafe { IsWindowEnabled(control(i32::from(settings::FEEDBACK))) } != 0,
        crate::win::identity::package_installed("Microsoft.WindowsFeedbackHub_8wekyb3d8bbwe"),
    );
    assert!(c.settings.access_key(&app, b'U', true));
    assert!(c.settings.access_key(&app, b'L', false));
    assert_eq!(app.state.borrow().preferences.rate, Rate::Low);
    assert!(c.settings.access_key(&app, b'U', true));
    assert!(c.settings.access_key(&app, b'N', false));
    assert_eq!(app.state.borrow().preferences.rate, Rate::Normal);
    let click = |id| {
        send(control(id), BM_CLICK, 0, 0);
    };
    let checked = |id| send(control(id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
    for id in 314..=320 {
        assert!(visible(control(id)));
        let rect = bounds_of(control(id));
        assert!(rect.left >= bounds_of(c.navigation).right && rect.right <= bounds_of(reset).right);
        assert!(rect.bottom < bounds_of(c.status).top);
    }
    assert!(bounds_of(control(315)).right < bounds_of(control(316)).left);
    assert!(bounds_of(control(318)).left > bounds_of(control(317)).left);
    assert!(checked(316) && !checked(317) && !checked(318) && !checked(319));
    assert_eq!(unsafe { IsWindowEnabled(control(318)) }, 0);
    for id in [314, 315, 316, 317, 318, 319] {
        click(id);
    }
    let selected = Preferences::load();
    assert!(selected.full_account_name && selected.history_all_processes && !selected.all_history);
    assert_eq!(selected.kernel_dump.bits(), 14);
    click(317);
    assert_eq!(unsafe { IsWindowEnabled(control(318)) }, 0);
    click(317);
    assert!(checked(318));
    click(320);
    assert_eq!(
        Preferences::load(),
        Preferences {
            kernel_dump: Default::default(),
            ..selected
        }
    );
    assert_eq!(unsafe { IsWindowEnabled(control(318)) }, 0);
    assert!(checked(316) && !checked(317) && !checked(318) && !checked(319));
    click(314);
    click(315);
    go_to(Page::Details);
    app.command(384, 0);
    assert_eq!(app.state.borrow().page, Page::Settings);
    assert_eq!(unsafe { GetFocus() }, control(316));
    assert!(bounds_of(unsafe { GetDlgItem(window.0, 300) }).right <= bounds_of(reset).left);
    send(window.0, app.tray.taskbar_created, 0, 0);
    let replacement = unsafe { GetDlgItem(window.0, 310) };
    assert!(visible(replacement));
    let enabled = crate::actions::replacement::status().unwrap()
        == crate::actions::replacement::Status::Enabled;
    assert_eq!(
        send(replacement, BM_GETCHECK, 0, 0) == BST_CHECKED as isize,
        enabled
    );
    assert!(win::window_text(unsafe { GetDlgItem(window.0, 311) }).contains("Ctrl+Shift+Esc"));
    assert!(win::window_text(unsafe { GetDlgItem(window.0, 311) }).contains("Ctrl+Alt+Delete"));
    assert!(bounds_of(unsafe { GetDlgItem(window.0, 312) }).bottom < bounds_of(c.status).top);
    app.controls.get().unwrap().settings.sync_replacement(true);
    assert_eq!(unsafe { IsWindowEnabled(replacement) }, 0);
    app.controls.get().unwrap().settings.sync_replacement(false);
    assert_eq!(
        send(replacement, BM_GETCHECK, 0, 0) == BST_CHECKED as isize,
        enabled
    );
    let hide_when_minimized = app.state.borrow().preferences.hide_when_minimized;
    app.change_preferences(|p| p.hide_when_minimized = true);
    unsafe { ShowWindow(window.0, SW_MINIMIZE) };
    assert_eq!(send(window.0, actions::replacement::ACTIVATE, 0, 0), 1);
    assert_ne!(unsafe { IsWindowVisible(window.0) }, 0);
    assert_eq!(unsafe { IsIconic(window.0) }, 0);
    app.change_preferences(|p| p.hide_when_minimized = hide_when_minimized);
    let rate_combo = unsafe { GetDlgItem(window.0, 301) };
    assert!(visible(rate_combo));
    for (rate, millis) in [
        (Rate::Low, 4000),
        (Rate::Fast, 500),
        (Rate::Normal, 1000),
        (Rate::Paused, 0),
    ] {
        send(rate_combo, CB_SETCURSEL, rate as usize, 0);
        send(
            window.0,
            WM_COMMAND,
            301 | (CBN_SELCHANGE as usize) << 16,
            rate_combo as LPARAM,
        );
        assert_eq!(app.state.borrow().preferences.rate, rate);
        if rate != Rate::Paused {
            wait_for(Duration::from_secs(10), || {
                app.state.borrow().snapshot.interval == Duration::from_millis(millis)
            });
        }
    }
    let theme_combo = unsafe { GetDlgItem(window.0, 302) };
    send(theme_combo, CB_SETCURSEL, 2, 0);
    send(
        window.0,
        WM_COMMAND,
        302 | (CBN_SELCHANGE as usize) << 16,
        theme_combo as LPARAM,
    );
    assert_eq!(
        app.state.borrow().preferences.theme,
        crate::panels::preferences::Theme::Dark
    );
    if !app.palette.get().high_contrast {
        assert!(app.palette.get().dark);
    }
    go_to(Page::Details);
    assert_eq!(win::window_text(c.search), "不存在的服务校验");
    wait_for(Duration::from_secs(20), || {
        app.state
            .borrow()
            .snapshot
            .processes
            .iter()
            .any(|row| row.id.pid == std::process::id() && row.owner.is_some())
    });

    go_to(Page::Processes);
    assert_eq!(win::window_text(c.search), "不存在的服务校验");
    assert_eq!(send(c.list, LVM_GETITEMCOUNT, 0, 0), 0);

    // Simulate completion outcomes without showing UAC or launching a privileged process.
    *app.result.lock().unwrap() = Some(Ok(Effect::None));
    app.action_done();
    assert_ne!(
        unsafe { IsWindow(window.0) },
        0,
        "cancellation keeps the current window"
    );
    go_to(Page::Startup);
    wait_for(Duration::from_secs(20), || {
        matches!(
            &app.state.borrow().snapshot.panel,
            crate::panels::PanelData::Startup(_)
        )
    });
    app.record_diagnostic_failure("启动诊断已读取，但解析失败：CpuUsage 单位不支持".into(), 13);
    app.status();
    assert!(win::window_text(c.status).contains("解析失败"));
    assert!(!win::window_text(c.status).contains("不可读取（5）"));
    let before = app.state.borrow().snapshot.time;
    app.command(REFRESH, 0);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.time != before
    });
    assert_eq!(
        win::window_text(c.status).contains("解析失败"),
        app.diagnostic_prompt.borrow().access_denied,
        "keep the helper error only while the local sample is inaccessible"
    );
    app.diagnostic_prompt.borrow_mut().access_denied = true;
    let diagnostics = crate::panels::startup::impact::Diagnostics::from_xml("<StartupInfo><Process PID=\"1\"><CommandLine>example.exe</CommandLine></Process></StartupInfo>").unwrap();
    *app.result.lock().unwrap() = Some(Ok(Effect::Diagnostics(diagnostics)));
    app.action_done();
    assert_ne!(
        unsafe { IsWindow(window.0) },
        0,
        "diagnostics never restart the UI"
    );
    assert!(app.diagnostics.borrow().is_some());
    assert!(app.diagnostic_failure.borrow().is_none());
    let mut readable = Arc::from([]);
    app.update_startup_diagnostics(&mut readable);
    assert!(app.diagnostics.borrow().is_none());
    assert!(!app.diagnostic_prompt.borrow().can_request(true, false));
    assert!(!win::window_text(c.status).contains("解析失败"));
    assert_eq!(app.elevated, actions::elevation::is_elevated().unwrap());
}

#[test]
fn go_to_details_selects_the_process_across_filters_sort_and_refresh() {
    let app = Box::new(App::new(
        unsafe { GetModuleHandleW(null()) },
        Preferences::default(),
    ));
    let _window = Window(create_window(&app).unwrap());
    let c = app.controls.get().unwrap();
    let id = ProcessId {
        pid: 1_000_001,
        started: 42,
    };
    let query = "Wanted";
    app.state.borrow_mut().snapshot.processes = vec![
        Process {
            id,
            name: "zzz.exe".into(),
            display_name: Some("Wanted window".into()),
            ..Default::default()
        },
        Process {
            id: ProcessId {
                pid: 1_000_002,
                started: 43,
            },
            name: "wanted.exe".into(),
            ..Default::default()
        },
        Process {
            id: ProcessId {
                pid: 1_000_003,
                started: 44,
            },
            name: "other.exe".into(),
            ..Default::default()
        },
    ];
    app.switch_page(Page::Processes);
    win::set_text(c.search, query);
    processes::refresh(&app, Some(id), true);
    app.command(tables::GOTO_DETAILS, 0);
    let selected_id = || tables::selected_process(&app).map(|p| p.id);
    let rows = || send(c.table, LVM_GETITEMCOUNT, 0, 0);
    assert_eq!(app.state.borrow().page, Page::Details);
    assert_eq!(win::window_text(c.search), query);
    assert_eq!((selected_id(), rows()), (Some(id), 2));
    let index = processes::selected_index(c.table).unwrap();
    let click = NMLISTVIEW {
        iSubItem: 0,
        ..Default::default()
    };
    tables::notify(&app, LVN_COLUMNCLICK, &click as *const _ as LPARAM);
    assert_ne!(processes::selected_index(c.table).unwrap(), index);
    assert_eq!(selected_id(), Some(id));
    let selected = tables::selection(&app);
    tables::refresh(&app, selected.as_ref(), false);
    assert_eq!(selected_id(), Some(id));
    app.switch_page(Page::Processes);
    assert_eq!(win::window_text(c.search), query);
    app.switch_page(Page::Details);
    assert_eq!((selected_id(), rows()), (None, 1));

    app.show_details(id);
    win::set_text(c.search, "wanted.exe");
    assert_eq!((selected_id(), rows()), (None, 1));
    win::set_text(c.search, "");
    app.show_details(id);
    assert_eq!((selected_id(), rows()), (Some(id), 3));
    win::set_text(c.search, query);
    app.show_details(id);
    let selected = tables::selection(&app);
    app.state.borrow_mut().snapshot.processes[0].id.started += 1;
    tables::refresh(&app, selected.as_ref(), false);
    assert_eq!((selected_id(), rows()), (None, 1));

    let new_id = app.state.borrow().snapshot.processes[0].id;
    app.state.borrow_mut().snapshot.panel =
        crate::panels::PanelData::Services(vec![crate::panels::services::Service {
            name: "WantedService".into(),
            description: "fixture".into(),
            pid: new_id.pid,
            state: 4,
            controls: 0,
            group: None,
        }]);
    app.switch_page(Page::Services);
    processes::select(c.table, 0, false);
    assert!(tables::access_key(&app, b'D'));
    assert_eq!(selected_id(), Some(new_id));
    assert_eq!(win::window_text(c.search), query);
}

#[test]
fn windows_use_localized_headings_settings_and_details_columns() {
    use crate::i18n::{Language, TEST_LANGUAGE};
    for (lang, title, feedback, search) in [
        (
            Language::English,
            "Rust Task Manager",
            "Give feedback",
            "Search by process name or PID",
        ),
        (
            Language::Traditional,
            "Rust 工作管理員",
            "提供意見反應",
            "搜尋處理程序名稱或 PID",
        ),
    ] {
        TEST_LANGUAGE.set(lang);
        let app = Box::new(App::new(
            unsafe { GetModuleHandleW(null()) },
            Preferences::default(),
        ));
        let window = Window(create_window(&app).unwrap());
        assert_eq!(win::window_text(window.0), title);
        let c = app.controls.get().unwrap();
        app.switch_page(Page::Processes);
        let mut cue = [0u16; 128];
        unsafe {
            SendMessageW(
                c.search,
                EM_GETCUEBANNER,
                cue.as_mut_ptr() as usize,
                cue.len() as isize,
            )
        };
        assert_eq!(win::from_wide(&cue), search);
        app.switch_page(Page::Settings);
        assert_eq!(
            win::window_text(unsafe { GetDlgItem(window.0, settings::FEEDBACK as i32) }),
            feedback
        );
        app.switch_page(Page::Details);
        assert_eq!(win::window_text(c.heading), Page::Details.title());
    }
    TEST_LANGUAGE.set(Language::Simplified);
}
