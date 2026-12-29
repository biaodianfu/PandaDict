//! 应用配置的持久化。
//!
//! 把「词典根目录列表」「每部词典的开关」「拖拽顺序」写入 JSON 配置文件，
//! 下次启动时恢复——否则这些用户偏好只存在于内存，重启即丢失。
//!
//! 配置路径：Tauri 的 `app_config_dir()`（Windows 上为
//! `%APPDATA%\<identifier>\config.json`）。
//!
//! ## 写入策略
//!
//! 写入是**原子**的：先写到同目录下唯一命名的临时文件，`sync_all` 之后再
//! `rename` 覆盖目标文件。这样即使在写入途中进程崩溃/断电，旧配置仍然完整，
//! 不会出现半截 JSON。
//!
//! ## 损坏配置
//!
//! 文件存在但不是合法 JSON 时，**不会**直接覆盖：先把原文件重命名为
//! `config.json.corrupt-<时间戳>` 备份，再使用默认值继续启动。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 持久化的用户偏好。
///
/// `#[serde(default)]` 让旧版本/手工编辑后缺字段的配置文件仍可加载
/// （缺失字段取空值），不会因为新增字段而把整份配置判成损坏。
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// 词典根目录（绝对路径列表）。
    pub roots: Vec<String>,
    /// 词典路径 -> 是否启用。
    pub enabled: HashMap<String, bool>,
    /// 词典展示顺序（路径列表）。
    pub order: Vec<String>,
}

/// 临时文件名的进程内自增序号（配合 pid + 纳秒时间戳保证唯一）。
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

impl AppConfig {
    /// 从 JSON 文件加载。
    ///
    /// * 文件不存在 → 默认值（首次启动）。
    /// * JSON 解析失败 → 先把原文件改名备份为 `config.json.corrupt-<时间戳>`，
    ///   再返回默认值。备份失败时只记录日志，不覆盖原文件。
    /// * 其它读错误（权限等）→ 默认值，不碰原文件。
    #[must_use]
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Self>(&text) {
                Ok(cfg) => cfg,
                Err(err) => {
                    match backup_corrupt(path) {
                        Ok(backup) => eprintln!(
                            "配置文件损坏（{err}），已备份到 {} 并使用默认值",
                            backup.display()
                        ),
                        Err(be) => {
                            eprintln!("配置文件损坏（{err}），备份失败（{be}）；原文件保持不变")
                        }
                    }
                    Self::default()
                }
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                eprintln!("读取配置失败（{}）：{err}", path.display());
                Self::default()
            }
        }
    }

    /// 原子写回 JSON 文件（自动创建父目录）。
    ///
    /// # 错误
    ///
    /// 目录创建、写入、`sync_all` 或 `rename` 任一步失败都会返回错误；
    /// 失败时会清理临时文件，目标文件保持原样。
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_atomic(path, json.as_bytes())
    }
}

/// 把文件内容以「唯一临时文件 + fsync + rename」的方式原子写入 `path`。
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "配置文件名不合法"))?;

    // 同目录唯一临时文件：create_new 防碰撞，绝不与别的写入者共用同一个 tmp。
    let mut attempt = 0u32;
    let (tmp_path, mut file) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let tmp = dir.join(format!(
            ".{file_name}.tmp-{}-{nonce:x}-{seq}",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 16 => {
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    };

    let write_result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    // Unix 上顺带 fsync 目录项，降低 rename 丢失的概率；Windows 不支持，忽略。
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// 把损坏的配置文件改名备份为 `config.json.corrupt-<时间戳>[-n]`。
fn backup_corrupt(path: &Path) -> io::Result<PathBuf> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for attempt in 0..1000u32 {
        let suffix = if attempt == 0 {
            format!("{stamp}")
        } else {
            format!("{stamp}-{attempt}")
        };
        let cand = dir.join(format!("{file_name}.corrupt-{suffix}"));
        if cand.exists() {
            continue;
        }
        std::fs::rename(path, &cand)?;
        return Ok(cand);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "无法生成唯一的配置备份文件名",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("pandadict_cfg_{tag}_{}_{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_then_load_roundtrips() {
        let dir = tmp_dir("roundtrip");
        let path = dir.join("nested").join("config.json");
        let cfg = AppConfig {
            roots: vec![r"E:\词典分级".into()],
            enabled: HashMap::from([(r"E:\词典分级\a.mdx".into(), false)]),
            order: vec![r"E:\词典分级\a.mdx".into()],
        };
        cfg.save(&path).unwrap();
        assert_eq!(AppConfig::load(&path), cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_defaults_missing_fields() {
        let dir = tmp_dir("defaults");
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"roots": ["/some/dir"]}"#).unwrap();
        let cfg = AppConfig::load(&path);
        assert_eq!(cfg.roots, vec!["/some/dir".to_owned()]);
        assert!(cfg.enabled.is_empty());
        assert!(cfg.order.is_empty());
        // 空对象也能加载
        std::fs::write(&path, "{}").unwrap();
        assert_eq!(AppConfig::load(&path), AppConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_file_returns_default() {
        let dir = tmp_dir("missing");
        let cfg = AppConfig::load(&dir.join("does-not-exist.json"));
        assert_eq!(cfg, AppConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_is_backed_up_not_overwritten() {
        let dir = tmp_dir("corrupt");
        let path = dir.join("config.json");
        let garbage = r#"{"roots": ["x"], "enabled": {"a": tru"#;
        std::fs::write(&path, garbage).unwrap();

        let cfg = AppConfig::load(&path);
        assert_eq!(cfg, AppConfig::default(), "损坏配置应回退默认值");
        assert!(!path.exists(), "损坏文件应被移走备份");

        let backups: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("config.json.corrupt-"))
            })
            .collect();
        assert_eq!(backups.len(), 1, "应恰好生成一个备份：{backups:?}");
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), garbage);

        // 之后正常保存不会动到备份文件。
        let fresh = AppConfig {
            roots: vec!["/r".into()],
            ..Default::default()
        };
        fresh.save(&path).unwrap();
        assert_eq!(AppConfig::load(&path), fresh);
        assert_eq!(std::fs::read_to_string(&backups[0]).unwrap(), garbage);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temp_files() {
        let dir = tmp_dir("atomic");
        let path = dir.join("config.json");
        let first = AppConfig {
            roots: vec!["/one".into()],
            ..Default::default()
        };
        first.save(&path).unwrap();
        let second = AppConfig {
            roots: vec!["/two".into(), "/three".into()],
            ..Default::default()
        };
        second.save(&path).unwrap();
        assert_eq!(AppConfig::load(&path), second);
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["config.json".to_owned()],
            "不应残留临时文件：{names:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_unwritable_target_returns_error() {
        // 目标路径是一个目录：rename 必定失败，应返回错误而不是静默成功。
        let dir = tmp_dir("saveerr");
        let target = dir.join("config.json");
        std::fs::create_dir_all(&target).unwrap();
        let err = AppConfig::default().save(&target).unwrap_err();
        assert!(err.kind() != io::ErrorKind::NotFound || err.raw_os_error().is_some());
        // 临时文件必须清理掉
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".config.json.tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "失败后应清理临时文件：{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
