//! 全局应用状态。
//!
//! Tauri 2 通过 `app.manage()` 注册，命令函数通过 `tauri::State<T>` 取用。
//!
//! ## 锁设计（防死锁 / 缩短持锁时间）
//!
//! 所有需要「读状态 → 写磁盘」的命令都在 `save_lock` 内串行执行；`save_lock`
//! 是最外层锁。其内部只短暂地拿 `prefs` / `registry` / `icons` / `mdds`
//! 中的**一个**锁做内存读写，**绝不**在持有这些状态锁时做磁盘写入或耗时的
//! 解码/查询。磁盘 IO、扫描、图标读取都在锁外完成，拿到结果后再进锁提交。
//!
//! 加锁顺序（若同时需要多个）：`save_lock` → `prefs` / `registry` / `icons`
//! → `mdds` 单条目的 `Arc<Mutex<MddSet>>`。代码中应避免同时持有多个状态锁；
//! 必须嵌套时严格遵守该顺序。
//!
//! 字段全部私有，命令模块只通过 [`AppState::new`] 构造、通过 `lock_*` /
//! 快照 / 配置路径等访问器访问，避免直接操作原始锁。
//!
//! ## 渲染偏好与持久化
//!
//! 词典的「启用/关闭」与「拖拽顺序」是**用户偏好**：它们必须跨重扫存活。
//! 因此除了写进 `Registry`（当前生效），还在 `prefs` 里存一份；扫描完成
//! 时重新读取**最新**偏好并应用（roots 若在扫描期间变化则重新扫描）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use panda_dict::mdict::registry::Registry as DictRegistry;
use panda_dict::mdict::MddSet;

/// 文件签名（大小 + 修改时间），用于判断缓存是否过期。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileSig {
    pub(crate) len: u64,
    pub(crate) modified: Option<SystemTime>,
}

impl FileSig {
    pub(crate) fn of(meta: &std::fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        }
    }
}

/// 图标缓存条目：`source` 记录选中图标文件的签名，文件更新后重新读取。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct IconCacheEntry {
    /// 选中的同目录同名图标文件 + 签名；`None` 表示没有找到图标文件。
    pub(crate) source: Option<(PathBuf, FileSig)>,
    /// `data:<mime>;base64,...` 或 `None`。
    pub(crate) data_url: Option<String>,
}

/// `.mdd` 资源集缓存条目（按 mdx 路径索引）。
///
/// `signature` 记录所有 mdd 分卷的 `(路径, size, mtime)`；查询时若发现签名
/// 变化（资源包被更新/增删）就丢弃旧缓存重建，避免拿到过期资源。
/// 真正的解析对象放在独立的 `Arc<Mutex<MddSet>>` 里：全局 `mdds` 锁只用于
/// 取/换条目，耗时的资源解压不会阻塞其它词典的查询。
pub(crate) struct MddsCacheEntry {
    pub(crate) signature: Vec<(PathBuf, FileSig)>,
    pub(crate) set: Arc<Mutex<MddSet>>,
}

/// 用户偏好（roots / enabled / order）+ 修订号。
#[derive(Clone, Debug, Default)]
pub(crate) struct Prefs {
    /// 词典根目录列表（已 canonicalize，按添加顺序）。
    pub(crate) roots: Vec<PathBuf>,
    /// 用户手动设置：路径 -> 是否启用。
    pub(crate) enabled: HashMap<PathBuf, bool>,
    /// 用户拖拽顺序。
    pub(crate) order: Vec<PathBuf>,
    /// 每次用户修改 +1（仅用于诊断；扫描判断 roots 是否变化直接比较 roots）。
    pub(crate) revision: u64,
}

/// 熊猫词典 Tauri 应用的全局状态。
///
/// 只包含 `Arc`，可以直接 `clone()` 后 move 进 `spawn_blocking` / 后台线程，
/// 无需依赖 Tauri runtime。
#[derive(Clone)]
pub(crate) struct AppState {
    /// 用户偏好（roots / enabled / order）。
    prefs: Arc<Mutex<Prefs>>,
    /// 词典注册表（当前生效，含 enabled 标志与顺序）。
    registry: Arc<Mutex<DictRegistry>>,
    /// 词典图标缓存：mdx 路径 -> 图标条目。
    icons: Arc<Mutex<HashMap<PathBuf, IconCacheEntry>>>,
    /// `.mdd` 资源集缓存：mdx 路径 -> 缓存条目（带文件签名，惰性打开）。
    ///
    /// 一部词典可能有多个资源包（`xx.mdd` + `xx.1.mdd` + `xx.2.mdd`…），
    /// 因此这里存的是 `MddSet` 而非单个 `Mdd`。
    mdds: Arc<Mutex<HashMap<PathBuf, MddsCacheEntry>>>,
    /// 是否正在后台扫描（CAS 原子占用；ScanGuard 负责复位）。
    scanning: Arc<AtomicBool>,
    /// 自启动查询（仅 debug 构建可由 `PANDA_DEMO_QUERY` 注入）。
    demo_query: Arc<Mutex<Option<String>>>,
    /// 配置文件的落盘路径（由 setup 计算并存于此；None 表示禁用持久化）。
    config_path: Arc<Mutex<Option<PathBuf>>>,
    /// 配置写入串行锁：所有「改偏好 + 落盘」的命令与扫描收尾都持有它。
    save_lock: Arc<Mutex<()>>,
    /// 词条索引磁盘缓存目录（None 表示禁用缓存）。
    cache_dir: Arc<Mutex<Option<PathBuf>>>,
}

impl AppState {
    /// 构造全局状态：缓存初始为空、扫描标记为 false、`save_lock` 可用。
    pub(crate) fn new(
        prefs: Prefs,
        registry: DictRegistry,
        demo_query: Option<String>,
        config_path: Option<PathBuf>,
        cache_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            prefs: Arc::new(Mutex::new(prefs)),
            registry: Arc::new(Mutex::new(registry)),
            icons: Arc::new(Mutex::new(HashMap::new())),
            mdds: Arc::new(Mutex::new(HashMap::new())),
            scanning: Arc::new(AtomicBool::new(false)),
            demo_query: Arc::new(Mutex::new(demo_query)),
            config_path: Arc::new(Mutex::new(config_path)),
            save_lock: Arc::new(Mutex::new(())),
            cache_dir: Arc::new(Mutex::new(cache_dir)),
        }
    }

    /// 短暂持 `prefs` 锁，返回偏好的克隆快照。
    pub(crate) fn prefs_snapshot(&self) -> Result<Prefs, String> {
        self.lock_prefs().map(|prefs| prefs.clone())
    }

    /// 锁住用户偏好。只在短暂的内存读改写时持有。
    pub(crate) fn lock_prefs(&self) -> Result<MutexGuard<'_, Prefs>, String> {
        self.prefs.lock().map_err(|e| e.to_string())
    }

    /// 锁住词典注册表。只在短暂的内存读写时持有。
    pub(crate) fn lock_registry(&self) -> Result<MutexGuard<'_, DictRegistry>, String> {
        self.registry.lock().map_err(|e| e.to_string())
    }

    /// 锁住图标缓存。
    pub(crate) fn lock_icons(
        &self,
    ) -> Result<MutexGuard<'_, HashMap<PathBuf, IconCacheEntry>>, String> {
        self.icons.lock().map_err(|e| e.to_string())
    }

    /// 锁住 `.mdd` 缓存表（条目内的 `MddSet` 仍有各自的锁）。
    pub(crate) fn lock_mdds(
        &self,
    ) -> Result<MutexGuard<'_, HashMap<PathBuf, MddsCacheEntry>>, String> {
        self.mdds.lock().map_err(|e| e.to_string())
    }

    /// 锁住「改偏好 + 落盘」的串行锁（最外层锁）。
    pub(crate) fn lock_save(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.save_lock.lock().map_err(|e| e.to_string())
    }

    /// 配置文件落盘路径；`None` 表示禁用持久化。
    pub(crate) fn config_path(&self) -> Option<PathBuf> {
        self.config_path.lock().ok().and_then(|p| p.clone())
    }

    /// 词条索引磁盘缓存目录；`None` 表示禁用缓存。
    pub(crate) fn cache_dir(&self) -> Option<PathBuf> {
        self.cache_dir.lock().ok().and_then(|c| c.clone())
    }

    /// 自启动查询（仅 debug 构建可能由环境变量注入）。
    pub(crate) fn demo_query(&self) -> Result<Option<String>, String> {
        let q = self.demo_query.lock().map_err(|e| e.to_string())?;
        Ok(q.clone())
    }

    /// 是否正在后台扫描。
    pub(crate) fn is_scanning(&self) -> bool {
        self.scanning.load(Ordering::SeqCst)
    }

    /// 扫描状态原子标记；CAS 占用与 `ScanGuard` 复位都通过它完成。
    pub(crate) fn scanning_flag(&self) -> &Arc<AtomicBool> {
        &self.scanning
    }

    #[cfg(test)]
    pub(crate) fn set_scanning(&self, scanning: bool) {
        self.scanning.store(scanning, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn set_config_path(&self, path: Option<PathBuf>) {
        if let Ok(mut p) = self.config_path.lock() {
            *p = path;
        }
    }
}
