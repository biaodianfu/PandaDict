//! 图标缓存与 `.mdd` 资源集缓存的读取、签名比较与失效。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use panda_dict::mdict::registry::Registry as DictRegistry;
use panda_dict::mdict::MddSet;

use crate::fsutil::read_regular_file_limited;
use crate::state::{AppState, FileSig, IconCacheEntry, MddsCacheEntry};

/// 词典图标上限。
const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;

/// 图标候选扩展名（按优先级）。
const ICON_EXTS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"];

/// 由扩展名推断 MIME。
fn mime_for(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
}

/// 找出与 `.mdx` 同目录、同 stem 的图标文件（按优先级）及其文件签名。
fn icon_candidate(mdx: &Path) -> Option<(PathBuf, FileSig)> {
    let dir = mdx.parent()?;
    let stem = mdx.file_stem()?.to_string_lossy().to_string();
    for ext in ICON_EXTS {
        let cand = dir.join(format!("{stem}.{ext}"));
        if let Ok(meta) = std::fs::metadata(&cand) {
            if meta.is_file() {
                return Some((cand, FileSig::of(&meta)));
            }
        }
    }
    None
}

/// 为一个 mdx 计算图标缓存条目（读取带大小上限）。
fn icon_entry(mdx: &Path) -> IconCacheEntry {
    match icon_candidate(mdx) {
        Some((path, sig)) => {
            let data_url = read_regular_file_limited(&path, MAX_ICON_BYTES).map(|bytes| {
                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                format!("data:{};base64,{b64}", mime_for(&ext))
            });
            IconCacheEntry {
                source: Some((path, sig)),
                data_url,
            }
        }
        None => IconCacheEntry::default(),
    }
}

/// 为注册表里每部词典计算图标（锁外执行）。
pub(super) fn compute_icons(registry: &DictRegistry) -> HashMap<PathBuf, IconCacheEntry> {
    registry
        .dicts()
        .iter()
        .map(|d| (d.path.clone(), icon_entry(&d.path)))
        .collect()
}

/// 文件更新时刷新图标缓存：只有选中图标文件的签名变化才重新读盘。
pub(super) fn refresh_icons(state: &AppState, paths: &[PathBuf]) {
    let cached: HashMap<PathBuf, Option<(PathBuf, FileSig)>> = match state.lock_icons() {
        Ok(m) => paths
            .iter()
            .map(|p| (p.clone(), m.get(p).and_then(|e| e.source.clone())))
            .collect(),
        Err(_) => return,
    };
    let mut changed: Vec<PathBuf> = Vec::new();
    for p in paths {
        let sig = icon_candidate(p);
        if cached.get(p).cloned().flatten() != sig {
            changed.push(p.clone());
        }
    }
    if changed.is_empty() {
        return;
    }
    // 读盘在锁外完成。
    let fresh: Vec<(PathBuf, IconCacheEntry)> = changed
        .into_iter()
        .map(|p| {
            let e = icon_entry(&p);
            (p, e)
        })
        .collect();
    if let Ok(mut m) = state.lock_icons() {
        for (p, e) in fresh {
            if m.contains_key(&p) {
                m.insert(p, e);
            }
        }
    }
}

/// 某部词典所有 `.mdd` 分卷的 (路径, size, mtime) 签名。
fn mdds_signature(mdx_path: &Path) -> Vec<(PathBuf, FileSig)> {
    let Some(stem) = mdx_path.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Some(dir) = mdx_path.parent() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let main = dir.join(format!("{stem}.mdd"));
    if let Ok(meta) = std::fs::metadata(&main) {
        if meta.is_file() {
            out.push((main, FileSig::of(&meta)));
        }
    }
    // 分卷：xx.1.mdd / xx.2.mdd …… 编号连续，遇到缺失即停（与 MddSet::discover 一致）。
    for n in 1..=64u64 {
        let p = dir.join(format!("{stem}.{n}.mdd"));
        match std::fs::metadata(&p) {
            Ok(meta) if meta.is_file() => out.push((p, FileSig::of(&meta))),
            _ => break,
        }
    }
    out
}

/// 取得（必要时重建）某部词典的 `.mdd` 资源集。
///
/// 文件签名变化（mdd 被更新/增删）时旧缓存失效重建。全局 `mdds` 锁只用于
/// 取/换条目；真正的资源解压发生在单词典的 `Arc<Mutex<MddSet>>` 里。
pub(super) fn get_mdds(state: &AppState, mdx_path: &Path) -> Option<Arc<Mutex<MddSet>>> {
    let sig = mdds_signature(mdx_path);
    if sig.is_empty() {
        // 没有资源包：同时让该路径的旧缓存失效。
        if let Ok(mut m) = state.lock_mdds() {
            m.remove(mdx_path);
        }
        return None;
    }
    {
        let map = state.lock_mdds().ok()?;
        if let Some(entry) = map.get(mdx_path) {
            if entry.signature == sig {
                return Some(entry.set.clone());
            }
        }
    }
    // 路径探测在锁外完成；重复插入时以先插入者为准（有同签名就复用）。
    let set = Arc::new(Mutex::new(MddSet::discover(mdx_path)));
    let mut map = state.lock_mdds().ok()?;
    if let Some(entry) = map.get(mdx_path) {
        if entry.signature == sig {
            return Some(entry.set.clone());
        }
    }
    map.insert(
        mdx_path.to_path_buf(),
        MddsCacheEntry {
            signature: sig,
            set: set.clone(),
        },
    );
    Some(set)
}
