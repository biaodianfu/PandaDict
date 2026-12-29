//! 扫描调度：扫描状态 CAS、`ScanGuard`、后台扫描线程与相关 Tauri 命令。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use panda_dict::mdict::registry::Registry as DictRegistry;

use crate::state::AppState;

use super::cache::compute_icons;
use super::prefs::{config_from_prefs, sync_prefs_with_registry};

/// 把所有根目录重建为注册表（此时 enabled/order 还是默认值，稍后再应用最新偏好）。
fn rebuild(roots: &[PathBuf], cache_dir: Option<&Path>) -> DictRegistry {
    match cache_dir {
        Some(dir) => DictRegistry::scan_roots_cached(roots.to_vec(), dir),
        None => DictRegistry::scan_roots(roots.to_vec()),
    }
}

/// 扫描状态守卫：线程退出时（**含 panic 栈展开**）把 `scanning` 复位。
///
/// 只有通过 CAS 成功占用 `scanning` 的扫描线程才持有它；因此它的 Drop 不会
/// 影响别的并发扫描（并发扫描根本拿不到 guard）。
struct ScanGuard(Arc<AtomicBool>);

impl Drop for ScanGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// 原子地占用扫描状态：false → true 的 compare_exchange 只会有一个赢家。
fn try_begin_scan(flag: &Arc<AtomicBool>) -> Result<ScanGuard, String> {
    flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "扫描正在进行中，请稍候".to_owned())?;
    Ok(ScanGuard(flag.clone()))
}

/// 启动后台扫描线程（`scanning` 在 spawn **之前** 已经由 CAS 置 true）。
pub(crate) fn start_scan(state: &AppState) -> Result<(), String> {
    let guard = try_begin_scan(state.scanning_flag())?;
    let st = state.clone();
    match std::thread::Builder::new()
        .name("pandadict-scan".to_owned())
        .spawn(move || {
            // 即使 scan_worker panic，guard 也会在栈展开时复位 scanning。
            let _guard = guard;
            scan_worker(&st);
        }) {
        Ok(_) => Ok(()),
        Err(e) => {
            // spawn 失败时闭包（连同 guard）被丢弃 → scanning 自动复位。
            Err(format!("启动扫描线程失败：{e}"))
        }
    }
}

/// 后台扫描主体。
///
/// 1. 取 roots 快照 → 在锁外扫描 + 计算图标（慢 IO 不持状态锁）；
/// 2. 取 `save_lock` 进入提交临界区：重读最新偏好；
/// 3. 若 roots 在扫描期间变化 → 换新快照重扫（`continue`）；
/// 4. 用新注册表裁剪/对齐偏好（`enabled`/`order` 用最新值），应用到注册表；
/// 5. 短暂持锁替换 registry / icons、清理已失效路径的 mdd 缓存；
/// 6. 释放所有状态锁后原子落盘配置。
fn scan_worker(state: &AppState) {
    let cache_dir = state.cache_dir();
    let mut snapshot: Vec<PathBuf> = match state.lock_prefs() {
        Ok(p) => p.roots.clone(),
        Err(e) => {
            eprintln!("扫描中止：prefs 锁中毒：{e}");
            return;
        }
    };
    loop {
        // 1) 纯读盘/解码/建索引：不持任何状态锁。
        let mut reg = rebuild(&snapshot, cache_dir.as_deref());
        let icons_new = compute_icons(&reg);

        // 2) 提交阶段。
        let Ok(save_guard) = state.lock_save() else {
            eprintln!("扫描中止：save_lock 中毒");
            return;
        };

        // 3) 重读最新偏好；roots 变化则按新 roots 重扫（不拿旧结果覆盖）。
        let (cfg_to_save, enabled_now, order_now) = {
            let Ok(mut prefs) = state.lock_prefs() else {
                eprintln!("扫描中止：prefs 锁中毒");
                return;
            };
            if prefs.roots != snapshot {
                snapshot = prefs.roots.clone();
                drop(prefs);
                drop(save_guard);
                continue;
            }
            // 4) 用新注册表裁剪/对齐偏好（未知路径清掉、Windows 大小写对齐）
            let changed = sync_prefs_with_registry(&reg, &mut prefs);
            if changed {
                prefs.revision = prefs.revision.wrapping_add(1);
            }
            (
                config_from_prefs(&prefs),
                prefs.enabled.clone(),
                prefs.order.clone(),
            )
        };

        for (path, flag) in &enabled_now {
            reg.set_enabled(path, *flag);
        }
        reg.reorder_by(&order_now);
        let known: HashSet<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();

        // 5) 短临界区：替换注册表 / 图标表、清掉已不在当前注册表里的 mdd 缓存。
        let mut ok = true;
        match state.lock_registry() {
            Ok(mut r) => *r = reg,
            Err(_) => ok = false,
        }
        if ok {
            match state.lock_icons() {
                Ok(mut m) => *m = icons_new,
                Err(_) => ok = false,
            }
        }
        if ok {
            match state.lock_mdds() {
                Ok(mut m) => m.retain(|p, _| known.contains(p)),
                Err(_) => ok = false,
            }
        }

        // 6) 落盘（仍持 save_guard 以保证顺序；不持任何状态锁）。
        if let Some(path) = state.config_path() {
            if let Err(e) = cfg_to_save.save(&path) {
                eprintln!("扫描完成后保存配置失败（{}）：{e}", path.display());
            }
        }
        drop(save_guard);
        if !ok {
            eprintln!("扫描提交中断：某个状态锁中毒");
        }
        break;
    }
}

/// Tauri 命令：是否正在后台扫描。
#[tauri::command]
pub(crate) fn is_scanning(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    Ok(state.is_scanning())
}

/// Tauri 命令：在**后台线程**重新扫描当前所有根目录，并重新应用最新 enabled/order。
///
/// 立即返回；扫描在独立线程进行，避免阻塞 UI。`scanning` 在 spawn 之前通过
/// CAS 置位，重复调用返回错误。前端应轮询 `is_scanning`，直到 false 再调
/// `list_dicts` 刷新。
#[tauri::command]
pub(crate) fn rescan_dicts(state: tauri::State<'_, AppState>) -> Result<(), String> {
    start_scan(&state)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::commands::tests::test_state;

    #[test]
    fn scan_claim_is_atomic_and_guard_scoped() {
        let flag = Arc::new(AtomicBool::new(false));
        let guard = try_begin_scan(&flag).expect("首次应成功");
        assert!(flag.load(Ordering::SeqCst));
        // 并发第二次必须失败，且不能复位 scanning
        assert!(try_begin_scan(&flag).is_err());
        assert!(flag.load(Ordering::SeqCst), "失败者不得改动 scanning");
        drop(guard);
        assert!(!flag.load(Ordering::SeqCst), "guard 释放后应复位");
        // 复位后可以重新占用
        let again = try_begin_scan(&flag).expect("复位后应可再次扫描");
        drop(again);
        assert!(!flag.load(Ordering::SeqCst));
    }

    #[test]
    fn start_scan_sets_scanning_before_spawn_and_rejects_concurrent() {
        let state = test_state(); // roots 为空：后台扫描会立即结束
        state.set_scanning(true);
        let err = start_scan(&state).unwrap_err();
        assert!(err.contains("扫描正在进行中"), "{err}");
        assert!(state.is_scanning(), "并发调用不得复位别人的扫描状态");
        state.set_scanning(false);

        start_scan(&state).unwrap();
        // 等后台线程结束（空 roots 很快）
        for _ in 0..200 {
            if !state.is_scanning() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!state.is_scanning(), "扫描结束后 scanning 应复位");
    }
}
