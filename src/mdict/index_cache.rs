//! 词条索引的磁盘缓存（仿 goldendict-ng 的 `.idx`）。
//!
//! 打开一部词典的最大开销是**解压全部 key block 并抽取词条**（大词典可达数秒）。
//! 这里把 `(词条, 全局偏移)` 全量列表缓存到磁盘，并记录词典文件的
//! **大小 + 修改时间（含纳秒）+ 头/尾内容指纹** 作为有效性凭据；下次扫描时
//! 缓存命中即可跳过该阶段，直接由 [`crate::mdict::Mdx::open_from_index`]
//! 构建内存索引（毫秒级）。
//!
//! 只比较「大小 + 秒级 mtime」不够：同一秒内重写、或保留 mtime 的复制/工具
//! 都会让旧缓存仍然“有效”。因此 v2 格式额外记录文件开头与结尾各最多
//! 64 字节，任何一个字段不同都视为失效并重建。
//!
//! ## 格式（全部小端）
//!
//! ```text
//! magic  "PDID"      4 字节
//! version  u8        1（当前为 3；旧版缓存视为未命中）
//! mdx_size u64       词库文件字节数
//! mtime_secs u64     mdx 修改时间（Unix 秒）
//! mtime_nanos u32    mdx 修改时间的亚秒纳秒部分
//! head_len u32       文件头采样长度（<= 64）
//! head      [head_len] 字节
//! tail_len u32       文件尾采样长度（<= 64）
//! tail      [tail_len] 字节
//! count    u32       词条数
//! 重复 count 次：
//!   key_len u32      UTF-8 词条字节数
//!   key     [key_len] 字节
//!   key_id  u64      全局释义偏移
//! ```
//!
//! 从 v3 起 `entries` 保留重复词头的每条原始记录（`count` 为原始记录数），
//! 不再按词头去重。v2 及更早的缓存只有一个词头一条记录，不能安全复用，
//! 因此加载时按版本号直接视为未命中并重建。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const MAGIC: &[u8; 4] = b"PDID";
const VERSION: u8 = 3;
/// 头/尾内容指纹的采样字节数。
const SAMPLE_BYTES: usize = 64;
/// 缓存中一条记录的最小字节数：`key_len u32` + 空 key + `key_id u64`。
const MIN_ENTRY_BYTES: usize = 4 + 8;

/// 同一进程内生成互不相同的临时文件名（跨进程由 pid 区分）。
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 缓存文件名：由绝对路径的 FNV-1a 64 位哈希命名（避免路径字符干扰文件名）。
fn cache_file_name(mdx_path: &Path) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for b in mdx_path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.idx")
}

/// 缓存文件的完整路径。
#[must_use]
pub fn cache_path(cache_dir: &Path, mdx_path: &Path) -> PathBuf {
    cache_dir.join(cache_file_name(mdx_path))
}

/// 生成一个唯一的临时缓存路径（不改动文件系统）。
///
/// 旧实现固定使用 `xxx.idx.tmp`：同一部词典的两个并发扫描会互相覆盖/抢先
/// rename，留下截断缓存或直接失败。现在用 `pid + 进程内原子序号` 保证唯一，
/// [ `save` ] 再以 `create_new(true)` 原子占位。
fn temp_cache_path(final_path: &Path) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let name = final_path
        .file_name()
        .map_or_else(|| "index".to_owned(), |n| n.to_string_lossy().into_owned());
    final_path.with_file_name(format!("{name}.{}.{seq}.tmp", std::process::id()))
}

/// 词典文件的内容指纹。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint {
    size: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    head: Vec<u8>,
    tail: Vec<u8>,
}

/// 计算词典文件的指纹。元数据不可得时返回 `None`。
fn fingerprint(mdx_path: &Path) -> Option<Fingerprint> {
    let mut file = File::open(mdx_path).ok()?;
    let md = file.metadata().ok()?;
    if !md.is_file() {
        return None;
    }
    let size = md.len();
    let (mtime_secs, mtime_nanos) = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    let sample_len = usize::try_from(size.min(SAMPLE_BYTES as u64)).ok()?;
    let mut read_sample = |start: u64| -> Option<Vec<u8>> {
        let mut buf = vec![0u8; sample_len];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let head = read_sample(0)?;
    let tail = read_sample(size.saturating_sub(SAMPLE_BYTES as u64))?;
    Some(Fingerprint {
        size,
        mtime_secs,
        mtime_nanos,
        head,
        tail,
    })
}

/// 读取缓存：命中返回 `Some(entries)`；损坏/失效/缺失返回 `None`（调用方重建）。
///
/// 恶意或损坏的缓存文件不能在读到数据前就触发巨量预分配：`count` 会先与
/// 剩余字节数（每条至少 `MIN_ENTRY_BYTES` 字节）核对，再以 `try_reserve_exact`
/// 分配；任何越界/溢出/非法 UTF-8 都返回 `None`。
#[must_use]
pub fn load(cache_dir: &Path, mdx_path: &Path) -> Option<Vec<(String, u64)>> {
    let fp = fingerprint(mdx_path)?;
    let path = cache_path(cache_dir, mdx_path);
    let data = fs::read(&path).ok()?;
    let mut p: usize = 0;
    if data.get(0..4)? != MAGIC {
        return None;
    }
    p += 4;
    if *data.get(p)? != VERSION {
        return None;
    }
    p += 1;

    let read_u32 = |p: &mut usize| -> Option<u32> {
        let v = u32::from_le_bytes(data.get(*p..*p + 4)?.try_into().ok()?);
        *p += 4;
        Some(v)
    };
    let read_u64 = |p: &mut usize| -> Option<u64> {
        let v = u64::from_le_bytes(data.get(*p..*p + 8)?.try_into().ok()?);
        *p += 8;
        Some(v)
    };
    if read_u64(&mut p)? != fp.size
        || read_u64(&mut p)? != fp.mtime_secs
        || read_u32(&mut p)? != fp.mtime_nanos
    {
        return None;
    }
    let head_len = read_u32(&mut p)? as usize;
    if read_bytes(&data, &mut p, head_len)? != fp.head.as_slice() {
        return None;
    }
    let tail_len = read_u32(&mut p)? as usize;
    if read_bytes(&data, &mut p, tail_len)? != fp.tail.as_slice() {
        return None;
    }

    let count = read_u32(&mut p)? as usize;
    // 先校验 count，再预分配：每条至少占 key_len(4) + key_id(8) 字节。
    let remaining = data.len().checked_sub(p)?;
    if count > remaining / MIN_ENTRY_BYTES {
        return None;
    }
    let mut out: Vec<(String, u64)> = Vec::new();
    if out.try_reserve_exact(count).is_err() {
        return None;
    }
    for _ in 0..count {
        let key_len = read_u32(&mut p)? as usize;
        let key_bytes = read_bytes(&data, &mut p, key_len)?;
        let key = std::str::from_utf8(key_bytes).ok()?.to_owned();
        let key_id = read_u64(&mut p)?;
        out.push((key, key_id));
    }
    if p != data.len() {
        return None;
    }
    Some(out)
}

/// 从 `data[*p..]` 读取 `len` 字节并推进游标；越界或偏移溢出返回 `None`。
fn read_bytes<'a>(data: &'a [u8], p: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = p.checked_add(len)?;
    let bytes = data.get(*p..end)?;
    *p = end;
    Some(bytes)
}

/// 写缓存（尽力而为：失败不视为致命）。
///
/// 写入流程：唯一临时文件（`create_new`）→ `write_all` → `flush` →
/// `sync_all`（保证数据落盘后再出现在缓存路径）→ 原子 rename。
/// 任一步失败都会尽力删除临时文件，不留下半截 `.idx`。
pub fn save(cache_dir: &Path, mdx_path: &Path, entries: &[(String, u64)]) -> io::Result<()> {
    let fp = fingerprint(mdx_path).ok_or_else(|| io::Error::other("无法读取词库元数据"))?;
    let count = u32::try_from(entries.len())
        .map_err(|_| io::Error::other("词条数超过 u32 上限，缓存格式不支持"))?;

    let mut buf: Vec<u8> = Vec::new();
    // 预分配只是加速；失败时按普通错误返回，不 panic。
    let estimate = entries
        .len()
        .saturating_mul(24)
        .saturating_add(128 + fp.head.len() + fp.tail.len());
    buf.try_reserve(estimate)
        .map_err(|_| io::Error::other("缓存内容过大，无法分配内存"))?;
    buf.extend_from_slice(MAGIC);
    buf.push(VERSION);
    buf.extend_from_slice(&fp.size.to_le_bytes());
    buf.extend_from_slice(&fp.mtime_secs.to_le_bytes());
    buf.extend_from_slice(&fp.mtime_nanos.to_le_bytes());
    let head_len =
        u32::try_from(fp.head.len()).map_err(|_| io::Error::other("指纹头长度超过 u32 上限"))?;
    buf.extend_from_slice(&head_len.to_le_bytes());
    buf.extend_from_slice(&fp.head);
    let tail_len =
        u32::try_from(fp.tail.len()).map_err(|_| io::Error::other("指纹尾长度超过 u32 上限"))?;
    buf.extend_from_slice(&tail_len.to_le_bytes());
    buf.extend_from_slice(&fp.tail);
    buf.extend_from_slice(&count.to_le_bytes());
    for (key, key_id) in entries {
        let kl = u32::try_from(key.len()).map_err(|_| io::Error::other("词条长度超过 u32 上限"))?;
        buf.try_reserve(key.len().saturating_add(12))
            .map_err(|_| io::Error::other("缓存内容过大，无法分配内存"))?;
        buf.extend_from_slice(&kl.to_le_bytes());
        buf.extend_from_slice(key.as_bytes());
        buf.extend_from_slice(&key_id.to_le_bytes());
    }

    fs::create_dir_all(cache_dir)?;
    let final_path = cache_path(cache_dir, mdx_path);

    // 原子写：先写唯一临时文件并 fsync，再 rename。固定 `.idx.tmp` 名字会
    // 让并发扫描互相覆盖，所以这里用 create_new + pid/序号循环占位。
    let mut tmp: Option<(PathBuf, File)> = None;
    for _ in 0..32 {
        let candidate = temp_cache_path(&final_path);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                tmp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    let Some((tmp_path, mut file)) = tmp else {
        return Err(io::Error::other("无法创建唯一的临时缓存文件"));
    };

    let write_result = (|| -> io::Result<()> {
        file.write_all(&buf)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(e) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    match fs::rename(&tmp_path, &final_path) {
        Ok(()) => {
            // Unix 上 rename 之后 sync 目录项，才算真正落盘；
            // Windows 没有等价的便携目录 fsync，sync_all 文件本身已足够。
            #[cfg(unix)]
            {
                if let Some(dir) = final_path.parent() {
                    if let Ok(dir_file) = File::open(dir) {
                        let _ = dir_file.sync_all();
                    }
                }
            }
            Ok(())
        }
        Err(e) => {
            // rename 失败时清掉临时文件，避免垃圾堆积
            let _ = fs::remove_file(&tmp_path);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static TEST_DIR_SEQ: AtomicU32 = AtomicU32::new(0);

    fn fresh_dir(tag: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pandadict_cache_test_{tag}_{}_{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tmp_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "tmp"))
            .collect()
    }

    #[test]
    fn round_trip_with_fingerprint_validation() {
        let dir = fresh_dir("roundtrip");
        let cache = dir.join("cache");
        let mdx = dir.join("test.mdx");
        fs::write(&mdx, b"0123456789").unwrap();
        let entries = vec![
            ("hello".to_owned(), 0u64),
            ("世界".to_owned(), 123u64),
            ("z".to_owned(), 456u64),
        ];
        save(&cache, &mdx, &entries).expect("写缓存失败");
        assert_eq!(load(&cache, &mdx), Some(entries));
        assert!(tmp_files(&cache).is_empty(), "成功写入后不应残留临时文件");

        // 大小不变、内容变化 → 头/尾内容指纹失效。
        fs::write(&mdx, b"012345678X").unwrap();
        assert_eq!(load(&cache, &mdx), None, "同大小内容变化后缓存应失效");

        // 写回原内容并重建缓存；追加字节（大小变化）同样失效。
        fs::write(&mdx, b"0123456789").unwrap();
        save(&cache, &mdx, &[("hello".to_owned(), 0)]).unwrap();
        assert!(load(&cache, &mdx).is_some());
        fs::write(&mdx, b"0123456789!").unwrap();
        assert_eq!(load(&cache, &mdx), None, "文件变化后缓存应失效");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_includes_nanos_and_head_tail_bytes() {
        let dir = fresh_dir("fingerprint");
        let mdx = dir.join("big.mdx");
        let original: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
        fs::write(&mdx, &original).unwrap();
        let fp = fingerprint(&mdx).unwrap();
        assert_eq!(fp.size, 4096);
        assert_eq!(fp.head.len(), 64);
        assert_eq!(fp.tail.len(), 64);
        assert_eq!(fp.head, original[..64]);
        assert_eq!(fp.tail, original[4032..]);
        // 纳秒字段被记录（不能只用秒级 mtime）。
        let _ = fp.mtime_nanos;

        // 只改文件头 1 字节、总大小不变 → 指纹必须不同。
        let mut changed = original.clone();
        changed[0] ^= 0xff;
        fs::write(&mdx, &changed).unwrap();
        let fp_head = fingerprint(&mdx).unwrap();
        assert_eq!(fp_head.size, fp.size);
        assert_ne!(fp_head.head, fp.head, "头内容参与指纹");
        assert_ne!(fp_head, fp, "头变化后整个指纹必须变化");

        // 只改文件尾 1 字节、总大小不变 → 指纹必须不同。
        let mut changed_tail = original.clone();
        let last = changed_tail.len() - 1;
        changed_tail[last] ^= 0xff;
        fs::write(&mdx, &changed_tail).unwrap();
        let fp_tail = fingerprint(&mdx).unwrap();
        assert_eq!(fp_tail.size, fp.size);
        assert_ne!(fp_tail.tail, fp.tail, "尾内容参与指纹");
        assert_ne!(fp_tail, fp, "尾变化后整个指纹必须变化");

        // 端到端：写缓存后改尾 1 字节，load 必须未命中。
        fs::write(&mdx, &original).unwrap();
        save(&dir, &mdx, &[("a".to_owned(), 1)]).unwrap();
        assert!(load(&dir, &mdx).is_some());
        fs::write(&mdx, &changed_tail).unwrap();
        assert_eq!(load(&dir, &mdx), None, "尾内容变化后缓存应失效");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_absurd_count_without_preallocation() {
        let dir = fresh_dir("hugecount");
        let mdx = dir.join("test.mdx");
        fs::write(&mdx, b"0123456789").unwrap();
        save(&dir, &mdx, &[("a".to_owned(), 0)]).unwrap();
        let path = cache_path(&dir, &mdx);
        let mut raw = fs::read(&path).unwrap();
        // 当前布局：5 + 8(size) + 8(mtime_secs) + 4(nanos) + 4(head_len)
        //          + head + 4(tail_len) + tail + 4(count)。
        let head_len = 10usize; // mdx 文件 10 字节，头/尾采样各 10 字节
        let count_offset = 5 + 8 + 8 + 4 + 4 + head_len + 4 + head_len;
        raw[count_offset..count_offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&path, &raw).unwrap();
        // 若先 with_capacity(u32::MAX) 会立刻 OOM；必须先按剩余字节校验 count。
        assert_eq!(load(&dir, &mdx), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_truncated_trailing_or_wrong_version_cache() {
        let dir = fresh_dir("truncated");
        let mdx = dir.join("test.mdx");
        fs::write(&mdx, b"0123456789").unwrap();
        save(&dir, &mdx, &[("a".to_owned(), 0), ("b".to_owned(), 8)]).unwrap();
        let path = cache_path(&dir, &mdx);
        let clean = fs::read(&path).unwrap();

        // 尾部追加垃圾字节 → 未命中（全部字节都必须被消费）。
        let mut trailing = clean.clone();
        trailing.push(0);
        fs::write(&path, &trailing).unwrap();
        assert_eq!(load(&dir, &mdx), None);

        // 截断（去掉最后一个字节）→ 未命中。
        fs::write(&path, &clean[..clean.len() - 1]).unwrap();
        assert_eq!(load(&dir, &mdx), None);

        // 旧版本号（v1 与保留首次偏移的 v2）→ 未命中。
        let mut old_version = clean.clone();
        old_version[4] = 1;
        fs::write(&path, &old_version).unwrap();
        assert_eq!(load(&dir, &mdx), None);
        old_version[4] = 2;
        fs::write(&path, &old_version).unwrap();
        assert_eq!(load(&dir, &mdx), None, "v2 缓存不得按 v3 布局误读");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temporary_cache_paths_are_unique_and_not_left_behind() {
        let dir = fresh_dir("tempnames");
        let final_path = dir.join("abc.idx");
        let mut seen = std::collections::HashSet::new();
        for _ in 0..100 {
            let p = temp_cache_path(&final_path);
            assert_eq!(p.parent(), final_path.parent());
            assert_ne!(p, final_path);
            assert!(p.to_string_lossy().ends_with(".tmp"));
            assert!(seen.insert(p), "临时文件名必须互不相同");
        }
        let mdx = dir.join("test.mdx");
        fs::write(&mdx, b"0123456789").unwrap();
        save(&dir, &mdx, &[("a".to_owned(), 0)]).unwrap();
        assert!(tmp_files(&dir).is_empty(), "save 后不应留下 .tmp 文件");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_a_miss() {
        let dir = std::env::temp_dir().join("pandadict_cache_miss");
        let mdx = dir.join("nope.mdx");
        assert_eq!(load(&dir, &mdx), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
