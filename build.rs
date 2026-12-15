fn main() {
    println!("cargo:rerun-if-changed=assets/task-manager.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/task-manager.ico", "101")
            .set("FileDescription", "Rust 任务管理器")
            .set("ProductName", "Rust Task Manager")
            .compile()
            .expect("compile Windows icon resources using the Windows SDK");
        // GPUI already embeds the Windows DPI and common-controls manifest.
        println!("cargo:rustc-link-arg=/MANIFEST:NO");
    }
}
