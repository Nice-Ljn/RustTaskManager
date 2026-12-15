use super::Process;

/// The process CPU time and elapsed boot time are both measured in 100 ns ticks.
#[derive(Clone, Copy, Default)]
pub struct Scale {
    pub processors: u32,
    pub uptime_ticks: Option<u64>,
}

impl Scale {
    pub fn calculate(self, process: &Process) -> (Option<f64>, Option<f64>) {
        let Some(cpu) = process.cpu else {
            return (None, None);
        };
        let disk = process.disk_activity.unwrap_or_default() * 0.1;
        let accelerators =
            (process.gpu.unwrap_or_default() + process.npu.unwrap_or_default()) * 0.1;
        let current =
            (cpu * f64::from(self.processors.max(1)) + disk + accelerators).clamp(0.0, 100.0);
        let trend = process
            .cpu_time
            .zip(self.uptime_ticks)
            .map(|(ticks, uptime)| {
                let divisor = if uptime == 0 { ticks } else { uptime };
                let lifetime = ticks.checked_div(divisor).unwrap_or(0);
                (lifetime as f64 + (accelerators + cpu + disk)).clamp(0.0, 100.0)
            });
        (Some(current), trend)
    }
}

pub fn label(score: f64) -> &'static str {
    crate::i18n::text(if score < 10.0 {
        "非常低"
    } else if score < 30.0 {
        "低"
    } else if score < 60.0 {
        "中"
    } else if score < 90.0 {
        "高"
    } else {
        "非常高"
    })
}
