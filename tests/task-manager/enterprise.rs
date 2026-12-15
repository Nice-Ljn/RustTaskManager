use super::*;

#[test]
fn enterprise_context_obeys_exempt_personal_and_managed_state_precedence() {
    for (states, expected) in [(0, "个人"), (0x22, "个人"), (0x27, "例外")] {
        assert_eq!(format_context(states, || unreachable!()), expected);
    }
    assert_eq!(
        format_context(2 | 8 | 16, || "A、B".into()),
        "A、B (已启用、许可、文件复制例外)"
    );
    assert_eq!(
        context(std::process::id(), false).as_deref(),
        Some("不适用")
    );
}
