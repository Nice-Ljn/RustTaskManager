use super::*;
use crate::model::Group;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_DOWN, VK_RETURN, VK_UP};

struct Window(HWND);

struct SavedPreferences {
    preferences: Preferences,
    columns: u64,
}

impl Drop for SavedPreferences {
    fn drop(&mut self) {
        self.preferences
            .save()
            .expect("restore the user's preferences");
        crate::panels::preferences::save_detail_columns(self.columns)
            .expect("restore the user's column selection");
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

fn wait_for(timeout: Duration, mut ready: impl FnMut() -> bool) {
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
    let _preferences = SavedPreferences {
        preferences: Preferences::load(),
        columns: crate::panels::preferences::load_detail_columns(),
    };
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
    app.command(REFRESH, 0);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.time != first
    });

    let header = send(c.list, LVM_GETHEADER, 0, 0) as HWND;
    let mut bounds = RECT::default();
    assert_ne!(unsafe { GetClientRect(header, &mut bounds) }, 0);
    assert_eq!(bounds.bottom, scale(processes::HEADER_HEIGHT, app.dpi()));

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
    let memory = win::window_text(c.details);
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
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.panel.matches(Page::History)
    });
    assert!(win::window_text(c.status).contains("当前用户"));
    assert!(win::window_text(c.status).contains("Windows 系统历史"));
    assert!(visible(c.end));
    assert_eq!(
        unsafe { IsWindowEnabled(c.end) },
        0,
        "system history cannot be cleared as local data"
    );
    app.command(165, 0);
    wait_for(
        Duration::from_secs(20),
        || matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if h.mode != crate::panels::history::Mode::System),
    );
    assert!(app.state.borrow().preferences.local_history);
    app.command(165, 0);
    wait_for(
        Duration::from_secs(20),
        || matches!(&app.state.borrow().snapshot.panel, crate::panels::PanelData::History(h) if h.mode == crate::panels::history::Mode::System),
    );

    go_to(Page::Startup);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.panel.matches(Page::Startup)
    });
    assert!(win::window_text(c.status).contains("启动项"));
    go_to(Page::Users);
    wait_for(Duration::from_secs(20), || {
        app.state.borrow().snapshot.panel.matches(Page::Users)
    });
    assert!(win::window_text(c.status).contains("用户会话"));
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
    assert!(
        details.thread_count > 0 && details.priority.is_some() && details.architecture.is_some()
    );
    assert!(visible(c.end));

    go_to(Page::Services);
    wait_for(Duration::from_secs(20), || {
        send(c.table, LVM_GETITEMCOUNT, 0, 0) > 0
    });
    win::set_text(c.search, "不存在的服务校验");
    assert_eq!(send(c.table, LVM_GETITEMCOUNT, 0, 0), 0);

    go_to(Page::Settings);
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
    assert_eq!(win::window_text(c.search), std::process::id().to_string());
    wait_for(Duration::from_secs(20), || {
        app.state
            .borrow()
            .snapshot
            .processes
            .iter()
            .any(|row| row.id.pid == std::process::id() && row.owner.is_some())
    });

    go_to(Page::Processes);
    assert_eq!(win::window_text(c.search), "不存在的进程校验");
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
    assert!(win::window_text(c.status).contains("解析失败"));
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
    assert!(!win::window_text(c.status).contains("解析失败"));
    assert_eq!(app.elevated, actions::elevation::is_elevated().unwrap());
}
