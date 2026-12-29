//! 熊猫词典 Tauri 2 后端。
//!
//! 把 `panda_dict::mdict::registry::Registry` 包装成 Tauri 命令，
//! 让 WebView 前端可以调用。
//!
//! ## 线程模型
//!
//! Tauri 的同步命令运行在主线程（会阻塞窗口 UI），因此所有可能耗时的命令
//! （查询、联想、词典列表、音频读取、偏好修改）都是 `async fn`，命令体通过
//! `tauri::async_runtime::spawn_blocking` 丢到阻塞线程池；状态锁只在读取/提交
//! 快照的短临界区内持有，磁盘 IO 与解码都在锁外完成（见 `commands` 模块头）。
//!
//! ## 启动流程
//!
//! **不**在 `run()` 中预先扫描词典——多部词典可能需要 6 秒以上，
//! 会阻塞主线程导致 Tauri 窗口迟迟不出现。改为在 `setup` 钩子注册状态后
//! 由后台线程扫描（`scanning` 在 spawn 前已置位）；前端先调用 `list_dicts`
//! 拿到空列表，再轮询 `is_scanning`。
//!
//! ## 安全
//!
//! * 词条 HTML 经 `sanitize` 白名单净化后才交给前端；
//! * CSP 由 `tauri.conf.json` 限制为只加载应用自身资源（无远程脚本）；
//! * `navigation_guard_plugin` 阻止主 WebView 导航到应用入口页之外的地址；
//! * 所有磁盘读取（词典 CSS / 覆盖样式 / 图标 / mdd）都带路径约束与大小上限。

mod commands;
mod config;
mod fsutil;
mod render;
mod sanitize;
mod state;

#[cfg(test)]
mod test_support;

use std::collections::HashMap;
use std::path::PathBuf;

use panda_dict::mdict::registry::Registry as DictRegistry;
use tauri::plugin::{Builder as PluginBuilder, TauriPlugin};
use tauri::{Manager, Runtime};

use crate::state::{AppState, Prefs};

/// 默认词典根目录；启动时若此前未设置则使用它。
const DEFAULT_ROOT: &str = r"E:\词典分级";

/// 把诊断日志写到 `%TEMP%\pandadict-startup.log`。
fn diag_log(line: &str) {
    let path = std::env::temp_dir().join("pandadict-startup.log");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// 自启动查询（`PANDA_DEMO_QUERY` 环境变量）：**仅 debug 构建**读取，
/// 且经 `sanitize_demo_query` 去空白/限长/拒绝控制字符。release 恒为 `None`。
fn demo_query_from_env() -> Option<String> {
    #[cfg(debug_assertions)]
    let raw = std::env::var("PANDA_DEMO_QUERY").ok();
    #[cfg(not(debug_assertions))]
    let raw: Option<String> = None;
    raw.as_deref().and_then(commands::sanitize_demo_query)
}

/// 应用入口页路径（单页应用只有这一个文档）。
fn is_entry_path(path: &str) -> bool {
    matches!(path, "" | "/" | "/index.html")
}

/// 导航白名单：只允许应用自己的入口页（`tauri://localhost` /
/// `http(s)://tauri.localhost`，以及 dev 模式下 `devUrl` 的同源入口），
/// 外加 `about:blank`。其它一切（外部 https、javascript:、data:、file: …）
/// 一律拒绝；对主窗口而言也不允许同源的其它路径（避免把主窗口导航走）。
fn is_allowed_navigation(url: &tauri::Url, dev_url: Option<&tauri::Url>) -> bool {
    let scheme = url.scheme();
    let host = url.host_str().unwrap_or("");
    if scheme == "about" {
        return url.path() == "blank";
    }
    let is_prod = (scheme == "tauri" && host == "localhost")
        || ((scheme == "http" || scheme == "https") && host == "tauri.localhost");
    if is_prod {
        return is_entry_path(url.path());
    }
    if let Some(dev) = dev_url {
        if scheme == dev.scheme()
            && host == dev.host_str().unwrap_or("")
            && url.port_or_known_default() == dev.port_or_known_default()
        {
            return is_entry_path(url.path())
                || (!dev.path().is_empty() && url.path() == dev.path());
        }
    }
    false
}

/// 注入所有 WebView 的初始化脚本（在页面脚本之前运行）：
/// 封死 `window.open`、带 `target` 的链接跳转与表单提交（JS 层的第二道防线；
/// 真正的强制在 Rust 侧 `on_navigation` 与 `CSP`）。
///
/// 脚本正文外置在 `assets/nav_guard.js`，经 `include_str!` 编译期内嵌
/// （内容与原 raw string 逐字节等价，包含首尾换行）。
const NAV_GUARD_INIT_SCRIPT: &str = include_str!("assets/nav_guard.js");

/// 导航守卫插件：`on_navigation` 在 WebView 发起任何导航时返回是否放行。
/// 这里不拦截 IPC（IPC 走 `ipc://localhost` / `http://ipc.localhost` 的 fetch，
/// 由 CSP `connect-src` 放行，不经过导航回调）。
fn navigation_guard_plugin<R: Runtime>() -> TauriPlugin<R> {
    PluginBuilder::new("pandadict-navguard")
        .js_init_script(NAV_GUARD_INIT_SCRIPT)
        .on_navigation(|webview, url| {
            if webview.label() != "main" {
                return false;
            }
            let dev_url = webview.window().app_handle().config().build.dev_url.clone();
            let allowed = is_allowed_navigation(url, dev_url.as_ref());
            if !allowed {
                eprintln!("[nav-guard] 已阻止 WebView 导航：{url}");
            }
            allowed
        })
        .build()
}

/// 应用入口（被 `main.rs` 调用）。
pub fn run() {
    diag_log("[init] 启动 PandaDict Tauri 应用");
    let demo_query = demo_query_from_env();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(navigation_guard_plugin())
        .setup(move |app| {
            diag_log("[setup] 进入 setup 钩子");

            let default_root = PathBuf::from(DEFAULT_ROOT);
            // 配置文件：`app_config_dir()/config.json`，持久化用户偏好。
            let config_dir = app.path().app_config_dir().unwrap_or_default();
            let cfg_path = config_dir.join("config.json");
            let cache_dir = config_dir.join("index");
            let cfg = config::AppConfig::load(&cfg_path);

            // 校验已保存的 roots（目录可能已被删除/改名）：不可用的丢弃，
            // 全部无效时回退默认根目录（保持旧行为）。
            let mut roots: Vec<PathBuf> = Vec::new();
            for raw in &cfg.roots {
                if let Ok(p) = fsutil::validate_root_dir(raw) {
                    if !roots.iter().any(|r| fsutil::same_path(r, &p)) {
                        roots.push(p);
                    }
                }
            }
            if roots.is_empty() {
                roots.push(default_root.clone());
            }

            let enabled: HashMap<PathBuf, bool> = cfg
                .enabled
                .iter()
                .map(|(k, v)| (fsutil::simplify_path(PathBuf::from(k)), *v))
                .collect();
            let order: Vec<PathBuf> = cfg
                .order
                .iter()
                .map(|k| fsutil::simplify_path(PathBuf::from(k)))
                .collect();

            // 启动时先用空 Registry 占位，让前端能立即渲染。
            let prefs = Prefs {
                roots,
                enabled,
                order,
                revision: 0,
            };
            app.manage(AppState::new(
                prefs,
                DictRegistry::new(default_root),
                demo_query.clone(),
                Some(cfg_path),
                Some(cache_dir),
            ));
            diag_log("[setup] 已注册空 Registry 占位");

            // 把词典扫描放到**后台线程**，不阻塞窗口创建。
            // `scanning` 在 spawn 之前已由 CAS 置位；前端首次调用 list_dicts()
            // 会看到 scanning 状态，随后轮询 is_scanning。
            let state = app.state::<AppState>().inner().clone();
            if let Err(e) = commands::start_scan(&state) {
                diag_log(&format!("[setup] 启动后台扫描失败：{e}"));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_dicts,
            commands::lookup,
            commands::sound_data,
            commands::suggest,
            commands::get_dict_root,
            commands::version,
            commands::get_demo_query,
            commands::list_roots,
            commands::add_root,
            commands::remove_root,
            commands::rescan_dicts,
            commands::is_scanning,
            commands::set_dict_enabled,
            commands::reorder_dicts,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri 启动失败");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> tauri::Url {
        tauri::Url::parse(s).unwrap()
    }

    #[test]
    fn navigation_allows_only_app_entry() {
        let dev = url("http://localhost:1420/");
        for ok in [
            "tauri://localhost/",
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/",
            "https://tauri.localhost/index.html",
            "http://localhost:1420/",
            "about:blank",
        ] {
            assert!(is_allowed_navigation(&url(ok), Some(&dev)), "应允许 {ok}");
        }
        for bad in [
            "https://evil.example/",
            "http://evil.example/",
            "https://tauri.localhost.evil.example/",
            "http://tauri.localhost/other.html",
            "tauri://localhost/styles.css",
            "http://localhost:1421/",
            "http://127.0.0.1:1420/",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "file:///C:/Windows/win.ini",
            "about:srcdoc",
            "ipc://localhost/foo",
            "asset://localhost/x",
        ] {
            assert!(
                !is_allowed_navigation(&url(bad), Some(&dev)),
                "应阻止 {bad}"
            );
        }
        // 生产构建（无 devUrl）也不允许 localhost 开发地址
        assert!(!is_allowed_navigation(&url("http://localhost:1420/"), None));
    }
}
