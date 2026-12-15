use std::cell::LazyCell;
use std::fs;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::System::Threading::PROCESS_SET_INFORMATION;

use super::{apply_efficiency, check_critical, live_process, process_image_path};
use crate::{model::ProcessId, sampler, win};

#[derive(Debug, PartialEq)]
struct Rule {
    process: String,
    command: String,
    package: String,
}

impl Rule {
    fn parse(entry: &Value) -> Option<Self> {
        let (process, command, package) = if let Some(entry) = entry.as_str() {
            // Earlier Task Manager versions stored "process arguments <package>".
            let (process, rest) = entry.split_once(' ').unwrap_or((entry, ""));
            match rest.split_once('<') {
                Some((args, package)) => (
                    process,
                    args.strip_suffix(' ').unwrap_or(args),
                    package.strip_suffix('>')?,
                ),
                None => (process, rest, ""),
            }
        } else {
            let fields = entry.as_object()?;
            let optional = |key| fields.get(key).map_or(Some(""), Value::as_str);
            (
                fields.get("processName")?.as_str()?,
                optional("commandLine")?,
                optional("packageName")?,
            )
        };
        (!process.is_empty()).then(|| Self {
            process: process.to_lowercase(),
            command: command.to_lowercase(),
            package: package.to_lowercase(),
        })
    }
}

struct Rules(Vec<Rule>);

impl Rules {
    fn parse(value: &Value) -> Option<Self> {
        value
            .as_array()?
            .iter()
            .map(Rule::parse)
            .collect::<Option<_>>()
            .map(Self)
    }

    fn denies(
        &self,
        name: &str,
        is_manager: bool,
        command: impl FnOnce() -> Option<Arc<str>>,
        package: impl FnOnce() -> Option<Arc<str>>,
    ) -> bool {
        let name = name.to_lowercase();
        let mut matches = self
            .0
            .iter()
            .filter(|r| r.process == name || (is_manager && r.process == "taskmgr.exe"));
        if matches
            .clone()
            .any(|r| r.command.is_empty() && r.package.is_empty())
        {
            return true;
        }
        let command = LazyCell::new(|| command().map(|s| s.to_lowercase()).unwrap_or_default());
        let package = LazyCell::new(|| package().map(|s| s.to_lowercase()).unwrap_or_default());
        matches.any(|r| {
            (r.command.is_empty() || command.contains(&r.command))
                && (r.package.is_empty() || package.contains(&r.package))
        })
    }
}

// Built-in descriptors from Taskmgr.exe 10.0.26100.10248, used before the
// native Task Manager has saved its current user's list.
static BASELINE: LazyLock<Arc<Rules>> = LazyLock::new(|| {
    let value =
        serde_json::from_str(include_str!("../../../assets/task-manager-efficiency.json")).unwrap();
    Arc::new(Rules::parse(&value).unwrap())
});

struct Cache {
    rules: Arc<Rules>,
    last_good: String,
    checked: Option<Instant>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            rules: BASELINE.clone(),
            last_good: String::new(),
            checked: None,
        }
    }
}

impl Cache {
    fn read(&mut self, path: &Path, fresh: bool) -> Arc<Rules> {
        if fresh
            || self
                .checked
                .is_none_or(|time| time.elapsed() >= Duration::from_secs(1))
        {
            self.checked = Some(Instant::now());
            // A save can temporarily remove, lock or truncate the file. Keep the last
            // complete list until the replacement document can be read in full.
            if let Ok(text) = fs::read_to_string(path)
                && text != self.last_good
                && let Ok(Value::Object(fields)) =
                    serde_json::from_str(text.trim_start_matches('\u{feff}'))
                && let Some(rules) = match fields.get("EfficiencyModeDenyList") {
                    Some(entries) => Rules::parse(entries).map(Arc::new),
                    None => Some(BASELINE.clone()),
                }
            {
                self.rules = rules;
                self.last_good = text;
            }
        }
        self.rules.clone()
    }
}

fn current(fresh: bool) -> Arc<Rules> {
    static PATH: LazyLock<Option<PathBuf>> = LazyLock::new(|| win::task_manager_settings().ok());
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
    PATH.as_ref().map_or_else(
        || BASELINE.clone(),
        |path| {
            CACHE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .read(path, fresh)
        },
    )
}

fn eligible_process(id: ProcessId, rules: &Rules) -> io::Result<OwnedHandle> {
    if id.pid <= 4 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let handle = live_process(id, PROCESS_SET_INFORMATION)?;
    check_critical(&handle)?;
    let image = process_image_path(&handle)?;
    let path = Path::new(&image);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    static OWN_IMAGE: LazyLock<Option<PathBuf>> = LazyLock::new(|| std::env::current_exe().ok());
    let is_manager = id.pid == std::process::id()
        || OWN_IMAGE
            .as_ref()
            .is_some_and(|own| own.as_os_str().eq_ignore_ascii_case(&image));
    if rules.denies(
        &name.to_string_lossy(),
        is_manager,
        || sampler::command_line(handle.as_raw_handle()),
        || sampler::package_name(handle.as_raw_handle()),
    ) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            crate::i18n::text("Windows 任务管理器的效率模式排除名单包含此进程"),
        ));
    }
    Ok(handle)
}

pub fn available(id: ProcessId) -> bool {
    id.started != 0 && eligible_process(id, &current(false)).is_ok()
}

pub fn toggle(id: ProcessId, former_priority: Option<u32>) -> io::Result<Option<u32>> {
    toggle_with_rules(id, former_priority, &current(true))
}

fn toggle_with_rules(
    id: ProcessId,
    former_priority: Option<u32>,
    rules: &Rules,
) -> io::Result<Option<u32>> {
    let handle = eligible_process(id, rules)?;
    apply_efficiency(&handle, former_priority)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/efficiency.rs"]
mod tests;
