/* ============================================================
 * 熊猫词典 PandaDict - Tauri 运行时封装（原生 ES Module）
 *
 * 通过 `window.__TAURI_INTERNALS__.invoke` 调用 Rust 命令：
 *   - list_roots()            → 获取全部词典根目录
 *   - add_root(root)          → 添加目录（由调用方决定何时重扫）
 *   - remove_root(root)       → 移除目录（由调用方决定何时重扫）
 *   - rescan_dicts()          → 重新扫描全部目录
 *   - set_dict_enabled(path)  → 启用/禁用某部词典
 *   - reorder_dicts(order)    → 按路径顺序重排词典
 *   - list_dicts()            → 获取当前词典列表
 *   - lookup(word)            → 查询词条，返回所有词典的 HTML
 *   - suggest(prefix, n)      → 前缀联想
 *   - get_dict_root()         → 获取首个词典根目录
 *
 * 窗口控制通过同一入口调用插件命令：
 *   - plugin:window|close / minimize / maximize / unmaximize / is_maximized
 *   - plugin:dialog|open
 * ============================================================ */

// Tauri 2 在 window 上暴露的内部 API。
// 不直接引入 @tauri-apps/api（避免 ES module 路径解析），用最底层的全局对象。
const tauriInternals = /** @type {any} */ (window).__TAURI_INTERNALS__;
if (!tauriInternals) {
  document.body.innerHTML =
    '<div style="padding:40px;font-family:sans-serif;color:#666">' +
    '此页面必须在 Tauri 2 容器内运行。请使用 <code>cargo run --bin pandadict-app</code> 启动。' +
    '</div>';
  throw new Error('Tauri internals not found');
}

/** 调用 Rust 命令。Tauri 2 的底层入口是 `invoke(cmd, args)`。 */
export async function invoke(cmd, args = {}) {
  return tauriInternals.invoke(cmd, args);
}

/**
 * 窗口插件命令没有参数：原来就是直接调用 `tauriInternals.invoke(cmd)`，
 * 不补第二个参数。这里保持完全相同的调用方式与命令名。
 */
export async function invokeWindow(cmd) {
  return tauriInternals.invoke(cmd);
}
