//! 词典注册表：扫描目录、记录各词典的可用状态、统一分发查询。
//!
//! GUI 需要同时管理多部词典（有的可直接解析、有的需要注册码、有的格式不支持），
//! 这里把"扫描 + 分类 + 查询分发"封装起来，让界面层只处理展示。

use crate::mdict::index_cache;
use crate::mdict::render::decode_entities;
use crate::mdict::{Mdx, MdxError};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// 一部词典的可用状态。
#[derive(Debug)]
pub enum DictState {
    /// 已成功索引，可以查询。
    Ready {
        /// 词条数量。
        entries: usize,
    },
    /// 已加密，需要注册码。
    NeedPasscode {
        /// 注册方式（`EMail` / `DeviceID`）。
        register_by: String,
    },
    /// 当前版本不支持的格式或版本。
    Unsupported {
        /// 原因。
        reason: String,
    },
    /// 打开失败（文件损坏、IO 错误等）。
    Failed {
        /// 错误描述。
        message: String,
    },
}

impl DictState {
    /// 是否可以查询。
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// 一行状态说明，用于界面展示。
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Ready { entries } => format!("{entries} 条词条"),
            Self::NeedPasscode { register_by } => {
                format!("已加密，需注册码（{register_by}）")
            }
            Self::Unsupported { reason } => format!("暂不支持：{reason}"),
            Self::Failed { message } => format!("打开失败：{message}"),
        }
    }
}

/// 注册表中的一部词典。
pub struct DictEntry {
    /// 显示名（优先取文件内的 Title，其次取文件名）。
    pub name: String,
    /// 文件路径。
    pub path: PathBuf,
    /// 可用状态。
    pub state: DictState,
    /// 是否参与查询（用户可在设置里关闭；默认开启）。
    pub enabled: bool,
    /// 已打开的词典实例（仅 `Ready` 时存在）。
    dict: Option<Mdx>,
}

impl DictEntry {
    fn from_path(path: PathBuf) -> Self {
        Self::from_path_opts(path, None)
    }

    /// 缓存感知的打开：命中索引缓存 → 跳过 key block 解压；未命中 → 全量
    /// 打开并（尽力）写回缓存。这样大词典（如 23 万条的美国传统）在
    /// 首次扫描后即可秒开。
    fn from_path_cached(path: PathBuf, cache_dir: &Path) -> Self {
        match index_cache::load(cache_dir, &path) {
            Some(entries) => match Mdx::open_from_index(&path, entries) {
                Ok(mdx) => Self::ready(path, mdx),
                Err(_) => Self::from_path_opts(path, Some(cache_dir)),
            },
            None => Self::from_path_opts(path, Some(cache_dir)),
        }
    }

    /// `save_cache=true` 时，在成功打开后把索引写回 `cache_dir` 缓存。
    fn from_path_opts(path: PathBuf, cache_dir: Option<&Path>) -> Self {
        let fallback = path.file_stem().map_or_else(
            || "(未命名)".to_owned(),
            |s| s.to_string_lossy().to_string(),
        );
        match Mdx::open(&path) {
            Ok(mdx) => {
                if let Some(dir) = cache_dir {
                    let entries = mdx.export_index();
                    if let Err(e) = index_cache::save(dir, &path, &entries) {
                        eprintln!("索引缓存写入失败（{}）：{e}", path.display());
                    }
                }
                Self::ready(path, mdx)
            }
            Err(MdxError::NeedsPasscode { register_by, .. }) => Self {
                name: fallback,
                path,
                state: DictState::NeedPasscode { register_by },
                enabled: true,
                dict: None,
            },
            Err(MdxError::Unsupported { feature, detail }) => Self {
                name: fallback,
                path,
                state: DictState::Unsupported {
                    reason: format!("{feature}（{detail}）"),
                },
                enabled: true,
                dict: None,
            },
            Err(e) => Self {
                name: fallback,
                path,
                state: DictState::Failed {
                    message: e.to_string(),
                },
                enabled: true,
                dict: None,
            },
        }
    }

    fn ready(path: PathBuf, mdx: Mdx) -> Self {
        let fallback = path.file_stem().map_or_else(
            || "(未命名)".to_owned(),
            |s| s.to_string_lossy().to_string(),
        );
        // 部分 MDX 的 Title 带 HTML 实体（如 Merriam-Webster&apos;s），
        // 词典列表与查询结果标题都应显示还原后的可读名称。
        let name = decode_entities(mdx.title());
        let entries = mdx.len();
        Self {
            name: if name.trim().is_empty() || name.starts_with("Title (") {
                fallback
            } else {
                name
            },
            path,
            state: DictState::Ready { entries },
            enabled: true,
            dict: Some(mdx),
        }
    }

    /// 查询一个词。非 `Ready` 状态直接返回 `None`。
    pub fn lookup(&mut self, word: &str) -> Result<Option<String>, MdxError> {
        match self.dict.as_mut() {
            Some(mdx) => mdx.lookup(word),
            None => Ok(None),
        }
    }

    /// 查询一个词在该词典中的全部记录（按原始记录顺序）。
    ///
    /// 未命中或非 `Ready` 状态返回空 `Vec`。同一词头保存的每条不同记录
    /// 都会返回（与 [`Mdx::lookup_all`] 一致），供界面把同形异义/多词性
    /// 释义全部展示出来。
    pub fn lookup_all(&mut self, word: &str) -> Result<Vec<String>, MdxError> {
        match self.dict.as_mut() {
            Some(mdx) => mdx.lookup_all(word),
            None => Ok(Vec::new()),
        }
    }

    /// 前缀联想（供搜索框下拉使用）。
    #[must_use]
    pub fn suggest(&self, prefix: &str, limit: usize) -> Vec<String> {
        self.dict
            .as_ref()
            .map_or_else(Vec::new, |m| m.suggest(prefix, limit))
    }

    /// 是否收录该词。
    #[must_use]
    pub fn contains(&self, word: &str) -> bool {
        self.dict.as_ref().is_some_and(|m| m.contains(word))
    }
}

/// 词典注册表。
pub struct Registry {
    dicts: Vec<DictEntry>,
    /// 扫描的根目录（支持多个，查询时按 `dicts` 当前顺序输出）。
    roots: Vec<PathBuf>,
    /// 建立索引磁盘缓存时使用的目录（`rescan` 必须沿用）。
    cache_dir: Option<PathBuf>,
}

/// [`Registry::lookup_all_detailed`] 的一次成功命中。
#[derive(Debug, Clone)]
pub struct LookupHit {
    /// 词典在 [`Registry::dicts`] 中的下标。
    pub index: usize,
    /// 词典文件路径。
    pub path: PathBuf,
    /// 释义 HTML 原文。
    pub html: String,
}

/// 某部词典在查询时返回的解析错误。
#[derive(Debug)]
pub struct LookupFailure {
    /// 词典在 [`Registry::dicts`] 中的下标。
    pub index: usize,
    /// 词典文件路径。
    pub path: PathBuf,
    /// 解析/解压错误原文（不会被静默吞掉）。
    pub error: MdxError,
}

/// [`Registry::lookup_all_detailed`] 的完整结果。
#[derive(Debug, Default)]
pub struct LookupAllResult {
    /// 命中列表，按词典当前顺序排列。
    pub hits: Vec<LookupHit>,
    /// 查询时出错的词典（按词典当前顺序排列）。
    pub failures: Vec<LookupFailure>,
}

impl LookupAllResult {
    /// 是否有任何已启用词典在查询时报告了解析错误。
    #[must_use]
    pub fn has_failures(&self) -> bool {
        !self.failures.is_empty()
    }
}

impl Registry {
    /// 创建一个空注册表。
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            dicts: Vec::new(),
            roots: vec![root],
            cache_dir: None,
        }
    }

    /// 扫描根目录下所有 `.mdx` 并逐个尝试打开。
    ///
    /// 单部词典打开失败不会影响其他词典。
    pub fn scan(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self::scan_roots_inner(vec![root], None)
    }

    /// 在多个根目录下扫描所有 `.mdx` 并逐个尝试打开。
    ///
    /// 跨根目录去重（同一 `.mdx` 只收录一次），最终按路径排序。
    #[must_use]
    pub fn scan_roots(roots: Vec<PathBuf>) -> Self {
        Self::scan_roots_inner(roots, None)
    }

    /// 在多个根目录下扫描所有 `.mdx`；`cache_dir` 存放索引磁盘缓存
    /// （命中时跳过 key block 解压，显著加快启动/重扫）。
    #[must_use]
    pub fn scan_roots_cached(roots: Vec<PathBuf>, cache_dir: &Path) -> Self {
        Self::scan_roots_inner(roots, Some(cache_dir))
    }

    /// 单根目录 + 索引缓存（便捷入口）。
    #[must_use]
    pub fn scan_cached(root: impl Into<PathBuf>, cache_dir: &Path) -> Self {
        Self::scan_roots_inner(vec![root.into()], Some(cache_dir))
    }

    fn scan_roots_inner(roots: Vec<PathBuf>, cache_dir: Option<&Path>) -> Self {
        let mut files = Vec::new();
        for root in &roots {
            collect_mdx(root, &mut files);
        }
        files.sort();
        files.dedup();

        // 并行打开：建索引是 CPU 密集且各词典彼此独立。串行时实测
        // 15 部就要 45 分钟（单部 180 MB 的 TLD.mdx 超过 3 分钟），
        // 而前端轮询上限只有 60s —— 于是「改了目录，列表还是上一次的」。
        // 并发度取 CPU 数并夹在 2..=6：再高只是徒增内存（每部词典
        // 打开后常驻上百 MB），并不会更快。
        let width = std::thread::available_parallelism()
            .map_or(4, std::num::NonZeroUsize::get)
            .clamp(2, 6);

        let mut dicts = Vec::with_capacity(files.len());
        for chunk in files.chunks(width) {
            // 作用域线程：允许借用 `cache_dir`，且必定在 chunk 结束时回收。
            std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|f| {
                        let f = f.clone();
                        s.spawn(move || match cache_dir {
                            Some(dir) => DictEntry::from_path_cached(f, dir),
                            None => DictEntry::from_path(f),
                        })
                    })
                    .collect();
                // 按 spawn 顺序收集 → `dicts` 仍保持 files 的字典序
                for (i, h) in handles.into_iter().enumerate() {
                    let entry = match h.join() {
                        Ok(d) => d,
                        // 打开线程 panic（超大词典 OOM 等）：记为 Failed，
                        // 不能让整次扫描前功尽弃。
                        Err(_) => DictEntry {
                            name: chunk[i].file_stem().map_or_else(
                                || "(未命名)".to_owned(),
                                |s| s.to_string_lossy().to_string(),
                            ),
                            path: chunk[i].clone(),
                            state: DictState::Failed {
                                message: "打开时线程异常终止（可能是内存不足）".to_owned(),
                            },
                            enabled: true,
                            dict: None,
                        },
                    };
                    dicts.push(entry);
                }
            });
        }
        Self {
            dicts,
            roots,
            cache_dir: cache_dir.map(Path::to_path_buf),
        }
    }

    /// 重新扫描（切换词典目录后调用）。
    ///
    /// 保留创建时传入的 `cache_dir`，保留每部仍存在词典的 `enabled` 状态，
    /// 并保留原有排序（新扫描到的词典追加到末尾）。
    pub fn rescan(&mut self) {
        // 先记录旧状态，再整体重建。
        let old_enabled: Vec<(PathBuf, bool)> = self
            .dicts
            .iter()
            .map(|d| (d.path.clone(), d.enabled))
            .collect();
        let old_order: Vec<PathBuf> = self.dicts.iter().map(|d| d.path.clone()).collect();
        let mut fresh = Self::scan_roots_inner(self.roots.clone(), self.cache_dir.as_deref());
        for d in &mut fresh.dicts {
            if let Some((_, enabled)) = old_enabled.iter().find(|(p, _)| *p == d.path) {
                d.enabled = *enabled;
            }
        }
        fresh.reorder_by(&old_order);
        *self = fresh;
    }

    /// 更换根目录并重新扫描。
    pub fn set_root(&mut self, root: PathBuf) {
        self.roots = vec![root];
        self.rescan();
    }

    /// 当前根目录（多个时返回第一个，保留给旧调用方/测试）。
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.roots[0]
    }

    /// 所有根目录（按添加顺序）。
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// 当前使用的索引缓存目录（未启用缓存时为 `None`）。
    #[must_use]
    pub fn cache_dir(&self) -> Option<&Path> {
        self.cache_dir.as_deref()
    }

    /// 所有词典。
    #[must_use]
    pub fn dicts(&self) -> &[DictEntry] {
        &self.dicts
    }

    /// 可查询的词典数量。
    #[must_use]
    pub fn ready_count(&self) -> usize {
        self.dicts
            .iter()
            .filter(|d| d.state.is_ready() && d.enabled)
            .count()
    }

    /// 按路径设置某部词典是否参与查询（不存在则忽略）。返回是否命中。
    pub fn set_enabled(&mut self, path: &Path, enabled: bool) -> bool {
        if let Some(d) = self.dicts.iter_mut().find(|d| d.path == path) {
            d.enabled = enabled;
            true
        } else {
            false
        }
    }

    /// 按给定路径顺序重排词典列表；未出现在 `order` 中的词典（新扫描到的）追加到末尾。
    ///
    /// 这让用户可以拖拽调整顺序，查询结果即按此顺序输出。
    pub fn reorder_by(&mut self, order: &[PathBuf]) {
        let mut reordered: Vec<DictEntry> = Vec::with_capacity(self.dicts.len());
        for path in order {
            if let Some(pos) = self.dicts.iter().position(|d| d.path == *path) {
                reordered.push(self.dicts.remove(pos));
            }
        }
        // 追加剩余的（新词典），保持其相对顺序
        reordered.append(&mut self.dicts);
        self.dicts = reordered;
    }

    /// 在所有**已启用**的可用词典中查询一个词。
    ///
    /// 返回 `Vec<(词典下标, 释义)>`，只包含命中的记录。一部词典里同一
    /// 词头的每条不同记录各占一条，`dict_index` 相同；顺序为词典顺序 +
    /// 该词典内的原始记录顺序。
    ///
    /// 为了保持旧签名兼容，这里会忽略单部词典的解析错误。需要感知错误
    /// （例如界面提示“某词典损坏”）请改用 [`Registry::lookup_all_detailed`]。
    pub fn lookup_all(&mut self, word: &str) -> Vec<(usize, String)> {
        self.lookup_all_detailed(word)
            .hits
            .into_iter()
            .map(|hit| (hit.index, hit.html))
            .collect()
    }

    /// 在所有**已启用**的可用词典中查询一个词，并保留解析错误。
    ///
    /// 与 [`Registry::lookup_all`] 的命中完全一致（同一词典的每条不同记录
    /// 都是独立命中，`index` 相同），但单部词典查询返回 `Err` 时不会静默
    /// 丢弃，而是放进 [`LookupAllResult::failures`]。
    pub fn lookup_all_detailed(&mut self, word: &str) -> LookupAllResult {
        let mut out = LookupAllResult::default();
        for (i, d) in self.dicts.iter_mut().enumerate() {
            if !d.enabled {
                continue;
            }
            match d.lookup_all(word) {
                Ok(htmls) => {
                    for html in htmls {
                        out.hits.push(LookupHit {
                            index: i,
                            path: d.path.clone(),
                            html,
                        });
                    }
                }
                Err(error) => out.failures.push(LookupFailure {
                    index: i,
                    path: d.path.clone(),
                    error,
                }),
            }
        }
        out
    }

    /// 在**指定下标**的词典里查询一个词（不分 enabled，供跳转跟随等内部查询）。
    ///
    /// 只返回首条记录；下标越界或词典不可用时返回 `Ok(None)`。不改动词典的
    /// 启用状态。
    pub fn lookup_in(&mut self, idx: usize, word: &str) -> Result<Option<String>, MdxError> {
        match self.dicts.get_mut(idx) {
            Some(d) => d.lookup(word),
            None => Ok(None),
        }
    }

    /// 跨所有**已启用**的可用词典做前缀联想。
    ///
    /// 每部词典先各取一个比输出更大的候选窗口，避免第一本词典的长尾词形占满名额：
    /// 1. 同一词形在大小写、空格、连字符不同时合并，优先显示有空格的自然写法；
    /// 2. 先看有多少部词典提供该词形（越多的词越常用），再看词数、大小写、
    ///    异常标点、长度；最后才用用户词典顺序和字典序打破平局。
    ///
    /// 输入了完整词头时，该词形仍作为“精确匹配”排在第一项。
    #[must_use]
    pub fn suggest_all(&self, prefix: &str, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let per_dictionary = limit.saturating_mul(12).clamp(64, 256);
        let candidates: Vec<Vec<String>> = self
            .dicts
            .iter()
            .filter(|d| d.enabled)
            .map(|d| d.suggest(prefix, per_dictionary))
            .collect();
        rank_prefix_suggestions(prefix, &candidates, limit)
    }
}

/// 前缀联想的一个候选分组：只差大小写、空白、连字符或下划线的词形视为同一个。
struct SuggestionGroup {
    /// 每个原始写法 -> 提供它的词典下标集合。
    variants: HashMap<String, HashSet<usize>>,
    /// 提供任意一个写法的词典下标集合。
    dictionaries: HashSet<usize>,
    /// 最早提供该词形的词典顺序（用户排序）。
    first_dictionary: usize,
}

/// 建议词形的归并键：忽略大小写、空白和连字符/下划线，但保留撇号、加号等
/// 可能区分词义的符号（例如 `can't`/`cant`、`C++`/`C` 不合并）。
fn suggestion_key(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_whitespace() || matches!(ch, '-' | '_') {
            continue;
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// 大小写风格的偏好：全小写 > 句首大写 > 标题式 > 全大写 > 混合。
fn suggestion_case_style(value: &str) -> u8 {
    let mut styles = Vec::new();
    for word in value.split_whitespace() {
        let mut letters = word.chars().filter(|ch| ch.is_alphabetic());
        let Some(first) = letters.next() else {
            continue;
        };
        let rest: Vec<char> = letters.collect();
        let all_lower = first.is_lowercase() && rest.iter().all(|ch| ch.is_lowercase());
        let title = first.is_uppercase() && rest.iter().all(|ch| ch.is_lowercase());
        let all_upper = first.is_uppercase() && rest.iter().all(|ch| ch.is_uppercase());
        styles.push(if all_lower {
            0
        } else if title {
            1
        } else if all_upper {
            2
        } else {
            3
        });
    }
    if styles.is_empty() {
        return 0;
    }
    if styles.iter().all(|&style| style == 0) {
        0
    } else if styles[0] == 1 && styles[1..].iter().all(|&style| style == 0) {
        1
    } else if styles.iter().all(|&style| style == 1) {
        2
    } else if styles.iter().all(|&style| style == 2) {
        3
    } else {
        4
    }
}

/// 需要排后的异常标点；内部连字符属于正常复合词写法，不扣分。
fn suggestion_punctuation(value: &str) -> usize {
    const WEIRD: &[char] = &[
        '(', ')', '[', ']', '{', '}', ',', ';', ':', '/', '\\', '?', '!', '"', '“', '”',
    ];
    let mut count = value.chars().filter(|ch| WEIRD.contains(ch)).count();
    if value
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, '-' | '_'))
        || value
            .chars()
            .next_back()
            .is_some_and(|ch| matches!(ch, '-' | '_'))
    {
        count += 1;
    }
    count
}

fn suggestion_display_key(
    value: &str,
    raw_support: usize,
) -> (u8, usize, Reverse<usize>, usize, String, String) {
    (
        suggestion_case_style(value),
        suggestion_punctuation(value),
        Reverse(raw_support),
        value.chars().count(),
        value.to_lowercase(),
        value.to_owned(),
    )
}

/// 代表写法：只要组内存在带空格的原始词形，就优先带空格的写法（如
/// `flower bed` 而不是 `flower-bed`）；其次选大小写自然、标点少、词典支持多的。
fn suggestion_display(variants: &HashMap<String, HashSet<usize>>) -> String {
    let prefer_spaces = variants.keys().any(|value| value.contains(' '));
    variants
        .iter()
        .filter(|(value, _)| !prefer_spaces || value.contains(' '))
        .min_by_key(|(value, dictionaries)| suggestion_display_key(value, dictionaries.len()))
        .map(|(value, _)| value.clone())
        .unwrap_or_default()
}

fn rank_prefix_suggestions(
    prefix: &str,
    candidates_by_dictionary: &[Vec<String>],
    limit: usize,
) -> Vec<String> {
    if prefix.is_empty() || limit == 0 {
        return Vec::new();
    }
    let prefix_key = suggestion_key(prefix);
    let mut groups: HashMap<String, SuggestionGroup> = HashMap::new();
    for (dictionary_index, candidates) in candidates_by_dictionary.iter().enumerate() {
        for candidate in candidates {
            let key = suggestion_key(candidate);
            if key.is_empty() {
                continue;
            }
            let group = groups.entry(key).or_insert_with(|| SuggestionGroup {
                variants: HashMap::new(),
                dictionaries: HashSet::new(),
                first_dictionary: dictionary_index,
            });
            group
                .variants
                .entry(candidate.clone())
                .or_default()
                .insert(dictionary_index);
            group.dictionaries.insert(dictionary_index);
        }
    }

    let mut ranked: Vec<RankedSuggestion> = groups
        .into_iter()
        .map(|(key, group)| {
            let display = suggestion_display(&group.variants);
            let word_count = display.split_whitespace().count();
            let case_style = suggestion_case_style(&display);
            let punctuation = suggestion_punctuation(&display);
            RankedSuggestion {
                exact: !prefix_key.is_empty() && key == prefix_key,
                display,
                dictionary_count: group.dictionaries.len(),
                word_count,
                case_style,
                punctuation,
                key_len: key.chars().count(),
                first_dictionary: group.first_dictionary,
            }
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.exact
            .cmp(&a.exact)
            .then_with(|| b.dictionary_count.cmp(&a.dictionary_count))
            .then_with(|| a.word_count.cmp(&b.word_count))
            .then_with(|| a.case_style.cmp(&b.case_style))
            .then_with(|| a.punctuation.cmp(&b.punctuation))
            .then_with(|| a.key_len.cmp(&b.key_len))
            .then_with(|| a.first_dictionary.cmp(&b.first_dictionary))
            .then_with(|| a.display.to_lowercase().cmp(&b.display.to_lowercase()))
            .then_with(|| a.display.cmp(&b.display))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|item| item.display)
        .collect()
}

/// 联想候选的排序键；字段顺序与 `rank_prefix_suggestions` 的排序规则对应。
struct RankedSuggestion {
    exact: bool,
    display: String,
    dictionary_count: usize,
    word_count: usize,
    case_style: u8,
    punctuation: usize,
    key_len: usize,
    first_dictionary: usize,
}

/// 递归收集目录下所有 `.mdx` 文件。
///
/// 防御符号链接 / Windows junction 造成的目录环：
/// * 不进入符号链接（含 junction，`DirEntry::file_type().is_symlink()` 不跟随）；
/// * 另外用 `canonicalize` 后的真实路径维护 visited 集合，即使链接类型未被
///   文件系统正确报告，也不会两次进入同一目录而无限递归。
fn collect_mdx(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut visited = std::collections::HashSet::new();
    collect_mdx_inner(dir, out, &mut visited);
}

fn collect_mdx_inner(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    visited: &mut std::collections::HashSet<PathBuf>,
) {
    let Ok(canonical) = std::fs::canonicalize(dir) else {
        return;
    };
    if !visited.insert(canonical) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        // `DirEntry::file_type` 不跟随链接：链接（含 junction）一律跳过。
        let Ok(file_type) = e.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let p = e.path();
        if file_type.is_dir() {
            collect_mdx_inner(&p, out, visited);
        } else if file_type.is_file()
            && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mdx"))
        {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suggestion_lists(lists: &[&[&str]]) -> Vec<Vec<String>> {
        lists
            .iter()
            .map(|list| list.iter().map(|value| (*value).to_owned()).collect())
            .collect()
    }

    #[test]
    fn suggestion_ranking_prefers_multi_dictionary_consensus() {
        let candidates = suggestion_lists(&[
            &[
                "flower",
                "flower Of camphor",
                "flower TABLE(S)",
                "flower TROUGHS",
                "flower abscission",
                "flower and fruit of selfheal",
                "flower and rockery arranged in a flower pot",
                "flower and seed of common cock comb",
            ],
            &[
                "flower",
                "flower arranging",
                "flower girl",
                "flower power",
                "flower bed",
                "flower bud",
            ],
            &[
                "flower",
                "flower arranging",
                "flower girl",
                "flower power",
                "flowerbed",
                "flower beds",
            ],
        ]);
        let out = rank_prefix_suggestions("flower", &candidates, 8);
        assert_eq!(out[0], "flower");
        for expected in [
            "flower bed",
            "flower girl",
            "flower power",
            "flower arranging",
        ] {
            assert!(out.contains(&expected.to_owned()), "{out:?}");
        }
        for rare_tail in [
            "flower Of camphor",
            "flower TABLE(S)",
            "flower TROUGHS",
            "flower and fruit of selfheal",
            "flower and rockery arranged in a flower pot",
            "flower and seed of common cock comb",
        ] {
            assert!(
                !out.contains(&rare_tail.to_owned()),
                "不应让第一本词典的长尾词占位：{out:?}"
            );
        }
        // 只差空格/连字符的 flower bed、flower-bed、flowerbed 只保留自然写法。
        assert_eq!(
            out.iter()
                .filter(|value| suggestion_key(value) == "flowerbed")
                .count(),
            1
        );
        assert!(!out.contains(&"flowerbed".to_owned()));
        assert!(!out.contains(&"flower-bed".to_owned()));
    }

    #[test]
    fn suggestion_ranking_groups_spacing_and_hyphen_variants() {
        let candidates = suggestion_lists(&[
            &["flowerbed", "flower-arranging"],
            &["flower bed", "flower arranging"],
            &["flower-bed", "flower-arranging"],
        ]);
        assert_eq!(
            rank_prefix_suggestions("flower", &candidates, 8),
            vec!["flower bed", "flower arranging"]
        );
    }

    #[test]
    fn suggestion_ranking_prefers_natural_forms_and_dictionary_order_ties() {
        // 同为一部词典支持、同为两个词的候选：小写优于混合大小写/括号；
        // 完全平手时才按用户词典顺序。
        let candidates = suggestion_lists(&[
            &["flower TABLE(S)", "flower TROUGHS", "flower zzz"],
            &["flower aaa"],
        ]);
        let out = rank_prefix_suggestions("flower", &candidates, 8);
        assert!(
            out.iter().position(|v| v == "flower zzz")
                < out.iter().position(|v| v == "flower TABLE(S)")
        );
        assert!(
            out.iter().position(|v| v == "flower TROUGHS")
                < out.iter().position(|v| v == "flower TABLE(S)")
        );
        assert_eq!(out[0], "flower zzz", "完全平手时用户排在前的词典优先");
        assert_eq!(suggestion_key("can't"), suggestion_key("can't"));
        assert_ne!(suggestion_key("can't"), suggestion_key("cant"));
        assert_eq!(suggestion_key("Flower Bed"), suggestion_key("flower-bed"));
    }

    #[test]
    fn suggestion_ranking_empty_limit_and_exact_match() {
        let candidates = suggestion_lists(&[&["flower"], &["flower"], &["flower arranging"]]);
        assert_eq!(
            rank_prefix_suggestions("flower", &candidates, 2),
            vec!["flower", "flower arranging"]
        );
        assert_eq!(
            rank_prefix_suggestions("", &candidates, 8),
            Vec::<String>::new()
        );
        assert_eq!(
            rank_prefix_suggestions("flower", &candidates, 0),
            Vec::<String>::new()
        );
    }

    #[test]
    fn scan_finds_all_dictionaries() {
        let root = Path::new(r"E:\词典分级");
        if !crate::mdict::real_dict_available(r"E:\词典分级") {
            return;
        }
        let reg = Registry::scan(root);
        // 不写死数量：这个用例跑在真实词典目录上，用户增删词典就会变
        // （2026-09-08 实测已从 9 部变成 15 部）。只断言「扫得到」的下界。
        assert!(
            reg.dicts().len() >= 9,
            "应至少扫描到 9 部词典，实际 {} 部",
            reg.dicts().len()
        );
        assert!(
            reg.dicts().iter().any(|d| d.state.is_ready()),
            "至少应有一部可直接解析"
        );
        // 牛津 8 必须可用
        let oxford = reg
            .dicts()
            .iter()
            .find(|d| d.name.contains("牛津高阶"))
            .expect("应找到牛津高阶 8");
        assert!(oxford.state.is_ready());
        assert!(oxford.contains("serendipity"));
    }

    #[test]
    fn lookup_all_returns_html_from_ready_dicts() {
        let root = Path::new(r"E:\词典分级");
        if !crate::mdict::real_dict_available(r"E:\词典分级") {
            return;
        }
        let mut reg = Registry::scan(root);
        let hits = reg.lookup_all("hello");
        assert!(!hits.is_empty(), "hello 应至少被一部词典收录");
        for (idx, html) in &hits {
            assert_ne!(html, "");
            assert!(reg.dicts()[*idx].state.is_ready());
        }
    }

    #[test]
    fn suggest_all_deduplicates_and_limits() {
        let root = Path::new(r"E:\词典分级");
        if !crate::mdict::real_dict_available(r"E:\词典分级") {
            return;
        }
        let reg = Registry::scan(root);
        let s = reg.suggest_all("zoo", 6);
        assert!(s.len() <= 6);
        assert!(s.iter().all(|w| w.starts_with("zoo")), "{s:?}");
        // 去重：不应有重复项
        let mut uniq = s.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), s.len(), "联想结果应去重：{s:?}");
    }

    #[test]
    fn state_descriptions_are_non_empty() {
        let s = DictState::Ready { entries: 100 };
        assert!(s.is_ready());
        assert!(s.describe().contains("100"));
        let s = DictState::NeedPasscode {
            register_by: "EMail".to_owned(),
        };
        assert!(!s.is_ready());
        assert!(s.describe().contains("EMail"));
    }

    #[test]
    fn dictionary_title_entities_are_decoded_for_display() {
        assert_eq!(
            decode_entities("Merriam-Webster&apos;s Collegiate Dictionary"),
            "Merriam-Webster's Collegiate Dictionary"
        );
        assert_eq!(
            decode_entities("A &amp; B &mdash; Dictionary"),
            "A & B — Dictionary"
        );
    }

    #[test]
    fn enabled_flag_gates_lookup() {
        let root = Path::new(r"E:\词典分级");
        if !crate::mdict::real_dict_available(r"E:\词典分级") {
            return;
        }
        let mut reg = Registry::scan(root);
        // 全部关闭后应无命中
        let all: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
        for p in &all {
            reg.set_enabled(p, false);
        }
        assert!(reg.lookup_all("hello").is_empty(), "全部关闭后应无命中");
        assert_eq!(reg.suggest_all("zoo", 6).len(), 0, "全部关闭后联想应为空");
        // 只启用第一部，应命中
        if let Some(first) = all.first() {
            reg.set_enabled(first, true);
            let hits = reg.lookup_all("hello");
            assert!(!hits.is_empty(), "仅启用第一部后应命中");
            assert!(hits.iter().all(|(i, _)| reg.dicts()[*i].enabled));
        }
    }

    #[test]
    fn reorder_by_reorders_dicts_and_appends_new() {
        let root = Path::new(r"E:\词典分级");
        if !crate::mdict::real_dict_available(r"E:\词典分级") {
            return;
        }
        let mut reg = Registry::scan(root);
        let paths: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
        assert!(paths.len() >= 2, "需要至少两部词典来验证排序");
        // 反转顺序
        let rev: Vec<PathBuf> = paths.iter().rev().cloned().collect();
        reg.reorder_by(&rev);
        let now: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
        assert_eq!(now, rev, "词典应严格按传入顺序重排");
        // 传入一个不存在的路径（模拟新词典）应被追加到末尾
        let mut with_new = rev.clone();
        let ghost = PathBuf::from(r"E:\词典分级\GHOST_NOT_EXIST.mdx");
        with_new.push(ghost.clone());
        reg.reorder_by(&with_new);
        let now2: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
        assert!(now2.first() == rev.first(), "首部应为传入的第一个");
        // ghost 不存在，不应出现在结果里（忽略）
        assert!(!now2.contains(&ghost), "不存在的路径应被忽略");
        assert_eq!(now2, rev, "幽灵路径不影响已有词典顺序");
    }
}
