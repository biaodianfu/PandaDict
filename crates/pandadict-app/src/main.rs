//! 应用入口。实际逻辑在 lib.rs 中，符合 Tauri 2 的最佳实践。
//!
//! debug 模式保留 console 让 println!/eprintln! 工作，便于排查启动错误；
//! release 模式无 console 窗口（windows_subsystem = "windows"）。
#![cfg_attr(
    all(not(debug_assertions), not(feature = "show-stderr")),
    windows_subsystem = "windows"
)]

fn main() {
    pandadict_app_lib::run()
}
