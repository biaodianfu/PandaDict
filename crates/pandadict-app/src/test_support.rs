//! 跨模块共享的测试辅助（临时目录命名与清理，仅 `#[cfg(test)]` 编译）。
//!
//! 顶层 `render` 模块独立于 `commands`，其测试不再反向依赖命令层的测试模块，
//! 因此把临时目录辅助放在 crate 级共用。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// 进程内唯一的临时目录序号。
pub(crate) static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// 创建（并清空）一个按 `tag`、进程 id 与序号命名的临时目录。
pub(crate) fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pandadict_cmd_{tag}_{}_{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
