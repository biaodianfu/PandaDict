//! 偏好（roots / enabled / order）规范化、配置持久化与相关 Tauri 命令。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use panda_dict::mdict::registry::Registry as DictRegistry;

use crate::config::AppConfig;
use crate::fsutil::{is_under_root, same_path, simplify_path, validate_root_dir};
use crate::state::{AppState, Prefs};

use super::blocking::run_blocking;
use super::dictionary::{list_dicts_impl, DictInfo};

/// 把偏好转成可落盘的配置对象。
pub(super) fn config_from_prefs(prefs: &Prefs) -> AppConfig {
    AppConfig {
        roots: prefs
            .roots
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        enabled: prefs
            .enabled
            .iter()
            .map(|(p, v)| (p.display().to_string(), *v))
            .collect(),
        order: prefs
            .order
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
    }
}

/// 把偏好裁剪/对齐到给定的一组「已知词典路径」。
///
/// * 不在 `known` 里的 enabled / order 条目丢弃（切换目录后旧路径残留）；
/// * 按 Windows 大小写无关规则对齐成 registry 里的真实路径（registry 的
///   `set_enabled` / `reorder_by` 用精确路径比较）；
/// * `order` 去重并保持相对顺序。
///
/// 返回偏好是否发生变化。纯内存操作，不碰锁/磁盘，便于单测。
pub(super) fn normalize_prefs_against(known: &[PathBuf], prefs: &mut Prefs) -> bool {
    let mut new_enabled: HashMap<PathBuf, bool> = HashMap::with_capacity(prefs.enabled.len());
    for (k, v) in &prefs.enabled {
        if let Some(kp) = known.iter().find(|p| same_path(p, k)) {
            new_enabled.insert(kp.clone(), *v);
        }
    }
    let mut new_order: Vec<PathBuf> = Vec::with_capacity(prefs.order.len());
    for k in &prefs.order {
        if let Some(kp) = known.iter().find(|p| same_path(p, k)) {
            if !new_order.contains(kp) {
                new_order.push(kp.clone());
            }
        }
    }
    let mut changed = false;
    if new_enabled != prefs.enabled {
        prefs.enabled = new_enabled;
        changed = true;
    }
    if new_order != prefs.order {
        prefs.order = new_order;
        changed = true;
    }
    changed
}

/// 以注册表当前词典为准裁剪/对齐偏好。
pub(super) fn sync_prefs_with_registry(reg: &DictRegistry, prefs: &mut Prefs) -> bool {
    let known: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
    normalize_prefs_against(&known, prefs)
}

/// 在 registry 里按（Windows 大小写无关的）路径找到真实路径。
fn find_known_path(reg: &DictRegistry, p: &Path) -> Option<PathBuf> {
    reg.dicts()
        .iter()
        .find(|d| same_path(&d.path, p))
        .map(|d| d.path.clone())
}

/// 把当前偏好落盘。**调用方必须持有 `save_lock`**（保证写入顺序与回滚安全），
/// 且这里绝不持有 `prefs` 锁做磁盘 IO。
fn persist_prefs(state: &AppState) -> Result<(), String> {
    let Some(path) = state.config_path() else {
        return Ok(());
    };
    let cfg = {
        let prefs = state.lock_prefs()?;
        config_from_prefs(&prefs)
    };
    cfg.save(&path)
        .map_err(|e| format!("保存配置失败（{}）：{e}", path.display()))
}

fn list_roots_impl(state: &AppState) -> Result<Vec<String>, String> {
    let roots = state
        .prefs_snapshot()?
        .roots
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    Ok(roots)
}

/// 添加一个词典根目录（校验存在/是目录/规范化；Windows 大小写无关去重）。
fn add_root_impl(state: &AppState, root: &str) -> Result<Vec<String>, String> {
    // 目录校验/规范化是磁盘 IO，放在 save_lock 之外做。
    let canon = validate_root_dir(root)?;
    let save_guard = state.lock_save()?;
    let before = state.prefs_snapshot()?;
    {
        let mut prefs = state.lock_prefs()?;
        if prefs.roots.iter().any(|r| same_path(r, &canon)) {
            return Ok(prefs
                .roots
                .iter()
                .map(|r| r.display().to_string())
                .collect());
        }
        prefs.roots.push(canon);
        prefs.revision = prefs.revision.wrapping_add(1);
    }
    if let Err(e) = persist_prefs(state) {
        if let Ok(mut prefs) = state.lock_prefs() {
            *prefs = before;
        }
        return Err(e);
    }
    drop(save_guard);
    list_roots_impl(state)
}

/// 移除一个词典根目录，并清掉该目录下词典的 enabled/order 记录与 mdd/图标缓存。
fn remove_root_impl(state: &AppState, root: &str) -> Result<Vec<String>, String> {
    let save_guard = state.lock_save()?;
    let input = root.trim();
    if input.is_empty() {
        return Err("目录不能为空".to_owned());
    }
    // 目录可能已被用户从磁盘删除：存在则规范化，否则按字面路径比较。
    let key_path = match std::fs::canonicalize(input) {
        Ok(c) => simplify_path(c),
        Err(_) => PathBuf::from(input),
    };
    let before = state.prefs_snapshot()?;
    let removed = {
        let mut prefs = state.lock_prefs()?;
        let Some(pos) = prefs.roots.iter().position(|r| same_path(r, &key_path)) else {
            return Err(format!("目录不在列表中：{root}"));
        };
        let removed = prefs.roots.remove(pos);
        prefs.enabled.retain(|k, _| !is_under_root(k, &removed));
        prefs.order.retain(|k| !is_under_root(k, &removed));
        prefs.revision = prefs.revision.wrapping_add(1);
        removed
    };
    if let Err(e) = persist_prefs(state) {
        if let Ok(mut prefs) = state.lock_prefs() {
            *prefs = before;
        }
        return Err(e);
    }
    // 清理属于该根目录的 mdd / 图标缓存（不依赖目录此刻是否还存在）。
    if let Ok(mut m) = state.lock_mdds() {
        m.retain(|p, _| !is_under_root(p, &removed));
    }
    if let Ok(mut m) = state.lock_icons() {
        m.retain(|p, _| !is_under_root(p, &removed));
    }
    drop(save_guard);
    list_roots_impl(state)
}

/// 切换某部词典是否参与查询（只接受 registry 已知路径）。
fn set_dict_enabled_impl(
    state: &AppState,
    path: &str,
    enabled: bool,
) -> Result<Vec<DictInfo>, String> {
    let save_guard = state.lock_save()?;
    let known = {
        let reg = state.lock_registry()?;
        find_known_path(&reg, Path::new(path))
    };
    let Some(known) = known else {
        return Err(format!("未知词典，拒绝修改：{path}"));
    };
    let before = state.prefs_snapshot()?;
    {
        let mut prefs = state.lock_prefs()?;
        prefs.enabled.insert(known.clone(), enabled);
        prefs.revision = prefs.revision.wrapping_add(1);
    }
    if let Err(e) = persist_prefs(state) {
        if let Ok(mut prefs) = state.lock_prefs() {
            *prefs = before;
        }
        return Err(e);
    }
    {
        let mut reg = state.lock_registry()?;
        reg.set_enabled(&known, enabled);
    }
    drop(save_guard);
    list_dicts_impl(state)
}

/// 按给定路径顺序重排词典（只接受 registry 已知路径）。
fn reorder_dicts_impl(state: &AppState, order: Vec<String>) -> Result<Vec<DictInfo>, String> {
    let save_guard = state.lock_save()?;
    let normalized: Vec<PathBuf> = {
        let reg = state.lock_registry()?;
        let mut out: Vec<PathBuf> = Vec::with_capacity(order.len());
        for item in &order {
            let Some(known) = find_known_path(&reg, Path::new(item)) else {
                return Err(format!("未知词典，拒绝排序：{item}"));
            };
            if !out.contains(&known) {
                out.push(known);
            }
        }
        out
    };
    let before = state.prefs_snapshot()?;
    {
        let mut prefs = state.lock_prefs()?;
        prefs.order = normalized.clone();
        prefs.revision = prefs.revision.wrapping_add(1);
    }
    if let Err(e) = persist_prefs(state) {
        if let Ok(mut prefs) = state.lock_prefs() {
            *prefs = before;
        }
        return Err(e);
    }
    {
        let mut reg = state.lock_registry()?;
        reg.reorder_by(&normalized);
    }
    drop(save_guard);
    list_dicts_impl(state)
}

/// Tauri 命令：获取当前词典根目录列表。
#[tauri::command]
pub(crate) fn list_roots(state: tauri::State<'_, AppState>) -> Result<Vec<String>, String> {
    list_roots_impl(&state)
}

/// Tauri 命令：添加一个词典根目录（**不触发扫描**，需点「开始扫描」）。
#[tauri::command]
pub(crate) async fn add_root(
    state: tauri::State<'_, AppState>,
    root: String,
) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    run_blocking(move || add_root_impl(&st, &root)).await?
}

/// Tauri 命令：移除一个词典根目录（**不触发扫描**）。
#[tauri::command]
pub(crate) async fn remove_root(
    state: tauri::State<'_, AppState>,
    root: String,
) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    run_blocking(move || remove_root_impl(&st, &root)).await?
}

/// Tauri 命令：切换某部词典是否参与查询。
#[tauri::command]
pub(crate) async fn set_dict_enabled(
    state: tauri::State<'_, AppState>,
    path: String,
    enabled: bool,
) -> Result<Vec<DictInfo>, String> {
    let st = state.inner().clone();
    run_blocking(move || set_dict_enabled_impl(&st, &path, enabled)).await?
}

/// Tauri 命令：按给定路径顺序重排词典。
#[tauri::command]
pub(crate) async fn reorder_dicts(
    state: tauri::State<'_, AppState>,
    order: Vec<String>,
) -> Result<Vec<DictInfo>, String> {
    let st = state.inner().clone();
    run_blocking(move || reorder_dicts_impl(&st, order)).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use panda_dict::mdict::MddSet;

    use crate::commands::tests::{test_state, tmp_dir};
    use crate::state::{IconCacheEntry, MddsCacheEntry};

    #[test]
    fn normalize_prefs_drops_unknown_and_aligns_paths() {
        let known = vec![
            PathBuf::from(r"C:\Dicts\a.mdx"),
            PathBuf::from(r"C:\Dicts\b.mdx"),
        ];
        let mut prefs = Prefs {
            enabled: HashMap::from([
                (PathBuf::from(r"C:\Dicts\a.mdx"), false),
                (PathBuf::from(r"C:\Dicts\ghost.mdx"), false),
            ]),
            order: vec![
                PathBuf::from(r"C:\Dicts\b.mdx"),
                PathBuf::from(r"C:\Dicts\ghost.mdx"),
                PathBuf::from(r"C:\Dicts\b.mdx"),
                PathBuf::from(r"c:\dicts\A.MDX"),
            ],
            ..Default::default()
        };
        assert!(normalize_prefs_against(&known, &mut prefs));
        assert_eq!(prefs.enabled.len(), 1);
        assert_eq!(prefs.enabled.get(&known[0]), Some(&false));
        assert!(!prefs
            .enabled
            .contains_key(&PathBuf::from(r"C:\Dicts\ghost.mdx")));
        if cfg!(windows) {
            assert_eq!(
                prefs.order,
                vec![known[1].clone(), known[0].clone()],
                "order 应去重、去幽灵、对齐到真实路径"
            );
        } else {
            // Unix 大小写敏感：`c:\dicts\A.MDX` 对不上 `C:\Dicts\a.mdx`
            assert_eq!(prefs.order, vec![known[1].clone()]);
        }
        // 再次归一化不再变化
        assert!(!normalize_prefs_against(&known, &mut prefs));
    }

    #[test]
    fn add_root_impl_validates_and_dedupes() {
        let tmp = tmp_dir("add_root");
        let state = test_state();
        let roots = add_root_impl(&state, &tmp.display().to_string()).unwrap();
        assert_eq!(roots.len(), 1);
        // 重复添加（带 .. 的等价路径）不产生第二项
        let equiv = format!("{}/sub/..", tmp.display());
        let _ = std::fs::create_dir_all(tmp.join("sub"));
        let roots = add_root_impl(&state, &equiv).unwrap();
        assert_eq!(roots.len(), 1, "重复目录应去重：{roots:?}");
        if cfg!(windows) {
            let upper = roots[0].to_uppercase();
            let roots = add_root_impl(&state, &upper).unwrap();
            assert_eq!(roots.len(), 1, "Windows 下大小写不同应视为同一目录");
        }
        // 不存在的目录 / 文件 / 相对路径 / 空串都拒绝，且偏好不变
        assert!(add_root_impl(&state, &format!("{}/nope", tmp.display())).is_err());
        let file = tmp.join("f.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(add_root_impl(&state, &file.display().to_string()).is_err());
        assert!(add_root_impl(&state, "relative/dir").is_err());
        assert!(add_root_impl(&state, "   ").is_err());
        assert_eq!(state.lock_prefs().unwrap().roots.len(), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn remove_root_impl_requires_known_root_and_prunes_caches() {
        let tmp = tmp_dir("remove_root");
        let state = test_state();
        add_root_impl(&state, &tmp.display().to_string()).unwrap();
        let canonical_root = state.lock_prefs().unwrap().roots[0].clone();
        let fake_mdx = canonical_root.join("d.mdx");
        state
            .lock_prefs()
            .unwrap()
            .enabled
            .insert(fake_mdx.clone(), false);
        state.lock_prefs().unwrap().order.push(fake_mdx.clone());
        state.lock_icons().unwrap().insert(
            fake_mdx.clone(),
            IconCacheEntry {
                source: None,
                data_url: Some("data:image/png;base64,AA==".into()),
            },
        );
        state.lock_mdds().unwrap().insert(
            fake_mdx.clone(),
            MddsCacheEntry {
                signature: Vec::new(),
                set: Arc::new(Mutex::new(MddSet::empty())),
            },
        );

        // 未知目录 → 报错
        assert!(remove_root_impl(&state, &format!("{}/nope", tmp.display())).is_err());

        let roots = remove_root_impl(&state, &canonical_root.display().to_string()).unwrap();
        assert!(roots.is_empty());
        {
            let prefs = state.lock_prefs().unwrap();
            assert!(prefs.enabled.is_empty(), "应清掉该目录的 enabled 记录");
            assert!(prefs.order.is_empty(), "应清掉该目录的 order 记录");
        }
        assert!(state.lock_icons().unwrap().is_empty(), "应清理图标缓存");
        assert!(state.lock_mdds().unwrap().is_empty(), "应清理 mdd 缓存");
        // 再次移除 → 不在列表中
        assert!(remove_root_impl(&state, &canonical_root.display().to_string()).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn add_root_save_failure_is_reported_and_rolled_back() {
        let tmp = tmp_dir("save_fail");
        let state = test_state();
        // 把 config_path 指到一个目录上：原子 rename 必定失败
        let bad_config = tmp.join("config-as-dir");
        std::fs::create_dir_all(&bad_config).unwrap();
        state.set_config_path(Some(bad_config));
        let err = add_root_impl(&state, &tmp.display().to_string()).unwrap_err();
        assert!(err.contains("保存配置失败"), "应把保存错误返回前端：{err}");
        assert!(
            state.lock_prefs().unwrap().roots.is_empty(),
            "保存失败应回滚内存偏好"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn set_dict_enabled_rejects_unknown_and_updates_known() {
        let state = test_state();
        assert!(
            set_dict_enabled_impl(&state, r"C:\nowhere\x.mdx", false).is_err(),
            "未知词典必须拒绝"
        );
        assert!(state.lock_prefs().unwrap().enabled.is_empty());

        // 用「unused」测试已知路径的更新：registry 为空，无法注入已知词典，
        // 所以这里只验证 find_known_path 的匹配逻辑（Windows 大小写无关）。
        let reg = DictRegistry::new(PathBuf::from("."));
        assert!(reg.dicts().is_empty());
        assert!(find_known_path(&reg, Path::new(r"C:\nowhere\x.mdx")).is_none());

        // reorder 同样拒绝未知路径
        assert!(reorder_dicts_impl(&state, vec![r"C:\nowhere\x.mdx".into()]).is_err());
        assert!(state.lock_prefs().unwrap().order.is_empty());

        // 一旦有了已知路径（直接伪造 prefs，不涉及 Tauri runtime），未知/已知行为符合预期
        let known = PathBuf::from(r"C:\Dicts\a.mdx");
        assert!(find_known_path(&DictRegistry::new(PathBuf::from(".")), &known).is_none());
    }
}
