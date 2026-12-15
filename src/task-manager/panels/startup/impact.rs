//! Windows boot diagnostics. Missing or inaccessible measurements stay unknown.
use super::{Entry, Source, Status};
use crate::win::{owned, owned_wide};
use std::os::windows::io::AsRawHandle;
use std::{
    collections::{BTreeMap, HashMap},
    fs::{File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    System::{
        SystemInformation::GetWindowsDirectoryW,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub(crate) const MAX_FILE: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_XML: usize = MAX_FILE as usize * 3 / 2;
mod command;
mod xml;
use command::Command;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub cpu_us: u64,
    pub disk_bytes: u64,
}
impl Usage {
    pub fn level(self) -> u8 {
        // Windows uses 0.292 MiB for the lower disk boundary.
        if self.cpu_us > 1_000_000 || self.disk_bytes > 3 * 1024 * 1024 {
            3
        } else if self.cpu_us >= 300_000 || self.disk_bytes >= 306_185 {
            2
        } else {
            1
        }
    }
    #[cfg(test)]
    pub fn title(self) -> &'static str {
        level_title(Some(self.level()))
    }
    fn add(&mut self, other: Self) {
        self.cpu_us = self.cpu_us.saturating_add(other.cpu_us);
        self.disk_bytes = self.disk_bytes.saturating_add(other.disk_bytes);
    }
}
#[derive(Default)]
struct Process {
    pid: u32,
    parent: u32,
    start: u64,
    parent_start: u64,
    command: Option<Command>,
    cpu: Option<u64>,
    disk: Option<u64>,
    display: Option<BootProcess>,
}

#[derive(Clone, Debug)]
pub struct BootProcess {
    pub id: crate::model::ProcessId,
    pub command: Arc<str>,
    pub image: Arc<BootImage>,
    pub usage: Usage,
}

#[derive(Debug)]
pub struct BootImage {
    pub name: Arc<str>,
    pub publisher: Option<Arc<str>>,
    pub path: Option<PathBuf>,
}

impl BootProcess {
    pub fn running(&self, processes: &[crate::model::Process]) -> Option<bool> {
        let Some(p) = processes.iter().find(|p| p.id.pid == self.id.pid) else {
            return Some(false);
        };
        if self.id.started == 0 || p.id.started == 0 {
            return None;
        }
        // The WDI trace and GetProcessTimes can differ by up to ten seconds.
        Some(
            p.id.started >> 32 == self.id.started >> 32
                && p.id.started.abs_diff(self.id.started) <= 100_000_000,
        )
    }
}

#[derive(Default)]
pub struct Diagnostics {
    records: Vec<Process>,
    usable: bool,
}

pub(crate) struct DisplayDiagnostics {
    diagnostics: Diagnostics,
    last: Option<AnnotatedList>,
}

struct AnnotatedList {
    source: Arc<[Entry]>,
    displayed: Arc<[Entry]>,
}

impl DisplayDiagnostics {
    pub(crate) fn new(diagnostics: Diagnostics) -> Self {
        Self {
            diagnostics,
            last: None,
        }
    }

    pub(crate) fn apply(&mut self, entries: &mut Arc<[Entry]>) {
        if let Some(last) = &self.last
            && Arc::ptr_eq(entries, &last.source)
        {
            *entries = last.displayed.clone();
            return;
        }
        // The sampler shares an immutable list between enumerations. A fresh
        // allocation means registrations or their state may have changed.
        let source = entries.clone();
        self.diagnostics.apply(Arc::make_mut(entries));
        self.last = Some(AnnotatedList {
            source,
            displayed: entries.clone(),
        });
    }

    pub(crate) fn leave_page(&mut self) {
        self.last = None;
    }
}

impl Diagnostics {
    pub(crate) fn from_file(xml: Option<&str>) -> io::Result<Self> {
        match xml {
            Some(xml) => Self::from_xml(xml),
            None => Ok(Self::default()),
        }
    }

    pub fn from_xml(xml: &str) -> io::Result<Self> {
        let mut data = xml::parse(xml)?;
        if data.usable {
            // Resolve version resources once per image on the diagnostic reader thread.
            let mut images = HashMap::new();
            for record in &mut data.records {
                let Some(command) = record.command.as_ref().map(Command::text) else {
                    continue;
                };
                let Some((exe, _)) = command.strip_prefix('"').and_then(|s| s.split_once('"'))
                else {
                    continue;
                };
                let image = images.entry(exe.to_lowercase()).or_insert_with(|| {
                    let path = super::command_path(&command);
                    let fallback = Path::new(exe)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(exe);
                    Arc::new(BootImage {
                        name: super::display_name(path.as_deref(), fallback),
                        publisher: path.as_deref().and_then(super::company),
                        path,
                    })
                });
                record.display = Some(BootProcess {
                    id: crate::model::ProcessId {
                        pid: record.pid,
                        started: record.start,
                    },
                    command: command.into(),
                    image: image.clone(),
                    usage: record.measured_fields(),
                });
            }
        }
        Ok(data)
    }

    pub fn apply(&self, entries: &mut [Entry]) {
        for entry in entries.iter_mut() {
            entry.impact = None;
            entry.impact_error = None;
            entry.children = Arc::default();
        }
        if !self.usable {
            return;
        }
        let mut trees = ProcessTrees::new(&self.records);
        // Each process can be claimed once. Windows visits folders, Run keys, then packages.
        let mut ordered: Vec<_> = entries.iter_mut().collect();
        ordered.sort_by_key(|e| match e.source {
            Source::UserFolder => 0,
            Source::CommonFolder => 1,
            Source::MachineRun => 2,
            Source::UserRun => 3,
            Source::MachineRun32 => 4,
            Source::Package => 5,
        });
        for entry in ordered {
            let key = if entry.source == Source::Package {
                // Task Manager compares the system-supplied package executable verbatim.
                entry
                    .package_runtime
                    .as_ref()
                    .map(|p| Command::literal(&p.executable))
            } else {
                Command::parse(&entry.command)
            };
            if let Some((total, children)) = key.and_then(|key| trees.claim(&key)) {
                entry.impact = Some(total);
                // Task Manager expands the matched root and descendants only when it has at least two rows.
                if children.len() >= 2 {
                    entry.children = children.into();
                }
            }
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        (
            self.records.len(),
            self.records.iter().filter(|p| p.usage().is_some()).count(),
        )
    }

    pub fn usable(&self) -> bool {
        self.usable
    }
}

impl Process {
    fn measured_fields(&self) -> Usage {
        Usage {
            cpu_us: self.cpu.unwrap_or_default(),
            disk_bytes: self.disk.unwrap_or_default(),
        }
    }

    fn usage(&self) -> Option<Usage> {
        Some(Usage {
            cpu_us: self.cpu?,
            disk_bytes: self.disk?,
        })
    }
}

pub(super) fn attach(entries: &mut [Entry]) {
    match load() {
        Ok(data) => data.apply(entries),
        Err(e) => {
            for entry in entries {
                entry.impact_error = Some(e.raw_os_error().unwrap_or(13));
            }
        }
    }
}
pub(super) fn level(entry: &Entry) -> Option<u8> {
    entry.impact.map(Usage::level).or_else(|| {
        let disabled = entry.package_runtime.as_ref().map_or_else(
            || matches!(entry.status, Status::Disabled | Status::DisabledByPolicy),
            |p| p.state != 2,
        );
        disabled.then_some(0)
    })
}
pub(crate) fn level_title(level: Option<u8>) -> &'static str {
    match level {
        Some(0) => crate::i18n::text("无"),
        Some(1) => crate::i18n::text("低"),
        Some(2) => crate::i18n::text("中"),
        Some(3) => crate::i18n::text("高"),
        _ => crate::i18n::text("未计量"),
    }
}
fn invalid() -> io::Error {
    io::Error::from_raw_os_error(13)
}
pub(crate) fn process_sid(process: windows_sys::Win32::Foundation::HANDLE) -> io::Result<String> {
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let mut size = 0;
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut size,
        )
    };
    if size == 0 || size > 65536 {
        return Err(invalid());
    }
    let mut data = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let user = unsafe { &*data.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = unsafe { owned_wide(sid) };
    unsafe { LocalFree(sid.cast()) };
    Ok(result)
}
fn load() -> io::Result<Diagnostics> {
    let sid = process_sid(unsafe { GetCurrentProcess() })?;
    Diagnostics::from_file(read_xml(&sid)?.as_deref())
}

/// Fixed Windows diagnostic location; no caller-supplied path is accepted.
pub(crate) fn read_xml(sid: &str) -> io::Result<Option<String>> {
    if !sid.starts_with("S-1-")
        || !sid
            .bytes()
            .all(|c| c.is_ascii_digit() || c == b'-' || c == b'S')
    {
        return Err(invalid());
    }
    let mut windows = [0; 32768];
    let len = unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) } as usize;
    if len == 0 || len >= windows.len() {
        return Err(io::Error::last_os_error());
    }
    let dir = PathBuf::from(String::from_utf16_lossy(&windows[..len]))
        .join("System32/WDI/LogFiles/StartupInfo");
    match read_latest(&dir, sid) {
        Ok(xml) => Ok(Some(xml)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn read_latest(dir: &Path, sid: &str) -> io::Result<String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    // WDI rotates five files. Their known paths can be readable even when directory listing is denied.
    let mut latest = None;
    let mut error = io::Error::from_raw_os_error(2);
    for slot in 1..=5 {
        let path = dir.join(format!("{sid}_StartupInfo{slot}.xml"));
        let stamp = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .and_then(|file| file.metadata())
            .map(|m| m.last_write_time());
        match stamp {
            Ok(time) if latest.as_ref().is_none_or(|(at, _)| time > *at) => {
                latest = Some((time, path));
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => error = e,
            _ => {}
        }
    }
    let (_, path) = latest.ok_or(error)?;
    let mut bytes = Vec::new();
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    xml::decode(&bytes)
}

struct ProcessTrees<'a> {
    records: &'a [Process],
    roots: BTreeMap<&'a Command, Vec<usize>>,
    children: HashMap<(u32, u64), Vec<usize>>,
    claimed: Vec<bool>,
}

impl<'a> ProcessTrees<'a> {
    fn new(records: &'a [Process]) -> Self {
        let mut trees = Self {
            records,
            roots: BTreeMap::new(),
            children: HashMap::new(),
            claimed: vec![false; records.len()],
        };
        for (index, p) in records.iter().enumerate() {
            if let Some(command) = &p.command {
                trees.roots.entry(command).or_default().push(index);
            }
            trees
                .children
                .entry((p.parent, p.parent_start))
                .or_default()
                .push(index);
        }
        trees
    }

    fn claim(&mut self, command: &Command) -> Option<(Usage, Vec<BootProcess>)> {
        let root = *self
            .roots
            .get(command)?
            .iter()
            .find(|&&i| !self.claimed[i])?;
        let mut pending = vec![root];
        let mut total = Usage::default();
        let mut rows = Vec::new();
        while let Some(index) = pending.pop() {
            if std::mem::replace(&mut self.claimed[index], true) {
                continue;
            }
            let p = &self.records[index];
            total.add(p.measured_fields());
            if let Some(row) = &p.display {
                rows.push(row.clone());
            }
            if let Some(children) = self.children.get(&(p.pid, p.start)) {
                pending.extend(children.iter().rev());
            }
        }
        Some((total, rows))
    }
}

pub(super) fn arguments(command: &str) -> Option<Vec<String>> {
    let mut args = expanded_arguments(command)?;
    let exe = args.first_mut()?;
    *exe = exe.replace('/', "\\").to_lowercase();
    Some(args)
}

pub(super) fn expanded_arguments(command: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
    if command.trim().is_empty() {
        return None;
    }
    let mut count = 0;
    let ptr = unsafe { CommandLineToArgvW(crate::win::wide(command.trim()).as_ptr(), &mut count) };
    if ptr.is_null() {
        return None;
    }
    let mut args: Vec<_> = (0..count as usize)
        .map(|i| unsafe { owned_wide(*ptr.add(i)) })
        .collect();
    unsafe { LocalFree(ptr.cast()) };
    for argument in &mut args {
        *argument = expand_environment(argument);
    }
    Some(args)
}

fn expand_environment(value: &str) -> String {
    if !value.contains('%') {
        return value.to_owned();
    }
    let source = crate::win::wide(value);
    let mut buffer = vec![0u16; 32768];
    let length = unsafe {
        windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW(
            source.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    };
    if length > 1 && length as usize <= buffer.len() {
        crate::win::from_wide(&buffer[..length as usize - 1])
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
#[path = "../../../../tests/task-manager/startup_impact.rs"]
mod tests;
