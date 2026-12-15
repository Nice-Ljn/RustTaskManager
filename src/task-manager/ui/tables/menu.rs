use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::actions;
use crate::model::Process;
use crate::panels::{Page, PanelData, history::Mode, services::Change, sessions, startup};
use crate::win;

use super::super::{
    App, DUMP, EFFICIENCY, END, Effect, LOCATION, ONLINE, PROPERTIES, SWITCH, checked, processes,
    scale, send,
};
use super::data::Target;

const FULL_KERNEL: u16 = 382;
const KERNEL_STACKS: u16 = 383;
const DUMP_SETTINGS: u16 = 384;
const MANAGE_USERS: u16 = 380;
const SWITCH_ACCOUNT: u16 = 385;
const OPEN_HISTORY: u16 = 381;
const STARTUP_EXPAND: u16 = 387;
const STARTUP_COLLAPSE: u16 = 388;
const CLEAR_HISTORY: u16 = 140;
const HISTORY_SCOPE: u16 = 141;
const STARTUP_SETTINGS: u16 = 142;
const SERVICES_CONSOLE: u16 = 143;
const CHOOSE_COLUMNS: u16 = 144;
const STARTUP_ENABLE: u16 = 145;
const STARTUP_DISABLE: u16 = 146;
const STARTUP_LOCATION: u16 = 147;
const STARTUP_PROPERTIES: u16 = 148;
const STARTUP_ONLINE: u16 = 149;
const DISCONNECT: u16 = 150;
const LOGOFF: u16 = 151;
const SERVICE_START_ID: u16 = 152;
const SERVICE_STOP_ID: u16 = 153;
const SERVICE_RESTART_ID: u16 = 154;
const SERVICE_PAUSE_ID: u16 = 155;
const SERVICE_RESUME_ID: u16 = 156;
pub(in crate::ui) const GOTO_DETAILS: u16 = 157;
pub(in crate::ui) const GOTO_SERVICES: u16 = 158;
const SERVICE_ONLINE: u16 = 159;
const PROCESS_TREE: u16 = 160;
const PRIORITY: u16 = 161;
const AFFINITY: u16 = 162;
const WAIT_CHAIN: u16 = 163;
const VIRTUALIZATION: u16 = 164;
const HISTORY_SOURCE: u16 = 165;
const CONNECT_USER: u16 = 166;
const MESSAGE_USER: u16 = 167;
const COPY_STARTUP: u16 = 168;
const HISTORY_PROCESSES: u16 = 169;
const PRIORITY_FIRST: u16 = 170;

const SEPARATOR: (u16, &str, u32) = (0, "", MF_SEPARATOR);

pub(in crate::ui) fn append_options(
    app: &App,
    page: Page,
    entries: &mut Vec<(u16, &'static str, u32)>,
) {
    let entry = match page {
        Page::History => (
            HISTORY_SCOPE,
            crate::i18n::text("所有用户（系统历史需要管理员权限）"),
            checked(app.state.borrow().preferences.all_history),
        ),
        Page::Startup => (
            STARTUP_SETTINGS,
            crate::i18n::text("打开 Windows 启动应用设置"),
            0,
        ),
        Page::Services => (SERVICES_CONSOLE, crate::i18n::text("打开服务管理器"), 0),
        Page::Details | Page::Users => (CHOOSE_COLUMNS, crate::i18n::text("选择列…"), 0),
        _ => return,
    };
    entries.extend([SEPARATOR, entry]);
    if page == Page::Users {
        entries.push((MANAGE_USERS, crate::i18n::text("管理用户账户"), 0));
    }
    if page == Page::History {
        let prefs = app.state.borrow().preferences;
        entries.push((
            HISTORY_PROCESSES,
            crate::i18n::text("显示所有进程的历史记录"),
            checked(prefs.history_all_processes) | if prefs.local_history { MF_GRAYED } else { 0 },
        ));
        entries.push((
            OPEN_HISTORY,
            crate::i18n::text("打开应用"),
            if matches!(super::selection(app), Some(Target::History(row)) if row.local()) {
                0
            } else {
                MF_GRAYED
            },
        ));
    }
    if page == Page::Startup {
        entries.push((
            COPY_STARTUP,
            crate::i18n::text("复制启动影响（当前列表）"),
            if app.state.borrow().tables.rows.is_empty() {
                MF_GRAYED
            } else {
                0
            },
        ));
    }
    if matches!(page, Page::History | Page::Startup | Page::Services) {
        entries.push((CHOOSE_COLUMNS, crate::i18n::text("选择列…"), 0));
    }
    if page == Page::History {
        entries.push((
            HISTORY_SOURCE,
            crate::i18n::text("显示本地采集历史"),
            checked(app.state.borrow().preferences.local_history),
        ));
    }
}

pub(in crate::ui) fn command(app: &App, command: u16) -> bool {
    match command {
        DUMP_SETTINGS => {
            app.switch_page(Page::Settings);
            if let Some(c) = app.controls.get() {
                c.settings.focus_dump_options();
            }
        }
        HISTORY_PROCESSES if app.state.borrow().page == Page::History => {
            app.change_preferences(|p| {
                if !p.local_history {
                    p.history_all_processes = !p.history_all_processes;
                }
            });
        }
        COPY_STARTUP if app.state.borrow().page == Page::Startup => {
            let report = {
                let s = app.state.borrow();
                startup::impact_report(s.tables.rows.iter().filter_map(|row| {
                    match row.record(s.page, &s.snapshot) {
                        Some(super::Record::Startup(entry, _)) => Some(entry),
                        _ => None,
                    }
                }))
            };
            if let Some(report) = report {
                win::copy_text(app.window.get(), &report);
            }
        }
        MANAGE_USERS => app.run_job(|w| actions::manage_users(w).map(|()| Effect::None)),
        OPEN_HISTORY => {
            if let Some(Target::History(row)) = super::selection(app)
                && row.local()
            {
                if let Some(process) = history_window(app, &row.key) {
                    app.process_action_on(SWITCH, process);
                } else {
                    app.run_job(move |w| {
                        actions::open_history_app(w, &row.key).map(Effect::HistoryLaunch)
                    });
                }
            }
        }
        CLEAR_HISTORY => {
            if history_clearable(app) {
                let prefs = app.state.borrow().preferences;
                if prefs.local_history {
                    if app.confirm(crate::i18n::text(
                        "要清除 Rust 任务管理器的本地使用历史吗？Windows 系统历史会保留。",
                    )) && let Some(sampler) = app.sampler.get()
                    {
                        sampler.clear_history();
                        app.refresh_page_data(Page::History);
                    }
                } else if app.confirm(crate::i18n::text(
                    "要删除使用历史记录吗？原版和 Rust 版将共用新的统计起点。",
                )) {
                    app.run_job(|_| {
                        crate::panels::system_history::reset_usage()
                            .map(|()| Effect::PageChanged(Page::History))
                    });
                }
            }
        }
        HISTORY_SCOPE => {
            app.change_preferences(|preferences| preferences.all_history = !preferences.all_history)
        }
        STARTUP_SETTINGS => {
            app.run_job(|window| actions::startup_settings(window).map(|()| Effect::None))
        }
        HISTORY_SOURCE => app.change_preferences(|p| p.local_history = !p.local_history),
        SERVICES_CONSOLE => {
            app.run_job(|window| actions::services_console(window).map(|()| Effect::None))
        }
        CHOOSE_COLUMNS => {
            let mut anchor = POINT::default();
            unsafe { GetCursorPos(&mut anchor) };
            super::choose_columns(app, anchor.x, anchor.y);
        }
        GOTO_DETAILS if app.state.borrow().page == Page::Processes => {
            if let Some(process) = processes::selection(app) {
                app.show_details(process.id);
            }
        }
        GOTO_SERVICES if app.state.borrow().page == Page::Processes => {
            if let Some(process) = processes::selection(app) {
                app.show_services(process.id.pid.to_string());
            }
        }
        _ => return false,
    }
    true
}

fn history_clearable(app: &App) -> bool {
    let state = app.state.borrow();
    state.page == Page::History
        && matches!(&state.snapshot.panel, PanelData::History(data)
            if if state.preferences.local_history { matches!(data.mode, Mode::Saved | Mode::Temporary)
                && (!data.entries.is_empty() || data.error.is_some()) } else { data.mode == Mode::System && !data.loading_usage && data.error.is_none() })
}

fn history_clear_label(app: &App) -> &'static str {
    if app.state.borrow().preferences.local_history {
        crate::i18n::text("清除本地历史")
    } else {
        crate::i18n::text("删除使用历史记录")
    }
}

pub(in crate::ui) fn primary_label(app: &App) -> Option<(&'static str, bool)> {
    let page = app.state.borrow().page;
    if page == Page::History {
        return Some((history_clear_label(app), history_clearable(app)));
    }
    match super::selection(app)? {
        Target::Startup(entry) => match entry.status {
            startup::Status::Enabled => Some((crate::i18n::text("禁用"), true)),
            startup::Status::Disabled => Some((crate::i18n::text("启用"), true)),
            _ => None,
        },
        Target::User(user) => Some((
            crate::i18n::text("断开连接"),
            user.connected && user.logon_time.is_some(),
        )),
        Target::Process(row) if page == Page::Details => Some((
            crate::i18n::text("结束任务"),
            row.id.pid > 4 && row.id.started != 0,
        )),
        Target::Service(row, _) => match row.state {
            SERVICE_STOPPED => Some((crate::i18n::text("启动服务"), true)),
            SERVICE_RUNNING => Some((
                crate::i18n::text("停止服务"),
                row.controls & SERVICE_ACCEPT_STOP != 0,
            )),
            SERVICE_PAUSED => Some((
                crate::i18n::text("继续服务"),
                row.controls & SERVICE_ACCEPT_PAUSE_CONTINUE != 0,
            )),
            _ => None,
        },
        _ => None,
    }
}

pub(in crate::ui) fn primary(app: &App) {
    if app.job.borrow().is_some() || !primary_label(app).is_some_and(|(_, enabled)| enabled) {
        return;
    }
    if app.state.borrow().page == Page::History {
        command(app, CLEAR_HISTORY);
        return;
    }
    let Some(selected) = super::selection(app) else {
        return;
    };
    let action = match &selected {
        Target::Startup(row) if row.status == startup::Status::Enabled => STARTUP_DISABLE,
        Target::Startup(_) => STARTUP_ENABLE,
        Target::User(_) => DISCONNECT,
        Target::Process(_) => END,
        Target::Service(row, _) if row.state == SERVICE_STOPPED => SERVICE_START_ID,
        Target::Service(row, _) if row.state == SERVICE_PAUSED => SERVICE_RESUME_ID,
        Target::Service(..) => SERVICE_STOP_ID,
        Target::History(_) | Target::StartupProcess(..) => return,
    };
    execute(app, selected, action);
}

pub(in crate::ui) fn context(app: &App, (mut x, mut y): (i32, i32)) {
    let list = app.controls.get().unwrap().table;
    let page = app.state.borrow().page;
    let mut hit_row = true;
    if (x, y) == (-1, -1) {
        (x, y) = context_anchor(list, app.dpi());
    } else {
        let mut point = POINT { x, y };
        unsafe { ScreenToClient(list, &mut point) };
        let mut hit = LVHITTESTINFO {
            pt: point,
            ..Default::default()
        };
        let row = send(list, LVM_SUBITEMHITTEST, 0, &mut hit as *mut _ as LPARAM);
        if let Ok(row) = usize::try_from(row) {
            processes::select(list, row, false);
        } else {
            hit_row = false;
        }
    }
    let selected = hit_row.then(|| super::selection(app)).flatten();
    let entries = menu_entries(app, page, selected.as_ref());
    if let Some(action) = app.menu_choice(&entries, x, y, TPM_LEFTALIGN)
        && !command(app, action)
        && let Some(selected) = selected
    {
        execute(app, selected, action);
    }
}

pub(super) fn menu_entries(
    app: &App,
    page: Page,
    selected: Option<&Target>,
) -> Vec<(u16, &'static str, u32)> {
    let busy = app.job.borrow().is_some();
    let disabled = |enabled| if enabled && !busy { 0 } else { MF_GRAYED };
    match selected {
        Some(Target::Startup(row)) => {
            let mut entries = Vec::new();
            if !row.children.is_empty() {
                let expanded = processes::selected_index(app.controls.get().unwrap().table)
                    .is_some_and(|i| {
                        super::startup_children_visible(&app.state.borrow().tables, i)
                    });
                entries.push(if expanded {
                    (STARTUP_COLLAPSE, crate::i18n::text("折叠"), 0)
                } else {
                    (STARTUP_EXPAND, crate::i18n::text("展开"), 0)
                });
            }
            entries.extend([
                (
                    STARTUP_ENABLE,
                    crate::i18n::text("启用"),
                    disabled(row.status == startup::Status::Disabled),
                ),
                (
                    STARTUP_DISABLE,
                    crate::i18n::text("禁用"),
                    disabled(row.status == startup::Status::Enabled),
                ),
                SEPARATOR,
                (
                    STARTUP_LOCATION,
                    crate::i18n::text("打开文件所在的位置"),
                    disabled(row.path.is_some()),
                ),
                (
                    STARTUP_PROPERTIES,
                    crate::i18n::text("属性"),
                    disabled(row.path.is_some()),
                ),
                (
                    STARTUP_ONLINE,
                    crate::i18n::text("联机搜索"),
                    disabled(true),
                ),
                (
                    STARTUP_SETTINGS,
                    crate::i18n::text("打开 Windows 启动应用设置"),
                    disabled(true),
                ),
            ]);
            entries
        }
        Some(Target::StartupProcess(_, child)) => vec![
            (
                STARTUP_LOCATION,
                crate::i18n::text("打开文件所在的位置"),
                disabled(child.image.path.is_some()),
            ),
            (
                STARTUP_ONLINE,
                crate::i18n::text("联机搜索"),
                disabled(true),
            ),
            (
                STARTUP_PROPERTIES,
                crate::i18n::text("属性"),
                disabled(child.image.path.is_some()),
            ),
        ],
        Some(Target::User(row)) => vec![
            (
                MANAGE_USERS,
                crate::i18n::text("管理用户账户"),
                disabled(true),
            ),
            (
                SWITCH_ACCOUNT,
                crate::i18n::text("切换用户账户"),
                disabled(sessions::can_switch_account(row)),
            ),
            (
                CONNECT_USER,
                crate::i18n::text("连接"),
                disabled(
                    row.logon_time.is_some()
                        && sessions::current_session().is_some_and(|id| id != row.id),
                ),
            ),
            (
                MESSAGE_USER,
                crate::i18n::text("发送消息…"),
                disabled(row.logon_time.is_some()),
            ),
            (
                DISCONNECT,
                crate::i18n::text("断开连接"),
                disabled(row.connected && row.logon_time.is_some()),
            ),
            (
                LOGOFF,
                crate::i18n::text("注销"),
                disabled(row.logon_time.is_some()),
            ),
        ],
        Some(Target::History(row)) => vec![
            (
                OPEN_HISTORY,
                crate::i18n::text("打开应用"),
                disabled(row.local()),
            ),
            (
                SWITCH,
                crate::i18n::text("切换到窗口"),
                disabled(row.local() && history_window(app, &row.key).is_some()),
            ),
            (
                ONLINE,
                crate::i18n::text("联机搜索"),
                disabled(!row.name.trim().is_empty()),
            ),
            (
                PROPERTIES,
                crate::i18n::text("属性"),
                disabled(actions::history_file(&row.key).is_some()),
            ),
            (
                HISTORY_SOURCE,
                crate::i18n::text("显示本地采集历史"),
                checked(app.state.borrow().preferences.local_history),
            ),
        ],
        Some(Target::Process(row)) if page == Page::Users => vec![
            (GOTO_DETAILS, crate::i18n::text("转到详细信息"), 0),
            (
                SWITCH,
                crate::i18n::text("切换到窗口"),
                disabled(row.window != 0 && row.id.started != 0),
            ),
            (
                END,
                crate::i18n::text("结束任务"),
                disabled(row.id.started != 0),
            ),
            (
                PROPERTIES,
                crate::i18n::text("属性"),
                disabled(row.id.started != 0),
            ),
        ],
        Some(Target::Process(row)) => {
            let system = row.id.pid == 4;
            let allowed = disabled(row.id.started != 0 && !system);
            let mut entries = vec![
                (END, crate::i18n::text("结束任务\tDelete"), allowed),
                (PROCESS_TREE, crate::i18n::text("结束进程树…"), allowed),
                (
                    EFFICIENCY,
                    crate::i18n::text("效率模式"),
                    disabled(app.efficiency_allowed(row)) | checked(row.efficient == Some(true)),
                ),
                SEPARATOR,
                (PRIORITY, crate::i18n::text("设置优先级…"), allowed),
                (AFFINITY, crate::i18n::text("设置关联性…"), allowed),
                (
                    VIRTUALIZATION,
                    crate::i18n::text("UAC 虚拟化"),
                    disabled(row.details.virtualization.is_some())
                        | checked(row.details.virtualization == Some(true)),
                ),
                (WAIT_CHAIN, crate::i18n::text("分析等待链…"), allowed),
                (
                    super::super::DEBUG,
                    crate::i18n::text("调试"),
                    allowed | disabled(actions::debugger::registered(row.id)),
                ),
            ];
            if row.desktop_shell && page == Page::Details {
                entries.push((
                    super::super::RESTART_EXPLORER,
                    crate::i18n::text("重新启动"),
                    allowed,
                ));
            }
            if system {
                entries.extend([
                    (
                        FULL_KERNEL,
                        crate::i18n::text("创建完整实时内核内存转储…"),
                        disabled(true),
                    ),
                    (
                        KERNEL_STACKS,
                        crate::i18n::text("创建内核堆栈内存转储…"),
                        disabled(true),
                    ),
                    (DUMP_SETTINGS, crate::i18n::text("转储设置"), 0),
                ]);
            } else {
                entries.push((DUMP, crate::i18n::text("创建内存转储文件…"), allowed));
            }
            entries.extend([
                SEPARATOR,
                (LOCATION, crate::i18n::text("打开文件所在的位置"), allowed),
                (ONLINE, crate::i18n::text("联机搜索"), disabled(true)),
                (PROPERTIES, crate::i18n::text("属性"), allowed),
                (GOTO_SERVICES, crate::i18n::text("转到服务"), 0),
                SEPARATOR,
                (CHOOSE_COLUMNS, crate::i18n::text("选择其他列…"), 0),
            ]);
            entries
        }
        Some(Target::Service(row, host)) => {
            let can_stop = matches!(row.state, SERVICE_RUNNING | SERVICE_PAUSED)
                && row.controls & SERVICE_ACCEPT_STOP != 0;
            let can_pause = row.controls & SERVICE_ACCEPT_PAUSE_CONTINUE != 0;
            vec![
                (
                    SERVICE_START_ID,
                    crate::i18n::text("启动"),
                    disabled(row.state == SERVICE_STOPPED),
                ),
                (
                    SERVICE_STOP_ID,
                    crate::i18n::text("停止"),
                    disabled(can_stop),
                ),
                (
                    SERVICE_RESTART_ID,
                    crate::i18n::text("重新启动"),
                    disabled(can_stop),
                ),
                (
                    SERVICE_PAUSE_ID,
                    crate::i18n::text("暂停"),
                    disabled(can_pause && row.state == SERVICE_RUNNING),
                ),
                (
                    SERVICE_RESUME_ID,
                    crate::i18n::text("继续"),
                    disabled(can_pause && row.state == SERVICE_PAUSED),
                ),
                SEPARATOR,
                (
                    GOTO_DETAILS,
                    crate::i18n::text("转到详细信息"),
                    if host.is_some() { 0 } else { MF_GRAYED },
                ),
                (
                    SERVICE_ONLINE,
                    crate::i18n::text("联机搜索"),
                    disabled(true),
                ),
                (
                    SERVICES_CONSOLE,
                    crate::i18n::text("打开服务管理器"),
                    disabled(true),
                ),
            ]
        }
        _ => match page {
            Page::History => vec![
                (
                    CLEAR_HISTORY,
                    history_clear_label(app),
                    disabled(history_clearable(app)),
                ),
                (
                    HISTORY_SCOPE,
                    crate::i18n::text("所有用户（系统历史需要管理员权限）"),
                    checked(app.state.borrow().preferences.all_history),
                ),
                (
                    HISTORY_SOURCE,
                    crate::i18n::text("显示本地采集历史"),
                    checked(app.state.borrow().preferences.local_history),
                ),
            ],
            Page::Details => vec![(CHOOSE_COLUMNS, crate::i18n::text("选择其他列…"), 0)],
            Page::Startup => vec![(
                STARTUP_SETTINGS,
                crate::i18n::text("打开 Windows 启动应用设置"),
                disabled(true),
            )],
            Page::Services => vec![(
                SERVICES_CONSOLE,
                crate::i18n::text("打开服务管理器"),
                disabled(true),
            )],
            _ => vec![],
        },
    }
}

pub(in crate::ui) fn access_key(app: &App, key: u8) -> bool {
    let page = app.state.borrow().page;
    let id = match (page, key) {
        (Page::Details, b'E') => END,
        (Page::Details, b'R') => super::super::RESTART_EXPLORER,
        (Page::Details, b'I') => PROPERTIES,
        (Page::Details, b'O') => LOCATION,
        (Page::Details, b'L') => ONLINE,
        (Page::History, b'O') => OPEN_HISTORY,
        (Page::History, b'S' | b'L') => ONLINE,
        (Page::History, b'P' | b'I') => PROPERTIES,
        (Page::Startup, b'E') => STARTUP_ENABLE,
        (Page::Startup, b'D') => STARTUP_DISABLE,
        (Page::Startup, b'I') => STARTUP_PROPERTIES,
        (Page::Startup, b'O') => STARTUP_LOCATION,
        (Page::Startup, b'L') => STARTUP_ONLINE,
        (Page::Users, b'M') => {
            command(app, MANAGE_USERS);
            return true;
        }
        (Page::Users, b'D') => DISCONNECT,
        (Page::Services, b'O') => {
            command(app, SERVICES_CONSOLE);
            return true;
        }
        (Page::Services, b'S') => SERVICE_START_ID,
        (Page::Services, b'T') => SERVICE_STOP_ID,
        (Page::Services, b'R') => SERVICE_RESTART_ID,
        (Page::Services, b'D') => GOTO_DETAILS,
        _ => return false,
    };
    let selected = super::selection(app);
    if menu_entries(app, page, selected.as_ref())
        .iter()
        .any(|entry| entry.0 == id && entry.2 & MF_GRAYED == 0)
        && let Some(selected) = selected
    {
        execute(app, selected, id);
    }
    true
}

fn context_anchor(list: HWND, dpi: u32) -> (i32, i32) {
    let mut point = POINT {
        x: scale(20, dpi),
        y: scale(42, dpi),
    };
    if let Some(index) = processes::selected_index(list) {
        let mut bounds = RECT {
            left: LVIR_BOUNDS as i32,
            ..Default::default()
        };
        if send(
            list,
            LVM_GETITEMRECT,
            index,
            &mut bounds as *mut _ as LPARAM,
        ) != 0
        {
            point.y = bounds.bottom;
        }
    }
    unsafe { ClientToScreen(list, &mut point) };
    (point.x, point.y)
}

fn execute(app: &App, selected: Target, command_id: u16) {
    if command(app, command_id) {
        return;
    }
    match selected {
        Target::Process(process) => process_action(app, *process, command_id),
        Target::Startup(entry) => match command_id {
            STARTUP_EXPAND | STARTUP_COLLAPSE => {
                super::expand(app, Some(command_id == STARTUP_EXPAND))
            }
            STARTUP_ENABLE | STARTUP_DISABLE => app.run_job(move |owner| {
                let enabled = command_id == STARTUP_ENABLE;
                if let Some(action) = startup::machine_request(&entry, enabled) {
                    action.run(owner).map(|done| {
                        if done {
                            Effect::PageChanged(Page::Startup)
                        } else {
                            Effect::None
                        }
                    })
                } else {
                    startup::change(&entry, enabled).map(|()| Effect::PageChanged(Page::Startup))
                }
            }),
            _ => startup_file_action(app, command_id, entry.path, entry.name),
        },
        Target::StartupProcess(_, child) => startup_file_action(
            app,
            command_id,
            child.image.path.clone(),
            child.image.name.clone(),
        ),
        Target::User(user) => {
            if command_id == SWITCH_ACCOUNT {
                app.run_job(move |_| sessions::switch_account(&user).map(|()| Effect::None));
                return;
            }
            if matches!(command_id, CONNECT_USER | MESSAGE_USER) {
                let connect = command_id == CONNECT_USER;
                match actions::session_dialog::prompt(
                    app.instance,
                    app.window.get(),
                    &user,
                    connect,
                ) {
                    Ok(Some(input)) => app.run_job(move |_| {
                        if connect {
                            sessions::connect(&user, input.text())
                        } else {
                            sessions::send_message(&user, input.text())
                        }
                        .map(|()| Effect::Updated)
                    }),
                    Ok(None) => {}
                    Err(error) => win::message(app.window.get(), &error.to_string(), true),
                }
                return;
            }
            if !matches!(command_id, DISCONNECT | LOGOFF) {
                return;
            }
            let logoff = command_id == LOGOFF;
            let text = if logoff {
                crate::local_format!(
                    "确定要注销 {} 吗？该会话中未保存的工作可能丢失。",
                    "確定要登出 {} 嗎？該會話中未保存的工作可能丟失。",
                    "Sign off {}? Unsaved work in that session may be lost.",
                    user.account
                )
            } else {
                crate::local_format!(
                    "确定要断开 {} 的会话吗？",
                    "確定要斷開 {} 的會話嗎？",
                    "Disconnect the session for {}?",
                    user.account
                )
            };
            if app.confirm(&text) {
                app.run_job(move |_| {
                    sessions::end_session(&user, logoff).map(|()| Effect::Updated)
                });
            }
        }
        Target::Service(service, host) => {
            let change = match command_id {
                GOTO_DETAILS => {
                    if let Some(id) = host {
                        app.show_details(id);
                    }
                    return;
                }
                SERVICE_ONLINE => {
                    app.run_job(move |owner| {
                        actions::search_online(owner, &service.description).map(|()| Effect::None)
                    });
                    return;
                }
                SERVICE_START_ID => Change::Start,
                SERVICE_STOP_ID => Change::Stop,
                SERVICE_RESTART_ID => Change::Restart,
                SERVICE_PAUSE_ID => Change::Pause,
                SERVICE_RESUME_ID => Change::Resume,
                _ => return,
            };
            app.privileged_action(actions::privileged::Action::service(&service.name, change));
        }
        Target::History(row) => match command_id {
            SWITCH if row.local() => {
                if let Some(process) = history_window(app, &row.key) {
                    app.process_action_on(SWITCH, process);
                }
            }
            ONLINE => app.run_job(move |owner| {
                actions::search_online(owner, &actions::history_search(&row.key, &row.name))
                    .map(|()| Effect::None)
            }),
            PROPERTIES => app.run_job(move |owner| {
                let path = actions::history_file(&row.key)
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
                actions::file_properties(owner, path.as_os_str()).map(|()| Effect::None)
            }),
            _ => {}
        },
    }
}

fn startup_file_action(
    app: &App,
    command: u16,
    path: Option<std::path::PathBuf>,
    name: std::sync::Arc<str>,
) {
    match command {
        STARTUP_LOCATION | STARTUP_PROPERTIES => {
            if let Some(path) = path {
                app.run_job(move |owner| {
                    if command == STARTUP_LOCATION {
                        actions::open_path_location(owner, path.as_os_str())?;
                    } else {
                        actions::file_properties(owner, path.as_os_str())?;
                    }
                    Ok(Effect::None)
                });
            }
        }
        STARTUP_ONLINE => {
            app.run_job(move |owner| actions::search_online(owner, &name).map(|()| Effect::None))
        }
        _ => {}
    }
}

fn history_window(app: &App, raw: &str) -> Option<Process> {
    let session = sessions::current_session()?;
    let normalized = crate::win::identity::shell_identity(raw);
    let key = normalized.as_deref().unwrap_or(raw);
    let key = key.strip_prefix("shell:AppsFolder\\").unwrap_or(key);
    matching_window(&app.state.borrow().snapshot.processes, session, key).cloned()
}

pub(super) fn matching_window<'a>(
    processes: &'a [Process],
    session: u32,
    key: &str,
) -> Option<&'a Process> {
    let mut matches = processes.iter().filter(|p| {
        p.window != 0
            && p.id.started != 0
            && p.session == Some(session)
            && [p.application.as_deref(), p.image.as_deref()]
                .into_iter()
                .flatten()
                .any(|a| a.eq_ignore_ascii_case(key))
    });
    let found = matches.next()?;
    matches.next().is_none().then_some(found)
}

pub(super) fn switch_history(app: &App) {
    command(app, OPEN_HISTORY);
}

fn process_action(app: &App, process: Process, action: u16) {
    match action {
        FULL_KERNEL | KERNEL_STACKS if process.id.pid == 4 && app.job.borrow().is_none() => {
            let mode = if action == FULL_KERNEL {
                actions::KernelDump::Full
            } else {
                actions::KernelDump::Stacks
            };
            if let Some(path) = actions::kernel_dump_path(app.window.get(), mode) {
                app.kernel_dump(mode, path);
            }
        }
        VIRTUALIZATION => {
            if let Some(enabled) = process.details.virtualization {
                app.privileged_action(actions::privileged::Action::Virtualization(
                    process.id, !enabled,
                ));
            }
        }
        GOTO_DETAILS => app.show_details(process.id),
        GOTO_SERVICES => app.show_services(process.id.pid.to_string()),
        END => {
            if app.confirm(&crate::local_format!(
                "确定要结束 {}（PID {}）吗？",
                "確定要結束 {}（PID {}）嗎？",
                "End {} (PID {})?",
                process.name,
                process.id.pid
            )) {
                app.process_action_on(END, process);
            }
        }
        PROCESS_TREE => {
            let tree = actions::process_tree(process.id, &app.state.borrow().snapshot.processes);
            if app.confirm(&crate::local_format!(
                "确定要结束 {} 的进程树吗？此操作会影响 {} 个进程。",
                "確定要結束 {} 的處理程序樹嗎？此操作會影響 {} 個處理程序。",
                "End the process tree for {}? This affects {} processes.",
                process.name,
                tree.len()
            )) {
                app.privileged_action(actions::privileged::Action::End(tree));
            }
        }
        PRIORITY => {
            let entries = actions::PRIORITIES.map(|(value, label)| {
                (
                    value,
                    crate::i18n::text(label),
                    checked(process.priority == Some(value)),
                )
            });
            let commands = std::array::from_fn::<_, { actions::PRIORITIES.len() }, _>(|index| {
                (
                    PRIORITY_FIRST + index as u16,
                    entries[index].1,
                    entries[index].2,
                )
            });
            let mut anchor = POINT::default();
            unsafe { GetCursorPos(&mut anchor) };
            if let Some(choice) = app.menu_choice(&commands, anchor.x, anchor.y, TPM_LEFTALIGN)
                && let Some(&(value, name, _)) = entries.get((choice - PRIORITY_FIRST) as usize)
                && app.confirm(&crate::local_format!(
                    "将 {} 的优先级设置为「{name}」？",
                    "將 {} 的優先順序設定為「{name}」？",
                    "Change the priority of {} to {name}?",
                    process.name
                ))
            {
                app.privileged_action(actions::privileged::Action::Priority(process.id, value));
            }
        }
        AFFINITY => match actions::affinity_dialog(app.instance, app.window.get(), process.id) {
            Ok(true) => app.command(super::super::REFRESH, 0),
            Err(error) => win::message(app.window.get(), &error.to_string(), true),
            Ok(false) => {}
        },
        super::super::RESTART_EXPLORER => app.process_action(action),
        WAIT_CHAIN => {
            let identities = app
                .state
                .borrow()
                .snapshot
                .processes
                .iter()
                .filter(|row| row.id.started != 0)
                .map(|row| (row.id.pid, (row.id, row.name.clone())))
                .collect();
            app.run_job(move |_| {
                actions::inspection::analyze_wait_chain(process.id, &identities)
                    .map(Effect::WaitChain)
            })
        }
        _ => app.process_action_on(action, process),
    }
}
