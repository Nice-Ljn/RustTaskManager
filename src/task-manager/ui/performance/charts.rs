#[derive(Clone, Copy)]
struct Chart {
    dc: HDC,
    line_color: COLORREF,
    now: Instant,
    scale: f64,
    stroke: i32,
    span: std::time::Duration,
}

impl Chart {
    fn grid(self, area: RECT, columns: i32, rows: i32, color: COLORREF) {
        self.pen(color, 1, |dc| {
            for index in 0..=columns {
                let x = area.left + (area.right - area.left) * index / columns;
                unsafe {
                    MoveToEx(dc, x, area.top, null_mut());
                    LineTo(dc, x, area.bottom + 1);
                }
            }
            for index in 0..=rows {
                let y = area.top + (area.bottom - area.top) * index / rows;
                unsafe {
                    MoveToEx(dc, area.left, y, null_mut());
                    LineTo(dc, area.right + 1, y);
                }
            }
        });
    }

    fn line(self, area: RECT, history: &History, fill: Option<COLORREF>) {
        let mut points = [POINT::default(); HISTORY_LENGTH + 2];
        let mut length = 0;
        for sample in history.within(self.now, self.span) {
            let time = (self
                .now
                .saturating_duration_since(sample.time)
                .as_secs_f64()
                / self.span.as_secs_f64())
            .min(1.0);
            points[length] = POINT {
                x: area.right - (time * f64::from(area.right - area.left)) as i32,
                y: area.bottom
                    - ((sample.value / self.scale).min(1.0) * f64::from(area.bottom - area.top))
                        as i32,
            };
            length += 1;
        }
        if length == 1 {
            unsafe { SetPixelV(self.dc, points[0].x, points[0].y, self.line_color) };
        }
        if length < 2 {
            return;
        }
        if let Some(color) = fill {
            points[length] = POINT {
                x: points[length - 1].x,
                y: area.bottom,
            };
            points[length + 1] = POINT {
                x: points[0].x,
                y: area.bottom,
            };
            unsafe {
                let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
                let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
                SetDCBrushColor(self.dc, color);
                Polygon(self.dc, points.as_ptr(), (length + 2) as i32);
                SelectObject(self.dc, brush);
                SelectObject(self.dc, pen);
            }
        }
        self.pen(self.line_color, self.stroke, |dc| unsafe {
            Polyline(dc, points.as_ptr(), length as i32);
        });
    }

    fn pen(self, color: COLORREF, width: i32, draw: impl FnOnce(HDC)) {
        let pen = unsafe { CreatePen(PS_SOLID, width, color) };
        if pen.is_null() {
            return;
        }
        unsafe {
            let old = SelectObject(self.dc, pen);
            draw(self.dc);
            SelectObject(self.dc, old);
            DeleteObject(pen);
        }
    }
}
use std::io;
use std::ptr::null_mut;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{PCWSTR, w};

use super::super::processes::{Network, Size, Transfer};
use super::super::{App, app, scale, send, style};
use super::{COMPOSITION_LABELS, DeviceColors, Timelines, colors, key};
use crate::model::{DeviceKind, HISTORY_LENGTH, History, MemoryComposition};

#[cfg(test)]
#[path = "../../../../tests/task-manager/charts.rs"]
mod tests;

pub(in crate::ui) const CLASS: PCWSTR = w!("RustTaskManagerGraph");

pub(in crate::ui) fn register(instance: HINSTANCE) -> io::Result<()> {
    let class = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(graph_proc),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0
        && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

unsafe extern "system" fn graph_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_LBUTTONDOWN => {
            if let Some(app) = app(unsafe { GetParent(window) }) {
                let (x, y) = super::super::coordinates(lparam);
                engine_heading(app, window, POINT { x, y });
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            if let Some(app) = app(unsafe { GetParent(window) }) {
                app.command(super::SUMMARY, 0);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = unsafe { BeginPaint(window, &mut paint) };
            paint_window(window, dc);
            unsafe { EndPaint(window, &paint) };
            0
        }
        WM_PRINTCLIENT => {
            paint_window(window, wparam as HDC);
            0
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            unsafe { InvalidateRect(window, std::ptr::null(), 0) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn paint_window(window: HWND, dc: HDC) {
    if dc.is_null() {
        return;
    }
    let mut bounds = RECT::default();
    unsafe { GetClientRect(window, &mut bounds) };
    if let Some(app) = app(unsafe { GetParent(window) }) {
        style::fill(dc, bounds, app.palette.get().surface);
        paint_charts(app, dc, bounds);
        if unsafe { GetFocus() } == window
            && send(window, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0
        {
            unsafe { DrawFocusRect(dc, &bounds) };
        }
    }
}

fn paint_charts(app: &App, dc: HDC, bounds: RECT) {
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let view = &state.performance;
    let snapshot = &state.snapshot;
    let Some(device) = view.device(snapshot) else {
        return;
    };
    let Some(now) = snapshot.time else { return };
    let Some(history) = view.histories.get(&key(device)) else {
        return;
    };
    let palette = app.palette.get();
    let graph = Graph {
        dc,
        dpi: app.dpi(),
        font: app.small_font.get(),
        palette,
        colors: colors(device.kind, palette),
        span: view.graph_rate.interval() * 60,
        now,
    };
    match device.kind {
        DeviceKind::Cpu if view.numa && !view.nodes.is_empty() => {
            let columns = (view.nodes.len() as f64).sqrt().ceil() as i32;
            let rows = view.nodes.len().div_ceil(columns as usize) as i32;
            for (i, (id, (line, kernel))) in view.nodes.iter().enumerate() {
                let (w, h) = (
                    (bounds.right - bounds.left) / columns,
                    (bounds.bottom - bounds.top) / rows,
                );
                let (left, top) = (
                    bounds.left + (i as i32 % columns) * w,
                    bounds.top + (i as i32 / columns) * h,
                );
                let cell = RECT {
                    left,
                    top,
                    right: left + w - graph.s(4),
                    bottom: top + h - graph.s(4),
                };
                let title =
                    crate::local_format!("NUMA 节点 {id}", "NUMA 節點 {id}", "NUMA node {id}");
                graph.usage(cell, line, &title, "100%");
                if view.show_kernel
                    && let Some((area, _)) = graph.axes(cell, &title, "100%")
                {
                    graph
                        .chart(graph.colors.secondary, 100.0)
                        .line(area, kernel, None);
                }
            }
        }
        DeviceKind::Cpu if view.per_cpu && !view.cores.is_empty() => graph.cores(
            bounds,
            &view.cores,
            view.show_kernel.then_some(view.core_kernels.as_slice()),
        ),
        DeviceKind::Cpu if view.show_kernel => {
            graph.usage(
                bounds,
                &history.usage,
                crate::i18n::text("利用率 / 内核时间"),
                "100%",
            );
            if let Some((area, _)) =
                graph.axes(bounds, crate::i18n::text("利用率 / 内核时间"), "100%")
            {
                graph
                    .chart(graph.colors.secondary, 100.0)
                    .line(area, &view.kernel, None);
            }
        }
        DeviceKind::Memory => {
            let composition = RECT {
                top: bounds.bottom - graph.s(77),
                ..bounds
            };
            let usage = RECT {
                bottom: composition.top - graph.s(6),
                ..bounds
            };
            graph.usage(
                usage,
                &history.usage,
                crate::i18n::text("内存使用量"),
                &Size(snapshot.memory.total as f64).to_string(),
            );
            graph.composition(composition, snapshot.memory.composition);
        }
        DeviceKind::Disk => {
            let (activity, throughput) = split(bounds, graph.s(12));
            graph.usage(
                activity,
                &history.usage,
                crate::i18n::text("活动时间"),
                "100%",
            );
            let maximum = peak(history, now, graph.span, 1024.0 * 1024.0);
            graph.pair(
                throughput,
                history,
                crate::i18n::text("磁盘传输速率"),
                [crate::i18n::text("读取"), crate::i18n::text("写入")],
                maximum,
                &Transfer(maximum).to_string(),
            );
        }
        DeviceKind::Network => {
            let maximum = peak(history, now, graph.span, 125.0);
            graph.pair(
                bounds,
                history,
                crate::i18n::text("吞吐量"),
                [crate::i18n::text("接收"), crate::i18n::text("发送")],
                maximum,
                &Network(maximum).to_string(),
            );
        }
        DeviceKind::Gpu | DeviceKind::Npu => {
            let has_memory = device.shared.is_some() || device.dedicated.is_some();
            let (usage, memory) = if has_memory {
                split(bounds, graph.s(12))
            } else {
                (bounds, RECT::default())
            };
            let chosen = view
                .engine_selection
                .get(&key(device))
                .map(|name| name.as_ref());
            graph.engines(usage, history, chosen, view.engine_slots.get(&key(device)));
            if !has_memory {
                return;
            }
            let maximum = peak(history, now, graph.span, 1024.0);
            graph.pair(
                memory,
                history,
                crate::i18n::text("内存使用量"),
                [crate::i18n::text("专用"), crate::i18n::text("共享")],
                maximum,
                &Size(maximum).to_string(),
            );
        }
        _ => graph.usage(bounds, &history.usage, crate::i18n::text("利用率"), "100%"),
    }
}

fn engine_cell(bounds: RECT, count: usize, index: usize, dpi: u32) -> RECT {
    let columns = count.min(2);
    let rows = count.div_ceil(columns);
    let w = (bounds.right - bounds.left) / columns as i32;
    let h = (bounds.bottom - bounds.top) / rows as i32;
    let left = bounds.left + (index % columns) as i32 * w;
    let top = bounds.top + (index / columns) as i32 * h;
    RECT {
        left,
        top,
        right: left + w - scale(6, dpi),
        bottom: top + h - scale(4, dpi),
    }
}

fn engine_at_heading(bounds: RECT, count: usize, dpi: u32, point: POINT) -> Option<usize> {
    (0..count).find(|&i| {
        let cell = engine_cell(bounds, count, i, dpi);
        point.x >= cell.left
            && point.x < cell.right
            && point.y >= cell.top
            && point.y < (cell.top + scale(21, dpi)).min(cell.bottom)
    })
}

fn engine_heading(app: &App, window: HWND, mut point: POINT) {
    let mut bounds = RECT::default();
    unsafe { GetClientRect(window, &mut bounds) };
    let state = app.state.borrow();
    let view = &state.performance;
    let Some(device) = view.device(&state.snapshot) else {
        return;
    };
    if !matches!(device.kind, DeviceKind::Gpu | DeviceKind::Npu) {
        return;
    }
    let key = key(device);
    let Some(history) = view.histories.get(&key) else {
        return;
    };
    let single = view.engine_selection.contains_key(&key);
    if device.shared.is_some() || device.dedicated.is_some() {
        bounds = split(bounds, scale(12, app.dpi())).0;
    }
    let count = if single {
        1
    } else {
        history.engines.len().min(4)
    };
    let Some(slot) = engine_at_heading(bounds, count, app.dpi(), point) else {
        return;
    };
    let names: Vec<_> = history.engines.keys().cloned().collect();
    let current = if single {
        view.engine_selection.get(&key)
    } else {
        view.engine_slots
            .get(&key)
            .and_then(|slots| slots[slot].as_ref())
            .or_else(|| names.get(slot))
    }
    .cloned();
    drop(state);
    let entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            (
                1 + i as u16,
                name.as_ref(),
                super::checked(Some(name) == current.as_ref()),
            )
        })
        .collect();
    unsafe { ClientToScreen(window, &mut point) };
    if let Some(i) = app.menu_choice(&entries, point.x, point.y, TPM_LEFTALIGN)
        && let Some(name) = names.get(usize::from(i) - 1)
    {
        let mut state = app.state.borrow_mut();
        if single {
            state.performance.engine_selection.insert(key, name.clone());
        } else {
            state.performance.engine_slots.entry(key).or_default()[slot] = Some(name.clone());
        }
        drop(state);
        unsafe { InvalidateRect(window, std::ptr::null(), 0) };
    }
}

fn split(bounds: RECT, gap: i32) -> (RECT, RECT) {
    let seam = bounds.top + (bounds.bottom - bounds.top - gap) / 2;
    (
        RECT {
            bottom: seam,
            ..bounds
        },
        RECT {
            top: seam + gap,
            ..bounds
        },
    )
}

pub(super) fn miniature(
    dc: HDC,
    area: RECT,
    kind: DeviceKind,
    history: &Timelines,
    now: Instant,
    span: std::time::Duration,
    colors: DeviceColors,
) {
    let network = kind == DeviceKind::Network;
    let scale = if network {
        peak(history, now, span, 125.0)
    } else {
        100.0
    };
    let chart = Chart {
        dc,
        line_color: colors.line,
        now,
        scale,
        stroke: 1,
        span,
    };
    chart.grid(area, 1, 1, colors.line);
    let inner = RECT {
        left: area.left + 1,
        right: area.right - 1,
        top: area.top + 1,
        bottom: area.bottom - 1,
    };
    if network {
        chart.line(inner, &history.incoming, Some(colors.fill));
        Chart {
            line_color: colors.secondary,
            ..chart
        }
        .line(inner, &history.outgoing, None);
    } else {
        chart.line(inner, &history.usage, Some(colors.fill));
    }
}

fn peak(history: &Timelines, now: Instant, span: std::time::Duration, minimum: f64) -> f64 {
    let maximum = history
        .incoming
        .within(now, span)
        .chain(history.outgoing.within(now, span))
        .fold(minimum, |peak, point| peak.max(point.value));
    // Power-of-two steps keep the scale steady through small rate changes.
    2.0_f64.powf(maximum.log2().ceil())
}

struct Graph {
    dc: HDC,
    dpi: u32,
    font: HFONT,
    palette: style::Palette,
    colors: DeviceColors,
    span: std::time::Duration,
    now: Instant,
}

impl Graph {
    fn engines(
        &self,
        bounds: RECT,
        history: &Timelines,
        chosen: Option<&str>,
        slots: Option<&[Option<std::sync::Arc<str>>; 4]>,
    ) {
        if let Some((name, line)) = chosen.and_then(|name| history.engines.get_key_value(name)) {
            self.usage(bounds, line, &format!("{name} ▾"), "100%");
            return;
        }
        if history.engines.is_empty() {
            self.usage(bounds, &history.usage, crate::i18n::text("利用率"), "100%");
            return;
        }
        let count = history.engines.len().min(4);
        for (index, default) in history.engines.iter().take(count).enumerate() {
            let (name, line) = slots
                .and_then(|s| s[index].as_ref())
                .and_then(|name| history.engines.get_key_value(name))
                .unwrap_or(default);
            let cell = engine_cell(bounds, count, index, self.dpi);
            self.usage(cell, line, &format!("{name} ▾"), "100%");
        }
    }

    fn s(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    fn label(&self, text: &str, bounds: RECT, alignment: u32) {
        style::text(
            self.dc,
            text,
            bounds,
            self.font,
            self.palette.muted,
            alignment,
        );
    }

    fn chart(&self, color: COLORREF, maximum: f64) -> Chart {
        Chart {
            dc: self.dc,
            line_color: color,
            now: self.now,
            scale: maximum,
            stroke: self.s(1),
            span: self.span,
        }
    }

    fn axes(&self, bounds: RECT, title: &str, maximum: &str) -> Option<(RECT, RECT)> {
        let area = RECT {
            left: bounds.left,
            top: bounds.top + self.s(21),
            right: bounds.right - 1,
            bottom: bounds.bottom - self.s(19),
        };
        if area.right <= area.left || area.bottom <= area.top {
            return None;
        }
        let heading = RECT {
            bottom: area.top - self.s(2),
            ..bounds
        };
        self.label(title, heading, DT_LEFT);
        self.label(maximum, heading, DT_RIGHT);
        let footer = RECT {
            top: area.bottom + self.s(2),
            ..bounds
        };
        self.label(
            match self.span.as_secs() {
                30 => crate::i18n::text("30 秒前"),
                240 => crate::i18n::text("4 分钟前"),
                _ => crate::i18n::text("60 秒前"),
            },
            footer,
            DT_LEFT,
        );
        self.label(crate::i18n::text("现在"), footer, DT_RIGHT);
        Some((area, footer))
    }

    fn usage(&self, bounds: RECT, history: &History, title: &str, maximum: &str) {
        let Some((area, _)) = self.axes(bounds, title, maximum) else {
            return;
        };
        let chart = self.chart(self.colors.line, 100.0);
        chart.grid(area, 6, 4, self.palette.grid);
        let fill = (!self.palette.high_contrast).then_some(self.colors.fill);
        chart.line(area, history, fill);
    }

    fn pair(
        &self,
        bounds: RECT,
        history: &Timelines,
        title: &str,
        legend: [&str; 2],
        maximum: f64,
        maximum_label: &str,
    ) {
        let Some((area, footer)) = self.axes(bounds, title, maximum_label) else {
            return;
        };
        self.chart(self.colors.line, maximum)
            .grid(area, 6, 4, self.palette.grid);
        for (index, ((label, color), line)) in legend
            .into_iter()
            .zip([self.colors.line, self.colors.secondary])
            .zip([&history.incoming, &history.outgoing])
            .enumerate()
        {
            self.chart(color, maximum).line(area, line, None);
            let center = bounds.left + (bounds.right - bounds.left) / 2;
            let left = center - self.s(53) + index as i32 * self.s(61);
            let middle = (footer.top + footer.bottom) / 2;
            style::fill(
                self.dc,
                RECT {
                    left,
                    top: middle - self.s(1),
                    right: left + self.s(11),
                    bottom: middle + self.s(1),
                },
                color,
            );
            self.label(
                label,
                RECT {
                    left: left + self.s(16),
                    right: left + self.s(58),
                    ..footer
                },
                DT_LEFT,
            );
        }
    }

    fn cores(&self, bounds: RECT, cores: &[History], kernels: Option<&[History]>) {
        let Some((area, _)) = self.axes(bounds, crate::i18n::text("逻辑处理器利用率"), "100%")
        else {
            return;
        };
        let columns = (cores.len() as f64).sqrt().ceil() as i32;
        let rows = cores.len().div_ceil(columns as usize) as i32;
        let width = (area.right - area.left) / columns;
        let height = (area.bottom - area.top) / rows;
        if width <= 5 || height <= 5 {
            return;
        }
        let chart = self.chart(self.colors.line, 100.0);
        let gap = self.s(5).min(width / 4).min(height / 4);
        let fill = (!self.palette.high_contrast).then_some(self.colors.fill);
        for (index, line) in cores.iter().enumerate() {
            let left = area.left + index as i32 % columns * width;
            let top = area.top + index as i32 / columns * height;
            let cell = RECT {
                left,
                top,
                right: left + width - gap,
                bottom: top + height - gap,
            };
            chart.grid(cell, 4, 2, self.palette.grid);
            chart.line(cell, line, fill);
            if let Some(kernel) = kernels.and_then(|lines| lines.get(index)) {
                self.chart(self.colors.secondary, 100.0)
                    .line(cell, kernel, None);
            }
        }
    }

    fn composition(&self, bounds: RECT, composition: Option<MemoryComposition>) {
        let heading = RECT {
            bottom: bounds.top + self.s(18),
            ..bounds
        };
        self.label(crate::i18n::text("内存组合"), heading, DT_LEFT);
        let Some(composition) = composition else {
            self.label(
                "—",
                RECT {
                    top: heading.bottom,
                    ..bounds
                },
                DT_LEFT,
            );
            return;
        };
        let bytes = composition.bytes();
        let bar = RECT {
            top: bounds.top + self.s(21),
            bottom: bounds.top + self.s(43),
            ..bounds
        };
        let rgb = style::rgb;
        let colors = if self.palette.high_contrast {
            [
                self.palette.accent,
                self.palette.text,
                self.palette.grid,
                self.palette.surface,
            ]
        } else {
            [
                rgb(174, 188, 244),
                rgb(109, 130, 215),
                self.colors.fill,
                self.palette.surface,
            ]
        };
        let width = bar.right - bar.left - 2;
        if width <= 0 {
            return;
        }
        style::fill(self.dc, bar, self.colors.line);
        let edges = composition_edges(bytes, width);
        for (index, ((label, bytes), color)) in COMPOSITION_LABELS
            .map(crate::i18n::text)
            .into_iter()
            .zip(bytes)
            .zip(colors)
            .enumerate()
        {
            if edges[index] < edges[index + 1] {
                style::fill(
                    self.dc,
                    RECT {
                        left: bar.left + 1 + edges[index],
                        right: bar.left + 1 + edges[index + 1],
                        top: bar.top + 1,
                        bottom: bar.bottom - 1,
                    },
                    color,
                );
            }
            let cell = (bounds.right - bounds.left) / 4;
            let left = bounds.left + index as i32 * cell;
            let top = bar.bottom + self.s(6);
            let marker = RECT {
                left,
                top: top + self.s(4),
                right: left + self.s(8),
                bottom: top + self.s(12),
            };
            style::fill(self.dc, marker, self.colors.line);
            style::fill(
                self.dc,
                RECT {
                    left: marker.left + 1,
                    right: marker.right - 1,
                    top: marker.top + 1,
                    bottom: marker.bottom - 1,
                },
                color,
            );
            let label_bounds = RECT {
                left: left + self.s(13),
                right: left + cell - self.s(4),
                top,
                bottom: top + self.s(16),
            };
            self.label(label, label_bounds, DT_LEFT);
            self.label(
                &Size(bytes as f64).to_string(),
                RECT {
                    top: label_bounds.bottom,
                    bottom: bounds.bottom,
                    ..label_bounds
                },
                DT_LEFT,
            );
        }
    }
}

fn composition_edges(bytes: [u64; 4], width: i32) -> [i32; 5] {
    let total: u128 = bytes.into_iter().map(u128::from).sum();
    if total == 0 || width <= 0 {
        return [0; 5];
    }
    let mut edges = [0; 5];
    let mut used = 0;
    for (index, bytes) in bytes.into_iter().enumerate() {
        used += u128::from(bytes);
        edges[index + 1] = (used * width as u128 / total) as i32;
    }
    edges
}
