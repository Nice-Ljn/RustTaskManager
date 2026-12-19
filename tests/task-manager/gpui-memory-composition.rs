use super::*;
use crate::model::MemoryComposition;

#[test]
fn composition_excludes_modified_pages_from_in_use_and_preserves_real_zero() {
    let memory = Memory {
        total: 100,
        available: 30,
        composition: MemoryComposition::new(100, 10, 30, 0),
        ..Default::default()
    };
    let parts = segments(memory);
    assert_eq!(
        parts.iter().map(|v| v.1).collect::<Vec<_>>(),
        [60, 10, 30, 0]
    );
    assert_eq!(parts[2].0, "备用");
}
#[test]
fn memory_falls_back_to_observed_totals_when_page_lists_are_unavailable() {
    assert!(segments(Memory::default()).is_empty());
    let mut s = Snapshot {
        time: Some(std::time::Instant::now()),
        memory: Memory {
            total: 100,
            available: 40,
            nonpaged_pool: 7,
            compressed: Some(2),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut plots = Plots::default();
    plots.capture(&s, [None; 5], None, None);
    assert_eq!(
        segments(plots.memory)
            .iter()
            .map(|v| v.1)
            .collect::<Vec<_>>(),
        [60, 40]
    );
    assert_eq!(plots.current("metric:非分页池"), Some(7.));
    assert_eq!(plots.current("metric:压缩内存"), Some(2.));
    s.time = s.time.map(|t| t + Duration::from_secs(1));
    s.memory.compressed = None;
    plots.capture(&s, [None; 5], None, None);
    assert_eq!(plots.current("metric:压缩内存"), None);
}
