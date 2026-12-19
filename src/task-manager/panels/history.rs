use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, HANDLE};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
use windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData;

use crate::model::TransferCounters;
use crate::win::{from_wide, known_folder};

const MAX_ROWS: usize = 768;
const MAX_KEY: usize = 512;
const MAX_NAME: usize = 256;
const MAX_FILE: u64 = 1024 * 1024;
const INTERVAL: Duration = Duration::from_secs(20);
const VERSION: &str = "rust-task-manager-history-v1";

#[derive(Clone, Debug)]
pub struct Entry {
    pub key: Arc<str>,
    pub name: Arc<str>,
    pub cpu: u64,
    pub received: Option<u64>,
    pub sent: Option<u64>,
    pub metered: Option<u64>,
    pub unmetered: Option<u64>,
    pub tile_bytes: Option<u64>,
    // The system accounts for a notification host's total and received bytes independently.
    pub(super) system_network_total: Option<u64>,
    pub(super) system_kind: Option<SystemAppKind>,
    pub cpu_available: bool,
    pub(super) local: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SystemAppKind {
    #[default]
    Other,
    Packaged,
    Edge,
}

impl Entry {
    pub(crate) fn is_packaged(&self) -> bool {
        matches!(self.system_kind, Some(SystemAppKind::Packaged))
            || (self.system_kind.is_none() && self.key.contains('!') && !self.key.contains('\\'))
    }

    pub fn local(&self) -> bool {
        self.local
    }

    pub fn visible_without_desktop_processes(&self) -> bool {
        match self.system_kind {
            None | Some(SystemAppKind::Packaged) => true,
            Some(SystemAppKind::Other) => false,
            Some(SystemAppKind::Edge) => self.cpu != 0 || self.network().is_some_and(|n| n != 0),
        }
    }

    pub fn network(&self) -> Option<u64> {
        self.system_network_total.or_else(|| {
            self.received
                .zip(self.sent)
                .map(|(received, sent)| received.saturating_add(sent))
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Temporary,
    Saved,
    ReadOnly,
    System,
}

#[derive(Clone, Default)]
pub struct Summary {
    pub since: u64,
    pub entries: Vec<Entry>,
    pub mode: Mode,
    pub loading_usage: bool,
    pub full: bool,
    pub error: Option<i32>,
}

struct Records {
    since: u64,
    rows: HashMap<(Arc<str>, bool), Entry>,
}

impl Records {
    fn empty() -> Self {
        Self {
            since: unix_seconds(),
            rows: HashMap::new(),
        }
    }

    fn read(path: &Path) -> io::Result<Self> {
        let mut data = String::new();
        File::open(path)?
            .take(MAX_FILE + 1)
            .read_to_string(&mut data)?;
        if data.len() as u64 > MAX_FILE {
            return Err(invalid());
        }
        let mut lines = data.lines();
        let (version, since) = lines
            .next()
            .and_then(|line| line.split_once('\t'))
            .ok_or_else(invalid)?;
        if version != VERSION {
            return Err(invalid());
        }
        let mut records = Self {
            since: since.parse().map_err(|_| invalid())?,
            rows: HashMap::new(),
        };
        for line in lines {
            let fields: Vec<_> = line.split('\t').take(7).collect();
            let [local, key, name, cpu, received, sent] = fields.as_slice() else {
                return Err(invalid());
            };
            let local = match *local {
                "1" => true,
                "0" => false,
                _ => return Err(invalid()),
            };
            let parse = |value: &str| -> io::Result<Option<u64>> {
                if value == "-" {
                    Ok(None)
                } else {
                    value.parse().map(Some).map_err(|_| invalid())
                }
            };
            if !valid_text(key, MAX_KEY)
                || !valid_text(name, MAX_NAME)
                || records.rows.len() >= MAX_ROWS
            {
                return Err(invalid());
            }
            let key: Arc<str> = Arc::from(*key);
            records.rows.insert(
                (key.clone(), local),
                Entry {
                    key,
                    name: Arc::from(*name),
                    cpu: cpu.parse().map_err(|_| invalid())?,
                    received: parse(received)?,
                    sent: parse(sent)?,
                    local,
                    metered: None,
                    unmetered: None,
                    tile_bytes: None,
                    system_network_total: None,
                    system_kind: None,
                    cpu_available: true,
                },
            );
        }
        Ok(records)
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let temp = path.with_extension("tmp");
        let mut file = BufWriter::new(File::create(&temp)?);
        writeln!(file, "{VERSION}\t{}", self.since)?;
        for row in self.rows.values() {
            write!(
                file,
                "{}\t{}\t{}\t{}\t",
                u8::from(row.local),
                row.key,
                row.name,
                row.cpu
            )?;
            if let Some(received) = row.received {
                write!(file, "{received}")?;
            } else {
                write!(file, "-")?;
            }
            write!(file, "\t")?;
            if let Some(sent) = row.sent {
                writeln!(file, "{sent}")?;
            } else {
                writeln!(file, "-")?;
            }
        }
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        fs::rename(temp, path)
    }
}

struct Storage {
    folder: PathBuf,
    lock: Option<File>,
    path: PathBuf,
}

pub struct History {
    storage: Option<Storage>,
    records: Records,
    mode: Mode,
    sync_at: Instant,
    dirty: bool,
    error: Option<i32>,
}

impl History {
    pub fn open() -> Self {
        if cfg!(test) {
            return Self::with_folder(None);
        }
        let folder = known_folder(&FOLDERID_LocalAppData).map(|path| path.join("RustTaskManager"));
        Self::with_folder(folder)
    }

    fn with_folder(folder: Option<PathBuf>) -> Self {
        let mut history = Self {
            storage: folder.map(|folder| Storage {
                path: folder.join("app-history-v1.tsv"),
                folder,
                lock: None,
            }),
            records: Records::empty(),
            mode: Mode::Temporary,
            sync_at: Instant::now() + INTERVAL,
            dirty: false,
            error: None,
        };
        history.load();
        history
    }

    fn load(&mut self) {
        let Some(storage) = &mut self.storage else {
            return;
        };
        if storage.lock.is_none() {
            let lock = fs::create_dir_all(&storage.folder).and_then(|()| {
                OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(FILE_SHARE_READ)
                    .open(storage.folder.join("history.lock"))
            });
            match lock {
                Ok(lock) => storage.lock = Some(lock),
                Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
                    self.mode = Mode::ReadOnly;
                }
                Err(error) => {
                    self.error = Some(code(&error));
                    return;
                }
            }
        }
        match Records::read(&storage.path) {
            Ok(records) => self.records = records,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                self.error = Some(code(&error));
                return;
            }
        }
        self.error = None;
        if storage.lock.is_some() {
            self.mode = Mode::Saved;
        }
    }

    pub fn can_collect(&self) -> bool {
        self.mode != Mode::ReadOnly
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        if now < self.sync_at {
            return false;
        }
        self.sync_at = now + INTERVAL;
        match self.mode {
            Mode::Saved => self.flush(),
            Mode::ReadOnly => {
                self.load();
                return self.mode == Mode::Saved;
            }
            Mode::Temporary => {}
            Mode::System => unreachable!(),
        }
        false
    }

    pub fn record(
        &mut self,
        key: Arc<str>,
        name: &Arc<str>,
        local: bool,
        cpu: u64,
        network: Option<TransferCounters>,
    ) {
        if !valid_text(name, MAX_NAME) || !valid_text(&key, MAX_KEY) {
            return;
        }
        let rows = &mut self.records.rows;
        let has_room = rows.len() < MAX_ROWS;
        let row = match rows.entry((key.clone(), local)) {
            std::collections::hash_map::Entry::Occupied(row) => row.into_mut(),
            std::collections::hash_map::Entry::Vacant(row) if has_room => row.insert(Entry {
                key,
                name: name.clone(),
                cpu: 0,
                received: None,
                sent: None,
                local,
                metered: None,
                unmetered: None,
                tile_bytes: None,
                system_network_total: None,
                system_kind: None,
                cpu_available: true,
            }),
            _ => return,
        };
        row.cpu = row.cpu.saturating_add(cpu);
        if let Some(network) = network {
            row.received = Some(row.received.unwrap_or(0).saturating_add(network.bytes_in));
            row.sent = Some(row.sent.unwrap_or(0).saturating_add(network.bytes_out));
        }
        self.dirty = true;
    }

    pub fn summarize(&self, summary: &mut Summary, all: bool) {
        summary.since = self.records.since;
        summary.mode = self.mode;
        summary.full = self.records.rows.len() == MAX_ROWS;
        summary.error = self.error;
        summary.entries.clear();
        summary.entries.extend(
            self.records
                .rows
                .values()
                .filter(|entry| entry.local || all)
                .cloned(),
        );
    }

    pub fn clear(&mut self) {
        if self.mode == Mode::ReadOnly {
            return;
        }
        let empty = Records::empty();
        if let Some(storage) = &self.storage
            && storage.lock.is_some()
        {
            if let Err(error) = empty.write(&storage.path) {
                self.error = Some(code(&error));
                return;
            }
            self.mode = Mode::Saved;
        }
        self.records = empty;
        self.dirty = false;
        self.error = None;
    }

    fn flush(&mut self) {
        if self.mode != Mode::Saved || !self.dirty {
            return;
        }
        if let Some(storage) = &self.storage {
            match self.records.write(&storage.path) {
                Ok(()) => {
                    self.dirty = false;
                    self.error = None;
                }
                Err(error) => self.error = Some(code(&error)),
            }
        }
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.flush();
    }
}

pub fn identity(handle: HANDLE) -> Option<Arc<str>> {
    let mut model = [0; 256];
    let mut length = model.len() as u32;
    if unsafe { GetApplicationUserModelId(handle, &mut length, model.as_mut_ptr()) } == 0 {
        let name = from_wide(&model).to_lowercase();
        if valid_text(&name, MAX_KEY) {
            return Some(name.into());
        }
    }
    let mut path = [0; 512];
    let mut length = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length) } != 0 {
        let path = from_wide(&path[..length as usize]).to_lowercase();
        if valid_text(&path, MAX_KEY) {
            return Some(path.into());
        }
    }
    None
}

fn valid_text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        crate::i18n::text("应用历史记录格式无效"),
    )
}

fn code(error: &io::Error) -> i32 {
    error.raw_os_error().unwrap_or(13)
}

#[cfg(test)]
#[path = "../../../tests/task-manager/history.rs"]
mod tests;
