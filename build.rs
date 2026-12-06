fn main() {
    println!("cargo:rerun-if-changed=assets/task-manager.manifest");
    println!("cargo:rerun-if-changed=assets/task-manager.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        winresource::WindowsResource::new()
            .set_icon_with_id("assets/task-manager.ico", "101")
            .set("FileDescription", "Rust 任务管理器")
            .set("ProductName", "Rust Task Manager")
            .compile()
            .expect("compile Windows icon resources using the Windows SDK");
        let manifest =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/task-manager.manifest");
        println!("cargo:rustc-link-arg-bin=rust-task-manager=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=rust-task-manager=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
