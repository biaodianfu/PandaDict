//! 文件系统安全辅助。
//!
//! 词条 HTML / CSS 里引用的文件路径来自不可信的第三方词典：绝不能直接
//! `dir.join(href)` 去读。这里提供：
//!
//! * [`resolve_contained_file`]：把相对引用解析成 canonical 目录**内**的常规文件；
//!   拒绝绝对路径、UNC、盘符、`..`、`:`（NTFS 备用数据流）以及指向目录外的符号链接；
//! * [`read_regular_file_limited`]：只读常规文件并限制大小（防超大文件 OOM）；
//! * [`validate_root_dir`] / [`path_key`]：根目录的规范化与（Windows）大小写无关比较。

use std::borrow::Cow;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// 只读常规文件，最多 `limit` 字节。
///
/// 先检查元数据，再用 `take(limit + 1)` 限额读取并在超限时放弃——即使读的
/// 过程中文件被替换/增长，也不会把无界数据读入内存。
pub(crate) fn read_regular_file_limited(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return None;
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(limit).saturating_add(1));
    file.take(limit as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > limit {
        return None;
    }
    Some(buf)
}

/// 把 `rel` 解析成 `canon_dir` **内部**的常规文件（canonical 路径）。
///
/// `canon_dir` 必须是已经 `canonicalize()` 过的目录。任何越界/非法输入都返回
/// `None`，调用方直接丢弃该引用即可。
pub(crate) fn resolve_contained_file(canon_dir: &Path, rel: &str, limit: usize) -> Option<PathBuf> {
    if rel.is_empty() || rel.len() > 1024 || rel.contains('\0') || rel.contains(':') {
        return None;
    }
    // 统一分隔符：`a\b.css`（部分词典在 HTML 里用反斜杠）按子目录处理。
    let normalized = rel.replace('\\', "/");
    if normalized.starts_with('/') {
        // 绝对路径或 UNC（`//server/share`）。
        return None;
    }
    let rel_path = Path::new(&normalized);
    let mut saw_normal = false;
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) => saw_normal = true,
            // `.` / `..` / 根 / 盘符前缀一律拒绝。
            _ => return None,
        }
    }
    if !saw_normal {
        return None;
    }
    let joined = canon_dir.join(rel_path);
    let canon = std::fs::canonicalize(&joined).ok()?;
    if !canon.starts_with(canon_dir) {
        // 符号链接/junction 指向词典目录之外。
        return None;
    }
    let meta = std::fs::metadata(&canon).ok()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return None;
    }
    Some(canon)
}

/// 读取 `canon_dir` 内的文本文件（带大小上限）。
pub(crate) fn read_text_contained(canon_dir: &Path, rel: &str, limit: usize) -> Option<String> {
    let path = resolve_contained_file(canon_dir, rel, limit)?;
    let bytes = read_regular_file_limited(&path, limit)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 去掉 Windows canonicalize 产生的 `\\?\` / `\\?\UNC\` 前缀。
fn strip_verbatim(s: &str) -> Cow<'_, str> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        Cow::Owned(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        // `rest` 是 s 的子切片，属性仍指向原字符串。这里必须转成 Owned，
        // simplify_path 才会用去掉前缀后的路径重建 PathBuf。
        Cow::Owned(rest.to_owned())
    } else {
        Cow::Borrowed(s)
    }
}

/// 把 canonicalize 得到的路径还原成普通显示形式（去 `\\?\` 前缀）。
pub(crate) fn simplify_path(p: PathBuf) -> PathBuf {
    match p.to_str() {
        Some(s) => match strip_verbatim(s) {
            Cow::Borrowed(_) => p,
            Cow::Owned(o) => PathBuf::from(o),
        },
        None => p,
    }
}

/// 路径比较键：Windows 上做分隔符归一 + 小写（大小写无关去重），Unix 上保持原样。
pub(crate) fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = strip_verbatim(&s);
    if cfg!(windows) {
        let mut t = s.replace('/', "\\");
        // 保留 `C:\` 这类根前缀，只去掉多余的尾部反斜杠。
        while t.len() > 3 && t.ends_with('\\') {
            t.pop();
        }
        t.to_lowercase()
    } else {
        let mut t = s.into_owned();
        while t.len() > 1 && t.ends_with('/') {
            t.pop();
        }
        t
    }
}

/// 两个路径是否指向同一位置（Windows 大小写无关）。
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// `p` 是否等于 `root` 或位于 `root` 之下（按路径组件边界判断，`C:\a` 不会误匹配 `C:\ab`）。
pub(crate) fn is_under_root(p: &Path, root: &Path) -> bool {
    let pk = path_key(p);
    let rk = path_key(root);
    if pk == rk {
        return true;
    }
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let mut prefix = rk;
    if !prefix.ends_with(sep) {
        prefix.push(sep);
    }
    pk.starts_with(&prefix)
}

/// 校验并规范化一个用户输入的词典根目录。
///
/// * 必须是绝对路径；
/// * 必须存在且是目录；
/// * 返回 canonicalize 后（去掉 `\\?\` 前缀）的路径。
pub(crate) fn validate_root_dir(input: &str) -> Result<PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("目录不能为空".to_owned());
    }
    if trimmed.len() > 4096 || trimmed.contains('\0') {
        return Err("目录路径不合法".to_owned());
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() {
        return Err("请输入绝对路径".to_owned());
    }
    let canon = std::fs::canonicalize(p).map_err(|e| format!("目录不存在或无法访问：{e}"))?;
    let meta = std::fs::metadata(&canon).map_err(|e| format!("目录无法访问：{e}"))?;
    if !meta.is_dir() {
        return Err("该路径不是目录".to_owned());
    }
    Ok(simplify_path(canon))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pandadict_fs_{tag}_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    #[test]
    fn resolve_rejects_traversal_and_absolute_paths() {
        let dir = tmp_dir("traversal");
        let outside = dir.parent().unwrap().join(format!(
            "pandadict_outside_{}_{}.css",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&outside, "secret").unwrap();
        std::fs::write(dir.join("ok.css"), ".ok{}").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("in.css"), ".in{}").unwrap();

        assert!(resolve_contained_file(&dir, "ok.css", 1024).is_some());
        assert!(resolve_contained_file(&dir, "sub/in.css", 1024).is_some());
        assert!(resolve_contained_file(&dir, "sub\\in.css", 1024).is_some());

        let outside_name = outside.file_name().unwrap().to_string_lossy().into_owned();
        for bad in [
            "..".to_owned(),
            ".".to_owned(),
            format!("../{outside_name}"),
            format!("sub/../../{outside_name}"),
            "sub/../ok.css".to_owned(),
            "./ok.css".to_owned(),
            outside.display().to_string(),
            format!("/{outside_name}"),
            format!("//server/share/{outside_name}"),
            format!("\\\\server\\share\\{outside_name}"),
            "ok.css:stream".to_owned(),
            String::new(),
        ] {
            assert!(
                resolve_contained_file(&dir, &bad, 1024).is_none(),
                "应拒绝非法路径 {bad:?}"
            );
        }
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_rejects_directories_missing_files_and_large_files() {
        let dir = tmp_dir("invalid");
        std::fs::create_dir_all(dir.join("adir")).unwrap();
        std::fs::write(dir.join("big.css"), vec![b'x'; 64]).unwrap();
        assert!(resolve_contained_file(&dir, "adir", 1024).is_none());
        assert!(resolve_contained_file(&dir, "missing.css", 1024).is_none());
        assert!(resolve_contained_file(&dir, "big.css", 63).is_none());
        assert!(resolve_contained_file(&dir, "big.css", 64).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_symlink_escaping_directory() {
        use std::os::unix::fs::symlink;
        let dir = tmp_dir("symlink");
        let outside = std::env::temp_dir().join(format!(
            "pandadict_symlink_target_{}.css",
            std::process::id()
        ));
        std::fs::write(&outside, "secret").unwrap();
        symlink(&outside, dir.join("link.css")).unwrap();
        assert!(resolve_contained_file(&dir, "link.css", 1024).is_none());
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_limited_respects_cap() {
        let dir = tmp_dir("limit");
        let path = dir.join("a.bin");
        std::fs::write(&path, b"0123456789").unwrap();
        assert!(read_regular_file_limited(&path, 5).is_none());
        assert_eq!(read_regular_file_limited(&path, 10).unwrap(), b"0123456789");
        assert!(read_regular_file_limited(&dir, 10).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_root_dir_requires_existing_directory() {
        let dir = tmp_dir("root");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("f.txt");
        std::fs::write(&file, "x").unwrap();
        let ok = validate_root_dir(&format!("{}", dir.display())).unwrap();
        assert_eq!(
            ok,
            simplify_path(dir.clone()),
            "应返回去掉 verbatim 前缀的规范化路径"
        );
        // 带 `..` 的输入会被规范化（用 join 生成，避免 verbatim `\\?\` 前缀与 `/` 混用）
        let ok2 = validate_root_dir(&dir.join("sub").join("..").display().to_string()).unwrap();
        assert_eq!(ok2, simplify_path(dir.clone()));
        assert!(validate_root_dir(&format!("{}", file.display())).is_err());
        assert!(validate_root_dir(&format!("{}/missing", dir.display())).is_err());
        assert!(validate_root_dir("relative/path").is_err());
        assert!(validate_root_dir("   ").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_key_and_under_root() {
        let base = if cfg!(windows) {
            r"C:\Dicts\One"
        } else {
            "/Dicts/One"
        };
        let a = Path::new(base);
        let b = Path::new(base);
        let ab = PathBuf::from(format!("{base}Extra")).join("x.mdx");
        let inside = a.join("sub").join("x.mdx");
        assert!(same_path(a, b));
        assert!(is_under_root(&inside, a));
        assert!(!is_under_root(&ab, a), "前缀相同但不是子路径");
        if cfg!(windows) {
            assert!(same_path(a, Path::new(r"c:\dicts\one\")));
            assert!(is_under_root(Path::new(r"c:\DICTS\one\X.MDX"), a));
        }
    }

    #[test]
    fn simplify_path_strips_windows_verbatim_prefixes() {
        assert_eq!(
            simplify_path(PathBuf::from(r"\\?\E:\英语词典\01_英语词典")),
            PathBuf::from(r"E:\英语词典\01_英语词典")
        );
        assert_eq!(
            simplify_path(PathBuf::from(r"\\?\UNC\server\share\dicts")),
            PathBuf::from(r"\\server\share\dicts")
        );
        let normal = PathBuf::from(r"E:\英语词典");
        assert_eq!(simplify_path(normal.clone()), normal);
    }
}
