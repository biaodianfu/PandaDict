//! 命令模块共享的测试辅助（临时目录、不依赖 Tauri runtime 的空 `AppState`）。

use std::path::PathBuf;

use panda_dict::mdict::registry::Registry as DictRegistry;

use crate::state::{AppState, Prefs};

// 临时目录辅助提升到 crate 级（顶层 `render` 的测试也要用），这里转出供命令测试使用。
pub(crate) use crate::test_support::tmp_dir;

/// 构造一个不依赖 Tauri runtime 的 AppState（空注册表、空缓存、无持久化）。
pub(crate) fn test_state() -> AppState {
    AppState::new(
        Prefs::default(),
        DictRegistry::new(PathBuf::from(".")),
        None,
        None,
        None,
    )
}
