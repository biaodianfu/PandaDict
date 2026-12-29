//! MDict `.mdd` 资源文件解析器。
//!
//! `.mdd` 是与 `.mdx` 同源的 MDict 容器：头部标签换成 `<Library Data ...>`，
//! 键是 **UTF-16LE** 的资源路径（用反斜杠，如 `\COLImg\flower_1.jpg`），
//! 记录是资源的原始字节（图片/样式/脚本等二进制），不是以 `\0` 结尾的文本。
//!
//! 本模块从 `.mdd` 里按资源名提取字节，用于：
//! * 把词条 HTML 里 `file://COLImg/xxx.jpg` 的内嵌图片转成 data URL；
//! * 取回磁盘上缺失的词典 CSS（许多词典把 `colcobuildstyle.css` 等放进 `.mdd`）。
//!
//! 与 `.mdx` 共用 V1/V2 解析器：头部 `GeneratedByEngineVersion` 为 1.x 时
//! 使用 4 字节长度字段，2.x 使用 8 字节字段。
//!
//! ## 与 `.mdx` 的关键差异
//!
//! 1. 键编码恒为 UTF-16LE（资源路径），与头部 `Encoding` 属性无关；
//!    因此这里**强制**用 [`TextEncoding::Utf16Le`] 解析 key block info 与 key block。
//! 2. 记录是原始字节，没有 `\0` 终止符；一条记录的字节长度由「下一条记录在
//!    全局解压偏移空间里的偏移」之差决定。因此索引后额外维护一份升序的
//!    `key_ids`，查资源时用它找下一条记录的起点。
//!
//! ## 加密
//!
//! `Encrypted=2` 的 key block info 与 MDX 一致，用 `block::decrypt_index`
//! 混淆（密钥 `RIPEMD128(adler || 95 36 00 00)`），无需注册码，可直接解出索引。

use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};

use crate::Dict;

use super::header::{MdxError, MdxFormat, TextEncoding};
use super::{
    block, header, lru_insert, lru_touch, read_at, read_key_block_info, read_key_blocks,
    read_record_blocks, try_reserve_vec, zeroed_vec, RecordBlock,
};

/// 一个已打开的 MDD 资源文件。
pub struct Mdd {
    path: PathBuf,
    file: File,
    /// 头部 `Title`（可能为空）。
    title: String,
    /// 资源名（反斜杠路径，如 `\COLImg\a.jpg`）-> 全局记录偏移。
    index: Dict<String, u64>,
    /// 所有记录的全局偏移（升序、去重），用于算出某条记录的字节长度。
    key_ids: Vec<u64>,
    /// record block 定位信息，按 `global_start` 升序。
    record_blocks: Vec<RecordBlock>,
    /// 解压缓存：block 序号 -> 解压后数据。
    cache: Dict<u32, Vec<u8>>,
    /// LRU 淘汰顺序（队首最久未用）。
    cache_order: VecDeque<u32>,
    /// 当前缓存中所有解压块的总字节数。
    cache_bytes: usize,
}

impl Mdd {
    /// 打开并索引一个 `.mdd` 资源文件。
    ///
    /// 会立即解压全部 key block 构建资源索引（资源路径 -> 记录偏移），
    /// 不解压任何 record block。资源名以 **反斜杠路径** 存储（如 `\COLImg\a.jpg`）。
    ///
    /// # 错误
    ///
    /// * 需要注册码的加密 MDD（`Encrypted=1/3`）返回 [`MdxError::NeedsPasscode`]；
    /// * 结构损坏或未支持的版本返回相应错误。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MdxError> {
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
            return Err(MdxError::Format("文件过短，不是合法的 MDD"));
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
        let hdr = header::parse_header(&head, &mut cursor, &path)?;

        if hdr.encrypted.needs_passcode() {
            return Err(MdxError::NeedsPasscode {
                title: hdr.title.clone(),
                register_by: hdr.register_by.clone(),
            });
        }
        let fmt = MdxFormat::from_version(&hdr.version)?;

        // MDD 键恒为 UTF-16LE，与头部 `Encoding` 无关。
        let encoding = TextEncoding::Utf16Le;
        let mut pos = cursor as u64;

        // ── 2/3. key block info + key blocks（强制 UTF-16LE）────────
        let key_index = read_key_block_info(
            &mut file,
            &path,
            &mut pos,
            file_len,
            encoding,
            hdr.encrypted,
            fmt,
        )?;
        let word_index = read_key_blocks(&mut file, &path, &mut pos, &key_index, encoding, fmt)?;
        let index = word_index.index;

        // ── 4. record 段头 + record block info ────────────────────
        let record_blocks = read_record_blocks(&mut file, &path, &mut pos, file_len, fmt)?;

        // 记录长度 = 下一条记录的全局偏移差，因此预排序所有偏移。
        // 重复资源名 / 同名不同记录也要计入，否则会算错前一条记录的长度。
        let mut key_ids: Vec<u64> = Vec::new();
        let extra_count: usize = word_index.duplicates.values().map(Vec::len).sum();
        try_reserve_vec("MDD 记录偏移表", &mut key_ids, index.len() + extra_count)?;
        key_ids.extend(index.values().copied());
        for extras in word_index.duplicates.values() {
            key_ids.extend(extras.iter().copied());
        }
        key_ids.sort_unstable();
        key_ids.dedup();

        Ok(Self {
            path,
            file,
            title: hdr.title,
            index,
            key_ids,
            record_blocks,
            cache: Dict::new(),
            cache_order: VecDeque::new(),
            cache_bytes: 0,
        })
    }

    /// 资源包标题——取自头部 `Title`，可能为空。
    #[must_use]
    pub fn title(&self) -> String {
        self.title.clone()
    }

    /// 文件路径。
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 资源数量。
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// 是否为空资源文件。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// 是否包含某个资源名（反斜杠路径，如 `\COLImg\a.jpg`）。
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// 遍历全部资源名（反斜杠路径，如 `\COLImg\flower_1.jpg`）。
    ///
    /// 按记录在 MDD 内的**存放顺序**返回（全局偏移升序；偏移相同的键按名称
    /// 字典序），因此结果与文件布局对齐，而不是哈希索引的不确定顺序。
    /// 旧实现虽然文档声称按存放顺序，实际却按名称字典序排序。
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        let mut by_offset: Vec<(u64, &String)> = self
            .index
            .iter()
            .map(|(name, &offset)| (offset, name))
            .collect();
        by_offset.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        by_offset
            .into_iter()
            .map(|(_, name)| name.clone())
            .collect()
    }

    /// 提取一个资源的原始字节。
    ///
    /// 资源名使用 `\` 前缀的反斜杠路径（例如 `\COLImg\flower_1.jpg`）。
    /// 返回 `Ok(None)` 表示不存在该资源。
    pub fn resource(&mut self, name: &str) -> Result<Option<Vec<u8>>, MdxError> {
        let Some(&key_id) = self.index.get(name) else {
            return Ok(None);
        };
        let block_idx = self.locate_block(key_id)?;
        let rb = self.record_blocks[block_idx];
        let offset = key_id - rb.global_start; // 块内偏移（u64）
                                               // 记录长度 = min(下一条记录的偏移, 块尾) - 当前偏移。
                                               // key_id 全局单调，下一条记录可能落在下个块；此时取本块末尾。
        let len = self.record_length(key_id, block_idx, offset)?;
        let data = self.block_data(block_idx)?;
        let start =
            usize::try_from(offset).map_err(|_| MdxError::Format("资源偏移超出平台位宽"))?;
        let end = start
            .checked_add(len)
            .ok_or(MdxError::Format("资源字节范围溢出"))?;
        if end > data.len() {
            return Err(MdxError::Format("资源字节超出所在 record block 的范围"));
        }
        Ok(Some(data[start..end].to_vec()))
    }

    /// 按累积解压长度二分定位 `key_id` 所在的 record block。
    fn locate_block(&self, key_id: u64) -> Result<usize, MdxError> {
        let idx = self
            .record_blocks
            .partition_point(|b| b.global_start <= key_id);
        if idx == 0 {
            return Err(MdxError::Format("资源偏移小于首个 record block 的起点"));
        }
        let idx = idx - 1;
        let b = &self.record_blocks[idx];
        if key_id - b.global_start >= b.decomp_size as u64 {
            return Err(MdxError::Format("资源偏移超出所在 record block 的范围"));
        }
        Ok(idx)
    }

    /// 计算 `key_id` 对应记录的字节长度。
    ///
    /// 优先取「比它大的下一个记录偏移」；若该偏移已落在下一个 block
    /// （即当前是块内最后一条记录），则取块尾。
    fn record_length(
        &self,
        key_id: u64,
        block_idx: usize,
        offset_in_block: u64,
    ) -> Result<usize, MdxError> {
        let rb = self.record_blocks[block_idx];
        let block_end = rb.decomp_size as u64;
        let pos = self.key_ids.partition_point(|&k| k <= key_id);
        if pos < self.key_ids.len() {
            let next = self.key_ids[pos];
            let next_offset = next - rb.global_start;
            if next_offset <= block_end {
                return usize::try_from(next_offset - offset_in_block)
                    .map_err(|_| MdxError::Format("资源长度超出平台位宽"));
            }
        }
        usize::try_from(block_end - offset_in_block)
            .map_err(|_| MdxError::Format("资源长度超出平台位宽"))
    }

    /// 取得某个 record block 的解压数据（带 LRU 缓存）。
    fn block_data(&mut self, idx: usize) -> Result<&[u8], MdxError> {
        let key = u32::try_from(idx)
            .map_err(|_| MdxError::Format("record block 序号超出 u32 范围，资源文件过大"))?;
        if self.cache.contains_key(&key) {
            lru_touch(&mut self.cache_order, key);
        } else {
            let rb = self.record_blocks[idx];
            let mut comp = zeroed_vec("MDD record block 压缩数据", rb.comp_size)?;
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
                super::CACHE_MAX_BYTES,
            );
        }
        self.cache
            .get(&key)
            .map(Vec::as_slice)
            .ok_or(MdxError::Format("record block 缓存写入后立即丢失"))
    }
}

impl std::fmt::Debug for Mdd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mdd")
            .field("path", &self.path)
            .field("resources", &self.index.len())
            .field("record_blocks", &self.record_blocks.len())
            .field("cached_blocks", &self.cache.len())
            .finish_non_exhaustive()
    }
}

// ────────────────────────────────────────────────────────────
// 多卷 `.mdd` 资源集
// ────────────────────────────────────────────────────────────

/// 一部词典的全部 `.mdd` 资源包（**多卷 mdd**）。
///
/// MDict 允许把一部词典的资源拆分到多个 `.mdd`：主包 `xx.mdd` 之外还有
/// `xx.1.mdd`、`xx.2.mdd`……（OALD 2024 就用 5 个包：主包放 CSS/字体/图标，
/// `.1`/`.3`/`.4` 放发音 mp3，`.2` 放插图）。资源名在整部词典内唯一，
/// 因此按包逐个查找即可，不需要预先合并索引。
///
/// 包是**惰性打开**的：先查已打开的包，未命中再依次打开其余包。
/// 探测顺序为「主包优先，其余按分卷编号 `.1`、`.2`… 升序」——与词典
/// 编制者的分卷顺序一致，也让资源解析结果稳定可预测。
pub struct MddSet {
    /// 候选 mdd 路径（按探测顺序）。
    paths: Vec<PathBuf>,
    /// 与 `paths` 平行的打开状态。失败的包记录为 `Failed`，不会被反复重试。
    opened: Vec<PackState>,
    /// 主包（`xx.mdd`）在 `paths` 中的下标；没有主包时为 `None`。
    primary: Option<usize>,
    /// 打开失败的包（路径 + 错误描述），供调用方报告。
    failures: Vec<(PathBuf, String)>,
    /// 已确认缺失的资源名，避免重复遍历全部包。
    missing: Dict<String, ()>,
    /// 是否所有包都已尝试打开过（此后 missing 集合即完整答案）。
    all_opened: bool,
}

/// 一个候选 `.mdd` 包的打开状态。
#[allow(clippy::large_enum_variant)] // `Mdd` 是主要状态；集合中通常只打开少量包，避免额外 indirection。
enum PackState {
    /// 尚未尝试打开。
    Pending,
    /// 已成功打开。
    Ready(Mdd),
    /// 尝试打开失败；原因可通过 [`MddSet::failed_packs`] 查询，后续不再重试。
    Failed,
}

impl MddSet {
    /// 探测一个 `.mdx` 对应的全部 `.mdd` 资源包。
    ///
    /// 只做路径探测（`is_file`），**不打开任何包**。返回空集表示这部词典没有资源包。
    #[must_use]
    pub fn discover(mdx_path: &Path) -> Self {
        let stem = match mdx_path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_owned(),
            None => return Self::empty(),
        };
        let Some(dir) = mdx_path.parent() else {
            return Self::empty();
        };

        let mut paths: Vec<PathBuf> = Vec::new();
        let mut primary: Option<usize> = None;
        let main = dir.join(format!("{stem}.mdd"));
        if main.is_file() {
            primary = Some(paths.len());
            paths.push(main);
        }
        // 分卷：xx.1.mdd / xx.2.mdd …… 编号连续，遇到缺失即停。
        // 顺序严格按分卷编号（主包最前），不能按文件体积重排，否则
        // 资源解析器探测分卷的优先级会随文件大小变化。
        for n in 1..=64u64 {
            let p = dir.join(format!("{stem}.{n}.mdd"));
            if !p.is_file() {
                break;
            }
            paths.push(p);
        }

        // `Mdd` 不可克隆，不能用 `vec![Pending; n]`，改用迭代器逐个构造。
        let opened: Vec<PackState> = (0..paths.len()).map(|_| PackState::Pending).collect();
        let all_opened = paths.is_empty();
        Self {
            opened,
            paths,
            primary,
            failures: Vec::new(),
            missing: Dict::new(),
            all_opened,
        }
    }

    /// 构造一个空资源集（没有任何 `.mdd`）。
    #[must_use]
    pub fn empty() -> Self {
        Self {
            paths: Vec::new(),
            opened: Vec::new(),
            primary: None,
            failures: Vec::new(),
            missing: Dict::new(),
            all_opened: true,
        }
    }

    /// 是否没有任何资源包。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// 资源包数量（不含尚未探测到的）。
    #[must_use]
    pub fn pack_count(&self) -> usize {
        self.paths.len()
    }

    /// 候选资源包的只读路径列表，按实际探测顺序排列（主包最前，其后
    /// `.1`、`.2`… 分卷编号升序）。未打开任何包时也可安全读取。
    #[must_use]
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// 是否已打开过至少一个包。
    #[must_use]
    pub fn any_opened(&self) -> bool {
        self.opened
            .iter()
            .any(|state| matches!(state, PackState::Ready(_)))
    }

    /// 已尝试打开但失败的包（路径 + 错误描述）。
    ///
    /// 失败结果会被缓存：同一个坏包在本次 `MddSet` 生命周期内只尝试打开一次，
    /// 不会在每次资源查询时重复解析/报错。
    #[must_use]
    pub fn failed_packs(&self) -> &[(PathBuf, String)] {
        &self.failures
    }

    /// 若第 `idx` 个包尚未尝试打开，则打开一次并记录成功/失败（含原因）。
    fn ensure_open(&mut self, idx: usize) {
        if !matches!(self.opened.get(idx), Some(PackState::Pending)) {
            return;
        }
        let path = self.paths[idx].clone();
        match Mdd::open(&path) {
            Ok(m) => self.opened[idx] = PackState::Ready(m),
            Err(e) => {
                let message = e.to_string();
                self.opened[idx] = PackState::Failed;
                self.failures.push((path, message));
            }
        }
    }

    /// 打开**主包**（`xx.mdd`）并列出其资源名；没有主包或主包打不开时返回 `None`。
    ///
    /// 用于只需扫描「CSS/字体/图标」这类小包的场合（如兜底查找 `.css`），
    /// 避免为列目录去打开 GB 级的音频分卷。
    ///
    /// 注意：旧实现把 `paths[0]` 当作主包，但主包缺失时 `paths[0]` 其实是
    /// 按体积排序后的第一个分卷；现在用 `primary` 下标严格区分。
    pub fn primary_keys(&mut self) -> Option<Vec<String>> {
        let idx = self.primary?;
        self.ensure_open(idx);
        match self.opened.get(idx) {
            Some(PackState::Ready(m)) => Some(m.keys()),
            _ => None,
        }
    }

    /// 按资源名取字节，依次在各包中查找；未命中返回 `Ok(None)`。
    ///
    /// 包按需打开，打开失败（如需要注册码的加密包）的包被跳过而非中断，
    /// 失败原因可通过 [`MddSet::failed_packs`] 查看，且不会重复尝试打开。
    /// 已成功打开的包如果取资源时报告数据损坏，错误会原样返回给调用方。
    pub fn resource(&mut self, name: &str) -> Result<Option<Vec<u8>>, MdxError> {
        if self.paths.is_empty() || self.missing.contains_key(name) {
            return Ok(None);
        }
        // 先只在已打开的包里找（避免为缺失资源打开全部大包）
        for slot in &mut self.opened {
            if let PackState::Ready(m) = slot {
                if let Some(b) = m.resource(name)? {
                    return Ok(Some(b));
                }
            }
        }
        if self.all_opened {
            self.missing.insert(name.to_owned(), ());
            return Ok(None);
        }
        // 仍未命中：逐个打开剩余的包，打开一个试一个
        for idx in 0..self.paths.len() {
            self.ensure_open(idx);
            let PackState::Ready(m) = &mut self.opened[idx] else {
                continue;
            };
            let found = m.resource(name)?;
            if let Some(b) = found {
                return Ok(Some(b));
            }
        }
        self.all_opened = true;
        self.missing.insert(name.to_owned(), ());
        Ok(None)
    }
}

impl std::fmt::Debug for MddSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MddSet")
            .field("packs", &self.paths)
            .field(
                "opened",
                &self
                    .opened
                    .iter()
                    .filter(|state| matches!(state, PackState::Ready(_)))
                    .count(),
            )
            .field("failed", &self.failures.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLLINS_MDD: &str =
        r"E:\词典分级\A\柯林斯英英双解切换版\CollinsCOBUILDOverhaul V 2-30.mdd";

    fn open_collins() -> Option<Mdd> {
        if !crate::mdict::real_dict_available(COLLINS_MDD) {
            return None;
        }
        Some(Mdd::open(COLLINS_MDD).expect("真实 Collins MDD 应能打开"))
    }

    /// 端到端：打开 Collins .mdd，确认可提取内嵌图片（JPEG）与缺失的词典 CSS。
    /// 默认缺文件时显式跳过（`PANDADICT_REAL_DICT_TESTS=1` 可强制要求执行）。
    #[test]
    fn opens_mdd_and_extracts_resource_bytes() {
        let Some(mut m) = open_collins() else {
            return;
        };
        assert!(m.len() > 100_000, "资源数应过十万，实际 {}", m.len());
        // 图片资源：真实 JPEG（ff d8 ff）
        let img = m
            .resource(r"\COLImg\flower_101359432.jpg")
            .expect("查询出错")
            .expect("应命中 flower 图片");
        assert_eq!(&img[..3], &[0xff, 0xd8, 0xff], "应为 JPEG 魔数");
        // 缺失的基础 CSS 可从 mdd 取回
        let css = m
            .resource(r"\colcobuildstyle.css")
            .expect("查询出错")
            .expect("应命中 colcobuildstyle.css");
        let s = String::from_utf8_lossy(&css);
        assert!(s.contains(".collinsbody"), "基础 CSS 应含 .collinsbody");
        // 声音资源（GUI 的 sound_data 命令走同一条取数路径）
        let mp3 = m
            .resource(r"\COLmp3\21609.mp3")
            .expect("查询出错")
            .expect("应命中 flower 发音");
        assert!(
            mp3.len() > 1_000
                && (mp3.starts_with(b"ID3") || (mp3[0] == 0xFF && (mp3[1] & 0xE0) == 0xE0)),
            "应为 MP3（ID3 头或 MPEG 帧同步 0xFFEx），实际前 4 字节 {:02x?}",
            &mp3[..mp3.len().min(4)]
        );
        // 不存在的资源返回 None 而非 Err
        assert!(m.resource(r"\nope\x.png").unwrap().is_none());
    }
}
