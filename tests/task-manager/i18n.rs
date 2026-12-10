use super::*;

#[test]
fn windows_display_language_selects_the_catalog_and_preserves_user_text() {
    assert_eq!(Language::from_id(0x0804), Language::Simplified);
    assert_eq!(Language::from_id(0x0c04), Language::Traditional);
    assert_eq!(Language::from_id(0x0809), Language::English);
    assert_eq!(Language::from_id(0x0411), Language::System);
    let filename = "我的 App & Résumé.exe";
    for (language, heading, unit) in [
        (Language::Simplified, "详细信息", "秒"),
        (Language::Traditional, "詳細資料", "秒"),
        (Language::English, "Details", "s"),
    ] {
        TEST_LANGUAGE.set(language);
        assert_eq!(text("详细信息"), heading);
        assert_eq!(text(filename), filename);
        assert_eq!(
            crate::local_format!("{filename}/秒", "{filename}/秒", "{filename}/s"),
            format!("{filename}/{unit}")
        );
    }
    TEST_LANGUAGE.set(Language::Simplified);
}

#[test]
fn catalog_keys_are_unique_and_native_menu_mnemonics_do_not_replace_ampersands() {
    let mut keys = std::collections::HashSet::new();
    for &(source, traditional, english, _) in catalog::STRINGS {
        assert!(keys.insert(source), "duplicate label {source}");
        assert!(!english.is_empty() && !traditional.is_empty());
    }
    assert_eq!(clean_label("屬性(&R)\tAlt+Enter"), "屬性");
    assert_eq!(clean_label("R&&D &tools"), "R&D tools");
}
