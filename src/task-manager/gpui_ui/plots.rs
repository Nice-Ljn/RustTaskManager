use super::*;
use gpui::{PathBuilder, canvas, point};
use std::{collections::HashMap, rc::Rc, time::Instant};
pub(super) const COLORS: [u32; 6] = [0x009de0, 0x8665fa, 0xe59214, 0x0ba756, 0xff3171, 0x088e9f];
pub(super) const LABELS: [&str; 5] = ["CPU", "内存", "磁盘", "网络", "GPU"];
#[derive(Default)]
pub(super) struct Plots {
    pub(super) memory: crate::model::Memory,
    pub(super) series: HashMap<String, VecDeque<(Instant, f64)>>,
    selected: Option<ProcessSelection>,
    time: Option<Instant>,
}
impl Plots {
    pub(super) fn current(&self, key: &str) -> Option<f64> {
        let (time, value) = self.series.get(key)?.back()?;
        (Some(*time) == self.time).then_some(*value)
    }

    pub fn moving(&self, rate: Rate) -> bool {
        self.time.is_some_and(|v| v.elapsed() < rate.interval())
    }
    fn push(&mut self, key: String, value: Option<f64>) {
        let Some(time) = self.time else { return };
        let series = self.series.entry(key).or_default();
        if let Some(v) = value.filter(|v| v.is_finite()) {
            if series.back().is_some_and(|(last, _)| *last == time) {
                series.pop_back();
            }
            series.push_back((time, v));
        }
        while series.len() > 640
            || series
                .front()
                .is_some_and(|(t, _)| time.duration_since(*t).as_secs() > 301)
        {
            series.pop_front();
        }
    }
    pub(super) fn selection(&mut self, p: Option<&Process>, application: bool) {
        let id = p.map(|p| ProcessSelection {
            id: p.id,
            application,
        });
        if self.selected != id {
            self.series.remove("selected0");
            self.series.remove("selected1");
            self.selected = id;
        }
        if let Some(p) = p {
            self.push("selected0".into(), p.cpu);
            self.push("selected1".into(), p.memory.map(|v| v as f64));
        }
    }
    pub(super) fn capture(
        &mut self,
        s: &Snapshot,
        mut values: [Option<f64>; 5],
        disk: Option<u64>,
        net: Option<u64>,
    ) {
        let Some(time) = s.time else { return };
        self.time = Some(time);
        self.memory = s.memory;
        self.series.retain(|_, v| {
            v.back()
                .is_some_and(|(t, _)| time.duration_since(*t).as_secs() <= 301)
        });
        values[2] = disk.map(|v| v as f64);
        values[3] = net.map(|v| v as f64);
        for (i, v) in values.into_iter().enumerate() {
            self.push(format!("total{i}"), v);
        }
        for (name, v) in [
            ("频率", s.cpu_mhz.map(|v| v as f64 / 1000.)),
            ("进程", Some(s.process_count as f64)),
            ("线程", Some(s.thread_count as f64)),
            ("句柄", Some(s.handle_count as f64)),
            ("压缩内存", s.memory.compressed.map(|v| v as f64)),
        ] {
            self.push(format!("metric:{name}"), v);
        }
        if s.memory.total > 0 || s.memory.committed > 0 || s.memory.available > 0 {
            for (name, value) in [
                ("已提交", s.memory.committed),
                ("可用", s.memory.available),
                (
                    "缓存",
                    s.memory
                        .composition
                        .map_or(s.memory.cache, |c| c.standby + c.modified),
                ),
                ("分页池", s.memory.paged_pool),
                ("非分页池", s.memory.nonpaged_pool),
            ] {
                self.push(format!("metric:{name}"), Some(value as f64));
            }
        }
        let kernel = s
            .logical_kernel
            .iter()
            .copied()
            .flatten()
            .filter(|v| v.is_finite());
        let count = kernel.clone().count();
        self.push(
            "kernel".into(),
            (count > 0).then(|| kernel.sum::<f64>() / count as f64),
        );
        for d in &s.devices {
            for (name, v) in [
                ("响应时间", d.response_ms),
                ("专用显存", d.dedicated.map(|v| v as f64)),
                ("共享显存", d.shared.map(|v| v as f64)),
                ("温度", d.temperature),
                (
                    "信号强度",
                    d.wifi.as_ref().map(|(_, quality)| f64::from(*quality)),
                ),
            ] {
                if v.is_some() {
                    self.push(format!("metric:{name}:{}", d.id), v);
                }
            }
            self.push(format!("device:{}", d.id), d.value);
            self.push(format!("in:{}", d.id), d.incoming);
            self.push(format!("out:{}", d.id), d.outgoing);
            for (name, v) in &d.engines {
                self.push(format!("engine:{}:{name}", d.id), Some(*v));
            }
        }
        for (i, v) in s.logical_cpus.iter().enumerate() {
            self.push(format!("core{i}"), Some(*v));
        }
    }
}
impl Monitor {
    pub(super) fn plot(
        &self,
        key: String,
        index: usize,
        grid: bool,
        seconds: f32,
    ) -> impl IntoElement {
        let interval = self.rate.interval();
        let paused = self.rate == Rate::Paused || self.ui.still;
        let latest = self.plots.time.unwrap_or_else(Instant::now);
        let points: Rc<[_]> = self
            .plots
            .series
            .get(&key)
            .into_iter()
            .flatten()
            .filter_map(|(t, v)| {
                let age = latest.duration_since(*t).as_secs_f32();
                (age <= seconds + 5.).then_some((age, *v as f32))
            })
            .collect();
        let auto = key.starts_with("metric:")
            || index == 3
            || key.starts_with("in:")
            || key.starts_with("out:")
            || matches!(key.as_str(), "selected1" | "total2" | "total3");
        let max = if auto {
            points.iter().map(|p| p.1).fold(1., f32::max) * 1.1
        } else {
            100.
        };
        let color = Hsla::from(rgb(COLORS[index]));
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w < 2. || h < 2. {
                    return;
                }
                let pos = |x: f32, y: f32| bounds.origin + point(px(x * w), px(y * (h - 2.) + 1.));
                if grid {
                    let mut axes = PathBuilder::stroke(px(0.65));
                    for i in 1..10 {
                        let x = i as f32 / 10.;
                        axes.move_to(pos(x, 0.));
                        axes.line_to(pos(x, 1.));
                    }
                    for i in 1..4 {
                        let y = i as f32 / 4.;
                        axes.move_to(pos(0., y));
                        axes.line_to(pos(1., y));
                    }
                    if let Ok(p) = axes.build() {
                        window.paint_path(p, color.opacity(0.18));
                    }
                }
                let dt = if paused {
                    interval.as_secs_f32()
                } else {
                    latest.elapsed().as_secs_f32().min(interval.as_secs_f32())
                };
                let mut line = PathBuilder::stroke(px(1.4));
                let mut fill = PathBuilder::fill();
                let mut first = None;
                let mut last = None;
                for &(age, v) in points.iter() {
                    let x = 1. - (age + dt - interval.as_secs_f32()) / seconds;
                    let y = 1. - (v / max).clamp(0., 1.);
                    if let Some((lx, ly)) = last
                        && x > 0.
                        && lx < 1.
                        && x > lx
                    {
                        let at = |a: f32| pos(a, ly + (y - ly) * (a - lx) / (x - lx));
                        if first.is_none() {
                            let start = lx.max(0.);
                            first = Some(start);
                            line.move_to(at(start));
                            fill.move_to(pos(start, 1.));
                            fill.line_to(at(start));
                        }
                        line.line_to(at(x.min(1.)));
                        fill.line_to(at(x.min(1.)));
                    }
                    last = Some((x, y));
                }
                if first.is_some() {
                    fill.line_to(pos(last.unwrap().0.min(1.), 1.));
                    fill.close();
                    if let Ok(p) = fill.build() {
                        window.paint_path(p, color.opacity(0.09));
                    }
                    if let Ok(p) = line.build() {
                        window.paint_path(p, color);
                    }
                }
            },
        )
        .size_full()
    }
}
