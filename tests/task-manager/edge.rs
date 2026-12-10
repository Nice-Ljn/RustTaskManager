use super::*;

#[test]
fn titles_follow_verified_pids_shared_rows_and_hidden_columns() {
    let id = ProcessId {
        pid: 48,
        started: 17,
    };
    let members = HashMap::from([(id.pid, id)]);
    let rows = [
        [
            "第 任务 列未排序",
            "第 内存 列未排序",
            "第 进程 ID 列未排序",
        ],
        ["标签页: A", "270", "48"],
        ["扩展: B", "48", "48"],
        ["其他", "48", "99"],
    ]
    .map(|row| row.map(String::from).to_vec());
    let mut titles = HashMap::new();
    associate(&rows, &members, &mut titles);
    assert_eq!(titles[&id], ["标签页: A", "扩展: B"]);
    let tracker = Tracker {
        titles,
        ..Default::default()
    };
    let processes = [Process {
        id,
        ..Default::default()
    }];
    let mut view = vec![crate::model::Row::Child(0)];
    tracker.shared_rows(&mut view, &processes);
    assert_eq!(
        view,
        [
            crate::model::Row::Child(0),
            crate::model::Row::BrowserTask(0, 0),
            crate::model::Row::BrowserTask(0, 1)
        ]
    );
    let hidden = [["Task", "Memory"], ["Tab: A", "48"]].map(|row| row.map(String::from).to_vec());
    let mut result = HashMap::new();
    associate(&hidden, &members, &mut result);
    assert!(result.is_empty());
    assert!(tracker.names(ProcessId { started: 100, ..id }).is_empty());
}

#[test]
#[ignore = "opens and closes a disposable Microsoft Edge profile to verify browser task labels in the real Rust window"]
fn live_edge_process_tree() {
    use crate::ui::{
        self, processes,
        tests::{Window, wait_for},
    };
    use std::{
        env, fs,
        path::PathBuf,
        process::{Child, Command},
    };
    use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::Controls::*};
    let executable = [
        env::var_os("ProgramFiles(x86)"),
        env::var_os("ProgramFiles"),
    ]
    .into_iter()
    .flatten()
    .map(|root| PathBuf::from(root).join("Microsoft/Edge/Application/msedge.exe"))
    .find(|file| file.is_file())
    .expect("Edge must be installed");
    let folder = env::temp_dir().join(format!(
        "RustTaskManager-Edge-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&folder).unwrap();
    const TITLE: &str = "RustTaskManager Edge fixture";
    struct Fixture(Child, PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let mut windows = Windows {
                pid: self.0.id(),
                handles: Vec::new(),
            };
            unsafe { EnumWindows(Some(collect), &mut windows as *mut Windows as LPARAM) };
            for hwnd in windows.handles {
                unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
            }
            for _ in 0..50 {
                if self.0.try_wait().unwrap().is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
            if self.0.try_wait().unwrap().is_none() {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
            for _ in 0..25 {
                if fs::remove_dir_all(&self.1).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        }
    }
    let child = Command::new(executable)
        .arg(format!("--user-data-dir={}", folder.display()))
        .args([
            "--no-first-run",
            "--disable-first-run-ui",
            "--disable-background-mode",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-sync",
            "--window-position=-8000,-8000",
        ])
        .arg(format!("data:text/html,<title>{TITLE}</title>"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let fixture = Fixture(child, folder);
    let pid = fixture.0.id();
    let mut app = Box::new(ui::App::new(
        unsafe { GetModuleHandleW(std::ptr::null()) },
        Default::default(),
    ));
    let window = Window(ui::create_window(&app).unwrap());
    app.start_sampler(window.0).unwrap();
    wait_for(Duration::from_secs(30), || {
        let state = app.state.borrow();
        state
            .snapshot
            .processes
            .iter()
            .any(|p| p.id.pid == pid && p.windows.iter().any(|(_, title)| title.contains(TITLE)))
            && state
                .snapshot
                .processes
                .iter()
                .any(|p| p.parent_pid == pid && role(p) == Some("渲染进程"))
    });
    // Limit the test's expansion to descendants of its own disposable browser.
    drop(app.sampler.take());
    {
        let mut state = app.state.borrow_mut();
        let mut ids = HashSet::from([pid]);
        loop {
            let before = ids.len();
            for p in &state.snapshot.processes {
                if ids.contains(&p.parent_pid) {
                    ids.insert(p.id.pid);
                }
            }
            if ids.len() == before {
                break;
            }
        }
        state.snapshot.processes.retain(|p| ids.contains(&p.id.pid));
    }
    processes::refresh(&app, None, false);
    let row = app
        .state
        .borrow()
        .processes
        .rows
        .iter()
        .position(|row| matches!(row, crate::model::Row::Application(_)))
        .unwrap();
    let list = app.controls.get().unwrap().list;
    processes::select(list, row, true);
    processes::activate(&app, row);
    let has_title = || {
        (0..ui::send(list, LVM_GETITEMCOUNT, 0, 0) as usize).any(|index| {
            let mut name = [0u16; 512];
            let mut item = LVITEMW {
                pszText: name.as_mut_ptr(),
                cchTextMax: 512,
                ..Default::default()
            };
            ui::send(list, LVM_GETITEMTEXTW, index, &mut item as *mut _ as LPARAM);
            crate::win::from_wide(&name).contains(TITLE)
        })
    };
    wait_for(Duration::from_secs(24), || {
        processes::refresh(&app, None, false);
        has_title()
    });
    let state = app.state.borrow();
    let root = state
        .snapshot
        .processes
        .iter()
        .find(|p| p.id.pid == pid)
        .unwrap();
    let manager = state
        .processes
        .edge
        .managed
        .get(&root.id)
        .expect("the fixture opened its own browser task manager")
        .hwnd;
    assert_eq!(unsafe { IsWindowVisible(manager as HWND) }, 0);
    drop(state);
    unsafe {
        PostMessageW(manager as HWND, WM_CLOSE, 0, 0);
    }
    wait_for(Duration::from_secs(15), || {
        processes::refresh(&app, None, false);
        !has_title()
    });
    processes::activate(&app, row);
    processes::activate(&app, row);
    wait_for(Duration::from_secs(20), || {
        processes::refresh(&app, None, false);
        has_title()
    });
    let managed = app
        .state
        .borrow()
        .processes
        .edge
        .managed
        .values()
        .next()
        .unwrap()
        .hwnd;
    app.switch_page(crate::panels::Page::Details);
    wait_for(
        Duration::from_secs(5),
        || unsafe { IsWindow(managed as HWND) } == 0,
    );
}
