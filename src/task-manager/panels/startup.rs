use std::ffi::OsStr;
pub(crate) mod impact;
mod runtime;
mod targets;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, FILETIME};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};

use super::registry::Key;
use crate::win::{from_wide, identity::package_installed, known_folder, ticks};

const CURRENT_VERSION: &str = "Software\\Microsoft\\Windows\\CurrentVersion";
const APP_MODEL: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Enabled,
    Disabled,
    DisabledByPolicy,
    EnabledByPolicy,
    Unknown,
}

impl Status {
    pub fn title(self) -> &'static str {
        match self {
            Self::Enabled => crate::i18n::text("已启用"),
            Self::Disabled => crate::i18n::text("已禁用"),
            Self::DisabledByPolicy => crate::i18n::text("已被策略禁用"),
            Self::EnabledByPolicy => crate::i18n::text("已由策略启用"),
            Self::Unknown => crate::i18n::text("未知"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    CommonFolder,
    Package,
}

impl Source {
    fn root(self) -> HKEY {
        match self {
            Self::MachineRun | Self::MachineRun32 | Self::CommonFolder => HKEY_LOCAL_MACHINE,
            _ => HKEY_CURRENT_USER,
        }
    }

    fn approval(self) -> &'static str {
        match self {
            Self::UserRun | Self::MachineRun => "Run",
            Self::MachineRun32 => "Run32",
            Self::UserFolder | Self::CommonFolder => "StartupFolder",
            Self::Package => unreachable!("packaged startup tasks have a separate state key"),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::UserRun => crate::i18n::text("当前用户 · 注册表"),
            Self::MachineRun => crate::i18n::text("所有用户 · 注册表"),
            Self::MachineRun32 => crate::i18n::text("所有用户 · 32 位注册表"),
            Self::UserFolder => crate::i18n::text("当前用户 · 启动文件夹"),
            Self::CommonFolder => crate::i18n::text("所有用户 · 启动文件夹"),
            Self::Package => crate::i18n::text("打包应用"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    source: Source,
    pub key: Arc<str>,
    pub name: Arc<str>,
    pub publisher: Option<Arc<str>>,
    pub command: Arc<str>,
    pub path: Option<PathBuf>,
    pub status: Status,
    package_state: Option<u32>,
    package_runtime: Option<runtime::Properties>,
    pub disabled_at: Option<u64>,
    pub impact: Option<impact::Usage>,
    pub impact_error: Option<i32>,
    pub children: Arc<[impact::BootProcess]>,
}

#[derive(Clone, Debug)]
pub struct ItemId(Source, Arc<str>);

impl PartialEq for ItemId {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && self.1.eq_ignore_ascii_case(&other.1)
    }
}
impl Eq for ItemId {}

impl Entry {
    /// Identifies a packaged startup task for Shell artwork lookup.
    pub fn package_task(&self) -> Option<(&str, &str)> {
        (self.source == Source::Package)
            .then(|| self.key.split_once('\\'))
            .flatten()
    }
    pub fn impact_level(&self) -> Option<u8> {
        impact::level(self)
    }
    pub fn source(&self) -> &'static str {
        self.source.title()
    }

    pub fn same_item(&self, other: &Self) -> bool {
        self.id() == other.id()
    }

    pub fn id(&self) -> ItemId {
        ItemId(self.source, self.key.clone())
    }
}

pub(crate) use targets::package_icon_identity;

pub(crate) fn impact_report<'a>(entries: impl Iterator<Item = &'a Entry>) -> Option<String> {
    use std::fmt::Write;
    let mut entries = entries.peekable();
    entries.peek()?;
    let cell = |s: &str| {
        let text = s.replace(char::is_control, " ");
        if text.trim_start().starts_with(['=', '+', '-', '@']) {
            format!("'{text}")
        } else {
            text
        }
    };
    let mut text = String::from(crate::i18n::text(
        "名称\t发布者\t来源\t状态\t启动影响\tCPU (ms)\t磁盘 I/O (字节)",
    ));
    for e in entries {
        let _ = write!(
            text,
            "\r\n{}\t{}\t{}\t{}\t{}",
            cell(&e.name),
            cell(e.publisher.as_deref().unwrap_or("—")),
            e.source(),
            e.status.title(),
            impact::level_title(e.impact_level())
        );
        if let Some(u) = e.impact {
            let _ = write!(
                text,
                "\t{}.{:03}\t{}",
                u.cpu_us / 1000,
                u.cpu_us % 1000,
                u.disk_bytes
            );
        } else {
            text.push_str(crate::i18n::text("\t未测量\t未测量"));
        }
    }
    Some(text)
}

pub fn enumerate() -> Arc<[Entry]> {
    let mut entries = Vec::new();
    for source in [Source::UserRun, Source::MachineRun, Source::MachineRun32] {
        run_entries(source, &mut entries);
    }
    for source in [Source::UserFolder, Source::CommonFolder] {
        folder_entries(source, &mut entries);
    }
    package_entries(&mut entries);
    impact::attach(&mut entries);
    entries.into()
}

pub fn firmware_post_ms() -> Option<u32> {
    let key = Key::open(
        HKEY_LOCAL_MACHINE,
        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power",
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
    .ok()?;
    let mut value = [0; 4];
    (key.read("FwPOSTTime", RRF_RT_REG_DWORD, &mut value).ok()? == value.len())
        .then_some(u32::from_le_bytes(value))
}

fn run_key(source: Source) -> io::Result<Key> {
    let view = if source == Source::MachineRun32 {
        KEY_WOW64_32KEY
    } else {
        KEY_WOW64_64KEY
    };
    Key::open(
        source.root(),
        &format!("{CURRENT_VERSION}\\Run"),
        KEY_QUERY_VALUE | view,
    )
}

fn read_command(key: &Key, name: &str, buffer: &mut [u16]) -> io::Result<String> {
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast(), std::mem::size_of_val(buffer))
    };
    let size = key.read(name, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, bytes)?;
    Ok(from_wide(&buffer[..size / 2]))
}

fn run_entries(source: Source, entries: &mut Vec<Entry>) {
    let Ok(key) = run_key(source) else { return };
    let mut buffer = vec![0; 16384];
    let approval = open_approval(source);
    let _ = key.each_name(false, |name| {
        let Ok(command) = read_command(&key, &name, &mut buffer) else {
            return;
        };
        if command.trim().is_empty() || entries.len() >= 2048 {
            return;
        }
        let path = command_path(&command);
        let publisher = path.as_deref().and_then(company);
        let (status, disabled_at) = approval_details(&approval, &name);
        entries.push(Entry {
            source,
            key: Arc::from(name.as_str()),
            name: display_name(path.as_deref(), &name),
            publisher,
            command: command.into(),
            path,
            status,
            disabled_at,
            package_state: None,
            package_runtime: None,
            impact: None,
            impact_error: None,
            children: Arc::default(),
        });
    });
}

fn startup_folder(source: Source) -> Option<PathBuf> {
    let id = if source == Source::CommonFolder {
        FOLDERID_CommonStartup
    } else {
        FOLDERID_Startup
    };
    known_folder(&id)
}

fn folder_entries(source: Source, entries: &mut Vec<Entry>) {
    let Some(folder) = startup_folder(source) else {
        return;
    };
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    let approval = open_approval(source);
    for file in files.flatten().take(512) {
        let name = file.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini")
            || !file.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        let path = file.path();
        let target = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            targets::shortcut(&path)
        } else {
            None
        };
        let label = path
            .file_stem()
            .unwrap_or(OsStr::new(&name))
            .to_string_lossy();
        let (status, disabled_at) = approval_details(&approval, &name);
        entries.push(Entry {
            source,
            key: Arc::from(name.as_str()),
            name: display_name(
                Some(target.as_ref().map_or(path.as_path(), |t| t.path.as_path())),
                &label,
            ),
            publisher: company(target.as_ref().map_or(path.as_path(), |t| t.path.as_path())),
            command: target.map_or_else(
                || Arc::from(format!("\"{}\"", path.display())),
                |t| t.command.into(),
            ),
            path: Some(path),
            status,
            disabled_at,
            package_state: None,
            package_runtime: None,
            impact: None,
            impact_error: None,
            children: Arc::default(),
        });
    }
}

fn package_entries(entries: &mut Vec<Entry>) {
    let Ok(model) = Key::open(HKEY_CURRENT_USER, APP_MODEL, KEY_READ) else {
        return;
    };
    let mut runtime = runtime::inventory().unwrap_or_default();
    let _ = model.each_name(true, |family| {
        let path = format!("{APP_MODEL}\\{family}");
        let Ok(package) = Key::open(HKEY_CURRENT_USER, &path, KEY_READ) else {
            return;
        };
        let mut installed = None;
        let _ = package.each_name(true, |task| {
            let path = format!("{path}\\{task}");
            let mut value = [0; 4];
            let Ok(task_key) = Key::open(HKEY_CURRENT_USER, &path, KEY_QUERY_VALUE) else {
                return;
            };
            let state = task_key.read("State", RRF_RT_REG_DWORD, &mut value);
            if !matches!(state, Ok(4)) || entries.len() >= 2048 {
                return;
            }
            if !*installed.get_or_insert_with(|| package_installed(&family)) {
                return;
            }
            let raw_state = u32::from_le_bytes(value);
            let kind = targets::task_kind(&family, &task);
            let package_runtime = runtime.remove(&runtime::key(&family, &task));
            let status = package_display_status(
                raw_state,
                kind,
                startup_support(kind),
                package_runtime.as_ref(),
            );
            let target = targets::package(&family, &task);
            let name = family
                .rsplit_once('_')
                .map_or(family.as_str(), |(name, _)| name);
            let name = targets::package_name(&family, &task).unwrap_or_else(|| Arc::from(name));
            entries.push(Entry {
                source: Source::Package,
                key: Arc::from(format!("{family}\\{task}")),
                name,
                publisher: targets::package_publisher(&family)
                    .or_else(|| target.as_ref().and_then(|t| company(&t.path))),
                command: target
                    .as_ref()
                    .map_or_else(|| Arc::from(task), |t| Arc::from(t.command.as_str())),
                path: target.map(|t| t.path),
                status,
                disabled_at: package_disabled_at(&task_key, status),
                package_state: Some(raw_state),
                package_runtime,
                impact: None,
                impact_error: None,
                children: Arc::default(),
            });
        });
    });
}

fn command_path(command: &str) -> Option<PathBuf> {
    let arguments = impact::expanded_arguments(command)?;
    let path = Path::new(arguments.first()?);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    if path.components().count() != 1 {
        return None;
    }
    let mut filename = path.to_owned();
    if filename.extension().is_none() {
        filename.set_extension("exe");
    }
    let system = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_System)?;
    let windows = system.parent()?.to_owned();
    let path_dirs = std::env::var_os("PATH").unwrap_or_default();
    [system, windows]
        .into_iter()
        .chain(std::env::split_paths(&path_dirs))
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&filename))
        .find(|candidate| candidate.is_file())
}

fn company(path: &Path) -> Option<Arc<str>> {
    crate::win::version_string(path, "CompanyName")
}

fn display_name(path: Option<&Path>, fallback: &str) -> Arc<str> {
    path.and_then(|p| crate::win::version_string(p, "FileDescription"))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| Arc::from(fallback))
}

fn approval_path(source: Source) -> String {
    format!(
        "{CURRENT_VERSION}\\Explorer\\StartupApproved\\{}",
        source.approval()
    )
}

fn open_approval(source: Source) -> io::Result<Key> {
    Key::open(
        source.root(),
        &approval_path(source),
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
}

fn read_approval(key: &io::Result<Key>, name: &str) -> io::Result<Option<u32>> {
    Ok(approval_record(key, name)?.map(|(flag, _)| flag))
}

fn approval_details(key: &io::Result<Key>, name: &str) -> (Status, Option<u64>) {
    let record = approval_record(key, name);
    let time = match &record {
        Ok(Some((3 | 7, ticks))) if *ticks != 0 && *ticks <= i64::MAX as u64 => Some(*ticks),
        _ => None,
    };
    (
        approved_status(record.map(|r| r.map(|(flag, _)| flag))),
        time,
    )
}

fn approval_record(key: &io::Result<Key>, name: &str) -> io::Result<Option<(u32, u64)>> {
    let mut value = [0; 64];
    let size = key
        .as_ref()
        .map_err(|error| io::Error::from_raw_os_error(error.raw_os_error().unwrap_or(1)))
        .and_then(|key| key.read(name, RRF_RT_REG_BINARY, &mut value));
    match size {
        Ok(12) => Ok(Some((
            u32::from_le_bytes(value[..4].try_into().unwrap()),
            u64::from_le_bytes(value[4..12].try_into().unwrap()),
        ))),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            crate::i18n::text("Windows 启动状态格式未知"),
        )),
        Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => Ok(None),
        Err(error) => Err(error),
    }
}

fn approved_status(result: io::Result<Option<u32>>) -> Status {
    match result {
        Ok(None | Some(2 | 6)) => Status::Enabled,
        Ok(Some(3 | 7)) => Status::Disabled,
        _ => Status::Unknown,
    }
}

fn approval_bytes(flag: Option<u32>, enabled: bool, time: u64) -> io::Result<[u8; 12]> {
    let base = match flag {
        None | Some(2 | 3) => 2u32,
        Some(6 | 7) => 6,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::i18n::text("Windows 启动状态格式未知"),
            ));
        }
    };
    let mut data = [0; 12];
    data[..4].copy_from_slice(&(base | u32::from(!enabled)).to_le_bytes());
    if !enabled {
        data[4..].copy_from_slice(&time.to_le_bytes());
    }
    Ok(data)
}

pub fn change(entry: &Entry, enabled: bool) -> io::Result<()> {
    let source = entry.source;
    let exists = match source {
        Source::Package => {
            return change_package(entry, enabled);
        }
        Source::CommonFolder | Source::UserFolder => startup_folder(source)
            .map(|path| path.join(&*entry.key))
            .is_some_and(|path| entry.path.as_ref() == Some(&path) && path.is_file()),
        _ => registered_command_matches(entry, run_key(source)),
    };
    change_approval(
        entry,
        enabled,
        exists,
        source.root(),
        &approval_path(source),
    )
}

pub(crate) fn machine_request(
    entry: &Entry,
    enabled: bool,
) -> Option<crate::actions::privileged::Action> {
    let kind = match entry.source {
        Source::MachineRun => 1,
        Source::MachineRun32 => 2,
        Source::CommonFolder => 3,
        _ => return None,
    };
    Some(crate::actions::privileged::Action::MachineStartup(
        kind,
        entry.key.to_string(),
        if kind == 3 {
            0
        } else {
            command_stamp(&entry.command)
        },
        enabled,
    ))
}

fn command_stamp(command: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    command.hash(&mut h);
    h.finish()
}

pub(crate) fn change_machine(kind: u8, name: &str, stamp: u64, enabled: bool) -> io::Result<()> {
    let source = match kind {
        1 => Source::MachineRun,
        2 => Source::MachineRun32,
        3 => Source::CommonFolder,
        _ => return Err(io::Error::from_raw_os_error(87)),
    };
    let exists = if kind == 3 {
        Path::new(name).file_name() == Some(OsStr::new(name))
            && !name.contains(':')
            && startup_folder(source).is_some_and(|p| p.join(name).is_file())
    } else {
        let command = read_command(&run_key(source)?, name, &mut vec![0; 16384])?;
        command_stamp(&command) == stamp
    };
    if !exists {
        return Err(io::Error::other(crate::i18n::text(
            "启动项已改变，请刷新后重试",
        )));
    }
    let flag = read_approval(&open_approval(source), name)?;
    let expected = if enabled {
        Status::Disabled
    } else {
        Status::Enabled
    };
    if approved_status(Ok(flag)) != expected {
        return Err(io::Error::other(crate::i18n::text(
            "启动状态已改变，请刷新后重试",
        )));
    }
    let mut now = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    Key::create(source.root(), &approval_path(source))?.write(
        name,
        REG_BINARY,
        &approval_bytes(flag, enabled, ticks(now))?,
    )
}

fn package_status(state: u32) -> Status {
    match state {
        0 | 1 => Status::Disabled,
        2 => Status::Enabled,
        3 => Status::DisabledByPolicy,
        4 => Status::EnabledByPolicy,
        _ => Status::Unknown,
    }
}

fn startup_support(kind: Option<targets::TaskKind>) -> io::Result<Option<u32>> {
    let name = match kind {
        Some(targets::TaskKind::FullTrust) => "SupportFullTrustStartupTasks",
        Some(targets::TaskKind::Uwp) => "SupportUwpStartupTasks",
        _ => return Ok(None),
    };
    let mut bytes = [0; 4];
    match Key::open(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        KEY_QUERY_VALUE | KEY_WOW64_64KEY,
    )
    .and_then(|key| key.read(name, RRF_RT_REG_DWORD, &mut bytes))
    {
        Ok(4) => Ok(Some(u32::from_le_bytes(bytes))),
        Err(e) if e.raw_os_error() == Some(2) => Ok(None),
        Err(e) => Err(e),
        _ => Err(io::Error::from_raw_os_error(13)),
    }
}

fn effective_package_status(
    raw: u32,
    kind: Option<targets::TaskKind>,
    support: io::Result<Option<u32>>,
) -> Status {
    match (kind, support) {
        (Some(_), Ok(Some(0))) => Status::DisabledByPolicy,
        _ if matches!(raw, 3 | 4) => package_status(raw),
        (Some(_), Ok(None | Some(1))) => package_status(raw),
        _ => Status::Unknown,
    }
}

fn package_display_status(
    raw: u32,
    kind: Option<targets::TaskKind>,
    support: io::Result<Option<u32>>,
    runtime: Option<&runtime::Properties>,
) -> Status {
    let fallback = effective_package_status(raw, kind, support);
    match (fallback, runtime) {
        (Status::DisabledByPolicy | Status::EnabledByPolicy, _) | (_, None) => fallback,
        (_, Some(task)) => package_status(task.state),
    }
}

fn package_disabled_at(key: &Key, status: Status) -> Option<u64> {
    if status != Status::Disabled {
        return None;
    }
    let mut value = [0; 8];
    (key.read("LastDisabledTime", RRF_RT_REG_QWORD, &mut value)
        .ok()?
        == value.len())
    .then_some(())?;
    let seconds = u64::from_le_bytes(value);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    if seconds == 0 || seconds > now {
        return None;
    }
    seconds.checked_add(11_644_473_600)?.checked_mul(10_000_000)
}

fn package_parts(key: &str) -> io::Result<(&str, &str)> {
    let (family, task) = key.split_once('\\').ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("无效的启动任务标识"),
        )
    })?;
    if [family, task].iter().any(|part| {
        part.is_empty() || part.contains(['\\', '/', '\0']) || matches!(*part, "." | "..")
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::text("无效的启动任务标识"),
        ));
    }
    Ok((family, task))
}

fn change_package(entry: &Entry, enabled: bool) -> io::Result<()> {
    let (family, task) = package_parts(&entry.key)?;
    if !package_installed(family) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("应用包已卸载，请刷新启动应用列表"),
        ));
    }
    let kind = targets::task_kind(family, task);
    let raw = entry
        .package_state
        .ok_or_else(|| io::Error::other(crate::i18n::text("缺少启动任务状态，请刷新后重试")))?;
    let path = format!("{APP_MODEL}\\{}", entry.key);
    if entry.package_runtime.is_some() {
        let mut bytes = [0; 4];
        let key = Key::open(HKEY_CURRENT_USER, &path, KEY_QUERY_VALUE)?;
        if key.read("State", RRF_RT_REG_DWORD, &mut bytes)? != 4 || u32::from_le_bytes(bytes) != raw
        {
            return Err(io::Error::other(crate::i18n::text(
                "启动任务状态已改变，请刷新后重试",
            )));
        }
        return runtime::change(
            family,
            task,
            |properties| {
                package_display_status(raw, kind, startup_support(kind), Some(properties))
                    == entry.status
                    && matches!(entry.status, Status::Enabled | Status::Disabled)
                    && entry
                        .package_runtime
                        .as_ref()
                        .is_some_and(|p| p.state == properties.state)
            },
            enabled,
        );
    }
    let status = effective_package_status(raw, kind, startup_support(kind));
    if !matches!(status, Status::Enabled | Status::Disabled) || status != entry.status {
        return Err(io::Error::other(crate::i18n::text(
            "任务注册或系统策略已改变，请在 Windows 启动应用设置中核对",
        )));
    }
    change_package_state(&path, raw, enabled)
}

fn change_package_state(path: &str, expected: u32, enabled: bool) -> io::Result<()> {
    // Open only an existing task. Never create a registration for an absent package.
    let key = Key::open(HKEY_CURRENT_USER, path, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    let mut bytes = [0; 4];
    if key.read("State", RRF_RT_REG_DWORD, &mut bytes)? != bytes.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            crate::i18n::text("启动任务状态格式无效"),
        ));
    }
    let raw = u32::from_le_bytes(bytes);
    let state = package_status(raw);
    if matches!(state, Status::DisabledByPolicy | Status::EnabledByPolicy) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            crate::i18n::text("此启动任务由组织策略管理"),
        ));
    }
    if state == Status::Unknown || raw != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            crate::i18n::text("启动任务状态已改变，请刷新后重试"),
        ));
    }
    // State 1 means explicitly disabled by this user; 0 means not yet enabled.
    // Other Windows-managed values (including consent metadata) are preserved.
    let desired = if enabled { 2u32 } else { 1u32 };
    key.write("State", REG_DWORD, &desired.to_le_bytes())?;
    if key.read("State", RRF_RT_REG_DWORD, &mut bytes)? != bytes.len()
        || u32::from_le_bytes(bytes) != desired
    {
        return Err(io::Error::other(crate::i18n::text(
            "Windows 未保留启动任务更改，请检查组织策略",
        )));
    }
    Ok(())
}

fn registered_command_matches(entry: &Entry, key: io::Result<Key>) -> bool {
    let mut buffer = vec![0; 16384];
    key.and_then(|key| read_command(&key, &entry.key, &mut buffer))
        .is_ok_and(|command| command == *entry.command)
}

fn change_approval(
    entry: &Entry,
    enabled: bool,
    exists: bool,
    root: HKEY,
    path: &str,
) -> io::Result<()> {
    if !exists {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::i18n::text("原启动项已更改或删除"),
        ));
    }
    let flag = read_approval(
        &Key::open(root, path, KEY_QUERY_VALUE | KEY_WOW64_64KEY),
        &entry.key,
    )?;
    let mut now = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    let data = approval_bytes(flag, enabled, ticks(now))?;
    Key::create(root, path)?.write(&entry.key, REG_BINARY, &data)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/startup.rs"]
mod tests;

/// Match current-session images and arguments, including resolved shortcut targets.
pub(crate) fn running(
    entry: &Entry,
    processes: &[crate::model::Process],
    session: Option<u32>,
) -> Option<bool> {
    let session = session?;
    let args = impact::arguments(&entry.command)?;
    let raw = Path::new(args.first()?);
    let target = if raw.is_absolute() {
        raw
    } else {
        entry.path.as_deref()?
    };
    if !target.is_absolute()
        || !target
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let filename = target.file_name()?.to_str()?;
    let mut unknown = false;
    for process in processes
        .iter()
        .filter(|p| p.session == Some(session) && p.name.eq_ignore_ascii_case(filename))
    {
        let Some(image) = &process.image else {
            unknown = true;
            continue;
        };
        if !target.as_os_str().eq_ignore_ascii_case(image.as_ref()) {
            continue;
        }
        if args.len() == 1 {
            return Some(true);
        }
        let Some(actual) = process.command.as_deref().and_then(impact::arguments) else {
            unknown = true;
            continue;
        };
        if actual[1..] == args[1..] {
            return Some(true);
        }
    }
    (!unknown).then_some(false)
}
