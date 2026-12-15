mod charts;
mod network_dialog;
mod sidebar;

use std::collections::{BTreeMap, HashMap};
use std::fmt::{Display, Write};
use std::ptr::null;
use std::sync::Arc;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::processes::{Network, Percent, Size, Transfer};
use super::{App, COPY, GRAPH, SUMMARY, checked, scale, send, style};
use crate::model::{Device, DeviceKind, History};
use crate::sampler::Snapshot;
use crate::win::{self, wide};
pub(super) use charts::{CLASS, register};
pub(super) use sidebar::{DEVICE_ROW_HEIGHT, paint_device_row};

const MAX_CORE_GRAPHS: usize = 256;
const COMPOSITION_LABELS: [&str; 4] = ["使用中", "已修改", "备用", "空闲"];

#[derive(Default)]
struct Timelines {
    usage: History,
    incoming: History,
    outgoing: History,
    engines: BTreeMap<Arc<str>, History>,
}

type Key = (DeviceKind, Arc<str>);

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Summary {
    #[default]
    Off,
    Graph,
    Sidebar,
}

#[derive(Default)]
pub(super) struct View {
    histories: HashMap<Key, Timelines>,
    cores: Vec<History>,
    nodes: BTreeMap<u32, (History, History)>,
    pub(super) numa: bool,
    kernel: History,
    core_kernels: Vec<History>,
    inventory: Vec<(Key, Arc<str>)>,
    selected: Option<Key>,
    refreshed_at: Option<Instant>,
    pub(super) per_cpu: bool,
    pub(super) summary: Summary,
    hide_sidebar_graphs: bool,
    show_kernel: bool,
    engine_selection: HashMap<Key, Arc<str>>,
    engine_slots: HashMap<Key, [Option<Arc<str>>; 4]>,
    pub(super) graph_rate: crate::sampler::Rate,
    layout_metrics: usize,
}

impl View {
    pub(super) fn load_sidebar(&mut self) {
        use crate::panels::preferences::read_view;
        self.hide_sidebar_graphs = read_view("SidebarGraphsV1") == [0];
        self.summary = match read_view("SidebarSummaryV1").as_slice() {
            [1] => Summary::Sidebar,
            [2] => Summary::Graph,
            _ => Summary::Off,
        };
    }

    pub(super) fn toggle_sidebar_graphs(&mut self) {
        self.hide_sidebar_graphs = !self.hide_sidebar_graphs;
        let _ = crate::panels::preferences::write_view(
            "SidebarGraphsV1",
            &[u8::from(!self.hide_sidebar_graphs)],
        );
    }

    pub(super) fn toggle_summary(&mut self, target: Summary) {
        self.summary = if self.summary == target {
            Summary::Off
        } else {
            target
        };
        let value = match self.summary {
            Summary::Off => 0,
            Summary::Sidebar => 1,
            Summary::Graph => 2,
        };
        let _ = crate::panels::preferences::write_view("SidebarSummaryV1", &[value]);
    }

    pub(super) fn record(&mut self, snapshot: &Snapshot) {
        let Some(time) = snapshot.time else { return };
        let step = self.graph_rate.interval();
        for device in &snapshot.devices {
            let history = self.histories.entry(key(device)).or_default();
            if let Some(value) = device.value {
                history.usage.push_at(time, value, step);
            }
            for (name, value) in &device.engines {
                if history.engines.len() < 64 || history.engines.contains_key(name) {
                    history
                        .engines
                        .entry(name.clone())
                        .or_default()
                        .push_at(time, *value, step);
                }
            }
            let (incoming, outgoing) = if matches!(device.kind, DeviceKind::Gpu | DeviceKind::Npu) {
                (
                    device.dedicated.map(|bytes| bytes as f64),
                    device.shared.map(|bytes| bytes as f64),
                )
            } else {
                (device.incoming, device.outgoing)
            };
            if let Some(value) = incoming {
                history.incoming.push_at(time, value, step);
            }
            if let Some(value) = outgoing {
                history.outgoing.push_at(time, value, step);
            }
        }
        self.histories.retain(|(kind, id), _| {
            snapshot
                .devices
                .iter()
                .any(|device| device.kind == *kind && device.id == *id)
        });
        self.engine_selection
            .retain(|k, _| self.histories.contains_key(k));
        self.engine_slots
            .retain(|k, _| self.histories.contains_key(k));
        self.nodes
            .retain(|id, _| snapshot.numa.iter().any(|(n, _)| n == id));
        for &(id, value) in &snapshot.numa {
            let lines = self.nodes.entry(id).or_default();
            lines.0.push_at(time, value, step);
            if let Some((_, kernel)) = snapshot.numa_kernel.iter().find(|(n, _)| *n == id) {
                lines.1.push_at(time, *kernel, step);
            }
        }
        if !snapshot.logical_cpus.is_empty() {
            self.cores.resize_with(
                snapshot.logical_cpus.len().min(MAX_CORE_GRAPHS),
                History::default,
            );
            for (line, &usage) in self.cores.iter_mut().zip(&snapshot.logical_cpus) {
                line.push_at(time, usage, step);
            }
            self.core_kernels
                .resize_with(self.cores.len(), History::default);
            for (line, &usage) in self.core_kernels.iter_mut().zip(&snapshot.logical_kernel) {
                if let Some(usage) = usage {
                    line.push_at(time, usage, step);
                }
            }
            if snapshot.logical_kernel.len() == snapshot.logical_cpus.len()
                && let Some(total) = snapshot
                    .logical_kernel
                    .iter()
                    .try_fold(0.0, |sum, value| Some(sum + (*value)?))
            {
                self.kernel
                    .push_at(time, total / snapshot.logical_cpus.len() as f64, step);
            }
        }
    }

    fn device<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a Device> {
        self.selected
            .as_ref()
            .and_then(|(kind, id)| {
                snapshot
                    .devices
                    .iter()
                    .find(|item| item.kind == *kind && item.id == *id)
            })
            .or_else(|| snapshot.devices.first())
    }

    pub(super) fn metrics_height(&self, snapshot: &Snapshot, width: i32, dpi: u32) -> i32 {
        let kind = self
            .device(snapshot)
            .map_or(DeviceKind::Cpu, |device| device.kind);
        let metrics = self
            .device(snapshot)
            .map_or(0, |device| readings(device, snapshot).len());
        let (columns, row_height) = metric_layout(kind, width, dpi);
        scale(metrics.div_ceil(columns) as i32 * row_height, dpi)
    }
}

fn key(device: &Device) -> Key {
    (device.kind, device.id.clone())
}

#[derive(Clone, Copy)]
struct DeviceColors {
    line: COLORREF,
    fill: COLORREF,
    secondary: COLORREF,
}

fn colors(kind: DeviceKind, palette: style::Palette) -> DeviceColors {
    let rgb = style::rgb;
    let (line, fill, secondary) = if palette.high_contrast {
        (palette.accent, palette.surface, palette.text)
    } else {
        match kind {
            DeviceKind::Cpu => (palette.accent, palette.plot_fill, palette.second_line),
            DeviceKind::Memory => (rgb(86, 107, 213), rgb(231, 235, 255), rgb(67, 83, 166)),
            DeviceKind::Disk => (rgb(29, 126, 129), rgb(211, 237, 236), rgb(41, 98, 162)),
            DeviceKind::Network => (rgb(183, 64, 129), rgb(248, 224, 238), rgb(112, 68, 152)),
            DeviceKind::Gpu | DeviceKind::Npu => {
                (rgb(120, 91, 171), rgb(235, 228, 249), rgb(91, 111, 175))
            }
        }
    };
    DeviceColors {
        line,
        fill,
        secondary,
    }
}

pub(super) fn refresh(app: &App) {
    let Some(controls) = app.controls.get() else {
        return;
    };
    let list = controls.devices;
    let replacement = {
        let mut state = app.state.borrow_mut();
        let state = &mut *state;
        let view = &mut state.performance;
        if view.refreshed_at == state.snapshot.time {
            return;
        }
        view.refreshed_at = state.snapshot.time;
        let devices = &state.snapshot.devices;
        let changed = view.inventory.len() != devices.len()
            || view
                .inventory
                .iter()
                .zip(devices)
                .any(|((key, title), device)| {
                    key.0 != device.kind || key.1 != device.id || *title != device.title
                });
        if changed {
            view.inventory.clear();
            view.inventory.extend(
                devices
                    .iter()
                    .map(|device| (key(device), device.title.clone())),
            );
            let index = view
                .selected
                .as_ref()
                .and_then(|key| view.inventory.iter().position(|(other, _)| key == other))
                .unwrap_or(0);
            view.selected = view.inventory.get(index).map(|(key, _)| key.clone());
            Some((
                view.inventory
                    .iter()
                    .map(|(_, title)| title.clone())
                    .collect::<Vec<_>>(),
                index,
            ))
        } else {
            None
        }
    };
    if let Some((titles, index)) = replacement {
        send(list, WM_SETREDRAW, 0, 0);
        send(list, LB_RESETCONTENT, 0, 0);
        for text in titles {
            send(list, LB_ADDSTRING, 0, wide(&text).as_ptr() as LPARAM);
        }
        send(list, LB_SETCURSEL, index, 0);
        send(list, WM_SETREDRAW, 1, 0);
        app.layout();
    }
    let changed = {
        let mut state = app.state.borrow_mut();
        let count = state
            .performance
            .device(&state.snapshot)
            .map_or(0, |device| readings(device, &state.snapshot).len());
        let changed = state.performance.layout_metrics != count;
        state.performance.layout_metrics = count;
        changed
    };
    if changed {
        app.layout();
    }
    unsafe { InvalidateRect(list, null(), 0) };
    draw_device(app);
}

pub(super) fn change_device(app: &App) {
    let Some(controls) = app.controls.get() else {
        return;
    };
    let index = send(controls.devices, LB_GETCURSEL, 0, 0);
    if let Ok(index) = usize::try_from(index) {
        let mut state = app.state.borrow_mut();
        state.performance.selected = state
            .performance
            .inventory
            .get(index)
            .map(|(key, _)| key.clone());
    }
    app.layout();
    draw_device(app);
}

fn draw_device(app: &App) {
    let Some(c) = app.controls.get() else { return };
    let (title, details) = {
        let state = app.state.borrow();
        if let Some(device) = state.performance.device(&state.snapshot) {
            (
                device_heading(device, &state.snapshot),
                describe(device, &state.snapshot),
            )
        } else {
            (String::new(), crate::i18n::text("正在采集系统数据…").into())
        }
    };
    win::set_text(c.device_title, &title);
    win::set_text(c.details, &details);
    unsafe { InvalidateRect(c.graph, null(), 0) };
}

fn device_heading(device: &Device, snapshot: &Snapshot) -> String {
    if let Some(subtitle) = heading_subtitle(device, snapshot) {
        format!("{}\r\n{subtitle}", device.title)
    } else {
        device.title.to_string()
    }
}

fn heading_subtitle(device: &Device, snapshot: &Snapshot) -> Option<String> {
    match device.kind {
        DeviceKind::Cpu => (!snapshot.cpu_name.is_empty()).then(|| snapshot.cpu_name.to_string()),
        DeviceKind::Memory => snapshot
            .memory
            .installed
            .map(|bytes| Size(bytes as f64).to_string()),
        DeviceKind::Disk => device
            .disk
            .as_ref()?
            .model
            .as_ref()
            .map(ToString::to_string),
        DeviceKind::Network => Some(device.network.as_ref()?.description.to_string()),
        DeviceKind::Gpu | DeviceKind::Npu => None,
    }
}

fn value<T: Display>(value: Option<T>) -> String {
    value.map_or_else(|| "—".to_owned(), |value| value.to_string())
}

fn readings<'a>(device: &'a Device, snapshot: &Snapshot) -> Vec<(&'a str, String)> {
    let usage = value(device.value.map(Percent));
    let size = |bytes: u64| Size(bytes as f64);
    match device.kind {
        DeviceKind::Cpu => {
            let uptime = snapshot.uptime.as_secs();
            let speed = |mhz: u32| format!("{:.2} GHz", f64::from(mhz) / 1000.0);
            let topology = snapshot.cpu_topology;
            vec![
                (crate::i18n::text("利用率"), usage),
                (
                    crate::i18n::text("速度"),
                    value(snapshot.cpu_mhz.map(speed)),
                ),
                (
                    crate::i18n::text("基准速度"),
                    value(snapshot.cpu_base_mhz.map(speed)),
                ),
                (
                    crate::i18n::text("运行时间"),
                    format!(
                        "{}:{:02}:{:02}:{:02}",
                        uptime / 86400,
                        uptime / 3600 % 24,
                        uptime / 60 % 60,
                        uptime % 60,
                    ),
                ),
                (
                    crate::i18n::text("进程"),
                    snapshot.process_count.to_string(),
                ),
                (crate::i18n::text("线程"), snapshot.thread_count.to_string()),
                (crate::i18n::text("句柄"), snapshot.handle_count.to_string()),
                (
                    crate::i18n::text("插槽"),
                    value(topology.map(|info| info.sockets)),
                ),
                (
                    crate::i18n::text("内核"),
                    value(topology.map(|info| info.cores)),
                ),
                (
                    crate::i18n::text("逻辑处理器"),
                    snapshot.logical_count.to_string(),
                ),
                (
                    crate::i18n::text("虚拟化"),
                    value(topology.map(|info| {
                        if info.virtualization {
                            crate::i18n::text("已启用")
                        } else {
                            crate::i18n::text("已禁用")
                        }
                    })),
                ),
                (
                    crate::i18n::text("L1 缓存"),
                    value(topology.and_then(|info| info.caches[0]).map(size)),
                ),
                (
                    crate::i18n::text("L2 缓存"),
                    value(topology.and_then(|info| info.caches[1]).map(size)),
                ),
                (
                    crate::i18n::text("L3 缓存"),
                    value(topology.and_then(|info| info.caches[2]).map(size)),
                ),
            ]
        }
        DeviceKind::Memory => {
            let memory = snapshot.memory;
            let modules = memory.modules.unwrap_or_default();
            vec![
                (
                    crate::i18n::text("使用中"),
                    size(
                        memory
                            .composition
                            .map_or_else(|| memory.used(), |item| item.in_use),
                    )
                    .to_string(),
                ),
                (
                    crate::i18n::text("已压缩"),
                    value(memory.compressed.map(size)),
                ),
                (
                    crate::i18n::text("可用"),
                    size(memory.available).to_string(),
                ),
                (crate::i18n::text("总内存"), size(memory.total).to_string()),
                (
                    crate::i18n::text("已提交"),
                    size(memory.committed).to_string(),
                ),
                (
                    crate::i18n::text("提交上限"),
                    size(memory.commit_limit).to_string(),
                ),
                (
                    crate::i18n::text("已缓存"),
                    size(
                        memory
                            .composition
                            .map_or(memory.cache, |item| item.standby + item.modified),
                    )
                    .to_string(),
                ),
                (
                    crate::i18n::text("分页池"),
                    size(memory.paged_pool).to_string(),
                ),
                (
                    crate::i18n::text("非分页池"),
                    size(memory.nonpaged_pool).to_string(),
                ),
                (
                    crate::i18n::text("硬件保留的内存"),
                    value(memory.hardware_reserved().map(size)),
                ),
                (
                    crate::i18n::text("速度"),
                    value(modules.speed.map(|speed| format!("{speed} MT/s"))),
                ),
                (
                    crate::i18n::text("已使用的插槽"),
                    value(
                        modules
                            .slots
                            .map(|(used, total)| format!("{used} / {total}")),
                    ),
                ),
                (crate::i18n::text("外形规格"), value(modules.form_factor)),
            ]
        }
        DeviceKind::Disk => vec![
            (crate::i18n::text("活动时间"), usage),
            (
                crate::i18n::text("平均响应时间"),
                value(device.response_ms.map(|millis| format!("{millis:.1} ms"))),
            ),
            (
                crate::i18n::text("读取速度"),
                value(device.incoming.map(Transfer)),
            ),
            (
                crate::i18n::text("写入速度"),
                value(device.outgoing.map(Transfer)),
            ),
            (
                crate::i18n::text("容量"),
                value(
                    device
                        .disk
                        .as_ref()
                        .and_then(|info| info.capacity)
                        .map(size),
                ),
            ),
            (
                crate::i18n::text("已格式化"),
                value(
                    device
                        .disk
                        .as_ref()
                        .and_then(|info| info.formatted)
                        .map(size),
                ),
            ),
            (
                crate::i18n::text("系统磁盘"),
                value(
                    device
                        .disk
                        .as_ref()
                        .and_then(|info| info.system)
                        .map(|yes| {
                            if yes {
                                crate::i18n::text("是")
                            } else {
                                crate::i18n::text("否")
                            }
                        }),
                ),
            ),
            (
                crate::i18n::text("页面文件"),
                value(
                    device
                        .disk
                        .as_ref()
                        .and_then(|info| info.pagefile)
                        .map(|yes| {
                            if yes {
                                crate::i18n::text("是")
                            } else {
                                crate::i18n::text("否")
                            }
                        }),
                ),
            ),
            (
                crate::i18n::text("类型"),
                value(
                    device
                        .disk
                        .as_ref()
                        .and_then(|info| info.media_type.as_deref()),
                ),
            ),
        ],
        DeviceKind::Network => {
            let info = device.network.as_deref();
            let link = |bits: u64| Network(bits as f64 / 8.0);
            let mut metrics = vec![
                (
                    crate::i18n::text("发送"),
                    value(device.outgoing.map(Network)),
                ),
                (
                    crate::i18n::text("接收"),
                    value(device.incoming.map(Network)),
                ),
                (
                    crate::i18n::text("连接类型"),
                    value(info.map(|info| info.link_type)),
                ),
                (
                    crate::i18n::text("适配器名称"),
                    value(info.map(|info| &*info.name)),
                ),
                (
                    crate::i18n::text("IPv4 地址"),
                    value(info.map(|info| &*info.ipv4).filter(|text| !text.is_empty())),
                ),
                (
                    crate::i18n::text("IPv6 地址"),
                    value(info.map(|info| &*info.ipv6).filter(|text| !text.is_empty())),
                ),
                (
                    crate::i18n::text("物理地址"),
                    value(
                        info.map(|info| &*info.physical_address)
                            .filter(|text| !text.is_empty()),
                    ),
                ),
                (
                    crate::i18n::text("发送链接速度"),
                    value(info.and_then(|info| info.transmit_link).map(link)),
                ),
                (
                    crate::i18n::text("接收链接速度"),
                    value(info.and_then(|info| info.receive_link).map(link)),
                ),
            ];
            if info.is_some_and(|nic| nic.link_type == "Wi-Fi") {
                metrics.push(("SSID", value(device.wifi.as_ref().map(|(ssid, _)| ssid))));
                metrics.push((
                    crate::i18n::text("信号强度"),
                    value(
                        device
                            .wifi
                            .as_ref()
                            .map(|(_, quality)| format!("{quality}%")),
                    ),
                ));
            }
            metrics
        }
        DeviceKind::Gpu | DeviceKind::Npu => {
            let (dedicated, shared) = if device.kind == DeviceKind::Npu {
                (
                    crate::i18n::text("专用 NPU 内存"),
                    crate::i18n::text("共享 NPU 内存"),
                )
            } else {
                (
                    crate::i18n::text("专用 GPU 内存"),
                    crate::i18n::text("共享 GPU 内存"),
                )
            };
            let mut metrics = Vec::with_capacity(9);
            let info = device.accelerator.as_deref();
            metrics.extend([
                (crate::i18n::text("利用率"), usage),
                (dedicated, value(device.dedicated.map(size))),
                (shared, value(device.shared.map(size))),
                (
                    crate::i18n::text("专用内存容量"),
                    value(info.and_then(|info| info.dedicated_capacity).map(size)),
                ),
                (
                    crate::i18n::text("共享内存容量"),
                    value(info.and_then(|info| info.shared_capacity).map(size)),
                ),
                (
                    crate::i18n::text("驱动程序版本"),
                    value(info.and_then(|info| info.driver_version.as_deref())),
                ),
                (
                    crate::i18n::text("驱动程序模型"),
                    value(info.and_then(|info| info.driver_model.as_deref())),
                ),
                (
                    crate::i18n::text("驱动程序日期"),
                    value(info.and_then(|info| info.driver_date.as_deref())),
                ),
                (
                    crate::i18n::text("Direct3D 功能级别"),
                    value(info.and_then(|info| info.feature_level.as_deref())),
                ),
                (
                    crate::i18n::text("物理位置"),
                    value(info.and_then(|info| info.location.as_deref())),
                ),
            ]);
            if device.kind == DeviceKind::Gpu {
                metrics.push((
                    crate::i18n::text("温度"),
                    value(device.temperature.map(|t| format!("{t:.1} °C"))),
                ));
            }
            metrics
        }
    }
}

fn describe(device: &Device, snapshot: &Snapshot) -> String {
    let mut text = String::new();
    for (label, value) in readings(device, snapshot) {
        if !text.is_empty() {
            text.push_str("\r\n");
        }
        let _ = write!(text, "{label}  {value}");
    }
    if device.kind == DeviceKind::Memory {
        text.push_str(crate::i18n::text("\r\n内存组合"));
        if let Some(composition) = snapshot.memory.composition {
            for (label, bytes) in COMPOSITION_LABELS
                .map(crate::i18n::text)
                .into_iter()
                .zip(composition.bytes())
            {
                let _ = write!(text, "\r\n{label}  {}", Size(bytes as f64));
            }
        } else {
            text.push_str("  —");
        }
    }
    for (label, value) in network_dialog::counters(device) {
        let _ = write!(text, "\r\n{label}  {value}");
    }
    if matches!(device.kind, DeviceKind::Gpu | DeviceKind::Npu) {
        for (engine, usage) in &device.engines {
            let _ = write!(text, "\r\n{engine}  {}", Percent(*usage));
        }
    }
    text
}

pub(super) fn paint_device_heading(app: &App, dc: HDC, rect: RECT) {
    let palette = app.palette.get();
    style::fill(dc, rect, palette.surface);
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let Some(device) = state.performance.device(&state.snapshot) else {
        return;
    };
    let mut title = rect;
    if let Some(subtitle) = heading_subtitle(device, &state.snapshot) {
        let dpi = app.dpi();
        let width = rect.right - rect.left;
        let title_width = match device.kind {
            DeviceKind::Cpu => scale(72, dpi),
            DeviceKind::Memory => scale(100, dpi),
            _ => (width / 2).min(scale(265, dpi)),
        };
        title.right = title.left + title_width;
        style::text(
            dc,
            &subtitle,
            RECT {
                left: title.right + scale(8, dpi),
                ..rect
            },
            app.small_font.get(),
            palette.muted,
            DT_RIGHT,
        );
    }
    style::text(
        dc,
        &device.title,
        title,
        app.device_font.get(),
        palette.text,
        DT_LEFT,
    );
}

fn metric_layout(kind: DeviceKind, width: i32, dpi: u32) -> (usize, i32) {
    let minimum = if kind == DeviceKind::Memory { 368 } else { 544 };
    let columns = if width >= scale(minimum, dpi) { 4 } else { 3 };
    let minimum_cell = if matches!(kind, DeviceKind::Gpu | DeviceKind::Npu) {
        136
    } else {
        110
    };
    let compact = width / columns < scale(minimum_cell, dpi);
    (columns as usize, if compact { 40 } else { 44 })
}

pub(super) fn paint_metrics(app: &App, dc: HDC, rect: RECT) {
    let palette = app.palette.get();
    style::fill(dc, rect, palette.surface);
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let Some(device) = state.performance.device(&state.snapshot) else {
        return;
    };
    let metrics = readings(device, &state.snapshot);
    let dpi = app.dpi();
    let s = |value| scale(value, dpi);
    let width = rect.right - rect.left;
    let (columns, row_height) = metric_layout(device.kind, width, dpi);
    let columns = columns as i32;
    let cell_width = width / columns;
    let compact = row_height < 44;
    let readings_font = if compact {
        app.strong_font.get()
    } else {
        app.reading_font.get()
    };
    for (index, (label, value)) in metrics.iter().enumerate() {
        let index = index as i32;
        let left = rect.left + index % columns * cell_width;
        let right = left + cell_width - s(if compact { 7 } else { 12 });
        let top = rect.top + s(index / columns * row_height);
        let label = if compact && *label == crate::i18n::text("硬件保留的内存") {
            crate::i18n::text("硬件保留")
        } else {
            label
        };
        style::text(
            dc,
            label,
            RECT {
                left,
                top,
                right,
                bottom: top + s(17),
            },
            app.small_font.get(),
            palette.muted,
            DT_LEFT,
        );
        style::text(
            dc,
            value,
            RECT {
                left,
                top: top + s(17),
                right,
                bottom: top + s(row_height - 4),
            },
            if ["驱动程序版本", "驱动程序日期", "物理位置"]
                .map(crate::i18n::text)
                .contains(&label)
            {
                app.strong_font.get()
            } else {
                readings_font
            },
            palette.text,
            DT_LEFT,
        );
    }
}

pub(super) fn sidebar_context(app: &App, (x, y): (i32, i32)) {
    let Some(c) = app.controls.get() else { return };
    let mut pt = POINT { x, y };
    if (x, y) == (-1, -1) {
        let index = send(c.devices, LB_GETCURSEL, 0, 0);
        let mut r = RECT::default();
        send(
            c.devices,
            LB_GETITEMRECT,
            index as usize,
            (&mut r as *mut RECT) as LPARAM,
        );
        pt = POINT {
            x: r.left + 8,
            y: r.top + 8,
        };
        unsafe { ClientToScreen(c.devices, &mut pt) };
    } else {
        let mut client = pt;
        unsafe { ScreenToClient(c.devices, &mut client) };
        let packed = (client.y as u16 as u32) << 16 | u32::from(client.x as u16);
        let hit = send(c.devices, LB_ITEMFROMPOINT, 0, packed as LPARAM) as u32;
        if hit >> 16 == 0 {
            send(c.devices, LB_SETCURSEL, (hit & 0xffff) as usize, 0);
            change_device(app);
        }
    }
    let state = app.state.borrow();
    let summary = state.performance.summary == Summary::Sidebar;
    let graphs = !state.performance.hide_sidebar_graphs;
    drop(state);
    let items = [
        (
            super::SIDEBAR_SUMMARY,
            crate::i18n::text("摘要视图"),
            checked(summary),
        ),
        (
            super::SIDEBAR_GRAPHS,
            crate::i18n::text(if graphs {
                "隐藏图形"
            } else {
                "显示图形"
            }),
            0,
        ),
        (0, "", MF_SEPARATOR),
        (COPY, crate::i18n::text("复制"), 0),
    ];
    if let Some(id) = app.menu_choice(&items, pt.x, pt.y, TPM_LEFTALIGN) {
        app.command(id, 0);
    }
}

pub(super) fn context(app: &App, (mut x, mut y): (i32, i32)) {
    let state = app.state.borrow();
    let Some(device) = state.performance.device(&state.snapshot) else {
        return;
    };
    let cpu = device.kind == DeviceKind::Cpu;
    let network = device.kind == DeviceKind::Network;
    let accelerator = matches!(device.kind, DeviceKind::Gpu | DeviceKind::Npu);
    let device_key = key(device);
    let engines: Vec<_> = state
        .performance
        .histories
        .get(&device_key)
        .map(|history| history.engines.keys().cloned().collect())
        .unwrap_or_default();
    let chosen = state.performance.engine_selection.get(&device_key).cloned();
    let per_cpu = state.performance.per_cpu;
    let numa = state.performance.numa;
    let has_nodes = state.performance.nodes.len() > 1;
    let show_kernel = state.performance.show_kernel;
    let summary = state.performance.summary == Summary::Graph;
    drop(state);
    if (x, y) == (-1, -1) {
        let mut rect = RECT::default();
        if let Some(c) = app.controls.get() {
            unsafe { GetWindowRect(c.graph, &mut rect) };
        }
        (x, y) = (rect.left + 12, rect.top + 12);
    }
    if cpu {
        if let Some(command) = app.menu_choice(
            &[
                (
                    397,
                    crate::i18n::text("总体利用率"),
                    checked(!per_cpu && !numa),
                ),
                (GRAPH, crate::i18n::text("显示逻辑处理器"), checked(per_cpu)),
                (
                    398,
                    crate::i18n::text("NUMA 节点"),
                    checked(numa) | if has_nodes { 0 } else { MF_GRAYED },
                ),
                (399, crate::i18n::text("显示内核时间"), checked(show_kernel)),
                (COPY, crate::i18n::text("复制"), 0),
                (SUMMARY, crate::i18n::text("图形摘要视图"), checked(summary)),
            ],
            x,
            y,
            TPM_LEFTALIGN,
        ) {
            if matches!(command, 397 | 398) {
                let mut s = app.state.borrow_mut();
                s.performance.numa = command == 398;
                s.performance.per_cpu = false;
                drop(s);
                if let Some(c) = app.controls.get() {
                    unsafe { InvalidateRect(c.graph, null(), 0) };
                }
            } else if command == 399 {
                app.state.borrow_mut().performance.show_kernel = !show_kernel;
                if let Some(controls) = app.controls.get() {
                    unsafe { InvalidateRect(controls.graph, null(), 0) };
                }
            } else {
                app.command(command, 0);
            }
        }
    } else if accelerator && !engines.is_empty() {
        let mut entries = vec![
            (COPY, crate::i18n::text("复制"), 0),
            (SUMMARY, crate::i18n::text("图形摘要视图"), checked(summary)),
            (
                400,
                crate::i18n::text("多个引擎"),
                checked(chosen.is_none()),
            ),
        ];
        entries.extend(engines.iter().enumerate().map(|(index, name)| {
            (
                401 + index as u16,
                name.as_ref(),
                checked(chosen.as_ref() == Some(name)),
            )
        }));
        match app.menu_choice(&entries, x, y, TPM_LEFTALIGN) {
            Some(COPY) => copy(app),
            Some(SUMMARY) => app.command(SUMMARY, 0),
            Some(command) if command >= 400 => {
                let mut state = app.state.borrow_mut();
                if command == 400 {
                    state.performance.engine_selection.remove(&device_key);
                } else if let Some(name) = engines.get((command - 401) as usize) {
                    state
                        .performance
                        .engine_selection
                        .insert(device_key, name.clone());
                }
                drop(state);
                if let Some(controls) = app.controls.get() {
                    unsafe { InvalidateRect(controls.graph, null(), 0) };
                }
            }
            _ => {}
        }
    } else {
        let mut entries = vec![
            (COPY, crate::i18n::text("复制"), 0),
            (SUMMARY, crate::i18n::text("图形摘要视图"), checked(summary)),
        ];
        if network {
            entries.push((
                network_dialog::SHOW,
                crate::i18n::text("查看网络详细信息…"),
                0,
            ));
        }
        if let Some(command) = app.menu_choice(&entries, x, y, TPM_LEFTALIGN) {
            match command {
                COPY => copy(app),
                SUMMARY => app.command(SUMMARY, 0),
                network_dialog::SHOW => network_dialog::show(app, &device_key),
                _ => {}
            }
        }
    }
}

pub(super) fn copy(app: &App) {
    let text = {
        let state = app.state.borrow();
        let Some(device) = state.performance.device(&state.snapshot) else {
            return;
        };
        format!(
            "{}\r\n{}",
            device_heading(device, &state.snapshot),
            describe(device, &state.snapshot)
        )
    };
    win::copy_text(app.window.get(), &text);
}
