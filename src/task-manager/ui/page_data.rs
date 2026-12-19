//! Read the two slow Windows inventories independently of process sampling.
use super::{Page, Preferences, Snapshot};
use crate::panels::{PanelData, history, sessions, startup, system_history};
use std::{
    io,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub(super) const READY: u32 = WM_APP + 7;

struct Slot<K, V> {
    key: Option<K>,
    revision: u64,
    pending: bool,
    completed: Option<Instant>,
    value: Option<V>,
}

impl<K, V> Default for Slot<K, V> {
    fn default() -> Self {
        Self {
            key: None,
            revision: 0,
            pending: false,
            completed: None,
            value: None,
        }
    }
}

impl<K: Copy + Eq, V> Slot<K, V> {
    fn invalidate(&mut self, discard: bool) {
        self.revision = self.revision.wrapping_add(1);
        self.pending = false;
        self.completed = None;
        if discard {
            self.value = None;
        }
    }

    fn request(&mut self, key: K, ttl: Duration) -> bool {
        if self.key != Some(key) {
            self.invalidate(true);
            self.key = Some(key);
        }
        if self.pending || self.completed.is_some_and(|t| t.elapsed() < ttl) {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.pending = true;
        true
    }

    fn publish(&mut self, revision: u64, value: V, complete: bool) -> bool {
        if revision != self.revision || !self.pending || (!complete && self.value.is_some()) {
            return false;
        }
        self.value = Some(value);
        if complete {
            self.completed = Some(Instant::now());
            self.pending = false;
        }
        true
    }
}

struct Loader<K, V> {
    slot: Arc<Mutex<Slot<K, V>>>,
    wake: mpsc::SyncSender<()>,
    ttl: Duration,
}

impl<K: Copy + Eq + Send + 'static, V: Clone + Send + 'static> Loader<K, V> {
    fn start(
        name: &str,
        window: HWND,
        page: Page,
        ttl: Duration,
        mut read: impl FnMut(K, &dyn Fn(V)) -> V + Send + 'static,
    ) -> io::Result<Self> {
        let (wake, requests) = mpsc::sync_channel(1);
        let slot = Arc::new(Mutex::new(Slot::<K, V>::default()));
        let target = Arc::downgrade(&slot);
        let window = window as usize;
        thread::Builder::new().name(name.into()).spawn(move || {
            let com = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) } >= 0;
            while requests.recv().is_ok() {
                let Some((revision, key)) = target.upgrade().and_then(|slot| {
                    let s = slot.lock().unwrap();
                    s.key.filter(|_| s.pending).map(|k| (s.revision, k))
                }) else {
                    continue;
                };
                // The UI can switch accounts, reset history, or close while a provider runs.
                let publish = |value, complete| {
                    if let Some(slot) = target.upgrade()
                        && slot.lock().unwrap().publish(revision, value, complete)
                        && window != 0
                    {
                        unsafe { PostMessageW(window as HWND, READY, page as usize, 0) };
                    }
                };
                let result = read(key, &|preview| publish(preview, false));
                publish(result, true);
            }
            if com {
                unsafe { CoUninitialize() };
            }
        })?;
        Ok(Self { slot, wake, ttl })
    }

    fn get(&self, key: K) -> Option<V> {
        let mut slot = self.slot.lock().unwrap();
        if slot.request(key, self.ttl) {
            // One outstanding wake is enough. The worker reads the most recent key.
            let _ = self.wake.try_send(());
        }
        slot.value.clone()
    }
}

#[derive(Clone)]
struct StartupList {
    entries: Arc<[startup::Entry]>,
    firmware_post_ms: Option<u32>,
}

pub(crate) struct PageData {
    history: Loader<bool, Arc<history::Summary>>,
    startup: Loader<(), StartupList>,
    session: Option<u32>,
}

impl PageData {
    pub(crate) fn start(window: HWND, prefs: Preferences) -> io::Result<Self> {
        let data = Self::on_demand(window)?;
        data.startup.get(());
        data.prepare_history(prefs);
        Ok(data)
    }

    pub(crate) fn on_demand(window: HWND) -> io::Result<Self> {
        let mut reader = system_history::Reader::default();
        let history = Loader::start(
            "task-manager-system-history",
            window,
            Page::History,
            Duration::from_secs(60),
            move |all, preview| reader.read(all, preview),
        )?;
        let startup = Loader::start(
            "task-manager-startup",
            window,
            Page::Startup,
            Duration::from_secs(10),
            |(), _| StartupList {
                entries: startup::enumerate(),
                firmware_post_ms: startup::firmware_post_ms(),
            },
        )?;
        Ok(Self {
            history,
            startup,
            session: sessions::current_session(),
        })
    }

    pub(crate) fn release_startup(&self) {
        self.startup.slot.lock().unwrap().invalidate(true);
    }

    pub(super) fn prepare_history(&self, prefs: Preferences) {
        if !prefs.local_history {
            self.history.get(prefs.all_history);
        }
    }

    pub(super) fn refresh(&self, page: Page, prefs: Preferences, discard: bool) {
        match page {
            Page::History if !prefs.local_history || discard => {
                self.history.slot.lock().unwrap().invalidate(discard);
                self.prepare_history(prefs);
            }
            Page::Startup => {
                self.startup.slot.lock().unwrap().invalidate(discard);
                self.startup.get(());
            }
            _ => {}
        }
    }

    /// A completed edit has a newer inventory than any in-flight periodic read.
    pub(crate) fn replace_startup(&self, entries: Arc<[startup::Entry]>) {
        let mut slot = self.startup.slot.lock().unwrap();
        let firmware_post_ms = slot.value.as_ref().and_then(|list| list.firmware_post_ms);
        slot.invalidate(false);
        slot.value = Some(StartupList {
            entries,
            firmware_post_ms,
        });
        slot.completed = Some(Instant::now());
    }

    pub(crate) fn apply(
        &self,
        page: Page,
        prefs: Preferences,
        snapshot: &mut Snapshot,
        local_revision: u64,
    ) {
        match page {
            Page::History => {
                let data = if prefs.local_history {
                    snapshot
                        .local_history
                        .as_ref()
                        .filter(|local| {
                            local.all == prefs.all_history && local.revision == local_revision
                        })
                        .map(|local| local.data.clone())
                } else {
                    self.history.get(prefs.all_history)
                };
                snapshot.panel = data.map_or(PanelData::None, PanelData::History);
            }
            Page::Startup => {
                snapshot.startup_running.clear();
                snapshot.panel = if let Some(list) = self.startup.get(()) {
                    snapshot.firmware_post_ms = list.firmware_post_ms;
                    if snapshot.time.is_some() && !snapshot.process_error {
                        snapshot
                            .startup_running
                            .extend(list.entries.iter().map(|entry| {
                                startup::running(entry, &snapshot.processes, self.session)
                            }));
                    }
                    PanelData::Startup(list.entries)
                } else {
                    snapshot.firmware_post_ms = None;
                    PanelData::None
                };
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/task-manager/page-data.rs"]
mod tests;
