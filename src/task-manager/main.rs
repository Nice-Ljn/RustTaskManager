#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod actions;
#[cfg(windows)]
mod counters;
#[cfg(windows)]
mod gpui_ui;
#[cfg(windows)]
mod i18n;
#[cfg(windows)]
mod io_trace;
#[cfg(all(not(windows), test))]
mod i18n {
    pub fn text(source: &str) -> &str {
        source
    }
}
#[cfg(any(windows, test))]
mod model;
#[cfg(windows)]
mod panels;
#[cfg(windows)]
mod process_disk;
#[cfg(windows)]
mod process_network;
#[cfg(windows)]
mod sampler;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    if std::env::args_os().skip(1).eq(["--gpui"]) {
        if let Err(error) = gpui_ui::run() {
            win::message(std::ptr::null_mut(), &error.to_string(), true);
        }
        return;
    }
    if let Some(code) =
        actions::verification::check_mode(&std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(code);
    }
    if let Some(code) =
        actions::privileged::helper_mode(&std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(code);
    }
    if let Some(code) =
        actions::diagnostics::helper_mode(&std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(code);
    }
    if let Some(code) =
        actions::diagnostics::check_mode(&std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(code);
    }
    if let Some(code) =
        actions::replacement::recovery_mode(&std::env::args_os().skip(1).collect::<Vec<_>>())
    {
        std::process::exit(code);
    }
    if let Err(error) = ui::run() {
        win::message(std::ptr::null_mut(), &error.to_string(), true);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Rust Task Manager requires Windows 11.");
}
