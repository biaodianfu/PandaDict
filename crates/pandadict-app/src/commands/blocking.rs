//! 在阻塞线程池执行命令体。

/// 在阻塞线程池里执行命令体，避免阻塞 Tauri 的 UI 线程 / async worker。
pub(super) async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("后台任务失败：{e}"))
}
