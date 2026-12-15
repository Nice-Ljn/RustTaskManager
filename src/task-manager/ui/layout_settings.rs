use super::{App, MIN_CLIENT, performance::Summary, scale, send};
use crate::panels::{
    Page,
    preferences::{read_view, write_view},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
    UI::{Controls::*, WindowsAndMessaging::*},
};

#[derive(Clone, Copy, PartialEq)]
struct Column {
    id: u8,
    width: u16,
}

fn decode(bytes: &[u8]) -> Vec<Column> {
    if !bytes.len().is_multiple_of(3) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for chunk in bytes.chunks_exact(3) {
        let width = u16::from_le_bytes([chunk[1], chunk[2]]);
        if width > 16000 || result.iter().any(|c: &Column| c.id == chunk[0]) {
            return Vec::new();
        }
        result.push(Column {
            id: chunk[0],
            width,
        });
    }
    result
}

#[derive(Default)]
pub(super) struct Grid {
    list: HWND,
    page: Option<Page>,
    ids: Vec<u8>,
    baseline: Vec<Column>,
}

impl Grid {
    pub(super) fn apply(
        &mut self,
        list: HWND,
        page: Page,
        ids: impl Iterator<Item = u8>,
        dpi: u32,
    ) {
        self.list = list;
        self.page = Some(page);
        self.ids = ids.collect();
        self.baseline.clear();
        if self.ids.is_empty() {
            return;
        }
        let saved = decode(&read_view(&format!("Grid{}V1", page as u8)));
        let mut order: Vec<i32> = Vec::new();
        for col in &saved {
            if let Some(i) = self.ids.iter().position(|id| *id == col.id) {
                send(
                    list,
                    LVM_SETCOLUMNWIDTH,
                    i,
                    scale(i32::from(col.width), dpi) as isize,
                );
                order.push(i as i32);
            }
        }
        for i in 0..self.ids.len() as i32 {
            if !order.contains(&i) {
                let at = order
                    .iter()
                    .position(|&present| present > i)
                    .unwrap_or(order.len());
                order.insert(at, i);
            }
        }
        send(
            list,
            LVM_SETCOLUMNORDERARRAY,
            order.len(),
            order.as_ptr() as isize,
        );
        self.baseline = self.current(dpi);
    }

    fn current(&self, dpi: u32) -> Vec<Column> {
        let mut order = vec![0i32; self.ids.len()];
        if order.is_empty()
            || send(
                self.list,
                LVM_GETCOLUMNORDERARRAY,
                order.len(),
                order.as_mut_ptr() as isize,
            ) == 0
        {
            return Vec::new();
        }
        order
            .into_iter()
            .filter_map(|i| {
                let id = *self.ids.get(usize::try_from(i).ok()?)?;
                let pixels = send(self.list, LVM_GETCOLUMNWIDTH, i as usize, 0) as i64;
                let width = ((pixels * 96 + i64::from(dpi) / 2) / i64::from(dpi.max(1)))
                    .clamp(0, 16000) as u16;
                Some(Column { id, width })
            })
            .collect()
    }

    pub(super) fn save(&mut self, dpi: u32) {
        let Some(page) = self.page else { return };
        let current = self.current(dpi);
        if current.len() != self.ids.len() || current == self.baseline {
            return;
        }
        let key = format!("Grid{}V1", page as u8);
        let mut saved = decode(&read_view(&key));
        // Preserve hidden columns and widths changed in another open window.
        let changed_order = !current
            .iter()
            .map(|c| c.id)
            .eq(self.baseline.iter().map(|c| c.id));
        for (index, col) in current.iter().enumerate() {
            match saved.iter_mut().find(|c| c.id == col.id) {
                Some(old)
                    if self
                        .baseline
                        .iter()
                        .any(|c| c.id == col.id && c.width != col.width) =>
                {
                    old.width = col.width
                }
                None => {
                    let next = current[index + 1..]
                        .iter()
                        .find_map(|next| saved.iter().position(|s| s.id == next.id));
                    saved.insert(next.unwrap_or(saved.len()), *col);
                }
                _ => {}
            }
        }
        if changed_order {
            let visible: Vec<_> = current
                .iter()
                .filter_map(|c| saved.iter().copied().find(|s| s.id == c.id))
                .collect();
            let mut ordered = visible.into_iter();
            for col in &mut saved {
                if self.ids.contains(&col.id) {
                    *col = ordered.next().unwrap();
                }
            }
        }
        let bytes = saved
            .iter()
            .flat_map(|c| {
                let [a, b] = c.width.to_le_bytes();
                [c.id, a, b]
            })
            .collect::<Vec<_>>();
        if write_view(&key, &bytes).is_ok() {
            self.baseline = current;
        }
    }
}

fn placement(window: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    (unsafe { GetWindowPlacement(window, &mut p) } != 0).then_some(p)
}

fn window_setting(app: &App) -> (&'static str, usize) {
    if app.performance_summary() == Summary::Off {
        ("WindowPlacementV1", 0)
    } else {
        ("SummaryWindowPlacementV1", 1)
    }
}

pub(super) fn save_window(app: &App) {
    let window = app.window.get();
    if unsafe { IsWindowVisible(window) } == 0 {
        return;
    }
    let Some(p) = placement(window) else { return };
    let r = p.rcNormalPosition;
    let maximized = p.showCmd == SW_MAXIMIZE as u32 || p.flags & WPF_RESTORETOMAXIMIZED != 0;
    let data = [r.left, r.top, r.right, r.bottom, maximized as i32];
    let (key, index) = window_setting(app);
    if app.placement[index].get() != Some(data)
        && write_view(
            key,
            &data
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .is_ok()
    {
        app.placement[index].set(Some(data));
    }
}

pub(super) fn restore_window(app: &App, startup: bool) -> Option<bool> {
    let (key, index) = window_setting(app);
    let bytes = read_view(key);
    if bytes.len() != 20 {
        return None;
    }
    let data: [i32; 5] =
        std::array::from_fn(|i| i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
    let [left, top, right, bottom, max] = data;
    let rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    if right.saturating_sub(left) < 100
        || bottom.saturating_sub(top) < 100
        || unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null()
    {
        return None;
    }
    let mut p = placement(app.window.get())?;
    p.rcNormalPosition = rect;
    p.flags = 0;
    p.showCmd = if startup {
        SW_HIDE
    } else if max == 1 {
        SW_MAXIMIZE
    } else {
        SW_SHOWNOACTIVATE
    } as u32;
    if unsafe { SetWindowPlacement(app.window.get(), &p) } == 0 {
        return None;
    }
    app.placement[index].set(Some(data));
    Some(max == 1)
}

pub(super) fn switch_window(app: &App) {
    let window = app.window.get();
    if unsafe { IsWindowVisible(window) } == 0 || unsafe { IsIconic(window) } != 0 {
        return;
    }
    if restore_window(app, false).is_some() || app.performance_summary() != Summary::Off {
        return;
    }
    // A previously saved compact view can predate the separate full-window setting.
    let dpi = app.dpi();
    let bounds = app.client();
    let dx = (scale(MIN_CLIENT.0, dpi) - bounds.right).max(0);
    let dy = (scale(MIN_CLIENT.1, dpi) - bounds.bottom).max(0);
    if dx + dy > 0 {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(window, &mut rect) } != 0 {
            unsafe {
                SetWindowPos(
                    window,
                    std::ptr::null_mut(),
                    0,
                    0,
                    rect.right - rect.left + dx,
                    rect.bottom - rect.top + dy,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}
