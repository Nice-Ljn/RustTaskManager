use super::*;
use crate::model::ProcessId;

#[test]
fn cached_icons_stay_with_the_process_generation_that_loaded_them() {
    let process = |started| Process {
        id: ProcessId { pid: 42, started },
        ..Default::default()
    };
    let original = Key::new(&process(100));
    let restarted = Key::new(&process(200));
    let first_image = Arc::new(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]));
    let second_image = Arc::new(Image::from_bytes(ImageFormat::Png, vec![4, 5, 6]));
    let mut cache = Cache::default();

    assert!(cache.insert(original.clone(), Some(first_image)).is_none());
    assert!(cache.get(&restarted).is_none());
    assert!(
        cache
            .insert(restarted.clone(), Some(second_image))
            .is_none()
    );

    assert_eq!(
        cache.get(&original).unwrap().unwrap().bytes.as_slice(),
        &[1, 2, 3]
    );
    assert_eq!(
        cache.get(&restarted).unwrap().unwrap().bytes.as_slice(),
        &[4, 5, 6]
    );
}

#[test]
fn replacing_a_stale_icon_returns_its_image_for_resource_cleanup() {
    let process = Process {
        id: ProcessId {
            pid: 42,
            started: 100,
        },
        ..Default::default()
    };
    let key = Key::new(&process);
    let previous = Arc::new(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]));
    let refreshed = Arc::new(Image::from_bytes(ImageFormat::Png, vec![4, 5, 6]));
    let mut cache = Cache::default();

    assert!(cache.insert(key.clone(), Some(previous)).is_none());
    let replaced = cache.insert(key.clone(), Some(refreshed)).unwrap();

    assert_eq!(replaced.bytes(), &[1, 2, 3]);
    assert_eq!(cache.get(&key).unwrap().unwrap().bytes(), &[4, 5, 6]);
}

#[test]
fn history_icons_distinguish_equal_filenames_and_cache_missing_artwork() {
    let mut cache = Cache::default();
    let first = Key::History(r"C:\One\App.exe".into());
    let second = Key::History(r"C:\Two\App.exe".into());
    cache.insert(first.clone(), None);
    cache.insert(
        second.clone(),
        Some(Arc::new(Image::from_bytes(ImageFormat::Png, vec![1]))),
    );
    assert!(!cache.stale(&first));
    assert!(cache.get(&first).unwrap().is_none());
    assert_eq!(cache.get(&second).unwrap().unwrap().bytes(), &[1]);
}

#[test]
fn scrolling_evicts_the_least_recently_used_icon() {
    let mut cache = Cache::default();
    let key = |n: usize| Key::History(n.to_string().into());
    for i in 0..CAPACITY {
        cache.insert(key(i), None);
    }
    let old = Instant::now() - Duration::from_secs(1);
    cache.entries.get_mut(&key(0)).unwrap().used = old;
    cache.entries.get_mut(&key(1)).unwrap().used = old;
    assert!(cache.get(&key(0)).is_some());
    cache.insert(key(CAPACITY), None);
    assert_eq!(cache.entries.len(), CAPACITY);
    assert!(cache.entries.contains_key(&key(0)));
    assert!(!cache.entries.contains_key(&key(1)));
}

#[test]
fn idle_icons_release_shared_render_data_once_after_the_last_user() {
    let mut cache = Cache::default();
    let live = Key::new(&Process::default());
    let shared = || Some(Arc::new(Image::from_bytes(ImageFormat::Png, vec![1])));
    cache.insert(Key::History("App.exe".into()), shared());
    cache.insert(Key::History("missing.exe".into()), None);
    cache.insert(live.clone(), shared());
    cache.insert(Key::History("copy.exe".into()), shared());
    let now = Instant::now() + IDLE;
    cache.entries.get_mut(&live).unwrap().used = now;
    let mut released = Vec::new();
    cache.sweep(now, &mut released);
    cache.filter_releases(&mut released);
    assert!(released.is_empty());
    assert_eq!(cache.entries.len(), 1);
    cache.sweep(now + IDLE, &mut released);
    cache.filter_releases(&mut released);
    assert_eq!(released.len(), 1);
    assert!(cache.entries.is_empty());
}
