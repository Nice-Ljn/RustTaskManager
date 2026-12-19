use crate::{
    model::{Process, ProcessId},
    ui::icons::PngLoader,
};
use gpui::{App, Image, ImageFormat, Window};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};

const CAPACITY: usize = 128;
const IDLE: Duration = Duration::from_secs(30);
const SWEEP: Duration = Duration::from_secs(5);
const PENDING: usize = 64;
const ICON_DPI: u32 = 192;
const REFRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Key {
    Live { process: ProcessId, window: isize },
    History(Arc<str>),
}

impl Key {
    fn new(process: &Process) -> Self {
        Self::Live {
            process: process.id,
            window: if process.shared_app_windows {
                0
            } else {
                process.window
            },
        }
    }
}

struct Entry {
    image: Option<Arc<Image>>,
    read: Instant,
    used: Instant,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    next_sweep: Option<Instant>,
}

impl Cache {
    fn get(&mut self, key: &Key) -> Option<Option<Arc<Image>>> {
        let entry = self.entries.get_mut(key)?;
        entry.used = Instant::now();
        Some(entry.image.clone())
    }

    fn stale(&self, key: &Key) -> bool {
        self.entries
            .get(key)
            .is_none_or(|entry| entry.read.elapsed() >= REFRESH)
    }

    fn insert(&mut self, key: Key, image: Option<Arc<Image>>) -> Option<Arc<Image>> {
        let replaced = self.entries.remove(&key).and_then(|entry| entry.image);
        let mut evicted = replaced;
        if self.entries.len() >= CAPACITY
            && let Some(old) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        {
            evicted = self.entries.remove(&old).and_then(|entry| entry.image);
        }
        let now = Instant::now();
        self.entries.insert(
            key,
            Entry {
                image,
                read: now,
                used: now,
            },
        );
        evicted
    }

    fn sweep(&mut self, now: Instant, evicted: &mut Vec<Arc<Image>>) {
        if self.next_sweep.is_some_and(|next| now < next) {
            return;
        }
        self.next_sweep = Some(now + SWEEP);
        self.entries.retain(|_, entry| {
            if now.duration_since(entry.used) < IDLE {
                return true;
            }
            evicted.extend(entry.image.take());
            false
        });
    }

    fn filter_releases(&self, evicted: &mut Vec<Arc<Image>>) {
        if evicted.is_empty() {
            return;
        }
        // GPUI identifies images by their bytes. Several rows can share one asset.
        let mut retained = self
            .entries
            .values()
            .filter_map(|entry| entry.image.as_ref().map(|image| image.id()))
            .collect::<HashSet<_>>();
        evicted.retain(|image| retained.insert(image.id()));
    }
}

struct Worker {
    requests: SyncSender<Key>,
    results: Receiver<(Key, Option<Vec<u8>>)>,
    stopped: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct ProcessIcons {
    cache: Cache,
    pending: HashSet<Key>,
    worker: Option<Worker>,
}

impl ProcessIcons {
    pub(super) fn get(&mut self, process: &Process) -> Option<Arc<Image>> {
        if process.id.started == 0 {
            return None;
        }
        self.request(Key::new(process))
    }

    pub(super) fn history(&mut self, identity: &str) -> Option<Arc<Image>> {
        self.request(Key::History(identity.into()))
    }

    fn request(&mut self, key: Key) -> Option<Arc<Image>> {
        let image = self.cache.get(&key).flatten();
        if self.cache.stale(&key) && self.pending.len() < PENDING && !self.pending.contains(&key) {
            if self.worker.is_none() {
                self.worker = worker();
            }
            if self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.requests.try_send(key.clone()).is_ok())
            {
                self.pending.insert(key);
            }
        }
        image
    }

    pub(super) fn drain(&mut self) -> (bool, Vec<Arc<Image>>) {
        let Some(worker) = &self.worker else {
            return (false, Vec::new());
        };
        let mut changed = false;
        let mut evicted = Vec::new();
        while let Ok((key, png)) = worker.results.try_recv() {
            self.pending.remove(&key);
            let image = png.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
            if let Some(image) = self.cache.insert(key, image) {
                evicted.push(image);
            }
            changed = true;
        }
        self.cache.sweep(Instant::now(), &mut evicted);
        self.cache.filter_releases(&mut evicted);
        (changed, evicted)
    }

    pub(super) fn release_evicted(images: Vec<Arc<Image>>, window: &mut Window, cx: &mut App) {
        for image in images {
            let rendered = image.clone().get_render_image(window, cx);
            image.remove_asset(cx);
            if let Some(rendered) = rendered {
                let _ = window.drop_image(rendered);
            }
        }
    }
}

fn worker() -> Option<Worker> {
    let (requests, incoming) = mpsc::sync_channel::<Key>(PENDING);
    let (results, outgoing) = mpsc::sync_channel(PENDING);
    let stopped = Arc::new(AtomicBool::new(false));
    let stop = stopped.clone();
    thread::Builder::new()
        .name("task-manager-gpui-icons".into())
        .spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_ok();
            let mut loader = PngLoader::default();
            let mut loaded = 0;
            loop {
                let key = match incoming.recv_timeout(IDLE) {
                    Ok(key) => key,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        loader = PngLoader::default();
                        loaded = 0;
                        continue;
                    }
                };
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let png = if initialized {
                    match &key {
                        Key::Live { process, window } => {
                            // Limit native file icons even during uninterrupted scrolling.
                            if loaded == CAPACITY {
                                loader = PngLoader::default();
                                loaded = 0;
                            }
                            loaded += 1;
                            loader.process(
                                &Process {
                                    id: *process,
                                    window: *window,
                                    ..Default::default()
                                },
                                ICON_DPI,
                            )
                        }
                        Key::History(identity) => loader.identity(identity, ICON_DPI),
                    }
                } else {
                    None
                };
                if results.send((key, png)).is_err() {
                    break;
                }
            }
            if initialized {
                unsafe { RoUninitialize() };
            }
        })
        .ok()?;
    Some(Worker {
        requests,
        results: outgoing,
        stopped,
    })
}

#[cfg(test)]
#[path = "../../../tests/task-manager/gpui-icons.rs"]
mod tests;
