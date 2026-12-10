//! Read the process IDs that Edge itself exposes in its browser task manager.
//! No debugging port, browser profile or page content is accessed.
use crate::model::{Applications, Process, ProcessId};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND as WinHwnd, System::Com::*, UI::Accessibility::*};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::*,
};

#[derive(Default)]
pub(super) struct Tracker {
    titles: Labels,
    open: HashSet<ProcessId>,
    pending: Option<Pending>,
    managed: HashMap<ProcessId, Managed>,
    previous: Option<Instant>,
    active: Vec<ProcessId>,
}
type Labels = HashMap<ProcessId, Vec<String>>;

#[derive(Default)]
struct Update {
    labels: Labels,
    opened: Vec<Managed>,
}

struct Pending {
    result: Receiver<Update>,
    worker: Option<thread::JoinHandle<()>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Managed {
    browser: ProcessId,
    hwnd: isize,
    caption: String,
}
impl Drop for Managed {
    fn drop(&mut self) {
        let hwnd = self.hwnd as HWND;
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == self.browser.pid
            && unsafe { IsWindowVisible(hwnd) } == 0
            && crate::win::window_text(hwnd) == self.caption
            && crate::actions::live_process(self.browser, 0).is_ok()
        {
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }
}

struct Source {
    browser: ProcessId,
    window: isize,
    members: HashMap<u32, ProcessId>,
    open: bool,
}

impl Tracker {
    pub(super) fn names(&self, id: ProcessId) -> &[String] {
        self.titles.get(&id).map_or(&[], Vec::as_slice)
    }

    pub(super) fn shared_rows(&self, rows: &mut Vec<crate::model::Row>, processes: &[Process]) {
        if !self.titles.values().any(|names| names.len() > 1) {
            return;
        }
        let previous = std::mem::take(rows);
        for row in previous {
            rows.push(row);
            if let crate::model::Row::Child(i) = row {
                let count = self.names(processes[i].id).len();
                if count > 1 {
                    rows.extend((0..count).map(|task| crate::model::Row::BrowserTask(i, task)));
                }
            }
        }
    }
    pub(super) fn request(&mut self, id: ProcessId) {
        self.open.insert(id);
        self.previous = None;
    }
    pub(super) fn suspend(&mut self) {
        if let Some(pending) = &self.pending {
            pending.cancelled.store(true, Ordering::Release);
        }
        self.receive();
        self.titles.clear();
        self.managed.clear();
        self.active.clear();
        self.open.clear();
        self.previous = None;
    }

    fn receive(&mut self) -> bool {
        if let Some(pending) = &self.pending {
            match pending.result.try_recv() {
                Ok(update) if !pending.cancelled.load(Ordering::Acquire) => {
                    self.titles = update.labels;
                    self.managed
                        .extend(update.opened.into_iter().map(|m| (m.browser, m)));
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                _ => self.titles.clear(),
            }
            self.pending = None;
        }
        true
    }

    pub(super) fn refresh(&mut self, owner: HWND, apps: &Applications, processes: &[Process]) {
        if !self.receive() {
            return;
        }
        let mut sources = Vec::new();
        for group in apps
            .items
            .iter()
            .filter(|g| apps.expanded.contains(&g.summary.id))
        {
            for browser in group.members.iter().map(|&i| &processes[i]).filter(|p| {
                p.window != 0
                    && p.id.started != 0
                    && p.name.eq_ignore_ascii_case("msedge.exe")
                    && p.image.is_some()
            }) {
                let members = group
                    .members
                    .iter()
                    .map(|&i| &processes[i])
                    .filter(|p| {
                        p.id.started != 0
                            && p.session == browser.session
                            && p.image
                                .as_deref()
                                .zip(browser.image.as_deref())
                                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                    })
                    .map(|p| (p.id.pid, p.id))
                    .collect();
                sources.push(Source {
                    browser: browser.id,
                    window: browser.window,
                    members,
                    open: self.open.contains(&group.summary.id),
                });
            }
        }
        let mut active: Vec<_> = sources.iter().map(|s| s.browser).collect();
        active.sort_unstable_by_key(|id| (id.pid, id.started));
        let changed = self.active != active;
        self.managed.retain(|id, _| active.contains(id));
        self.active = active;
        self.open.clear();
        if sources.is_empty() {
            self.titles.clear();
            self.previous = None;
            return;
        }
        if !changed
            && self
                .previous
                .is_some_and(|at| at.elapsed() < Duration::from_secs(4))
        {
            return;
        }
        self.previous = Some(Instant::now());
        let owner = owner as isize;
        let (tx, rx) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancelled);
        if let Ok(worker) = thread::Builder::new()
            .name("edge-task-names".into())
            .spawn(move || {
                let mut result = Update::default();
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
                    for source in sources {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        if let Ok(update) = read(&source, owner) {
                            result.labels.extend(update.labels);
                            result.opened.extend(update.opened);
                        }
                    }
                    unsafe { CoUninitialize() };
                }
                if stop.load(Ordering::Acquire) {
                    result = Update::default();
                }
                if tx.send(result).is_ok() {
                    unsafe { PostMessageW(owner as HWND, super::EDGE_READY, 0, 0) };
                }
            })
        {
            self.pending = Some(Pending {
                result: rx,
                worker: Some(worker),
                cancelled,
            });
        }
    }
}

struct Windows {
    pid: u32,
    handles: Vec<isize>,
}
unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> i32 {
    let state = unsafe { &mut *(param as *mut Windows) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid != state.pid {
        return 1;
    }
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), 64) };
    if class[..n.max(0) as usize]
        .iter()
        .copied()
        .eq("Chrome_WidgetWin_1".encode_utf16())
    {
        state.handles.push(hwnd as isize);
    }
    1
}
fn browser_windows(pid: u32) -> Vec<isize> {
    let mut windows = Windows {
        pid,
        handles: Vec::new(),
    };
    unsafe { EnumWindows(Some(collect), &mut windows as *mut Windows as LPARAM) };
    windows.handles
}

fn manager_view(api: &IUIAutomation2, hwnd: isize) -> Option<IUIAutomationElement> {
    // Edge localizes the window caption. Identify the Chromium Views class and only
    // descend through the dialog frame, so a tab with the same title cannot supply a grid.
    let root = unsafe { api.ElementFromHandle(WinHwnd(hwnd as _)).ok()? };
    let walker = unsafe { api.ControlViewWalker().ok()? };
    let mut pending = vec![root];
    let mut visited = 0;
    while let Some(parent) = pending.pop() {
        let Ok(mut child) = (unsafe { walker.GetFirstChildElement(&parent) }) else {
            continue;
        };
        loop {
            visited += 1;
            if visited > 48 {
                return None;
            }
            let class = unsafe { child.CurrentClassName() }.ok()?.to_string();
            if class == "TaskManagerView" {
                return Some(child);
            }
            if matches!(
                class.as_str(),
                "RootView" | "NonClientView" | "DialogClientView" | "ClientView"
            ) || class.ends_with("FrameView")
            {
                pending.push(child.clone());
            }
            let Ok(next) = (unsafe { walker.GetNextSiblingElement(&child) }) else {
                break;
            };
            child = next;
        }
    }
    None
}

fn read(source: &Source, owner: isize) -> io::Result<Update> {
    let _browser = crate::actions::live_process(source.browser, 0)?;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(source.window as HWND, &mut pid) };
    let mut update = Update::default();
    if pid != source.browser.pid {
        return Ok(update);
    }
    let api: IUIAutomation2 =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
            .map_err(io::Error::other)?;
    unsafe {
        api.SetConnectionTimeout(500)
            .and_then(|()| api.SetTransactionTimeout(500))
    }
    .map_err(io::Error::other)?;
    let before = browser_windows(pid);
    let mut managers: Vec<_> = before
        .iter()
        .filter_map(|&h| manager_view(&api, h).map(|view| (h, view)))
        .collect();
    if managers.is_empty() && source.open {
        let foreground = unsafe { GetForegroundWindow() };
        if unsafe { PostMessageW(source.window as HWND, WM_COMMAND, 40006, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let until = Instant::now() + Duration::from_secs(4);
        while managers.is_empty() && Instant::now() < until {
            thread::sleep(Duration::from_millis(90));
            for h in browser_windows(pid)
                .into_iter()
                .filter(|h| !before.contains(h))
            {
                if let Some(view) = manager_view(&api, h) {
                    let hwnd = h as HWND;
                    let caption = crate::win::window_text(hwnd);
                    unsafe {
                        ShowWindowAsync(hwnd, SW_HIDE);
                    }
                    if foreground == owner as HWND && unsafe { GetForegroundWindow() } == hwnd {
                        unsafe {
                            SetForegroundWindow(foreground);
                        }
                    }
                    update.opened.push(Managed {
                        browser: source.browser,
                        hwnd: h,
                        caption,
                    });
                    managers.push((h, view));
                }
            }
        }
    }
    for (_, view) in managers {
        if let Ok(rows) = grid(&api, &view) {
            associate(&rows, &source.members, &mut update.labels);
        }
    }
    for names in update.labels.values_mut() {
        names.sort();
    }
    Ok(update)
}

fn grid(
    api: &IUIAutomation2,
    view: &IUIAutomationElement,
) -> windows::core::Result<Vec<Vec<String>>> {
    use windows::Win32::System::Variant::VARIANT;
    let condition = unsafe {
        api.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_DataGridControlTypeId.0),
        )?
    };
    let table = unsafe { view.FindFirst(TreeScope_Descendants, &condition)? };
    // Cache all names in one provider call; never traverse browser documents.
    let request = unsafe { api.CreateCacheRequest()? };
    unsafe {
        request.AddProperty(UIA_NamePropertyId)?;
        request.SetTreeScope(TreeScope_Subtree)?;
    }
    let table = unsafe { table.BuildUpdatedCache(&request)? };
    let rows = unsafe { table.GetCachedChildren()? };
    let mut result = Vec::new();
    for i in 0..unsafe { rows.Length()? }.min(4096) {
        let row = unsafe { rows.GetElement(i)? };
        let Ok(cells) = (unsafe { row.GetCachedChildren() }) else {
            continue;
        };
        let mut values = Vec::new();
        for j in 0..unsafe { cells.Length()? }.min(64) {
            let cell = unsafe { cells.GetElement(j)? };
            values.push(unsafe { cell.CachedName()? }.to_string());
        }
        if !values.is_empty() {
            result.push(values);
        }
    }
    Ok(result)
}

fn associate(
    rows: &[Vec<String>],
    members: &HashMap<u32, ProcessId>,
    result: &mut HashMap<ProcessId, Vec<String>>,
) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    // A numeric memory or CPU cell can equal a real PID. Only accept a named PID column.
    let col = header.iter().position(|name| {
        let lower = name.to_lowercase();
        if lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "pid")
        {
            return true;
        }
        let name = lower.replace([' ', '-', '.'], "");
        [
            "进程id",
            "进程标识符",
            "processid",
            "處理程序識別碼",
            "處理程序id",
            "prozessid",
            "iddeproceso",
            "idduprocessus",
            "iddoprocesso",
            "idprocesso",
            "プロセスid",
            "프로세스id",
        ]
        .iter()
        .any(|label| name.contains(label))
    });
    let Some(col) = col else {
        return;
    };
    let title = header
        .iter()
        .position(|v| {
            let v = v.to_lowercase();
            v.contains("任务")
                || v.contains("工作")
                || v.contains("task")
                || v.contains("tâche")
                || v.contains("tarea")
                || v.contains("aufgabe")
                || v.contains("タスク")
        })
        .unwrap_or(0);
    if title == col {
        return;
    }
    for row in data {
        let Some(id) = row
            .get(col)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .and_then(|pid| members.get(&pid))
        else {
            continue;
        };
        if let Some(name) = row.get(title).filter(|s| !s.is_empty()) {
            result
                .entry(*id)
                .or_default()
                .push(name.chars().filter(|c| !c.is_control()).take(256).collect());
        }
    }
}

pub(super) fn role(process: &Process) -> Option<&'static str> {
    if !process.name.eq_ignore_ascii_case("msedge.exe") {
        return None;
    }
    let command = process.command.as_deref()?;
    let kind = command
        .split_ascii_whitespace()
        .find_map(|arg| arg.strip_prefix("--type="));
    match kind {
        Some("renderer")
            if command
                .split_ascii_whitespace()
                .any(|arg| arg == "--extension-process") =>
        {
            Some(crate::i18n::text("扩展程序"))
        }
        Some("renderer") => Some(crate::i18n::text("渲染进程")),
        Some("gpu-process") => Some(crate::i18n::text("GPU 进程")),
        Some("utility") if command.contains("--utility-sub-type=network.mojom.NetworkService") => {
            Some(crate::i18n::text("网络服务"))
        }
        Some("utility") => Some(crate::i18n::text("实用程序")),
        Some("crashpad-handler") => Some(crate::i18n::text("崩溃报告程序")),
        None if process.window != 0 => Some(crate::i18n::text("浏览器")),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/edge.rs"]
mod tests;
