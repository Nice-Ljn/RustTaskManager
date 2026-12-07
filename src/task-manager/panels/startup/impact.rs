//! Windows boot diagnostics. Missing or inaccessible measurements stay unknown.
use super::{Entry, Status};
use crate::win::{owned, owned_wide};
use std::os::windows::io::AsRawHandle;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, Read},
    path::PathBuf,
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
mod xml;
use xml::parse;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub cpu_us: u64,
    pub disk_bytes: u64,
}
impl Usage {
    pub fn title(self) -> &'static str {
        if self.cpu_us > 1_000_000 || self.disk_bytes > 3 * 1024 * 1024 {
            "高"
        } else if self.cpu_us >= 300_000 || self.disk_bytes >= 300 * 1024 {
            "中"
        } else {
            "低"
        }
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
    start: String,
    parent_start: String,
    command: String,
    cpu: Option<u64>,
    disk: Option<u64>,
}

pub struct Diagnostics(Vec<Process>);
impl Diagnostics {
    pub fn from_xml(xml: &str) -> io::Result<Self> {
        parse(xml).map(Self)
    }
    pub fn apply(&self, entries: &mut [Entry]) {
        let commands: Vec<_> = entries
            .iter()
            .map(|entry| {
                if entry.package_task().is_some() && entry.path.is_none() {
                    None // A manifest TaskId without a target is not a command line.
                } else {
                    arguments(&entry.command)
                }
            })
            .collect();
        let mut registrations = HashMap::new();
        for args in commands.iter().flatten() {
            *registrations.entry(args).or_insert(0usize) += 1;
        }
        for (entry, command) in entries.iter_mut().zip(&commands) {
            entry.impact = command
                .as_ref()
                .filter(|cmd| registrations.get(cmd) == Some(&1))
                .and_then(|cmd| measure_arguments(cmd, &self.0));
            entry.impact_error = None;
        }
    }
    pub fn counts(&self) -> (usize, usize) {
        (
            self.0.len(),
            self.0.iter().filter(|p| p.usage().is_some()).count(),
        )
    }
}
impl Process {
    fn usage(&self) -> Option<Usage> {
        Some(Usage {
            cpu_us: self.cpu?,
            disk_bytes: self.disk?,
        })
    }
}

pub(super) fn attach(entries: &mut [Entry]) {
    match load() {
        Ok(records) => Diagnostics(records).apply(entries),
        Err(e) => {
            for entry in entries {
                entry.impact_error = Some(e.raw_os_error().unwrap_or(13));
            }
        }
    }
}
pub(super) fn title(entry: &Entry) -> &'static str {
    if matches!(entry.status, Status::Disabled | Status::DisabledByPolicy) {
        "无"
    } else if let Some(usage) = entry.impact {
        usage.title()
    } else {
        "未测量"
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
fn load() -> io::Result<Vec<Process>> {
    let sid = process_sid(unsafe { GetCurrentProcess() })?;
    parse(&read_xml(&sid)?)
}

/// Fixed Windows diagnostic location; no caller-supplied path is accepted.
pub(crate) fn read_xml(sid: &str) -> io::Result<String> {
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
    let prefix = format!("{sid}_StartupInfo").to_lowercase();
    let mut latest = None;
    for file in std::fs::read_dir(dir)?.take(4096) {
        let file = file?;
        let name = file.file_name().to_string_lossy().to_lowercase();
        let Some(index) = name
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(".xml"))
        else {
            continue;
        };
        if index.is_empty() || !index.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        let time = metadata.modified()?;
        if latest.as_ref().is_none_or(|(at, _)| time > *at) {
            latest = Some((time, file.path()));
        }
    }
    let (_, path) = latest.ok_or_else(|| io::Error::from_raw_os_error(2))?;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid());
    }
    xml::decode(&bytes)
}
#[cfg(test)]
fn measure(command: &str, records: &[Process]) -> Option<Usage> {
    measure_arguments(&arguments(command)?, records)
}

fn measure_arguments(command: &[String], records: &[Process]) -> Option<Usage> {
    // Exact command matching prevents attributing a different invocation of
    // the same executable (e.g. an updater) to this startup registration.
    let mut selected: HashSet<usize> = records
        .iter()
        .enumerate()
        .filter(|(_, p)| arguments(&p.command).is_some_and(|args| args == command))
        .map(|(i, _)| i)
        .collect();
    if selected.is_empty() {
        return None;
    }
    let mut children = HashMap::<(u32, &str), Vec<usize>>::new();
    for (index, child) in records.iter().enumerate() {
        if !child.parent_start.is_empty() {
            children
                .entry((child.parent, &child.parent_start))
                .or_default()
                .push(index);
        }
    }
    let mut pending: Vec<_> = selected.iter().copied().collect();
    while let Some(index) = pending.pop() {
        if let Some(children) = children.get(&(records[index].pid, records[index].start.as_str())) {
            for &child in children {
                if selected.insert(child) {
                    pending.push(child);
                }
            }
        }
    }
    let mut total = Usage::default();
    for index in selected {
        total.add(records[index].usage()?);
    }
    Some(total)
}

fn arguments(command: &str) -> Option<Vec<String>> {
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
    for argument in args.iter_mut().skip(1) {
        *argument = expand_environment(argument);
    }
    let exe = args.first_mut()?;
    *exe = executable_identity(exe);
    Some(args)
}

fn executable_identity(executable: &str) -> String {
    let expanded = if executable.contains('%') {
        let source = crate::win::wide(executable);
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
            executable.to_owned()
        }
    } else {
        executable.to_owned()
    };
    expanded.replace('/', "\\").to_lowercase()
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
