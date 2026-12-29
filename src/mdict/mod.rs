//! MDict `.mdx` 词典文件解析器。
//!
//! MDX 是 MDict 的专有二进制格式。本模块按实测逆向出的布局实现解析，
//! 支持 **MDX 1.x 与 2.x**（长度字段分别为 4 / 8 字节）、未加密与
//! `Encrypted=2`（key 混淆），压缩类型支持 zlib 与 LZO1X。
//! 文本编码支持 UTF-8、UTF-16LE/BE、GB18030（含 GBK/GB2312 别名）、Big5、
//! Shift_JIS、EUC-JP、EUC-KR 与 Windows-1252。
//!
//! # 文件布局（已实测验证）
//!
//! ```text
//! ┌─ 头部 ─────────────────────────────────────────────┐
//! │ [4] header_len   [n] UTF-16LE XML   [4] adler32    │
//! ├─ key block info 段 ────────────────────────────────┤
//! │ [8] 块数 [8] 条目数 [8] info解压长 [8] info压缩长   │
//! │ [8] adler32                                        │
//! │ [12] 块头：[4]校验 [4]压缩类型 [4]解压后 adler32    │
//! │ [..] zlib 压缩的 info                              │
//! ├─ key blocks ───────────────────────────────────────┤
//! │ 每块直接是 zlib 流（无块头），解压后为：            │
//! │   [8] key_id（全局释义偏移） [n] key文本 [1] '\0'  │
//! ├─ record 段头 ──────────────────────────────────────┤
//! │ [8] 条目数 [8] info长度 [8] 数据总长                │
//! ├─ record block info ────────────────────────────────┤
//! │ 每项 16 字节：[8] comp_size [8] decomp_size         │
//! ├─ record blocks ────────────────────────────────────┤
//! │ [4] 压缩类型 [4] 解压后 adler32 [..] 压缩数据       │
//! └────────────────────────────────────────────────────┘
//! ```
//!
//! # 查询路径
//!
//! `key_id` 是**全局**的释义解压偏移（跨 record block 累积，实测单调
//! 递增且从不归零）。因此定位一条释义只需：
//!
//! 1. 从哈希索引取 `key_id`（O(1)；重复词头保留全部记录）
//! 2. 按累积 `decomp_size` 二分定位 record block（O(log n)）
//! 3. 解压该块并读取 `[key_id - 块起点, '\0')` 区间
//!
//! **全程不需要解压任何 record block 来建索引**，所以打开 9 万条目的
//! 词典只需解压约 680 KB 的 key block 区。
//!
//! 索引结构复用了本仓库自己的 [`Dict`]（O(1) 精确查询）与
//! [`OrderedDict`]（O(log n) 前缀联想），是泛型字典的一个真实应用。
//!
//! # 查词语义
//!
//! 原文精确匹配优先；未命中且头部未声明 `KeyCaseSensitive="Yes"` 时，再按
//! 「NFKD 去掉组合变音符号 → 小写 → 只保留字母数字」的折叠串匹配。
//! [`Mdx::lookup`] 返回首条记录，[`Mdx::lookup_all`] 返回该词头的全部不同记录。
//! 正文中的 `` `id` `` 样式占位符会在读取后按头部 `StyleSheet` 规则替换；
//! 以 `@@@LINK=` 开头的重定向正文不应用样式，以免破坏跳转目标。

mod block;
mod header;
pub mod index_cache;
pub mod mdd;
pub mod registry;
pub mod render;
mod ripemd;

pub use block::adler32;
pub use header::{Encryption, MdxError, MdxFormat, MdxHeader, StyleSheet, TextEncoding};
pub use mdd::{Mdd, MddSet};
pub use registry::{LookupAllResult, LookupFailure, LookupHit};
pub use ripemd::Ripemd128;

use crate::ordered::OrderedDict;
use crate::Dict;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// record block 解压缓存的容量（块数）。
///
/// 实测《牛津高阶 8》每个 record block 解压后约 64 KB，
/// 8 块约 512 KB，足以覆盖连续翻查同一字母区间的场景。
const CACHE_CAPACITY: usize = 8;

/// 单个数据块解压后的最大允许长度（512 MB）。
///
/// 实测各词典的 record block 解压后都在几十 KB 到几 MB 量级。
/// 设置上限是为了在文件损坏（或把 1.x 当成 2.0 解析）时，
/// 能在分配内存**之前**拒绝，而不是让进程因 OOM 被系统杀掉。
const MAX_DECOMPRESSED: u64 = 512 * 1024 * 1024;

/// 允许的最大数据块数量。正常词典最多几千个块。
const MAX_BLOCK_COUNT: u64 = 1 << 20;

/// 允许声明的最大词条数量。仅用于拒绝明显损坏/恶意的头部字段，
/// 真正的预分配容量还会被实际数据长度进一步限制。
const MAX_ENTRIES: u64 = 100_000_000;

/// record block 解压缓存允许保留的**总字节数**上限。
///
/// 块数量上限（[`CACHE_CAPACITY`]）之外的第二个护栏：单块 `decomp_size`
/// 最大可达 512 MB，若只按块数限制缓存，8 块最坏就是 4 GB。
/// 淘汰时至少保留刚插入的那一块（即使它单独就超过上限），
/// 所以缓存的实际上界是 `max(CACHE_MAX_BYTES, 最大单块)`。
const CACHE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// 用 `try_reserve_exact` 预留 `Vec` 容量，失败时返回可恢复的 [`MdxError::Allocation`]。
fn try_reserve_vec<T>(
    field: &'static str,
    vec: &mut Vec<T>,
    additional: usize,
) -> Result<(), MdxError> {
    vec.try_reserve_exact(additional)
        .map_err(|_| MdxError::Allocation {
            field,
            requested: additional,
        })
}

/// 用 `try_reserve_exact` 预留 `Dict` 容量。
///
/// `Dict::reserve` 会先做容量上限检查，失败时返回 [`crate::DictError`]；
/// 这里统一转换成 [`MdxError::Allocation`]。
fn try_reserve_dict<K, V>(
    field: &'static str,
    dict: &mut Dict<K, V>,
    additional: usize,
) -> Result<(), MdxError> {
    dict.reserve(additional).map_err(|_| MdxError::Allocation {
        field,
        requested: additional,
    })
}

/// 分配一个长度为 `len`、内容全 0 的字节向量；分配失败返回错误而非中止进程。
fn zeroed_vec(field: &'static str, len: usize) -> Result<Vec<u8>, MdxError> {
    let mut v = Vec::new();
    try_reserve_vec(field, &mut v, len)?;
    v.resize(len, 0);
    Ok(v)
}

/// LRU 缓存命中：把 `key` 移到队尾（最近使用）。
///
/// 旧实现只在插入新块时 `push_back`，命中并不会刷新顺序，因此缓存
/// 退化成了 FIFO，频繁访问的热块仍会被淘汰。
pub(crate) fn lru_touch(order: &mut VecDeque<u32>, key: u32) {
    if let Some(pos) = order.iter().position(|&k| k == key) {
        if pos + 1 != order.len() {
            order.remove(pos);
            order.push_back(key);
        }
    }
}

/// 向 LRU 缓存插入一块解压后的数据，并按块数与字节数双重上限淘汰队首。
///
/// 至少保留刚插入的 `key` 这一块，保证调用方随后仍能从缓存借到切片。
pub(crate) fn lru_insert(
    cache: &mut Dict<u32, Vec<u8>>,
    order: &mut VecDeque<u32>,
    cached_bytes: &mut usize,
    key: u32,
    data: Vec<u8>,
    max_bytes: usize,
) {
    *cached_bytes = cached_bytes.saturating_add(data.len());
    cache.insert(key, data);
    order.push_back(key);
    while (order.len() > CACHE_CAPACITY || *cached_bytes > max_bytes) && order.len() > 1 {
        let Some(old) = order.pop_front() else {
            break;
        };
        if let Some(old_data) = cache.remove(&old) {
            *cached_bytes = cached_bytes.saturating_sub(old_data.len());
        }
    }
}

/// 把 `u64` 长度字段转换为 `usize`。
///
/// 32 位平台上若长度超出可寻址范围则返回错误，避免静默截断后读到错误的偏移
/// ——这正是当初把 MDX 1.x 按 2.0 解析时进程崩溃的根因。
fn to_len(field: &'static str, value: u64) -> Result<usize, MdxError> {
    usize::try_from(value).map_err(|_| MdxError::BadSize {
        field,
        value,
        // usize -> u64 在 32/64 位平台上都是拓宽，不会截断。
        limit: usize::MAX as u64,
    })
}

/// 校验一个长度字段是否在合理范围内，并转换为 `usize`。
///
/// 必须在把该长度用于内存分配之前调用。
fn check_size(field: &'static str, value: u64, limit: u64) -> Result<usize, MdxError> {
    if value > limit {
        return Err(MdxError::BadSize {
            field,
            value,
            limit,
        });
    }
    to_len(field, value)
}

/// 一个 record block 的定位信息。
#[derive(Debug, Clone, Copy)]
struct RecordBlock {
    /// 该块在文件中的起始偏移。
    file_offset: u64,
    /// 压缩后长度（已通过 [`check_size`] 校验）。
    comp_size: usize,
    /// 解压后长度（已通过 [`check_size`] 校验）。
    decomp_size: usize,
    /// 该块解压后数据对应的**全局**释义偏移起点（前面所有块的解压长度之和）。
    global_start: u64,
}

/// 一个 key block 的定位信息（来自 key block info 段）。
#[derive(Debug, Clone, Copy)]
struct KeyBlockMeta {
    /// 该块内的词条数。
    count: u64,
    /// 压缩后长度。
    comp: usize,
    /// 解压后长度。
    decomp: usize,
}

/// 建好的词条索引。
struct WordIndex {
    /// 每个原始词头首次出现的偏移（精确查询用）。
    index: Dict<String, u64>,
    /// 同一原始词头在首次出现之后的**全部**记录偏移，按原始记录顺序保存。
    duplicates: Dict<String, Vec<u64>>,
    /// 去重后的有序索引，用于前缀联想（`range` 查询）。
    ordered: OrderedDict<String, u64>,
    /// 原始 key 记录总数（包含重复词头）。
    raw_len: usize,
}

/// key block info 段解析结果。
struct KeyIndex {
    /// 词典声明的词条总数（用于预分配容量，不保证精确）。
    num_entries: usize,
    /// 各 key block 的定位信息。
    blocks: Vec<KeyBlockMeta>,
    /// 段头声明的 key block 区段总长，用于校验遍历结果。
    total_key_block_size: u64,
}

/// 一个已打开的 MDX 词典。
///
/// 词条内容按需解压（懒加载 + LRU 缓存），因此打开大词典不会占用大量内存。
pub struct Mdx {
    path: PathBuf,
    file: File,
    header: MdxHeader,
    /// 精确查询：词条 -> 首次出现的全局释义偏移。均摊 O(1)。
    index: Dict<String, u64>,
    /// 同一词头后续记录的全局偏移（每条记录一个元素，保留重复的 key_id）。
    duplicates: Dict<String, Vec<u64>>,
    /// 有序索引：词条 -> 全局释义偏移。用于前缀联想（`range` 查询）。
    ordered: OrderedDict<String, u64>,
    /// 原始 key 记录总数（含重复词头）。
    raw_len: usize,
    /// 懒构建的折叠索引：折叠串 -> 第一个匹配的原始词头。
    ///
    /// 只在精确匹配失败后才构建，因此多数精确查询不会为它付出内存。
    folded: Option<Dict<String, String>>,
    /// record block 元数据，按 `global_start` 升序。
    record_blocks: Vec<RecordBlock>,
    /// 解压缓存：block 序号 -> 解压后数据。
    cache: Dict<u32, Vec<u8>>,
    /// LRU 淘汰顺序（队首最久未用）。
    cache_order: VecDeque<u32>,
    /// 当前缓存中所有解压块的总字节数。
    cache_bytes: usize,
}

impl Mdx {
    /// 打开并索引一个 `.mdx` 词典文件。
    ///
    /// 会立即构建完整的 key 索引（需要解压全部 key block，约几百 KB），
    /// 但不触碰任何 record block。
    ///
    /// # 错误
    ///
    /// * 词典为加密词典时返回 [`MdxError::NeedsPasscode`]；
    /// * 结构损坏或使用了未支持的压缩算法时返回相应错误。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MdxError> {
        Self::open_inner(path, None)
    }

    /// 用**预构建的索引**打开词典（跳过 key block 的解压与词条抽取）。
    ///
    /// `entries` 为 `(词条, 全局释义偏移)` 列表（通常来自
    /// [`Mdx::export_index`] 的磁盘缓存）。与 [`Mdx::open`] 相比只省去
    /// key block 阶段的耗时，语义完全一致：仍会校验头部、key block info、
    /// record 段，并按需要解压 record block。
    ///
    /// # 错误
    ///
    /// 与 [`Mdx::open`] 相同；另外会校验 `total_key_block_size` 的
    /// `checked_add` 与文件范围，并确认每个 `key_id` 都落在 record 数据范围内。
    /// 词条文本本身是否与文件一致无法廉价校验，调用方应保证缓存与文件匹配
    /// （本库的 `index cache` 以文件大小 + 纳秒修改时间 + 头/尾内容指纹校验）。
    pub fn open_from_index(
        path: impl AsRef<Path>,
        entries: Vec<(String, u64)>,
    ) -> Result<Self, MdxError> {
        Self::open_inner(path, Some(entries))
    }

    /// 导出全部 `(词条, 偏移)`，用于写入索引缓存。
    ///
    /// 按词条字典序输出；同一词头的多条记录按原始记录顺序**全部保留**
    /// （包括 key_id 相同的重复记录），因此
    /// [`Mdx::open_from_index`] 往返后 [`Mdx::len`] 与 [`Mdx::lookup_all`] 不变。
    #[must_use]
    pub fn export_index(&self) -> Vec<(String, u64)> {
        let mut out = Vec::with_capacity(self.raw_len);
        for (key, &first) in &self.ordered {
            out.push((key.clone(), first));
            if let Some(extras) = self.duplicates.get(key.as_str()) {
                for &key_id in extras {
                    out.push((key.clone(), key_id));
                }
            }
        }
        out
    }

    /// [`Mdx::open`] 与 [`Mdx::open_from_index`] 的公共实现。
    fn open_inner(
        path: impl AsRef<Path>,
        entries: Option<Vec<(String, u64)>>,
    ) -> Result<Self, MdxError> {
        let path = path.as_ref().to_path_buf();
        let mut file = File::open(&path).map_err(|source| MdxError::Io {
            path: path.clone(),
            source,
        })?;
        let file_len = file
            .metadata()
            .map_err(|source| MdxError::Io {
                path: path.clone(),
                source,
            })?
            .len();
        if file_len < 16 {
            return Err(MdxError::Format("文件过短，不是合法的 MDX"));
        }

        // ── 1. 头部 ──────────────────────────────────────────────
        let mut len_buf = [0u8; 4];
        read_at(&mut file, &path, 0, &mut len_buf)?;
        let header_len = u32::from_be_bytes(len_buf) as usize;
        let header_total = 8 + header_len;
        if header_total as u64 > file_len {
            return Err(MdxError::Format("头部长度超出文件范围"));
        }
        let mut head = vec![0u8; header_total];
        read_at(&mut file, &path, 0, &mut head)?;
        let mut cursor = 0usize;
        let header = header::parse_header(&head, &mut cursor, &path)?;

        if header.encrypted.needs_passcode() {
            return Err(MdxError::NeedsPasscode {
                title: header.title.clone(),
                register_by: header.register_by.clone(),
            });
        }
        // 格式主版本决定后续所有长度/偏移字段的字节宽度（1.x=4B，2.x=8B）。
        let fmt = MdxFormat::from_version(&header.version)?;
        let encoding = header.encoding;
        let mut pos = cursor as u64;

        // ── 2. key block info ────────────────────────────────────
        let key_index = read_key_block_info(
            &mut file,
            &path,
            &mut pos,
            file_len,
            encoding,
            header.encrypted,
            fmt,
        )?;

        // ── 3. key blocks：取出全部 (key, key_id) ─────────────────
        let from_cache = entries.is_some();
        let WordIndex {
            index,
            duplicates,
            ordered,
            raw_len,
        } = if let Some(entries) = entries {
            // 缓存命中：跳过 key block 数据区，直接用现成索引。
            // key block info 已把 `pos` 推进到 key blocks 起点，
            // 这里再整体跳过（其字节数 = total_key_block_size）。
            let next = pos
                .checked_add(key_index.total_key_block_size)
                .ok_or(MdxError::Format("跳过 key blocks 时文件偏移溢出"))?;
            if next > file_len {
                return Err(MdxError::Format(
                    "key blocks 区段长度超出文件范围（索引缓存与文件不匹配或头部损坏）",
                ));
            }
            pos = next;
            build_cached_index(entries)?
        } else {
            read_key_blocks(&mut file, &path, &mut pos, &key_index, encoding, fmt)?
        };

        // ── 4. record 段头 + record block info ────────────────────
        let record_blocks = read_record_blocks(&mut file, &path, &mut pos, file_len, fmt)?;

        // 缓存路径的额外范围校验：所有 key_id 必须落在 record 数据范围内，
        // 否则等到查询时才暴露，且可能把错误数据当成合法偏移。
        if from_cache {
            let total_decompressed =
                record_blocks
                    .last()
                    .map_or(Ok::<u64, MdxError>(0u64), |b| {
                        b.global_start
                            .checked_add(b.decomp_size as u64)
                            .ok_or(MdxError::Format("record 解压长度累计溢出"))
                    })?;
            let has_out_of_range = index
                .values()
                .chain(duplicates.values().flatten())
                .any(|&key_id| key_id >= total_decompressed);
            if has_out_of_range {
                return Err(MdxError::Format("索引缓存中的词条偏移超出 record 数据范围"));
            }
        }

        Ok(Self {
            path,
            file,
            header,
            index,
            duplicates,
            ordered,
            raw_len,
            folded: None,
            record_blocks,
            cache: Dict::new(),
            cache_order: VecDeque::new(),
            cache_bytes: 0,
        })
    }

    /// 词典名（来自头部的 `Title`）。
    #[must_use]
    pub fn title(&self) -> &str {
        &self.header.title
    }

    /// 已解析的头部元信息（版本、编码、`KeyCaseSensitive` 与 `StyleSheet` 等）。
    #[must_use]
    pub fn header(&self) -> &MdxHeader {
        &self.header
    }

    /// 文件路径。
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 原始词条记录总数（包含重复词头）。
    ///
    /// 旧版本返回去重后的词头数；现在保留每个 raw key 记录，因此同名但
    /// 偏移不同的多条释义都会计入。去重后的词头数请用 [`Mdx::unique_len`]。
    #[must_use]
    pub fn len(&self) -> usize {
        self.raw_len
    }

    /// 去重后的词头数量（不同 raw key 的个数）。
    #[must_use]
    pub fn unique_len(&self) -> usize {
        self.index.len()
    }

    /// 是否为空词典。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.raw_len == 0
    }

    /// 该词典是否包含某个**原文**词条（精确匹配，不做折叠）。
    #[must_use]
    pub fn contains(&self, word: &str) -> bool {
        self.index.contains_key(word)
    }

    /// 查询一个词条的释义（HTML 原文）。
    ///
    /// 精确原文匹配优先；未命中且词典未声明 `KeyCaseSensitive="Yes"` 时，
    /// 再按大小写/变音符号/标点空白折叠匹配。重复词头只返回首条记录，
    /// 全部记录请用 [`Mdx::lookup_all`]。读取到的正文会应用头部 `StyleSheet`
    /// 样式占位符（以 `@@@LINK=` 开头的重定向内容除外）。
    ///
    /// 返回 `Ok(None)` 表示词典中没有该词条；
    /// 只有数据结构损坏或 IO 失败时才返回 `Err`。
    pub fn lookup(&mut self, word: &str) -> Result<Option<String>, MdxError> {
        let key_id = if let Some(&key_id) = self.index.get(word) {
            key_id
        } else {
            let Some(folded_key) = self.resolve_folded(word) else {
                return Ok(None);
            };
            let Some(&key_id) = self.index.get(folded_key.as_str()) else {
                return Ok(None);
            };
            key_id
        };
        Ok(Some(self.read_record(key_id)?))
    }

    /// 查询一个词头的**全部**释义记录（按原始记录顺序）。
    ///
    /// 与 [`Mdx::lookup`] 使用相同的精确优先 + 折叠回退匹配；同一词头保存
    /// 的每条不同记录都会返回，其中 key_id 相同的重复记录只返回一次。
    /// 未命中返回空 `Vec`（不是错误）。
    pub fn lookup_all(&mut self, word: &str) -> Result<Vec<String>, MdxError> {
        let key = if self.index.contains_key(word) {
            word.to_owned()
        } else {
            let Some(folded_key) = self.resolve_folded(word) else {
                return Ok(Vec::new());
            };
            folded_key
        };
        let Some(&first) = self.index.get(key.as_str()) else {
            return Ok(Vec::new());
        };
        let mut key_ids = vec![first];
        if let Some(extras) = self.duplicates.get(key.as_str()) {
            for &key_id in extras {
                if !key_ids.contains(&key_id) {
                    key_ids.push(key_id);
                }
            }
        }
        let mut out = Vec::with_capacity(key_ids.len());
        for key_id in key_ids {
            out.push(self.read_record(key_id)?);
        }
        Ok(out)
    }

    /// 读取 `key_id` 处的释义，按需解压所在 record block 并应用样式。
    fn read_record(&mut self, key_id: u64) -> Result<String, MdxError> {
        let block_idx = self.locate_block(key_id)?;
        let global_start = self.record_blocks[block_idx].global_start;
        let offset = to_len("释义在 record block 内的偏移", key_id - global_start)?;
        // 先复制出编码方式，避免与下面的 `&mut self` 借用冲突
        let encoding = self.header.encoding;
        let data = self.block_data(block_idx)?;
        let (_, raw) = read_cstring(data, offset, encoding)?;
        Ok(self.apply_styles(raw))
    }

    /// 应用头部 `StyleSheet` 样式状态机；重定向正文保持原样。
    fn apply_styles(&self, raw: String) -> String {
        let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
        if trimmed.starts_with("@@@LINK=") || self.header.stylesheets.is_empty() {
            return raw;
        }
        apply_style_sheets(&raw, &self.header.stylesheets)
    }

    /// 精确匹配未命中时的折叠匹配：返回词典中实际存在的原始词头。
    ///
    /// `KeyCaseSensitive="Yes"` 时不启用折叠匹配。折叠索引懒构建，之后
    /// 每次查词只做一次归一化与哈希查找。
    fn resolve_folded(&mut self, word: &str) -> Option<String> {
        if self.header.key_case_sensitive {
            return None;
        }
        if self.folded.is_none() {
            let mut folded: Dict<String, String> = Dict::new();
            for (key, _) in &self.ordered {
                let normalized = fold_key(key);
                if normalized.is_empty() || folded.contains_key(normalized.as_str()) {
                    continue;
                }
                folded.insert(normalized, key.clone());
            }
            self.folded = Some(folded);
        }
        let normalized = fold_key(word);
        if normalized.is_empty() {
            return None;
        }
        self.folded
            .as_ref()
            .and_then(|folded| folded.get(normalized.as_str()))
            .cloned()
    }

    /// 前缀联想：返回以 `prefix` 开头的若干词条（按字典序）。
    ///
    /// 基于 [`OrderedDict`] 的区间查询实现，时间复杂度 O(log n + k)。
    /// 返回的是词典中展示用的原始词头；同一词头的重复记录只返回一次。
    #[must_use]
    pub fn suggest(&self, prefix: &str, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        // 有序索引上从 prefix 处开始扫描，一旦不再匹配前缀即停止。
        // 注意：OrderedDict 的 range 需要 String 类型的键，这里用 owned 上界。
        let upper = format!("{prefix}\u{10FFFF}");
        let mut out = Vec::with_capacity(limit.min(64));
        for (key, _) in self.ordered.range(prefix.to_string()..upper) {
            if out.len() >= limit {
                break;
            }
            out.push(key.clone());
        }
        out
    }

    /// 按累积解压长度二分定位 `key_id` 所在的 record block。
    fn locate_block(&self, key_id: u64) -> Result<usize, MdxError> {
        let idx = self
            .record_blocks
            .partition_point(|b| b.global_start <= key_id);
        if idx == 0 {
            return Err(MdxError::Format("释义偏移小于首个 record block 的起点"));
        }
        let idx = idx - 1;
        let b = &self.record_blocks[idx];
        if key_id - b.global_start >= b.decomp_size as u64 {
            return Err(MdxError::Format("释义偏移超出所在 record block 的范围"));
        }
        Ok(idx)
    }

    /// 取得某个 record block 的解压数据（带 LRU 缓存）。
    fn block_data(&mut self, idx: usize) -> Result<&[u8], MdxError> {
        let key = u32::try_from(idx)
            .map_err(|_| MdxError::Format("record block 序号超出 u32 范围，词典过大"))?;
        if self.cache.contains_key(&key) {
            // 命中也要刷新 LRU 顺序，否则退化为 FIFO。
            lru_touch(&mut self.cache_order, key);
        } else {
            let rb = self.record_blocks[idx];
            let mut comp = zeroed_vec("record block 压缩数据", rb.comp_size)?;
            read_at(&mut self.file, &self.path, rb.file_offset, &mut comp)?;
            if comp.len() < 8 {
                return Err(MdxError::Decompress {
                    block: idx,
                    reason: "record block 不足 8 字节，缺少块头".to_owned(),
                });
            }
            let ctype = comp[0];
            let adler = u32::from_be_bytes([comp[4], comp[5], comp[6], comp[7]]);
            let data = block::decompress(idx, ctype, &comp[8..], rb.decomp_size)?;
            block::verify(idx, &data, adler)?;
            lru_insert(
                &mut self.cache,
                &mut self.cache_order,
                &mut self.cache_bytes,
                key,
                data,
                CACHE_MAX_BYTES,
            );
        }
        self.cache
            .get(&key)
            .map(Vec::as_slice)
            .ok_or(MdxError::Format("record block 缓存写入后立即丢失"))
    }
}

/// 用 `open_from_index` 传入的 `(词条, 偏移)` 列表重建内存索引。
///
/// 列表里同一词头的多条记录会被完整保留（包括 key_id 相同的重复记录），
/// 从而让 `len`、`lookup_all` 与 `export_index` 在缓存往返后保持一致。
fn build_cached_index(entries: Vec<(String, u64)>) -> Result<WordIndex, MdxError> {
    let raw_len = entries.len();
    let mut index: Dict<String, u64> = Dict::new();
    let mut duplicates: Dict<String, Vec<u64>> = Dict::new();
    try_reserve_dict("缓存词条哈希索引", &mut index, entries.len())?;
    // 批量构建有序索引：逐条 `insert` 是 O(n²)，50 万词头要几分钟。
    let mut pairs: Vec<(String, u64)> = Vec::new();
    try_reserve_vec("缓存词条有序索引", &mut pairs, entries.len())?;
    for (k, v) in entries {
        if index.contains_key(k.as_str()) {
            if let Some(extras) = duplicates.get_mut(k.as_str()) {
                extras.push(v);
            } else {
                duplicates.insert(k, vec![v]);
            }
        } else {
            pairs.push((k.clone(), v));
            index.insert(k, v);
        }
    }
    Ok(WordIndex {
        index,
        duplicates,
        ordered: OrderedDict::from_vec(pairs),
        raw_len,
    })
}

/// 第 2 阶段：读取 key block info，解析出每个 key block 的定位信息。
///
/// ```text
/// [8] 块数 [8] 条目数 [8] info解压长 [8] info压缩长 [8] adler32
/// [12] 块头：[4]校验 [4]压缩类型 [4]解压后 adler32
/// [..] zlib 压缩的 info
/// ```
// 该函数是 V1/V2 双布局的逐字段解析（忠实于 goldendict-ng），
// 行数长但结构线性，拆分会损害可读性。
#[allow(clippy::too_many_lines)]
fn read_key_block_info(
    file: &mut File,
    path: &Path,
    pos: &mut u64,
    file_len: u64,
    encoding: TextEncoding,
    encrypted: Encryption,
    fmt: MdxFormat,
) -> Result<KeyIndex, MdxError> {
    let w = fmt.int_width();
    let num_key_blocks = read_int_at(file, path, pos, w)?;
    let num_entries = read_int_at(file, path, pos, w)?;
    // V2 的段头有「info 解压长」字段（info 本身经 zlib 压缩）；
    // V1 的 info **不压缩**，段头里没有独立的解压长字段，大小即实体。
    let (info_decomp, info_comp) = if fmt.info_compressed() {
        let d = read_int_at(file, path, pos, w)?;
        let c = read_int_at(file, path, pos, w)?;
        (d, c)
    } else {
        let s = read_int_at(file, path, pos, w)?;
        (s, s)
    };
    let total_key_block_size = read_int_at(file, path, pos, w)?;
    // 段头的完整性：长度字段错位（例如把 1.x 当 2.0 解析）会在这里就暴露
    if fmt.header_has_checksum() {
        // 校验和覆盖**校验和之前的 40 字节段头**（goldendict-ng / writemdict 规范）。
        // 此前误把 4 字节校验和本身也纳入 adler32 计算，真实 2.0 词典会必然校验失败。
        let header_len = fmt.info_header_len();
        let header_start = pos
            .checked_sub(header_len as u64)
            .ok_or(MdxError::Format("key block info 段头偏移溢出"))?;
        let mut header_bytes = [0u8; 40];
        let header_slice = &mut header_bytes[..header_len];
        read_at(file, path, header_start, header_slice)?;
        let header_sum = read_u32_at(file, path, pos)?;
        block::verify(0, header_slice, header_sum)?;
    }
    let info_pos = *pos;

    // 长度字段的合理性检查必须在分配之前完成。
    // V2：`info_comp` 是**含 8 字节块头**的总长度；V1：info 未压缩，无块头。
    let blob_len = check_size("key_block_info 长度", info_comp, file_len)?;
    let real_decomp = if fmt.info_compressed() {
        check_size("key_block_info 解压长度", info_decomp, MAX_DECOMPRESSED)?
    } else {
        blob_len
    };
    if num_key_blocks > MAX_BLOCK_COUNT {
        return Err(MdxError::BadSize {
            field: "key block 数量",
            value: num_key_blocks,
            limit: MAX_BLOCK_COUNT,
        });
    }
    if num_entries > MAX_ENTRIES {
        return Err(MdxError::BadSize {
            field: "词典条目数",
            value: num_entries,
            limit: MAX_ENTRIES,
        });
    }
    let block_count = to_len("key block 数量", num_key_blocks)?;
    let num_entries = to_len("词典条目数", num_entries)?;
    if fmt.info_compressed() && blob_len < 8 {
        return Err(MdxError::Format("key block info 长度不足 8 字节，缺少块头"));
    }

    let mut blob = zeroed_vec("key_block_info 数据", blob_len)?;
    read_at(file, path, info_pos, &mut blob)?;
    *pos = info_pos
        .checked_add(info_comp)
        .ok_or(MdxError::Format("key block info 结束偏移溢出"))?;

    let info: Vec<u8> = if fmt.info_compressed() {
        // V2：blob = [4]压缩类型 [4]解压后 adler32 [info_comp-8] 压缩载荷
        let compression = blob[0]; // 0=无 1=LZO 2=zlib
        let adler_field = [blob[4], blob[5], blob[6], blob[7]];
        let info_adler = u32::from_be_bytes(adler_field);
        let mut payload = blob.split_off(8);
        if encrypted.obfuscates_key_index() {
            block::decrypt_index(adler_field, &mut payload);
        }
        let info = block::decompress(0, compression, &payload, real_decomp)?;
        block::verify(0, &info, info_adler)?;
        info
    } else {
        // V1：info 明文（不受 Encrypted 影响，goldendict-ng 亦不解密不解压）
        blob
    };

    // 解析 info：每条 = 条目数 + 首key + 尾key + 压缩长 + 解压长。
    // V1：数/长均 4 字节，词头长度前缀 1 字节且**不含**结尾空字符；
    // V2：均 8 字节，词头长度前缀 2 字节且含结尾空字符。
    let mut blocks: Vec<KeyBlockMeta> = Vec::new();
    try_reserve_vec("key block 元数据表", &mut blocks, block_count)?;
    let mut i = 0usize;
    let prefix_w = if fmt.info_compressed() { 2 } else { 1 };
    for _ in 0..num_key_blocks {
        let count = header::read_uint(&info, &mut i, w)?;
        let first_len = to_len(
            "key block 首 key 长度",
            header::read_uint(&info, &mut i, prefix_w)?,
        )?;
        i += key_bytes(first_len, encoding)
            + if fmt.info_compressed() {
                null_bytes(encoding)
            } else {
                0
            };
        let last_len = to_len(
            "key block 尾 key 长度",
            header::read_uint(&info, &mut i, prefix_w)?,
        )?;
        i += key_bytes(last_len, encoding)
            + if fmt.info_compressed() {
                null_bytes(encoding)
            } else {
                0
            };
        let comp = check_size(
            "key block 压缩长度",
            header::read_uint(&info, &mut i, w)?,
            file_len,
        )?;
        let decomp = check_size(
            "key block 解压长度",
            header::read_uint(&info, &mut i, w)?,
            MAX_DECOMPRESSED,
        )?;
        blocks.push(KeyBlockMeta {
            count,
            comp,
            decomp,
        });
    }

    Ok(KeyIndex {
        num_entries,
        blocks,
        total_key_block_size,
    })
}

/// 第 3 阶段：遍历所有 key block，构建词条索引（保留全部重复记录）。
///
/// 每个 key block 自带 8 字节块头（`[4] 压缩类型 [4] 解压后 adler32`），
/// `comp` 长度**包含**这 8 字节。解压后是连续的 `key_id(8) + 词头 + 终止符` 序列。
///
/// 注意：key block **不加密**——`Encrypted=2` 只混淆 key block info。
/// 这一点由 goldendict-ng 确认（`readNextHeadWordIndex` 中没有解密调用），
/// 并在实测 6 部加密词典上验证通过（块头与 adler32 全部匹配）。
fn read_key_blocks(
    file: &mut File,
    path: &Path,
    pos: &mut u64,
    key_index: &KeyIndex,
    encoding: TextEncoding,
    fmt: MdxFormat,
) -> Result<WordIndex, MdxError> {
    let start = *pos;
    let key_id_w = fmt.int_width();
    // 预分配容量绝不能直接信任头部声明的 num_entries：损坏/恶意字段可能
    // 声明上亿条目，直接 `with_capacity` 会在还没读到任何数据前就 OOM。
    // 这里用「解压后 key 数据总字节数 ÷ 每条最小字节数」给出可达到的上界。
    let mut key_data_bytes = 0u64;
    for b in &key_index.blocks {
        key_data_bytes = key_data_bytes
            .checked_add(b.decomp as u64)
            .ok_or(MdxError::Format("key block 解压长度累计溢出"))?;
    }
    let min_entry_bytes = (key_id_w + null_bytes(encoding)) as u64;
    let max_entries_by_data =
        usize::try_from(key_data_bytes / min_entry_bytes).unwrap_or(usize::MAX);
    let prealloc = key_index.num_entries.min(max_entries_by_data);
    let mut index: Dict<String, u64> = Dict::new();
    try_reserve_dict("词条哈希索引", &mut index, prealloc)?;
    let mut duplicates: Dict<String, Vec<u64>> = Dict::new();
    // 先收集后批量排序：逐条 `OrderedDict::insert` 是 O(n²)，
    // 大词典（几十万词头）会退化到分钟级。
    let mut pairs: Vec<(String, u64)> = Vec::new();
    try_reserve_vec("词条有序索引", &mut pairs, prealloc)?;
    let mut raw_len = 0usize;
    for (idx, b) in key_index.blocks.iter().enumerate() {
        if b.comp < 8 {
            return Err(MdxError::Decompress {
                block: idx,
                reason: "key block 不足 8 字节，缺少块头".to_owned(),
            });
        }
        let mut blob = zeroed_vec("key block 压缩数据", b.comp)?;
        read_at(file, path, *pos, &mut blob)?;
        *pos = pos
            .checked_add(b.comp as u64)
            .ok_or(MdxError::Format("key block 文件偏移溢出"))?;

        let ctype = blob[0];
        let expected = u32::from_be_bytes([blob[4], blob[5], blob[6], blob[7]]);
        let data = block::decompress(idx, ctype, &blob[8..], b.decomp)?;
        block::verify(idx, &data, expected)?;

        let mut p = 0usize;
        for _ in 0..b.count {
            let key_id = header::read_uint(&data, &mut p, key_id_w)?;
            let (next, key) = read_cstring(&data, p, encoding)?;
            p = next;
            raw_len = raw_len
                .checked_add(1)
                .ok_or(MdxError::Format("词条记录数累计溢出"))?;
            // 同一 raw key 可能有多个条目（多词性、同形异义等）：首次偏移放
            // 进精确索引，后续每条记录（含相同 key_id）都按原始顺序保存。
            if index.contains_key(key.as_str()) {
                if let Some(extras) = duplicates.get_mut(key.as_str()) {
                    extras.push(key_id);
                } else {
                    duplicates.insert(key, vec![key_id]);
                }
            } else {
                index.insert(key.clone(), key_id);
                pairs.push((key, key_id));
            }
        }
    }
    // 段头独立声明了 key block 区段的总长，用它交叉验证遍历结果：
    // 两者不等说明块表解析错位，继续往下读会得到错误的 record 段偏移。
    let consumed = *pos - start;
    if consumed != key_index.total_key_block_size {
        return Err(MdxError::BadSize {
            field: "key block 区段实际长度",
            value: consumed,
            limit: key_index.total_key_block_size,
        });
    }
    Ok(WordIndex {
        index,
        duplicates,
        ordered: OrderedDict::from_vec(pairs),
        raw_len,
    })
}

/// 第 4 阶段：读取 record 段头与 block info 表，算出每个 block 的全局偏移起点。
///
/// 段头是 **4 个 u64 = 32 字节**（此前误按 3 个 u64 = 24 字节读取，
/// 与 key block info 段的偏移误差恰好抵消，只在 `Encrypted=2` 词典上才暴露）：
///
/// ```text
/// [8] record block 数 [8] 条目数 [8] info 长度 [8] 数据总长
/// [info 长度] 每块 16 字节：(comp_size, decomp_size)
/// [数据总长] record blocks，每块 [4]压缩类型 [4]adler32 [..]载荷
/// ```
///
/// 只读取元数据，不解压任何 record block。
fn read_record_blocks(
    file: &mut File,
    path: &Path,
    pos: &mut u64,
    file_len: u64,
    fmt: MdxFormat,
) -> Result<Vec<RecordBlock>, MdxError> {
    let w = fmt.int_width();
    let entry_w = 2 * w; // 每条 record info：V1=8B（u32+u32），V2=16B（u64+u64）
    let num_record_blocks = read_int_at(file, path, pos, w)?;
    let _num_entries = read_int_at(file, path, pos, w)?;
    let r_info_size = read_int_at(file, path, pos, w)?;
    let _r_data_size = read_int_at(file, path, pos, w)?;
    let info_len = check_size("record block info 长度", r_info_size, file_len)?;

    let mut rinfo = zeroed_vec("record block info 表", info_len)?;
    read_at(file, path, *pos, &mut rinfo)?;
    *pos = pos
        .checked_add(r_info_size)
        .ok_or(MdxError::Format("record block info 结束偏移溢出"))?;

    // 条目数应等于表长/entry_w；不一致说明段头读取位置有误
    if info_len % entry_w != 0 {
        return Err(MdxError::Format(
            "record block info 长度不是单条记录宽度的整数倍",
        ));
    }
    let count = info_len / entry_w;
    if num_record_blocks > MAX_BLOCK_COUNT {
        return Err(MdxError::BadSize {
            field: "record block 数量",
            value: num_record_blocks,
            limit: MAX_BLOCK_COUNT,
        });
    }
    if count != to_len("record block 数量", num_record_blocks)? {
        return Err(MdxError::BadSize {
            field: "record block 数量",
            value: num_record_blocks,
            limit: count as u64,
        });
    }
    let mut record_blocks: Vec<RecordBlock> = Vec::new();
    try_reserve_vec("record block 元数据表", &mut record_blocks, count)?;
    let mut global_start = 0u64;
    let mut file_off = *pos;
    let mut p = 0usize;
    for _ in 0..count {
        let c = header::read_uint(&rinfo, &mut p, w)?;
        let d = header::read_uint(&rinfo, &mut p, w)?;
        let comp = check_size("record block 压缩长度", c, file_len)?;
        let decomp = check_size("record block 解压长度", d, MAX_DECOMPRESSED)?;
        record_blocks.push(RecordBlock {
            file_offset: file_off,
            comp_size: comp,
            decomp_size: decomp,
            global_start,
        });
        file_off = file_off
            .checked_add(c)
            .ok_or(MdxError::Format("record block 文件偏移累计溢出"))?;
        global_start = global_start
            .checked_add(d)
            .ok_or(MdxError::Format("record block 解压偏移累计溢出"))?;
    }
    if file_off > file_len {
        return Err(MdxError::Format(
            "record block 数据区超出文件范围（文件被截断或长度字段损坏）",
        ));
    }
    Ok(record_blocks)
}

impl std::fmt::Debug for Mdx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mdx")
            .field("title", &self.header.title)
            .field("entries", &self.raw_len)
            .field("unique_entries", &self.index.len())
            .field("record_blocks", &self.record_blocks.len())
            .field("cached_blocks", &self.cache.len())
            .finish_non_exhaustive()
    }
}

/// 把词头折叠成查词键：NFKD 去掉组合变音符号并小写，只保留字母与数字。
///
/// 标点、空白（包括多词短语中的空格）与符号都会被忽略，因此
/// `SAT`/`sat`、`Sévigné`/`sevigne`、`New York`/`new-york` 得到同一个键。
fn fold_key(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.nfkd() {
        if is_combining_mark(ch) {
            continue;
        }
        for lower in ch.to_lowercase() {
            if lower.is_alphanumeric() {
                out.push(lower);
            }
        }
    }
    out
}

/// 解析正文中从 `start` 开始的 `` `digits` `` 占位符，返回 (结束偏移, id)。
fn parse_style_marker(text: &str, start: usize) -> Option<(usize, u32)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'`') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start + 1 || bytes.get(i) != Some(&b'`') {
        return None;
    }
    let id = text[start + 1..i].parse::<u32>().ok()?;
    Some((i + 1, id))
}

/// 按 Goldendict-ng 的前后缀状态机替换正文里的样式占位符。
///
/// 状态机维护「当前尚未闭合的后缀」：遇到占位符时先输出上一个样式的后缀，
/// 再输出新样式的前缀；未知 id 只闭合上一个样式并丢弃占位符；正文结束
/// 时补齐最后一个后缀。没有任何占位符时原样返回。
fn apply_style_sheets(article: &str, sheets: &[StyleSheet]) -> String {
    if sheets.is_empty() || !article.as_bytes().contains(&b'`') {
        return article.to_owned();
    }
    let bytes = article.as_bytes();
    let mut out = String::with_capacity(article.len());
    let mut end_style = "";
    let mut pos = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            if let Some((end, id)) = parse_style_marker(article, i) {
                out.push_str(&article[pos..i]);
                pos = end;
                i = end;
                if let Some(sheet) = sheets.iter().find(|sheet| sheet.id == id) {
                    out.push_str(end_style);
                    out.push_str(&sheet.prefix);
                    end_style = &sheet.suffix;
                } else {
                    out.push_str(end_style);
                    end_style = "";
                }
                continue;
            }
        }
        i += 1;
    }
    if pos == 0 {
        return article.to_owned();
    }
    out.push_str(&article[pos..]);
    out.push_str(end_style);
    out
}

/// key 文本占用的字节数。
///
/// 长度前缀对 UTF-8 与各字节编码记录的是字节数；对 UTF-16LE/BE 记录的是
/// 16 位单元数，需乘以 [`TextEncoding::unit_width`]（= 2）。
const fn key_bytes(len_units: usize, encoding: TextEncoding) -> usize {
    len_units * encoding.unit_width()
}

/// key 末尾空终止符占用的字节数。
const fn null_bytes(encoding: TextEncoding) -> usize {
    encoding.terminator_width()
}

/// 从 `data[start..]` 读到空终止符，返回 (终止符之后的偏移, 解码后的字符串)。
fn read_cstring(
    data: &[u8],
    start: usize,
    encoding: TextEncoding,
) -> Result<(usize, String), MdxError> {
    if start >= data.len() {
        return Err(MdxError::Format("读取字符串时起始偏移越界"));
    }
    if encoding.unit_width() == 1 {
        // UTF-8 与 GB18030/Big5/Shift_JIS/EUC-JP/EUC-KR/Windows-1252 的
        // 多字节尾部都不会是 0x00，因此按字节找 NUL 终止符是安全的。
        let rel = data[start..]
            .iter()
            .position(|&b| b == 0)
            .ok_or(MdxError::Format("字符串缺少终止符"))?;
        let end = start + rel;
        Ok((end + 1, encoding.decode(&data[start..end])))
    } else {
        let mut end = start;
        loop {
            if end + 2 > data.len() {
                return Err(MdxError::Format("UTF-16 字符串缺少终止符"));
            }
            if data[end] == 0 && data[end + 1] == 0 {
                break;
            }
            end += 2;
        }
        Ok((end + 2, encoding.decode(&data[start..end])))
    }
}

fn read_int_at(file: &mut File, path: &Path, pos: &mut u64, width: usize) -> Result<u64, MdxError> {
    let mut buf = [0u8; 8];
    read_at(file, path, *pos, &mut buf[8 - width..])?;
    *pos += width as u64;
    Ok(u64::from_be_bytes(buf))
}

fn read_at(file: &mut File, path: &Path, offset: u64, buf: &mut [u8]) -> Result<(), MdxError> {
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(buf))
        .map_err(|source| MdxError::Io {
            path: path.to_path_buf(),
            source,
        })
}

fn read_u32_at(file: &mut File, path: &Path, pos: &mut u64) -> Result<u32, MdxError> {
    let mut buf = [0u8; 4];
    read_at(file, path, *pos, &mut buf)?;
    *pos += 4;
    Ok(u32::from_be_bytes(buf))
}

/// 真实词典测试的环境闸门。
///
/// 默认：找不到真实词典时打印明确的 `SKIP(real-dictionary)` 提示并返回 false
/// （CI 没有这些大文件；同等的解析逻辑由合成夹具测试覆盖）。
/// 设置环境变量 `PANDADICT_REAL_DICT_TESTS=1` 后，缺失真实词典会直接 panic，
/// 用于在装有词典的机器上强制跑完整回归。
#[cfg(test)]
pub(crate) fn real_dict_available(path: &str) -> bool {
    if Path::new(path).exists() {
        return true;
    }
    match std::env::var("PANDADICT_REAL_DICT_TESTS").ok().as_deref() {
        Some("1" | "required" | "strict") => {
            panic!("PANDADICT_REAL_DICT_TESTS 已设置，但真实词典不存在：{path}");
        }
        _ => eprintln!(
            "SKIP(real-dictionary)：找不到 {path}；合成夹具测试仍会运行。\
             设置 PANDADICT_REAL_DICT_TESTS=1 可强制要求真实词典测试执行。"
        ),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的词典路径。若文件不存在则跳过（CI 环境没有这些大文件）。
    const OXFORD8: &str = r"E:\词典分级\S\牛津高阶英汉双解词典(简体)第8版\牛津高阶8简体.mdx";

    #[test]
    fn header_parse_reads_attributes() {
        // 用一段真实头部片段验证属性提取（属性形式，非子元素）
        let xml = r#"<Dictionary GeneratedByEngineVersion="2.0" Encrypted="2"
            RegisterBy="EMail" Title="Test Dict" Encoding="UTF-16" Format="Html"/>"#;
        assert_eq!(header::xml_attr(xml, "Encrypted"), Some("2"));
        assert_eq!(header::xml_attr(xml, "Encoding"), Some("UTF-16"));
        assert_eq!(header::xml_attr(xml, "Title"), Some("Test Dict"));
        assert_eq!(header::xml_attr(xml, "NotExist"), None);
    }

    /// `Encrypted` 的两种语义必须严格区分：
    /// * `1` / `3` 加密 record block（释义正文），密钥来自注册码，**读不了**；
    /// * `2` 只混淆 key block info，密钥来自文件内公开字段，**可直接解密**。
    #[test]
    fn encryption_semantics() {
        // 需要注册码的：record block 被加密
        assert!(!Encryption::None.needs_passcode());
        assert!(Encryption::RecordBlock.needs_passcode());
        assert!(Encryption::All.needs_passcode());
        // **不需要**注册码的：只有 key block info 被混淆
        assert!(!Encryption::KeyBlock.needs_passcode());

        // 混淆判定则相反
        assert!(!Encryption::None.obfuscates_key_index());
        assert!(!Encryption::RecordBlock.obfuscates_key_index());
        assert!(Encryption::KeyBlock.obfuscates_key_index());
        assert!(Encryption::All.obfuscates_key_index());
    }

    #[test]
    fn key_and_null_widths() {
        assert_eq!(key_bytes(24, TextEncoding::Utf8), 24);
        assert_eq!(key_bytes(24, TextEncoding::Utf16Le), 48);
        assert_eq!(null_bytes(TextEncoding::Utf8), 1);
        assert_eq!(null_bytes(TextEncoding::Utf16Le), 2);
    }

    #[test]
    fn read_cstring_handles_utf8_and_utf16() {
        let utf8 = b"hello\0world\0";
        let (next, s) = read_cstring(utf8, 0, TextEncoding::Utf8).unwrap();
        assert_eq!(s, "hello");
        assert_eq!(next, 6);
        let (_, s2) = read_cstring(utf8, next, TextEncoding::Utf8).unwrap();
        assert_eq!(s2, "world");

        let utf16 = b"a\0b\0\0\0c\0\0\0";
        let (next, s) = read_cstring(utf16, 0, TextEncoding::Utf16Le).unwrap();
        assert_eq!(s, "ab");
        assert_eq!(next, 6);
        let (_, s2) = read_cstring(utf16, next, TextEncoding::Utf16Le).unwrap();
        assert_eq!(s2, "c");
    }

    #[test]
    fn read_cstring_rejects_missing_terminator() {
        assert!(read_cstring(b"no-terminator", 0, TextEncoding::Utf8).is_err());
        assert!(read_cstring(b"\x01\x02", 0, TextEncoding::Utf16Le).is_err());
    }

    #[test]
    fn read_cstring_decodes_gbk_and_utf16be() {
        // “中文”的 GBK/GB18030 字节。
        let gbk = [0xD6, 0xD0, 0xCE, 0xC4, 0, b'x'];
        let (next, s) = read_cstring(&gbk, 0, TextEncoding::Gb18030).unwrap();
        assert_eq!(s, "中文");
        assert_eq!(next, 5);

        let be: Vec<u8> = "café"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .chain([0, 0])
            .collect();
        let (next, s) = read_cstring(&be, 0, TextEncoding::Utf16Be).unwrap();
        assert_eq!(s, "café");
        assert_eq!(next, be.len());
    }

    #[test]
    fn key_folding_normalizes_case_diacritics_punctuation_and_space() {
        assert_eq!(fold_key("SAT"), "sat");
        assert_eq!(fold_key("sat"), "sat");
        assert_eq!(fold_key("Sévigné"), "sevigne");
        assert_eq!(fold_key("SEVIGNE"), "sevigne");
        assert_eq!(fold_key("New York"), "newyork");
        assert_eq!(fold_key("new-york"), "newyork");
        assert_eq!(fold_key(" new  york "), "newyork");
        assert_eq!(fold_key("café"), fold_key("cafe"));
        assert_eq!(fold_key("！！"), "");
    }

    #[test]
    fn style_sheet_state_machine_matches_goldendict_ng() {
        let sheets: Vec<StyleSheet> = vec![
            StyleSheet {
                id: 1,
                prefix: "<b>".to_owned(),
                suffix: "</b>".to_owned(),
            },
            StyleSheet {
                id: 2,
                prefix: "<i>".to_owned(),
                suffix: "</i>".to_owned(),
            },
        ];
        // 无占位符：原文不变（即使样式表非空）。
        assert_eq!(apply_style_sheets("plain text", &sheets), "plain text");
        // 同一段里连续切换样式：前一个后缀在新前缀之前补齐。
        assert_eq!(
            apply_style_sheets("a `1`bold `2`italic", &sheets),
            "a <b>bold </b><i>italic</i>"
        );
        // 未知 id：只闭合上一个样式并丢弃占位符。
        assert_eq!(
            apply_style_sheets("a `1`bold `9`plain", &sheets),
            "a <b>bold </b>plain"
        );
        // 没有样式表时原样保留正文，不误删形似占位符的字符。
        assert_eq!(apply_style_sheets("a `1`b", &[]), "a `1`b");
        // 反引号但不是数字占位符：原样保留。
        assert_eq!(
            apply_style_sheets("code `x` and `12x`", &sheets),
            "code `x` and `12x`"
        );
    }

    /// 端到端：打开真实词典并查询。默认缺文件时显式跳过（见 [`real_dict_available`]）。
    #[test]
    fn open_and_query_real_dictionary() {
        if !real_dict_available(OXFORD8) {
            return;
        }
        let mut mdx = Mdx::open(OXFORD8).expect("打开词典失败");
        assert_ne!(mdx.title(), "");
        assert!(mdx.len() > 50_000, "条目数应大于 5 万，实际 {}", mdx.len());

        // 精确命中
        let html = mdx.lookup("'em").expect("查询出错").expect("应命中 'em");
        assert!(html.contains("pronoun"), "释义应包含词性标记：{html:?}");

        // 未命中返回 None 而非 Err
        assert!(mdx.lookup("__definitely_not_a_word__").unwrap().is_none());

        // 前缀联想
        let sugg = mdx.suggest("zoo", 5);
        assert!(!sugg.is_empty(), "应能联想出 zoo 开头的词");
        assert!(sugg.iter().all(|s| s.starts_with("zoo")));
    }

    /// 端到端：`Encrypted=2` 的词典**无需注册码**即可读取。
    ///
    /// 这是本模块最重要的回归测试：key block info 的解密、key block 的
    /// 8 字节块头、record 段头的 4×u64 宽度，三者任一出错都会让这个测试失败。
    #[test]
    fn opens_encrypted_dictionary_without_passcode() {
        const COLLINS: &str =
            r"E:\词典分级\A\柯林斯英英双解切换版\CollinsCOBUILDOverhaul V 2-30.mdx";
        if !real_dict_available(COLLINS) {
            return;
        }
        let mut mdx = Mdx::open(COLLINS).expect("加密词典应能直接打开");
        assert_eq!(mdx.len(), 141_091, "柯林斯原始记录总数应与实测一致");
        assert_eq!(mdx.unique_len(), 131_859, "去重后的词头数应与实测一致");

        // 解密后的索引必须能查到真实词条，且释义非空
        let html = mdx
            .lookup("serendipity")
            .expect("查询出错")
            .expect("应命中 serendipity");
        assert!(
            html.to_ascii_lowercase().contains("serendipity"),
            "释义应包含词头：{html:?}"
        );
        assert!(mdx.lookup("__definitely_not_a_word__").unwrap().is_none());
    }

    /// 端到端：UTF-16 编码的加密词典（唯一一部，最容易在字符串解析上出错）。
    #[test]
    fn opens_utf16_encrypted_dictionary() {
        const AHD: &str = r"E:\词典分级\B\American Heritage Dictionary of  the English Language 4th\美国传统英英 American Heritage Dictionary 4th.mdx";
        if !real_dict_available(AHD) {
            return;
        }
        let mut mdx = Mdx::open(AHD).expect("UTF-16 加密词典应能打开");
        assert_eq!(mdx.len(), 230_952, "AHD 原始记录总数应与实测一致");
        assert_eq!(mdx.unique_len(), 230_922, "AHD 去重词头数应与实测一致");

        // 词头带 MDict 内部标记（该词典 StripKey=Yes）
        let html = mdx
            .lookup("apple")
            .expect("查询出错")
            .expect("应命中 apple");
        assert!(!html.trim().is_empty(), "释义不应为空");
    }

    // ── MDX 1.x 合成夹具：手搓一个最小的 V1 文件 ──────────────────
    //
    // 布局按 goldendict-ng mdictparser.cc 与 eatgrass/mdict-parser 交叉验证：
    // * 段头 4×u32（块数/条目数/info 大小/key block 总长），无校验和；
    // * info 明文：每条 = 条目数(u32) + 首词(1字节长度) + 尾词(1字节长度)
    //   + 压缩长(u32) + 解压长(u32)（词头无结尾空字符）；
    // * key block：同 2.0 的 8 字节块头（首字节为压缩类型，实测为小端 0x02）；
    //   块内 key_id 为 **u32**；
    // * record 段头 4×u32，record info 每条 8 字节（u32+u32）。
    #[allow(clippy::cast_possible_truncation)] // 夹具按字段宽度写 u32，值恒小
    fn build_v1_fixture() -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        let enc_zlib = |raw: &[u8]| -> Vec<u8> {
            let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
            e.write_all(raw).unwrap();
            e.finish().unwrap()
        };

        // 1) 头部
        let xml = r#"<Dictionary GeneratedByEngineVersion="1.2" Encrypted="No" Encoding="UTF-8" Title="V1 Test Dict"/>"#;
        let xml_u16: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut data = Vec::new();
        data.extend_from_slice(&(xml_u16.len() as u32).to_be_bytes());
        data.extend_from_slice(&xml_u16);
        data.extend_from_slice(&crate::mdict::block::adler32(&xml_u16).to_le_bytes());

        // 2) key block 数据（解压后）：key_id(u32) + key + NUL
        let mut keys = Vec::new();
        keys.extend_from_slice(&0u32.to_be_bytes());
        keys.extend_from_slice(b"alpha\0");
        keys.extend_from_slice(&12u32.to_be_bytes());
        keys.extend_from_slice(b"beta\0");
        let keys_z = enc_zlib(&keys);
        let mut key_block = Vec::new();
        key_block.extend_from_slice(&[2, 0, 0, 0]); // ctype=2（小端），首字节即类型
        key_block.extend_from_slice(&crate::mdict::block::adler32(&keys).to_be_bytes());
        key_block.extend_from_slice(&keys_z);

        // 3) record block 数据（解压后）：两条释义
        let rec = b"hello alpha\0hello beta\0".to_vec(); // alpha@0, beta@12
        let rec_z = enc_zlib(&rec);
        let mut rec_block = Vec::new();
        rec_block.extend_from_slice(&[2, 0, 0, 0]);
        rec_block.extend_from_slice(&crate::mdict::block::adler32(&rec).to_be_bytes());
        rec_block.extend_from_slice(&rec_z);

        // 4) key block info：段头 + 明文 info
        let comp = key_block.len() as u32;
        let decomp = keys.len() as u32;
        let mut info = Vec::new();
        info.extend_from_slice(&2u32.to_be_bytes()); // 块内词条数
        info.push(5);
        info.extend_from_slice(b"alpha"); // 首词
        info.push(4);
        info.extend_from_slice(b"beta"); // 尾词
        info.extend_from_slice(&comp.to_be_bytes());
        info.extend_from_slice(&decomp.to_be_bytes());
        data.extend_from_slice(&1u32.to_be_bytes()); // block 数
        data.extend_from_slice(&2u32.to_be_bytes()); // 条目数
        data.extend_from_slice(&(info.len() as u32).to_be_bytes());
        data.extend_from_slice(&comp.to_be_bytes()); // key block 总长
        data.extend_from_slice(&info);
        data.extend_from_slice(&key_block);

        // 5) record 段头 + record info + record block
        let rcomp = rec_block.len() as u32;
        let rdecomp = rec.len() as u32;
        data.extend_from_slice(&1u32.to_be_bytes()); // record block 数
        data.extend_from_slice(&2u32.to_be_bytes()); // 条目数
        data.extend_from_slice(&8u32.to_be_bytes()); // record info 长度（1×8B）
        data.extend_from_slice(&rcomp.to_be_bytes());
        data.extend_from_slice(&rcomp.to_be_bytes()); // record info：comp
        data.extend_from_slice(&rdecomp.to_be_bytes()); // record info：decomp
        data.extend_from_slice(&rec_block);
        data
    }

    /// 合成 MDX 1.x 文件：能打开、词头数正确、查询与联想正常。
    #[test]
    fn opens_synthetic_v1_dictionary() {
        let bytes = build_v1_fixture();
        let path = std::env::temp_dir().join("pandadict_v1_fixture.mdx");
        std::fs::write(&path, &bytes).expect("写夹具失败");

        let mut mdx = Mdx::open(&path).expect("V1 词典应能打开");
        assert_eq!(mdx.title(), "V1 Test Dict");
        assert_eq!(mdx.len(), 2, "词头数应为 2");

        assert_eq!(
            mdx.lookup("alpha").expect("查询出错").as_deref(),
            Some("hello alpha")
        );
        assert_eq!(
            mdx.lookup("beta").expect("查询出错").as_deref(),
            Some("hello beta")
        );
        assert!(mdx.lookup("gamma").unwrap().is_none());
        assert_eq!(mdx.suggest("al", 8), vec!["alpha"]);

        let _ = std::fs::remove_file(&path);
    }

    /// 索引缓存一致性：`open_from_index`（缓存路径）与 `open`（全量）的
    /// 查询结果必须一致。用真实的 MDX 1.2 + LZO 词典验证。
    #[test]
    fn open_from_index_matches_open() {
        const YOUCI: &str = r"E:\词典分级\S\优词词根（18677）.mdx";
        if !real_dict_available(YOUCI) {
            return;
        }
        let mut cached = Mdx::open(YOUCI).expect("open 失败");
        let entries = cached.export_index();
        let mut warm = Mdx::open_from_index(YOUCI, entries).expect("open_from_index 失败");
        assert_eq!(warm.len(), cached.len(), "缓存路径词头数应与全量一致");
        for word in ["abacus", "zebra", "hello", "__nope__"] {
            assert_eq!(
                warm.lookup(word).expect("查询出错"),
                cached.lookup(word).expect("查询出错"),
                "词条 {word} 的释义应与全量打开一致"
            );
        }
        assert_eq!(warm.suggest("zo", 3), cached.suggest("zo", 3));
    }

    /// 合成 V1 夹具里 key block info 段的起始偏移（= 4 字节长度 + XML + 4 字节占位）。
    fn v1_info_offset(bytes: &[u8]) -> usize {
        let header_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        8 + header_len
    }

    fn overwrite_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    #[test]
    fn rejects_absurd_declared_entry_count_before_preallocation() {
        let mut bytes = build_v1_fixture();
        let info = v1_info_offset(&bytes);
        // 第 2 个 u32 = num_entries。改成 u32::MAX：旧代码会直接
        // `Dict::with_capacity(4294967295)` 在读到数据前就 OOM/崩溃。
        overwrite_u32(&mut bytes, info + 4, u32::MAX);
        let path = std::env::temp_dir().join("pandadict_v1_huge_entries.mdx");
        std::fs::write(&path, &bytes).unwrap();
        let err = Mdx::open(&path).expect_err("巨量条目声明应被拒绝");
        assert!(
            matches!(
                err,
                MdxError::BadSize {
                    field: "词典条目数",
                    ..
                }
            ),
            "应返回 BadSize，实际 {err:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_absurd_declared_key_block_count() {
        let mut bytes = build_v1_fixture();
        let info = v1_info_offset(&bytes);
        overwrite_u32(&mut bytes, info, u32::MAX);
        let path = std::env::temp_dir().join("pandadict_v1_huge_blocks.mdx");
        std::fs::write(&path, &bytes).unwrap();
        let err = Mdx::open(&path).expect_err("巨量块声明应被拒绝");
        assert!(
            matches!(
                err,
                MdxError::BadSize {
                    field: "key block 数量",
                    ..
                }
            ),
            "应返回 BadSize，实际 {err:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn open_from_index_checks_key_block_span_range() {
        let good = build_v1_fixture();
        let mdx = Mdx::open(write_temp("pandadict_v1_span_good.mdx", &good)).unwrap();
        let entries = mdx.export_index();
        let _ = std::fs::remove_file(std::env::temp_dir().join("pandadict_v1_span_good.mdx"));

        let mut bytes = build_v1_fixture();
        let info = v1_info_offset(&bytes);
        // 第 4 个 u32 = total_key_block_size（指向远超出文件末尾的位置）。
        overwrite_u32(&mut bytes, info + 12, 1_000_000_000);
        let path = std::env::temp_dir().join("pandadict_v1_span_bad.mdx");
        std::fs::write(&path, &bytes).unwrap();
        let err = Mdx::open_from_index(&path, entries).expect_err("越界段长应被拒绝");
        assert!(
            matches!(err, MdxError::Format(_)),
            "应返回 Format，实际 {err:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn open_from_index_rejects_entry_offsets_outside_record_data() {
        let bytes = build_v1_fixture();
        let path = std::env::temp_dir().join("pandadict_v1_bad_offsets.mdx");
        std::fs::write(&path, &bytes).unwrap();
        let mut entries = Mdx::open(&path).unwrap().export_index();
        // 把所有 key_id 推到 record 数据范围之外；旧代码打开成功、查询时才报错。
        for (_, offset) in &mut entries {
            *offset = 1_000_000;
        }
        let err = Mdx::open_from_index(&path, entries).expect_err("越界 key_id 应被拒绝");
        assert!(
            matches!(err, MdxError::Format(_)),
            "应返回 Format，实际 {err:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    fn write_temp(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn lru_touch_refreshes_recently_used_block() {
        let mut cache: Dict<u32, Vec<u8>> = Dict::new();
        let mut order = VecDeque::new();
        let mut bytes = 0usize;
        // 字节上限 20：每块 10 字节，只能放 2 块；块数上限（8）未触发。
        lru_insert(&mut cache, &mut order, &mut bytes, 0, vec![0; 10], 20);
        lru_insert(&mut cache, &mut order, &mut bytes, 1, vec![1; 10], 20);
        lru_touch(&mut order, 0);
        assert_eq!(order.iter().copied().collect::<Vec<_>>(), vec![1, 0]);
        lru_insert(&mut cache, &mut order, &mut bytes, 2, vec![2; 10], 20);
        // 命中刷新后，最久未用的是 1（原 FIFO 会错误淘汰 0）。
        assert!(cache.contains_key(&0), "刚命中过的块不应被淘汰");
        assert!(!cache.contains_key(&1), "最久未用的块应被淘汰");
        assert!(cache.contains_key(&2));
        assert!(bytes <= 20, "缓存字节数 {bytes} 超过上限");
        assert_eq!(order.iter().copied().collect::<Vec<_>>(), vec![0, 2]);
    }

    /// 真实 OALD10 / LDOCE5++ 回归：重复词头的全部记录必须保留且顺序正确。
    #[test]
    fn real_oald10_and_ldoce5_duplicate_records_are_preserved() {
        const OALD10: &str = r"E:\词典分级\A\2.英汉双 牛津高阶10 （精装完美版2）\牛津高阶英汉双解词典（第10版）V3.mdx";
        const LDOCE5_: &str = r"E:\词典分级\A\朗文当代5++\LDOCE5++ V 2-15.mdx";

        if real_dict_available(OALD10) {
            let mut mdx = Mdx::open(OALD10).expect("OALD10 应能打开");
            assert_eq!(mdx.len(), 283_816, "OALD10 原始记录数");
            assert_eq!(mdx.unique_len(), 279_100, "OALD10 去重词头数");
            let cir = mdx.lookup_all("cir.").expect("查询出错");
            assert_eq!(
                cir.iter().map(|h| h.trim()).collect::<Vec<_>>(),
                vec![
                    "@@@LINK=circle",
                    "@@@LINK=circuit",
                    "@@@LINK=circular",
                    "@@@LINK=circulation",
                    "@@@LINK=circumference",
                ],
                "OALD10 的 cir. 应保留 5 条不同重定向记录"
            );
            assert_eq!(
                mdx.lookup("cir.").unwrap().as_deref(),
                Some(cir[0].as_str())
            );
            let resume = mdx.lookup_all("resume").expect("查询出错");
            assert_eq!(resume.len(), 4, "OALD10 resume 应保留 4 条记录");
            assert!(resume[0].contains("resume_1"), "首条应是完整释义");
            for (html, target) in
                resume[1..]
                    .iter()
                    .zip(["@@@LINK=résumé", "@@@LINK=resumé", "@@@LINK=résume"])
            {
                assert_eq!(html.trim(), target, "重定向记录应按原始顺序保留");
            }
            // 缓存路径同样保留 283_816 条原始记录和重复样本。
            let exported = mdx.export_index();
            assert_eq!(exported.len(), 283_816);
            let mut warm =
                Mdx::open_from_index(OALD10, exported).expect("OALD10 open_from_index 应成功");
            assert_eq!(warm.len(), 283_816);
            assert_eq!(warm.unique_len(), 279_100);
            assert_eq!(warm.lookup_all("cir.").unwrap().len(), 5);
            assert_eq!(warm.lookup_all("resume").unwrap().len(), 4);
        }

        if real_dict_available(LDOCE5_) {
            let mut mdx = Mdx::open(LDOCE5_).expect("LDOCE5++ 应能打开");
            assert_eq!(mdx.len(), 283_110, "LDOCE5++ 原始记录数");
            assert_eq!(mdx.unique_len(), 245_864, "LDOCE5++ 去重词头数");
            let set = mdx.lookup_all("set").expect("查询出错");
            assert_eq!(set.len(), 2, "LDOCE5++ set 应保留 2 条记录");
            assert!(set[0].contains("set"), "首条应是完整释义");
            assert_eq!(set[1].trim(), "@@@LINK=sett");
            let square = mdx.lookup_all("Maths-topic square").expect("查询出错");
            assert_eq!(square.len(), 8, "话题词条应保留 8 条记录");
            for (i, html) in square.iter().enumerate() {
                let expected = if i % 2 == 0 {
                    "@@@LINK=Maths-topic"
                } else {
                    "@@@LINK=square"
                };
                assert_eq!(html.trim(), expected, "第 {i} 条记录顺序");
            }
            let cir = mdx.lookup_all("cir.").expect("查询出错");
            assert_eq!(cir.len(), 5);
            assert_eq!(cir[0].trim(), "@@@LINK=circle");
            assert_eq!(cir[4].trim(), "@@@LINK=circumference");
        }
    }

    /// 普通版 MW 的 `StyleSheet` 必须被解析，但正文没有占位符时不得被改动。
    #[test]
    fn real_merriam_webster_stylesheet_does_not_change_plain_articles() {
        const MW: &str = r"E:\词典分级\B\4.英英 韦氏大学词典 （普通版）\Merriam-Webster's Collegiate Dictionary 11th Edtion.mdx";
        if !real_dict_available(MW) {
            return;
        }
        let mut mdx = Mdx::open(MW).expect("MW 普通版应能打开");
        assert_eq!(
            mdx.header.stylesheets.len(),
            3,
            "MW 头部应解析出 3 条样式规则"
        );
        assert_eq!(
            mdx.header
                .stylesheets
                .iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(mdx.header.stylesheets[0].prefix, "<font size=5>");
        assert_eq!(mdx.header.stylesheets[0].suffix, "</font>");
        assert_eq!(mdx.header.stylesheets[1].prefix, "<br>");
        assert_eq!(mdx.header.stylesheets[1].suffix, "");
        assert!(
            mdx.header.stylesheets[2]
                .prefix
                .contains("Kingsoft Phonetic Plain"),
            "前缀的 &quot; 应已做 HTML 反转义"
        );
        let styled = mdx.lookup("the").unwrap().expect("MW 应收录 the");
        // 直接读取 raw 正文，确认普通版（无占位符）的内容与替换前逐字相同。
        let key_id = *mdx.index.get("the").expect("the 应有首次偏移");
        let block_idx = mdx.locate_block(key_id).unwrap();
        let offset = to_len(
            "测试用释义偏移",
            key_id - mdx.record_blocks[block_idx].global_start,
        )
        .unwrap();
        let encoding = mdx.header.encoding;
        let data = mdx.block_data(block_idx).unwrap();
        let (_, raw) = read_cstring(data, offset, encoding).unwrap();
        assert_eq!(styled, raw, "无占位符的普通版正文不得被 StyleSheet 改动");
        assert!(styled.to_ascii_lowercase().contains("the"));
    }

    #[test]
    fn lru_keeps_single_oversized_block_but_drops_older_ones() {
        let mut cache: Dict<u32, Vec<u8>> = Dict::new();
        let mut order = VecDeque::new();
        let mut bytes = 0usize;
        lru_insert(&mut cache, &mut order, &mut bytes, 0, vec![0; 10], 20);
        lru_insert(&mut cache, &mut order, &mut bytes, 1, vec![1; 100], 20);
        assert!(!cache.contains_key(&0), "超限时应先淘汰旧块");
        assert!(cache.contains_key(&1), "刚插入的大块必须保留供调用方借用");
        assert_eq!(bytes, 100);
        // 再插一块普通大小的块：旧的大块被淘汰，缓存回到上限内。
        lru_insert(&mut cache, &mut order, &mut bytes, 2, vec![2; 10], 20);
        assert!(!cache.contains_key(&1));
        assert!(cache.contains_key(&2));
        assert!(bytes <= 20);
    }
}
