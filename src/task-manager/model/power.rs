use std::time::{Duration, Instant};

// A relative activity indicator, not watts. A heavily used CPU, disk or GPU can
// dominate power demand. Keep the two-minute trend independent of refresh rate.
pub fn score(cpu: Option<f64>, disk: Option<f64>, gpu: Option<f64>) -> Option<f64> {
    let cpu = cpu?;
    Some(
        cpu.max(disk.unwrap_or_default())
            .max(gpu.unwrap_or_default())
            .clamp(0.0, 100.0),
    )
}

pub fn label(score: f64) -> &'static str {
    if score < 1.0 {
        crate::i18n::text("非常低")
    } else if score < 5.0 {
        crate::i18n::text("低")
    } else if score < 15.0 {
        crate::i18n::text("中")
    } else if score < 40.0 {
        crate::i18n::text("高")
    } else {
        crate::i18n::text("非常高")
    }
}

#[derive(Default)]
pub struct Trend(Option<(Instant, f64)>);

impl Trend {
    pub fn record(&mut self, now: Instant, sample: Option<f64>) -> Option<f64> {
        let Some(sample) = sample else {
            self.0 = None;
            return None;
        };
        let value = self.0.map_or(sample, |(previous, value)| {
            let elapsed = now.saturating_duration_since(previous);
            if elapsed >= Duration::from_secs(120) {
                sample
            } else {
                let weight = -(-elapsed.as_secs_f64() / 120.0).exp_m1();
                value + (sample - value) * weight
            }
        });
        self.0 = Some((now, value));
        Some(value)
    }
}
