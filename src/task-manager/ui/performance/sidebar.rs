use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::DT_LEFT;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};

use super::super::{App, scale, style};
use super::{charts, colors};
use crate::model::{Device, DeviceKind};
use crate::sampler::Snapshot;

pub(in crate::ui) const DEVICE_ROW_HEIGHT: i32 = 61;

pub(in crate::ui) fn paint_device_row(app: &App, item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let rect = item.rcItem;
    let palette = app.palette.get();
    style::fill(dc, rect, palette.surface);
    let Ok(state) = app.state.try_borrow() else {
        return;
    };
    let index = item.itemID as usize;
    let Some(((kind, id), _)) = state.performance.inventory.get(index) else {
        return;
    };
    let Some(device) = state
        .snapshot
        .devices
        .iter()
        .find(|device| device.kind == *kind && device.id == *id)
    else {
        return;
    };
    let dpi = app.dpi();
    let s = |value| scale(value, dpi);
    let selected = item.itemState & ODS_SELECTED != 0;
    let row = RECT {
        left: rect.left + s(2),
        top: rect.top + s(2),
        right: rect.right - s(2),
        bottom: rect.bottom - s(2),
    };
    let (foreground, muted) = if selected && palette.high_contrast {
        style::fill(dc, row, palette.selection);
        (palette.selection_text, palette.selection_text)
    } else {
        if selected {
            style::rounded(dc, row, s(8), palette.rail, palette.rail);
        }
        (palette.text, palette.muted)
    };
    let (title, subtitle) = labels(device);
    let top = rect.top + s(if subtitle.is_some() { 6 } else { 9 });
    let graphs = !state.performance.hide_sidebar_graphs;
    if graphs
        && let Some(now) = state.snapshot.time
        && let Some(history) = state.performance.histories.get(&super::key(device))
    {
        let mut shade = colors(device.kind, palette);
        if palette.high_contrast && selected {
            shade.line = foreground;
            shade.secondary = foreground;
            shade.fill = palette.selection;
        }
        charts::miniature(
            dc,
            RECT {
                left: rect.left + s(8),
                top: rect.top + s(12),
                right: rect.left + s(58),
                bottom: rect.bottom - s(12),
            },
            device.kind,
            history,
            now,
            state.performance.graph_rate.interval() * 60,
            shade,
        );
    }
    let left = rect.left + s(if graphs { 67 } else { 10 });
    let right = rect.right - s(7);
    style::text(
        dc,
        title,
        RECT {
            left,
            right,
            top,
            bottom: top + s(21),
        },
        app.font.get(),
        foreground,
        DT_LEFT,
    );
    if let Some(subtitle) = subtitle {
        style::text(
            dc,
            subtitle,
            RECT {
                left,
                right,
                top: top + s(20),
                bottom: top + s(36),
            },
            app.small_font.get(),
            muted,
            DT_LEFT,
        );
    }
    let y = top + s(if subtitle.is_some() { 37 } else { 22 });
    let summary = summary(device, &state.snapshot, right - left < s(137));
    style::text(
        dc,
        &summary,
        RECT {
            left,
            right,
            top: y,
            bottom: y + s(16),
        },
        app.small_font.get(),
        muted,
        DT_LEFT,
    );
    style::focus(dc, row, item.itemState);
}

fn labels(device: &Device) -> (&str, Option<&str>) {
    match device.kind {
        DeviceKind::Disk => (
            &device.title,
            device
                .disk
                .as_ref()
                .and_then(|info| info.media_type.as_deref()),
        ),
        DeviceKind::Network => device
            .network
            .as_deref()
            .map_or((&*device.title, None), |info| {
                (info.link_type, Some(info.name.as_ref()))
            }),
        DeviceKind::Gpu | DeviceKind::Npu => device
            .title
            .split_once(" · ")
            .map_or((&*device.title, None), |(title, model)| {
                (title, Some(model))
            }),
        DeviceKind::Cpu | DeviceKind::Memory => (&device.title, None),
    }
}

fn summary(device: &Device, snapshot: &Snapshot, compact: bool) -> String {
    let utilization = device
        .value
        .map_or_else(|| "—".to_owned(), |value| format!("{value:.0}%"));
    match device.kind {
        DeviceKind::Cpu => snapshot.cpu_mhz.map_or_else(
            || utilization.clone(),
            |mhz| format!("{utilization}  {:.2} GHz", f64::from(mhz) / 1000.0),
        ),
        DeviceKind::Memory if snapshot.memory.total > 0 => {
            const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
            let memory = snapshot.memory;
            format!(
                "{:.1}/{:.1} GiB ({utilization})",
                memory.used() as f64 / GIB,
                memory.total as f64 / GIB
            )
        }
        DeviceKind::Network => network_summary(device.outgoing, device.incoming, compact),
        _ => utilization,
    }
}

fn network_summary(sent: Option<f64>, received: Option<f64>, compact: bool) -> String {
    let peak_bits = sent.unwrap_or_default().max(received.unwrap_or_default()) * 8.0;
    let (divisor, unit, digits) = if peak_bits >= 1_000_000_000.0 {
        (1_000_000_000.0, "Gbps", 1)
    } else if peak_bits >= 1_000_000.0 {
        (1_000_000.0, "Mbps", 1)
    } else {
        (1_000.0, "Kbps", 0)
    };
    let rate = |rate: Option<f64>| {
        rate.map_or_else(
            || "—".to_owned(),
            |bytes| format!("{:.*}", digits, bytes * 8.0 / divisor),
        )
    };
    let (send, receive) = if compact {
        (crate::i18n::text("发"), crate::i18n::text("收"))
    } else {
        (crate::i18n::text("发送:"), crate::i18n::text("接收:"))
    };
    format!("{send} {}  {receive} {} {unit}", rate(sent), rate(received))
}
