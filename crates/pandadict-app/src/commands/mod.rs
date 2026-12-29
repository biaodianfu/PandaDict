//! Tauri 命令实现（被 `lib.rs` 注册到 `invoke_handler`）。
//!
//! 按职责拆分为子模块：
//!
//! * `prefs`：偏好（roots / enabled / order）规范化、配置持久化与相关命令；
//! * `scan`：扫描状态 CAS、`ScanGuard`、后台扫描线程；
//! * `cache`：图标缓存、`.mdd` 资源集缓存及其签名 / 失效；
//! * `dictionary`：词典 DTO、查询 / 联想 / 发音 / 列表等命令；
//! * `blocking`：把命令体丢到阻塞线程池的共享辅助。
//!
//! 词条 HTML 的渲染管线（mojibake 修复、资源内联、白名单净化、兜底样式）已提升为
//! 顶层 [`crate::render`] 模块，不属于命令层。
//!
//! ## 并发 / 锁约定
//!
//! * 所有会「改偏好并落盘」的命令都持有 `AppState::lock_save()` 串行执行；
//!   只通过 `AppState` 提供的 `lock_prefs` / `lock_registry` / `lock_icons` /
//!   `lock_mdds` 访问器短临界区读写内存，落盘（`persist_prefs`）与扫描都**不持**
//!   `prefs` / `registry` 锁。
//! * 锁顺序：`save_lock` → `prefs` / `registry` / `icons` → `mdds` 单条目的
//!   `Arc<Mutex<MddSet>>`；代码中应避免同时持有多个状态锁。
//! * 扫描线程在提交结果前重新读取最新偏好；若 `roots` 在扫描期间变了，
//!   丢弃本次结果、按新 roots 重扫（绝不拿旧快照覆盖新配置）。
//! * 耗时的命令（lookup / suggest / list_dicts / sound_data / 偏好修改）都是
//!   `async fn` + `tauri::async_runtime::spawn_blocking`，不会阻塞 UI 线程。
//! * 扫描状态用 CAS 占用（`try_begin_scan`），`ScanGuard` 只属于成功占用者，
//!   因此不会把并发扫描的状态提前复位。

mod blocking;
mod cache;
mod dictionary;
mod prefs;
mod scan;

#[cfg(test)]
mod tests;

pub(crate) use dictionary::{
    get_demo_query, get_dict_root, list_dicts, lookup, sanitize_demo_query, sound_data, suggest,
    version,
};
pub(crate) use prefs::{add_root, list_roots, remove_root, reorder_dicts, set_dict_enabled};
pub(crate) use scan::{is_scanning, rescan_dicts, start_scan};

// `#[tauri::command]` 会在原模块里生成隐藏的命令包装宏，`generate_handler!` 按
// `commands::__cmd__<name>` / `commands::__tauri_command_name_<name>` 查找它们；
// 这里随命令函数一起转发到 `commands` 命名空间，保持 `lib.rs` 中的路径不变。
pub(crate) use dictionary::{
    __cmd__get_demo_query, __cmd__get_dict_root, __cmd__list_dicts, __cmd__lookup,
    __cmd__sound_data, __cmd__suggest, __cmd__version, __tauri_command_name_get_demo_query,
    __tauri_command_name_get_dict_root, __tauri_command_name_list_dicts,
    __tauri_command_name_lookup, __tauri_command_name_sound_data, __tauri_command_name_suggest,
    __tauri_command_name_version,
};
pub(crate) use prefs::{
    __cmd__add_root, __cmd__list_roots, __cmd__remove_root, __cmd__reorder_dicts,
    __cmd__set_dict_enabled, __tauri_command_name_add_root, __tauri_command_name_list_roots,
    __tauri_command_name_remove_root, __tauri_command_name_reorder_dicts,
    __tauri_command_name_set_dict_enabled,
};
pub(crate) use scan::{
    __cmd__is_scanning, __cmd__rescan_dicts, __tauri_command_name_is_scanning,
    __tauri_command_name_rescan_dicts,
};
