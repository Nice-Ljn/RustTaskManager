use super::*;
use crate::panels::system_history::Usage;
#[test]
fn chinese_shortcut_names_require_unambiguous_targets() {
    let mut links = Names::new();
    register(&mut links, "EDITOR.exe", "Editor");
    register(&mut links, "editor.exe", "编辑器");
    assert_eq!(links["editor.exe"].as_deref(), Some("编辑器"));
    register(&mut links, "EDITOR.exe", "文档");
    assert_eq!(links["editor.exe"], None);
}
#[test]
fn launcher_names_follow_versioned_main_binaries_only() {
    let mut names = Names::new();
    register(&mut names, r"D:\Doubao\Doubao.exe", "豆包");
    register(&mut names, r"D:\tools\app-3.1.2\editor.exe", "编辑器");
    assert_eq!(
        lookup(&names, r"d:\doubao\app\doubao.exe").as_deref(),
        Some("豆包")
    );
    assert_eq!(
        lookup(&names, r"d:\tools\app-2.4.7\editor.exe").as_deref(),
        Some("编辑器")
    );
    assert_eq!(lookup(&names, r"d:\doubao\app\helper.exe"), None);
    assert_eq!(lookup(&names, r"d:\other\app\doubao.exe"), None);
    assert_eq!(lookup(&names, r"d:\tools\data\editor.exe"), None);
}
#[test]
fn desktop_names_preserve_search_keys_and_cache_misses() {
    let mut rows = [r"c:\first\app.exe", r"c:\second\app.exe"]
        .map(|key| Usage::new("app.exe").finish(key.into(), None, false));
    let mut cache = Names::new();
    apply(&mut rows, &mut cache, |key| {
        key.contains("first").then(|| "桌面程序".into())
    });
    apply(&mut rows, &mut cache, |_| panic!("cache miss"));
    assert_eq!(&*rows[0].name, "桌面程序");
    assert_eq!(&*rows[0].key, r"c:\first\app.exe");
    assert_eq!(&*rows[1].name, "app.exe");
}
