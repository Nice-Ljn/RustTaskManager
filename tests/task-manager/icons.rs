use super::*;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

fn own_process() -> Process {
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    assert_ne!(
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut start,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        },
        0
    );
    Process {
        id: ProcessId {
            pid: std::process::id(),
            started: ticks(start),
        },
        ..Process::default()
    }
}

pub(in crate::ui) fn verify_list_repaints_transparent_icon(
    app: &super::super::App,
    process: &Process,
) {
    use windows_sys::Win32::{Graphics::Gdi::*, UI::Controls::*};
    let list = app.controls.get().unwrap().list;
    let row = super::super::processes::selected_index(list).unwrap();
    let mut bounds = RECT::default();
    unsafe { GetClientRect(list, &mut bounds) };
    let notice = NMLVCUSTOMDRAW {
        nmcd: NMCUSTOMDRAW {
            hdr: NMHDR {
                hwndFrom: list,
                ..Default::default()
            },
            dwItemSpec: row,
            ..Default::default()
        },
        ..Default::default()
    };
    let slot = slot_rect(&notice).unwrap();
    let key = Key::new(process, app.dpi());
    let size = scale(ICON_DIP, app.dpi());
    let frame = raster::from_pixels(size, &vec![255; (size * size * 4) as usize]).unwrap();
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    for y in size / 4..size * 3 / 4 {
        for x in size / 4..size * 3 / 4 {
            let i = ((y * size + x) * 4) as usize;
            pixels[i + 2] = 255;
            pixels[i + 3] = 128;
        }
    }
    let loaded = raster::from_pixels(size, &pixels).unwrap();
    let set_icon = |icon| {
        app.icons.borrow_mut().entries.insert(
            key,
            Cached {
                icon: Some(icon),
                read: Instant::now(),
                used: 0,
            },
        );
    };
    unsafe {
        let screen = GetDC(list);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, bounds.right, bounds.bottom);
        let previous = SelectObject(dc, bitmap);
        ReleaseDC(list, screen);
        let render = || {
            send(list, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as LPARAM);
        };
        let read = || {
            let mut pixels = Vec::new();
            for y in slot.top..slot.bottom {
                for x in slot.left..slot.right {
                    pixels.push(GetPixel(dc, x, y));
                }
            }
            pixels
        };
        // Capture the desired image on a clean surface first.
        erase_slot(dc, bounds, app.palette.get().surface);
        set_icon(loaded.clone());
        render();
        let expected = read();
        assert!(
            expected
                .iter()
                .any(|color| *color & 255 > (*color >> 8) & 255),
            "the real list must paint the red test icon"
        );
        // Then replace an opaque placeholder on the same retained drawing surface.
        set_icon(frame);
        render();
        set_icon(loaded);
        for _ in 0..3 {
            render();
            assert!(
                read() == expected,
                "list repaint retained pixels from the previous icon"
            );
        }
        SelectObject(dc, previous);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
    app.icons.borrow_mut().entries.remove(&key);
}

#[test]
fn repaint_replaces_placeholder_and_does_not_accumulate_transparent_edges() {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 64, 40);
        ReleaseDC(null_mut(), screen);
        let old = SelectObject(dc, bitmap);
        let rect = RECT {
            left: 0,
            top: 0,
            right: 64,
            bottom: 40,
        };
        let placeholder = Icon::copy(LoadIconW(null_mut(), IDI_APPLICATION)).unwrap();
        let mut pixels = vec![0; 24 * 24 * 4];
        for y in 4..20 {
            for x in 4..20 {
                let at = (y * 24 + x) * 4;
                pixels[at + 2] = 255;
                pixels[at + 3] = 128;
            }
        }
        let loaded = raster::from_pixels(24, &pixels).unwrap();
        for background in [0xffffff, 0x202020, 0xe0d0c0] {
            erase_slot(dc, rect, background);
            DrawIconEx(
                dc,
                8,
                8,
                placeholder.handle(),
                32,
                24,
                0,
                null_mut(),
                DI_NORMAL,
            );
            // A late result may replace a placeholder, or sorting may put a child
            // icon at a different horizontal offset on the same physical row.
            let mut expected = None;
            for x in [8, 8, 8, 20, 20] {
                erase_slot(dc, rect, background);
                DrawIconEx(dc, x, 8, loaded.handle(), 24, 24, 0, null_mut(), DI_NORMAL);
                let edge = GetPixel(dc, x + 5, 13);
                if let Some(expected) = expected {
                    assert_eq!(edge, expected);
                }
                expected = Some(edge);
                for y in 0..40 {
                    for px in 0..64 {
                        if !(x + 4..x + 20).contains(&px) || !(12..28).contains(&y) {
                            assert_eq!(
                                GetPixel(dc, px, y),
                                background,
                                "old icon remained at ({px}, {y})"
                            );
                        }
                    }
                }
            }
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
}

#[test]
fn resized_icon_preserves_background_and_antialiased_edges() {
    use windows_sys::Win32::Graphics::Gdi::*;
    assert!(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
    let mut pixels = vec![0u8; 8 * 8 * 4];
    for y in 0..8 {
        for x in 3..8 {
            let i = (y * 8 + x) * 4;
            pixels[i + 2] = 255;
            pixels[i + 3] = 255;
        }
    }
    let source = raster::from_pixels(8, &pixels).unwrap();
    let resized = raster::scaled(&source, 4).unwrap();
    unsafe {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 4, 4);
        ReleaseDC(null_mut(), screen);
        let old = SelectObject(dc, bitmap);
        for background in [0xffffff, 0x804020] {
            let brush = CreateSolidBrush(background);
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 4,
                    bottom: 4,
                },
                brush,
            );
            DeleteObject(brush);
            assert_ne!(
                DrawIconEx(dc, 0, 0, resized.handle(), 4, 4, 0, null_mut(), DI_NORMAL),
                0
            );
            assert_eq!(GetPixel(dc, 0, 2), background);
            assert_eq!(GetPixel(dc, 3, 2), 0xff);
            let edge = GetPixel(dc, 1, 2);
            let expected_red = ((background & 255) + 255) as i32 / 2;
            assert!(
                ((edge & 255) as i32 - expected_red).abs() <= 2,
                "edge={edge:x}"
            );
            assert!((((edge >> 8) & 255) as i32 - ((background >> 8) & 255) as i32 / 2).abs() <= 2);
        }
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        CoUninitialize();
    }
}

#[test]
fn rectangular_icons_keep_all_four_corners_and_transparent_margins() {
    use windows::Win32::{
        Graphics::Imaging::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::WindowsAndMessaging::HICON,
    };
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        for (width, height) in [(14u32, 7u32), (7, 14)] {
            let mut source = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    source.extend_from_slice(&[
                        0,
                        if y < height / 2 { 0 } else { 255 },
                        if x < width / 2 { 0 } else { 255 },
                        255,
                    ]);
                }
            }
            let bitmap = factory
                .CreateBitmapFromMemory(
                    width,
                    height,
                    &GUID_WICPixelFormat32bppBGRA,
                    width * 4,
                    &source,
                )
                .unwrap();
            let icon = raster::fit_bitmap(&factory, &bitmap, 28).unwrap();
            let read = factory.CreateBitmapFromHICON(HICON(icon.handle())).unwrap();
            let read = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &read).unwrap();
            let mut pixels = [0u8; 28 * 28 * 4];
            read.CopyPixels(null(), 28 * 4, &mut pixels).unwrap();
            let pixel = |x: usize, y: usize| &pixels[(y * 28 + x) * 4..(y * 28 + x) * 4 + 4];
            let (x, y) = (
                (28 - width as usize * 2) / 2,
                (28 - height as usize * 2) / 2,
            );
            let (r, b) = (27 - x, 27 - y);
            for (px, py, color) in [
                (x, y, [0, 0, 0, 255]),
                (r, y, [0, 0, 255, 255]),
                (x, b, [0, 255, 0, 255]),
                (r, b, [0, 255, 255, 255]),
            ] {
                assert_eq!(pixel(px, py), color);
            }
            for py in 0..28 {
                for px in 0..28 {
                    if px < x || px > r || py < y || py > b {
                        assert_eq!(pixel(px, py)[3], 0);
                    }
                }
            }
        }
        CoUninitialize();
    }
}

#[test]
fn process_icons_validate_identity_and_share_file_cache() {
    assert!(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0);
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = Com;
    let process = own_process();
    let key = Key::new(&process, 96);
    let mut cache = HashMap::new();
    let first = load(key, &mut cache);
    let second = load(key, &mut cache);
    assert!(match (&first, &second) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    });
    assert_eq!(cache.len(), 1);
    let mut reused = key;
    reused.id.started += 1;
    assert!(load(reused, &mut cache).is_none());
    assert_ne!(key, reused);
    assert_ne!(key, Key { dpi: 144, ..key });
}

#[test]
fn icon_cache_supplies_fallback_and_bounds_owned_icons() {
    let mut cache = Cache::default();
    let mut process = Process {
        id: ProcessId { pid: 4, started: 0 },
        group: Group::System,
        ..Process::default()
    };
    assert!(cache.get(&process, 96, null_mut()).is_some());
    process.group = Group::Background;
    assert!(cache.get(&process, 192, null_mut()).is_some());
    assert!(
        cache.worker.is_none(),
        "unverifiable processes cannot schedule icon reads"
    );
    let (sender, receiver) = mpsc::sync_channel(PENDING);
    let (requests, _) = mpsc::sync_channel(PENDING);
    cache.worker = Some(Worker {
        requests,
        results: receiver,
        stopped: Arc::new(AtomicBool::new(false)),
    });
    for pid in 0..CAPACITY as u32 + 10 {
        let key = Key {
            id: ProcessId { pid, started: 1 },
            window: 0,
            dpi: 96,
        };
        sender.send((key, cache.fallback.clone())).unwrap();
        cache.drain();
        cache.clock += 1;
    }
    assert_eq!(cache.entries.len(), CAPACITY);
    assert!(!cache.entries.contains_key(&Key {
        id: ProcessId { pid: 0, started: 1 },
        window: 0,
        dpi: 96
    }));
    cache.stop();
    assert!(cache.worker.is_none());
}

#[test]
fn icon_worker_returns_visible_request_without_blocking_ui() {
    let process = own_process();
    let mut cache = Cache::default();
    assert!(cache.get(&process, 144, null_mut()).is_some());
    assert_eq!(cache.pending.len(), 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cache.pending.is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
        cache.drain();
    }
    assert!(cache.entries.contains_key(&Key::new(&process, 144)));
    assert!(cache.pending.is_empty());
    assert!(cache.get(&process, 144, null_mut()).is_some());
    assert!(
        cache.pending.is_empty(),
        "fresh icons must not be queried each frame"
    );
    cache.stop();
}

#[test]
fn window_icons_are_copied_and_reject_wrong_window_owner() {
    let process = own_process();
    let window = unsafe {
        CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            windows_sys::core::w!("Icon test"),
            0,
            0,
            0,
            20,
            20,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!window.is_null());
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }
    let _window = Window(window);
    let original = Icon::copy(unsafe { LoadIconW(null_mut(), IDI_WARNING) }).unwrap();
    unsafe {
        SendMessageW(
            window,
            WM_SETICON,
            ICON_SMALL as usize,
            original.handle() as LPARAM,
        )
    };
    let key = Key {
        window: window as isize,
        ..Key::new(&process, 96)
    };
    let copy = window_icon(key).unwrap();
    assert_ne!(copy.handle(), original.handle());
    drop(copy);
    assert!(Icon::copy(original.handle()).is_some());
    assert!(
        window_icon(Key {
            id: ProcessId {
                pid: u32::MAX,
                started: 1
            },
            ..key
        })
        .is_none()
    );
    assert!(window_icon(Key { window: 0, ..key }).is_none());
}
