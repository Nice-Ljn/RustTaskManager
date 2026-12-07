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
            "所有用户（系统历史需要管理员权限）",
            checked(app.state.borrow().preferences.all_history),
        ),
        Page::Startup => (STARTUP_SETTINGS, "打开 Windows 启动应用设置", 0),
        Page::Services => (SERVICES_CONSOLE, "打开服务管理器", 0),
        Page::Details => (CHOOSE_COLUMNS, "选择其他列…", 0),
        _ => return,
    };
    entries.extend([SEPARATOR, entry]);
    if page == Page::History {
        entries.push((
            HISTORY_SOURCE,
            "显示本地采集历史",
            checked(app.state.borrow().preferences.local_history),
        ));
    }
}

pub(in crate::ui) fn command(app: &App, command: u16) -> bool {
    match command {
        CLEAR_HISTORY => {
            if history_clearable(app)
                && app.confirm("要删除 Rust 任务管理器保存的使用历史记录吗？")
                && let Some(sampler) = app.sampler.get()
            {
                sampler.clear_history();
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
                app.jump(Page::Details, process.id.pid);
            }
        }
        GOTO_SERVICES if app.state.borrow().page == Page::Processes => {
            if let Some(process) = processes::selection(app) {
                app.jump(Page::Services, process.id.pid);
            }
        }
        _ => return false,
    }
    true
}

fn history_clearable(app: &App) -> bool {
    let state = app.state.borrow();
    matches!(&state.snapshot.panel, PanelData::History(data) if !matches!(data.mode, Mode::ReadOnly | Mode::System) && (!data.entries.is_empty() || data.error.is_some()))
}

pub(in crate::ui) fn primary_label(app: &App) -> Option<(&'static str, bool)> {
    let page = app.state.borrow().page;
    if page == Page::History {
        return Some(("删除使用历史", history_clearable(app)));
    }
    match super::selection(app)? {
        Target::Startup(entry) => match entry.status {
            startup::Status::Enabled => Some(("禁用", true)),
            startup::Status::Disabled => Some(("启用", true)),
            _ => None,
        },
        Target::User(user) => Some(("断开连接", user.connected && user.logon_time.is_some())),
        Target::Process(row) if page == Page::Details => Some(("结束任务", row.id.started != 0)),
        Target::Service(row) => match row.state {
            SERVICE_STOPPED => Some(("启动服务", true)),
            SERVICE_RUNNING => Some(("停止服务", row.controls & SERVICE_ACCEPT_STOP != 0)),
            SERVICE_PAUSED => Some((
                "继续服务",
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
        Target::Service(row) if row.state == SERVICE_STOPPED => SERVICE_START_ID,
        Target::Service(row) if row.state == SERVICE_PAUSED => SERVICE_RESUME_ID,
        Target::Service(_) => SERVICE_STOP_ID,
        Target::History(..) => return,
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
    let busy = app.job.borrow().is_some();
    let disabled = |enabled| if enabled && !busy { 0 } else { MF_GRAYED };
    let entries = match &selected {
        Some(Target::Startup(row)) => vec![
            (
                STARTUP_ENABLE,
                "启用",
                disabled(row.status == startup::Status::Disabled),
            ),
            (
                STARTUP_DISABLE,
                "禁用",
                disabled(row.status == startup::Status::Enabled),
            ),
            SEPARATOR,
            (
                STARTUP_LOCATION,
                "打开文件所在的位置",
                disabled(row.path.is_some()),
            ),
            (STARTUP_PROPERTIES, "属性", disabled(row.path.is_some())),
            (STARTUP_ONLINE, "联机搜索", disabled(true)),
            (
                STARTUP_SETTINGS,
                "打开 Windows 启动应用设置",
                disabled(true),
            ),
        ],
        Some(Target::User(row)) => vec![
            (
                CONNECT_USER,
                "连接",
                disabled(
                    row.logon_time.is_some()
                        && sessions::current_session().is_some_and(|id| id != row.id),
                ),
            ),
            (
                MESSAGE_USER,
                "发送消息…",
                disabled(row.logon_time.is_some()),
            ),
            (
                DISCONNECT,
                "断开连接",
                disabled(row.connected && row.logon_time.is_some()),
            ),
            (LOGOFF, "注销", disabled(row.logon_time.is_some())),
        ],
        Some(Target::Process(row)) if page == Page::Users => vec![
            (GOTO_DETAILS, "转到详细信息", 0),
            (
                SWITCH,
                "切换到窗口",
                disabled(row.window != 0 && row.id.started != 0),
            ),
            (END, "结束任务", disabled(row.id.started != 0)),
            (PROPERTIES, "属性", disabled(row.id.started != 0)),
        ],
        Some(Target::Process(row)) => {
            let allowed = disabled(row.id.started != 0);
            vec![
                (END, "结束任务\tDelete", allowed),
                (PROCESS_TREE, "结束进程树…", allowed),
                (
                    EFFICIENCY,
                    "效率模式",
                    allowed | checked(row.efficient == Some(true)),
                ),
                SEPARATOR,
                (PRIORITY, "设置优先级…", allowed),
                (AFFINITY, "设置关联性…", allowed),
                (
                    VIRTUALIZATION,
                    "UAC 虚拟化",
                    disabled(row.details.virtualization.is_some())
                        | checked(row.details.virtualization == Some(true)),
                ),
                (WAIT_CHAIN, "分析等待链…", allowed),
                (DUMP, "创建内存转储文件…", allowed),
                SEPARATOR,
                (LOCATION, "打开文件所在的位置", allowed),
                (ONLINE, "联机搜索", disabled(true)),
                (PROPERTIES, "属性", allowed),
                (GOTO_SERVICES, "转到服务", 0),
                SEPARATOR,
                (CHOOSE_COLUMNS, "选择其他列…", 0),
            ]
        }
        Some(Target::Service(row)) => {
            let can_stop = matches!(row.state, SERVICE_RUNNING | SERVICE_PAUSED)
                && row.controls & SERVICE_ACCEPT_STOP != 0;
            let can_pause = row.controls & SERVICE_ACCEPT_PAUSE_CONTINUE != 0;
            vec![
                (
                    SERVICE_START_ID,
                    "启动",
                    disabled(row.state == SERVICE_STOPPED),
                ),
                (SERVICE_STOP_ID, "停止", disabled(can_stop)),
                (SERVICE_RESTART_ID, "重新启动", disabled(can_stop)),
                (
                    SERVICE_PAUSE_ID,
                    "暂停",
                    disabled(can_pause && row.state == SERVICE_RUNNING),
                ),
                (
                    SERVICE_RESUME_ID,
                    "继续",
                    disabled(can_pause && row.state == SERVICE_PAUSED),
                ),
                SEPARATOR,
                (
                    GOTO_DETAILS,
                    "转到详细信息",
                    if row.pid != 0 { 0 } else { MF_GRAYED },
                ),
                (SERVICE_ONLINE, "联机搜索", disabled(true)),
                (SERVICES_CONSOLE, "打开服务管理器", disabled(true)),
            ]
        }
        _ => match page {
            Page::History => vec![
                (
                    CLEAR_HISTORY,
                    "删除使用历史记录",
                    disabled(history_clearable(app)),
                ),
                (
                    HISTORY_SCOPE,
                    "所有用户（系统历史需要管理员权限）",
                    checked(app.state.borrow().preferences.all_history),
                ),
                (
                    HISTORY_SOURCE,
                    "显示本地采集历史",
                    checked(app.state.borrow().preferences.local_history),
                ),
            ],
            Page::Details => vec![(CHOOSE_COLUMNS, "选择其他列…", 0)],
            Page::Startup => vec![(
                STARTUP_SETTINGS,
                "打开 Windows 启动应用设置",
                disabled(true),
            )],
            Page::Services => vec![(SERVICES_CONSOLE, "打开服务管理器", disabled(true))],
            _ => return,
        },
    };
    if let Some(action) = app.menu_choice(&entries, x, y, TPM_LEFTALIGN)
        && !command(app, action)
        && let Some(selected) = selected
    {
        execute(app, selected, action);
    }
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
        Target::Startup(entry) => app.run_job(move |owner| match command_id {
            STARTUP_ENABLE | STARTUP_DISABLE => {
                let enabled = command_id == STARTUP_ENABLE;
                if let Some(action) = startup::machine_request(&entry, enabled) {
                    action
                        .run(owner)
                        .map(|done| if done { Effect::Updated } else { Effect::None })
                } else {
                    startup::change(&entry, enabled).map(|()| Effect::Updated)
                }
            }
            STARTUP_LOCATION | STARTUP_PROPERTIES => {
                let Some(path) = entry.path else {
                    return Ok(Effect::None);
                };
                if command_id == STARTUP_LOCATION {
                    actions::open_path_location(owner, path.as_os_str())?;
                } else {
                    actions::file_properties(owner, path.as_os_str())?;
                }
                Ok(Effect::None)
            }
            STARTUP_ONLINE => actions::search_online(owner, &entry.name).map(|()| Effect::None),
            _ => Ok(Effect::None),
        }),
        Target::User(user) => {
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
                format!(
                    "确定要注销 {} 吗？该会话中未保存的工作可能丢失。",
                    user.account
                )
            } else {
                format!("确定要断开 {} 的会话吗？", user.account)
            };
            if app.confirm(&text) {
                app.run_job(move |_| {
                    sessions::end_session(&user, logoff).map(|()| Effect::Updated)
                });
            }
        }
        Target::Service(service) => {
            let change = match command_id {
                GOTO_DETAILS if service.pid != 0 => {
                    app.jump(Page::Details, service.pid);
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
        Target::History(..) => {}
    }
}

fn process_action(app: &App, process: Process, action: u16) {
    match action {
        VIRTUALIZATION => {
            if let Some(enabled) = process.details.virtualization {
                app.privileged_action(actions::privileged::Action::Virtualization(
                    process.id, !enabled,
                ));
            }
        }
        GOTO_DETAILS => app.jump(Page::Details, process.id.pid),
        GOTO_SERVICES => app.jump(Page::Services, process.id.pid),
        END => {
            if app.confirm(&format!(
                "确定要结束 {}（PID {}）吗？",
                process.name, process.id.pid
            )) {
                app.process_action_on(END, process);
            }
        }
        PROCESS_TREE => {
            let tree = actions::process_tree(process.id, &app.state.borrow().snapshot.processes);
            if app.confirm(&format!(
                "确定要结束 {} 的进程树吗？此操作会影响 {} 个进程。",
                process.name,
                tree.len()
            )) {
                app.privileged_action(actions::privileged::Action::End(tree));
            }
        }
        PRIORITY => {
            let entries = actions::PRIORITIES
                .map(|(value, label)| (value, label, checked(process.priority == Some(value))));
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
                && app.confirm(&format!("将 {} 的优先级设置为「{name}」？", process.name))
            {
                app.privileged_action(actions::privileged::Action::Priority(process.id, value));
            }
        }
        AFFINITY => match actions::affinity_dialog(app.instance, app.window.get(), process.id) {
            Ok(true) => app.command(super::super::REFRESH, 0),
            Err(error) => win::message(app.window.get(), &error.to_string(), true),
            Ok(false) => {}
        },
        WAIT_CHAIN => {
            app.run_job(move |_| actions::analyze_wait_chain(process.id).map(Effect::Message))
        }
        _ => app.process_action_on(action, process),
    }
}
