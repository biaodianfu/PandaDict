//! 词条 HTML 的样式表、图片与字体资源内联（纯函数层，不依赖 Tauri / AppState）。
//!
//! 负责：
//! * 把 `<link rel="stylesheet">` 指向的磁盘 / `.mdd` CSS 内联为 `<style>`，
//!   并剔除 `<script>` 与 `<head>`/`<body>` 包裹标签；
//! * 把 `file://` 引用、正文相对 `<img src>`、`style` 属性 / 正文 `<style>`
//!   里的 CSS `url(...)`（含 `@font-face` 字体）统一转成 data URL；
//! * 追加词典目录的 `pandadict-override.css`。
//!
//! # 统一资源优先级（[`ResourceResolver`]）
//!
//! 每一种资源引用都走同一条查找链：
//!
//! 1. **canonical mdx 目录内的本地常规文件**：先清理 query/hash，再经
//!    [`resolve_contained_file`] 做目录约束（拒绝绝对路径 / `..` / `:` / 符号链接
//!    逃逸）并用 [`read_regular_file_limited`] 做大小上限；
//! 2. **`.mdd` 资源包**：把引用规整成 `\dir\name` 键后交给 [`MddSet::resource`]，
//!    由资源集按主包优先 / 固定卷序查找（卷序由 `MddSet` 维护）。
//!
//! # 预算与缓存
//!
//! * 每条词条一份 [`InlineBudget`]：CSS 文本与 data URL 各自计量。data URL 缓存
//!   **只复用编码结果**，每次出现仍按 data URL 长度扣减本条词条的预算，绝不绕过
//!   每次 HTML 的预算统计。
//! * 同一条词条内相同引用（`img/a.png`、`img/a.png?v=2`、`file://img/a.png`
//!   归一化后是同一个 key）只读盘 / 解包 / base64 **一次**，重复出现复用同一份
//!   `Arc<str>`。`LDOCE6 good` 的同一张 26KB 图片重复 558 次不再编码 558 次。
//! * 跨词条有一个有界的只读缓存：本地文件按 canonical 路径 + 长度 + mtime、
//!   MDD 按「mdx 目录 + 目录内全部 `.mdd` 文件签名 + 资源键」作为 key；文件变化
//!   即自然失效。缓存命中也照常扣除本次词条的预算。
//! * 单条资源上限：图片 4MB、字体 8MB（取消旧的 256KB 图标字体硬上限）；
//!   图片与字体共享 24MB 的 data URL 总预算。内联 CSS 中无法内联的相对
//!   `url(...)` 显式替换为 `none`，不留下悬空的相对路径。
//!
//! 安全：所有磁盘路径都经 [`resolve_contained_file`] 做目录约束与大小上限校验；
//! 写出的 HTML 最终还会由 `render::content::sanitize_html` 白名单净化。

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use base64::Engine;
use panda_dict::mdict::MddSet;

use crate::fsutil::{read_regular_file_limited, read_text_contained, resolve_contained_file};
use crate::sanitize;

// ────────────────────────────────────────────────────────────
// 资源大小上限（字节）
// ────────────────────────────────────────────────────────────

/// 单个磁盘 CSS 文件上限。
const MAX_CSS_FILE_BYTES: usize = 4 * 1024 * 1024;
/// `pandadict-override.css` 上限。
const MAX_OVERRIDE_CSS_BYTES: usize = 1024 * 1024;
/// 单张内联图片（本地 / mdd）上限。
const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
/// 单个内联字体（本地 / mdd）上限。
///
/// 旧实现把字体硬限制在 256KB（只够图标字体），导致 OALD 2024 等词典的主要
/// 正文/音标字体被跳过、内联 CSS 里留下相对 `url(fonts/…)` 永远 404。现在不再
/// 按「图标字体」大小写死，而是与图片共享总预算，由下面的总预算兜底。
const MAX_FONT_BYTES: usize = 8 * 1024 * 1024;
/// 读取一个资源时统一的字节上限（调用方再按图片 / 字体各自的上限二次校验）。
const MAX_RESOURCE_BYTES: usize = MAX_FONT_BYTES;
/// 单次查询结果里内联 CSS 的总预算。
const MAX_INLINE_CSS_BYTES: usize = 12 * 1024 * 1024;
/// 单次查询结果里内联图片/字体（data URL）的总预算。
const MAX_INLINE_DATA_BYTES: usize = 24 * 1024 * 1024;
/// 跨词条只读 data URL 缓存的总内存上限（超出时整体清空后重建）。
const MAX_SHARED_URL_CACHE_BYTES: usize = 48 * 1024 * 1024;

/// 一次词条处理里内联资源的总预算。
///
/// 每处理一条词条都新建一份；缓存命中不改变「按本次实际内联的数据长度扣减」的
/// 语义，避免不同查询的预算被缓存串用。
pub(crate) struct InlineBudget {
    pub(super) css_bytes: usize,
    pub(super) data_bytes: usize,
}

impl InlineBudget {
    pub(super) fn new() -> Self {
        Self {
            css_bytes: MAX_INLINE_CSS_BYTES,
            data_bytes: MAX_INLINE_DATA_BYTES,
        }
    }
}

// ────────────────────────────────────────────────────────────
// 资源 key 归一化 / MIME / data URL
// ────────────────────────────────────────────────────────────

/// 去掉资源引用里的 `?query` 与 `#hash`（词典常用 `?v=1`、`#iefix` 之类）。
fn strip_query_hash(raw: &str) -> &str {
    let cut = raw.find(['?', '#']).unwrap_or(raw.len());
    &raw[..cut]
}

/// 取文件扩展名（小写、去 query/hash）。`img/a.PNG?v=1` → `png`。
fn ext_of(name: &str) -> Option<String> {
    let name = strip_query_hash(name);
    let base = name.rsplit(['/', '\\']).next()?;
    let (_, ext) = base.rsplit_once('.')?;
    if ext.is_empty() || ext.len() > 16 {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// 扩展名对应的 MIME（覆盖图片、图标字体、正文 Web 字体等常见类型）。
fn mime_for_ext(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "apng" => "image/apng",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" | "cur" => "image/x-icon",
        "avif" => "image/avif",
        "tif" | "tiff" => "image/tiff",
        "css" => "text/css",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "ttc" | "otc" => "font/collection",
        "eot" => "application/vnd.ms-fontobject",
        _ => return None,
    })
}

/// 按文件头魔数嗅探 MIME（引用没有扩展名、或扩展名与内容不符时使用）。
fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("image/x-icon");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis") {
        return Some("image/avif");
    }
    if bytes.starts_with(b"wOFF") {
        return Some("font/woff");
    }
    if bytes.starts_with(b"wOF2") {
        return Some("font/woff2");
    }
    if bytes.starts_with(b"OTTO") {
        return Some("font/otf");
    }
    if bytes.starts_with(&[0x00, 0x01, 0x00, 0x00]) || bytes.starts_with(b"true") {
        return Some("font/ttf");
    }
    if bytes.starts_with(b"ttcf") {
        return Some("font/collection");
    }
    let head = &bytes[..bytes.len().min(1024)];
    let start = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(head.len());
    let h = &head[start..];
    if h.starts_with(b"<svg") || h.starts_with(b"<?xml") {
        let lower: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
        if lower.windows(4).any(|w| w == b"<svg") {
            return Some("image/svg+xml");
        }
    }
    None
}

/// 按扩展名 / 魔数决定 MIME；都识别不出时退回 `application/octet-stream`。
fn mime_for(name: &str, bytes: &[u8]) -> &'static str {
    if let Some(ext) = ext_of(name) {
        if let Some(m) = mime_for_ext(&ext) {
            return m;
        }
    }
    sniff_mime(bytes).unwrap_or("application/octet-stream")
}

/// 扩展名对应的单条资源上限：字体 8MB，其余（图片等）4MB。
fn cap_for_ref(name: &str) -> usize {
    match ext_of(name).as_deref() {
        Some("ttf" | "otf" | "woff" | "woff2" | "eot" | "ttc" | "otc") => MAX_FONT_BYTES,
        _ => MAX_IMAGE_BYTES,
    }
}

/// 把资源字节编成 data URL（MIME 由名称扩展名 + 魔数决定）。
fn encode_data_url(name: &str, bytes: &[u8]) -> Option<String> {
    let mime = mime_for(name, bytes);
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

/// 把任意引用规整成统一的资源 key（相对 mdx 目录的 `/` 路径）。
///
/// * `file://X`（以及 `file:///X`）去掉 scheme 与前导斜杠；
/// * 其它带 `:` 的（`data:` / `http:` / `https:` / `blob:` / `sound:` 等）不是可
///   内联的本地 / mdd 资源，返回 `None`（原样保留，交给净化层处理）；
/// * 去掉 `?query` / `#hash`，`\` 归一化为 `/`，去掉前导斜杠。
fn normalize_resource_ref(raw: &str) -> Option<String> {
    // Collins COBUILD 3rd（英英）用 U+001E / U+001F 包住 MDD 图标文件名，
    // 例如 `\x1e8CB0DC57.png\x1f`。它们只是词典的内部包裹符，真实资源键是
    // `\8CB0DC57.png`；不清理会让整部词典的发音/评级图标全部破图。
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(*c, '\u{001e}' | '\u{001f}'))
        .collect();
    let mut s = cleaned.trim();
    if s.as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"file://"))
    {
        s = &s[7..];
    } else if s.contains(':') {
        return None;
    }
    s = strip_query_hash(s);
    s = s.trim_start_matches(['/', '\\']);
    if s.is_empty() || s.contains(':') || s.contains('\0') {
        return None;
    }
    let mut s = s.replace('\\', "/");
    // OALDPE 等词典用 `./oa10simp/thumb.jpg` 引用 MDD 资源；去掉前置的
    // `./`，否则本地路径与 `\oa10simp\thumb.jpg` 的 MDD key 都对不上。
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_owned();
    }
    if s.is_empty() {
        return None;
    }
    Some(s)
}

// ────────────────────────────────────────────────────────────
// 跨词条只读 data URL 缓存（按文件签名 / mdd 签名失效）
// ────────────────────────────────────────────────────────────

#[derive(Clone)]
struct CachedDataUrl {
    url: Arc<str>,
    raw_len: usize,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum SharedKey {
    Local {
        path: String,
        len: u64,
        mtime: u128,
    },
    Mdd {
        dir: String,
        stem: String,
        sig: Vec<(String, u64, u128)>,
        key: String,
    },
}

#[derive(Default)]
struct SharedUrlCache {
    entries: HashMap<SharedKey, CachedDataUrl>,
    bytes: usize,
}

static SHARED_URL_CACHE: LazyLock<Mutex<SharedUrlCache>> =
    LazyLock::new(|| Mutex::new(SharedUrlCache::default()));

fn shared_get(key: &SharedKey) -> Option<CachedDataUrl> {
    SHARED_URL_CACHE.lock().ok()?.entries.get(key).cloned()
}

fn shared_put(key: SharedKey, value: CachedDataUrl) {
    let Ok(mut guard) = SHARED_URL_CACHE.lock() else {
        return;
    };
    let size = value.url.len();
    if size > MAX_SHARED_URL_CACHE_BYTES / 2 {
        return;
    }
    if guard.entries.contains_key(&key) {
        return;
    }
    if guard.bytes.saturating_add(size) > MAX_SHARED_URL_CACHE_BYTES {
        guard.entries.clear();
        guard.bytes = 0;
    }
    guard.bytes += size;
    guard.entries.insert(key, value);
}

fn file_mtime_nanos(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// 当前 mdx 目录内全部 `.mdd` 文件的名字 + 长度 + mtime（排序后的稳定签名）。
#[derive(Clone)]
struct MddScope {
    dir: String,
    /// 该目录内的 MDD 主文件名（不含 `.mdd` / 卷号后缀）。
    stem: String,
    sig: Vec<(String, u64, u128)>,
}

/// `Book.1.mdd` → `Book`；`Book.mdd` → `Book`；`my.dict.mdd` → `my.dict`。
fn mdd_group_stem(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    let without_ext = lower.strip_suffix(".mdd").unwrap_or(&lower);
    match without_ext.rsplit_once('.') {
        Some((stem, tail))
            if !stem.is_empty() && !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) =>
        {
            stem.to_owned()
        }
        _ => without_ext.to_owned(),
    }
}

fn mdd_scope_for(mdd: &MddSet) -> Option<MddScope> {
    let paths = mdd.paths();
    if paths.is_empty() {
        return None;
    }
    let mut sig = Vec::with_capacity(paths.len());
    let mut stems: Vec<String> = Vec::new();
    for path in paths {
        let name = path.file_name()?.to_string_lossy().into_owned();
        let stem = mdd_group_stem(&name);
        if !stems.contains(&stem) {
            stems.push(stem);
        }
        let meta = std::fs::metadata(path).ok()?;
        sig.push((name, meta.len(), file_mtime_nanos(&meta)));
    }
    // 同一个 MddSet 只对应一部词典（stem 一致）；不一致时放弃跨词条缓存。
    if stems.len() != 1 {
        return None;
    }
    sig.sort();
    Some(MddScope {
        dir: paths[0].parent()?.to_string_lossy().into_owned(),
        stem: stems.remove(0),
        sig,
    })
}

// ────────────────────────────────────────────────────────────
// ResourceResolver：统一本地优先 → MDD、预算与去重
// ────────────────────────────────────────────────────────────

/// 一次 `render_entry` 的资源解析上下文。
///
/// 持有 canonical mdx 目录、可选的 `&mut MddSet`、本条词条的 [`InlineBudget`] 与
/// 词条级缓存。所有资源种类（`<link>` CSS、`file://`、正文相对 `<img src>`、
/// CSS `url()` / `@font-face`）共用同一个实例，因此共享同一份预算、同一个缓存与
/// 同一套「本地常规文件优先，其次 MDD」的查找顺序。
pub(crate) struct ResourceResolver<'a> {
    canon_dir: Option<PathBuf>,
    mdd: Option<&'a mut MddSet>,
    budget: &'a mut InlineBudget,
    /// 归一化资源 key -> 编码结果（`None` 表示确认缺失 / 超单条上限）。
    cache: HashMap<String, Option<CachedDataUrl>>,
    /// `None` = 尚未计算；`Some(None)` = 目录内没有可用 mdd 签名。
    mdd_scope: Option<Option<MddScope>>,
    encodes: usize,
    shared_hits: usize,
}

impl<'a> ResourceResolver<'a> {
    /// 创建解析器。`dir` 会 `canonicalize`；失败（目录不存在等）时退化为
    /// 「只用 MDD」（如果提供了 mdd）。
    pub(crate) fn new(
        dir: Option<&Path>,
        mdd: Option<&'a mut MddSet>,
        budget: &'a mut InlineBudget,
    ) -> Self {
        Self {
            canon_dir: dir.and_then(|d| std::fs::canonicalize(d).ok()),
            mdd,
            budget,
            cache: HashMap::new(),
            mdd_scope: None,
            encodes: 0,
            shared_hits: 0,
        }
    }

    /// 本实例实际做过的 base64 编码次数（测试用来断言同资源只编码一次）。
    #[cfg(test)]
    pub(crate) fn encode_count(&self) -> usize {
        self.encodes
    }

    /// 命中跨词条只读缓存的次数（测试用）。
    #[cfg(test)]
    pub(crate) fn shared_hit_count(&self) -> usize {
        self.shared_hits
    }

    fn mdd_scope_cached(&mut self) -> Option<MddScope> {
        if self.mdd_scope.is_none() {
            let computed = self.mdd.as_deref().and_then(mdd_scope_for);
            self.mdd_scope = Some(computed);
        }
        self.mdd_scope.as_ref().and_then(Clone::clone)
    }

    /// 归一化 key 的 data URL（尚未扣预算）。结果进词条级缓存。
    fn lookup_data_url(&mut self, raw_ref: &str) -> Option<CachedDataUrl> {
        let key = normalize_resource_ref(raw_ref)?;
        if let Some(slot) = self.cache.get(&key) {
            return slot.clone();
        }
        let resolved = self.resolve_data_url(&key);
        self.cache.insert(key, resolved.clone());
        resolved
    }

    /// 取一个资源引用的 data URL，并按本次使用扣除 data 预算。
    ///
    /// 缓存命中也照样扣预算（缓存只省重复读盘 / 解包 / base64，不改变预算语义）。
    fn data_url_for_ref(&mut self, raw_ref: &str, cap: usize) -> Option<Arc<str>> {
        let cached = self.lookup_data_url(raw_ref)?;
        if cached.raw_len > cap {
            return None;
        }
        if cached.url.len() > self.budget.data_bytes {
            return None;
        }
        self.budget.data_bytes -= cached.url.len();
        Some(cached.url.clone())
    }

    /// 真正解析一个归一化 key：本地常规文件优先，其次（有序）MDD。
    fn resolve_data_url(&mut self, key: &str) -> Option<CachedDataUrl> {
        // 1) canonical mdx 目录内本地常规文件（query/hash 已在 key 中剥离）。
        if let Some(dir) = self.canon_dir.clone() {
            if let Some(path) = resolve_contained_file(&dir, key, MAX_RESOURCE_BYTES) {
                let local_key = std::fs::metadata(&path).ok().map(|meta| SharedKey::Local {
                    path: path.to_string_lossy().into_owned(),
                    len: meta.len(),
                    mtime: file_mtime_nanos(&meta),
                });
                if let Some(ref sk) = local_key {
                    if let Some(hit) = shared_get(sk) {
                        self.shared_hits += 1;
                        return Some(hit);
                    }
                }
                if let Some(bytes) = read_regular_file_limited(&path, MAX_RESOURCE_BYTES) {
                    if let Some(encoded) = encode_data_url(key, &bytes) {
                        self.encodes += 1;
                        let cached = CachedDataUrl {
                            url: Arc::from(encoded),
                            raw_len: bytes.len(),
                        };
                        if let Some(sk) = local_key {
                            shared_put(sk, cached.clone());
                        }
                        return Some(cached);
                    }
                }
            }
        }

        // 2) 有序 MDD（`MddSet::resource` 负责主包优先 / 卷序）。
        if self.mdd.is_some() {
            let mdd_key = mdd_key_for_ref(key);
            let scope = self.mdd_scope_cached();
            let shared_key = scope.as_ref().map(|sc| SharedKey::Mdd {
                dir: sc.dir.clone(),
                stem: sc.stem.clone(),
                sig: sc.sig.clone(),
                key: mdd_key.clone(),
            });
            if let Some(ref sk) = shared_key {
                if let Some(hit) = shared_get(sk) {
                    self.shared_hits += 1;
                    return Some(hit);
                }
            }
            let bytes = match self.mdd.as_deref_mut() {
                Some(m) => m.resource(&mdd_key).ok().flatten(),
                None => None,
            };
            if let Some(bytes) = bytes {
                if bytes.len() <= MAX_RESOURCE_BYTES {
                    if let Some(encoded) = encode_data_url(key, &bytes) {
                        self.encodes += 1;
                        let cached = CachedDataUrl {
                            url: Arc::from(encoded),
                            raw_len: bytes.len(),
                        };
                        if let Some(sk) = shared_key {
                            shared_put(sk, cached.clone());
                        }
                        return Some(cached);
                    }
                }
            }
        }
        None
    }

    // ────────────────────────────────────────────────────────
    // <link rel="stylesheet"> → <style>，并剔除 script / 包裹标签
    // ────────────────────────────────────────────────────────

    /// 把词条 HTML 里指向词典目录 / `.mdd` 的外链样式表内联为 `<style>`，并剔除
    /// 脚本与 `<head>`/`<body>` 包裹标签。内联 CSS 里的 `file://` 与相对
    /// `url(...)`（图片、字体）会一并经统一解析器处理（共享本条词条预算）。
    #[must_use]
    pub(crate) fn inline_stylesheets(&mut self, html: &str) -> String {
        let mut out = String::with_capacity(html.len());
        let bytes = html.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                // 整段非标签内容按字符串切片原样复制（保持 UTF-8 完整）。
                let next = html[i..].find('<').map_or(bytes.len(), |p| i + p);
                out.push_str(&html[i..next]);
                i = next;
                continue;
            }
            // 注释原样保留
            if html[i..].starts_with("<!--") {
                let Some(end) = html[i..].find("-->") else {
                    out.push_str(&html[i..]);
                    break;
                };
                out.push_str(&html[i..i + end + 3]);
                i += end + 3;
                continue;
            }
            let Some(tag_end) = find_tag_end(html, i) else {
                out.push_str(&html[i..]);
                break;
            };
            let tag = &html[i + 1..tag_end];
            let name = tag_name(tag);

            match name.as_str() {
                "link" => {
                    let is_css = attr_value(tag, "rel")
                        .is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet"));
                    if is_css {
                        if let Some(href) = attr_value(tag, "href") {
                            if let Some(css) = self.load_stylesheet(&href) {
                                self.emit_inlined_css(&css, &mut out);
                            }
                        }
                        // href 解析失败则丢弃该 link（不输出）
                    }
                    // 非样式表 link（如 icon 等）直接丢弃
                    i = tag_end + 1;
                    continue;
                }
                "script" => {
                    // 跳过整个 <script>…</script> 块
                    let rest = &html[tag_end + 1..];
                    match rest.to_ascii_lowercase().find("</script>") {
                        Some(e) => {
                            i = tag_end + 1 + e + "</script>".len();
                        }
                        None => break,
                    }
                    continue;
                }
                "head" | "/head" | "body" | "/body" => {
                    // 剥离包裹标签，保留其内部内容
                    i = tag_end + 1;
                    continue;
                }
                _ => {
                    out.push_str(&html[i..=tag_end]);
                }
            }
            i = tag_end + 1;
        }
        out
    }

    /// 读取 `<link href>` 对应的 CSS 文本：本地常规文件优先 → MDD → 目录/mdd 兜底。
    fn load_stylesheet(&mut self, href: &str) -> Option<String> {
        let mut cleaned = href.trim();
        if let Some(rest) = cleaned.strip_prefix("file://") {
            cleaned = rest;
        }
        cleaned = strip_query_hash(cleaned);
        cleaned = cleaned.trim_start_matches(['/', '\\']);
        let cleaned = cleaned.replace('\\', "/");
        if cleaned.is_empty() {
            return None;
        }
        let dir = self.canon_dir.clone();
        // 1) 本地常规文件（受控：canonical 目录内、常规文件、大小上限）。
        let mut css = dir
            .as_ref()
            .and_then(|d| read_text_contained(d, &cleaned, MAX_CSS_FILE_BYTES));
        // 2) MDD 资源。
        if css.is_none() {
            css = match self.mdd.as_deref_mut() {
                Some(m) => mdd_css_for_ref(m, &cleaned),
                None => None,
            };
        }
        // 3) 兜底：词条引用的名字与真实文件名不一致（Vocabulary.com 等）。
        if css.is_none() {
            css = dir.as_ref().and_then(|d| fallback_disk_css(d));
        }
        if css.is_none() {
            css = match self.mdd.as_deref_mut() {
                Some(m) => fallback_mdd_css(m),
                None => None,
            };
        }
        css
    }

    /// 解析一份 CSS 文本里的引用并尽量内联进 `<style>`（受 css/data 预算约束）。
    fn emit_inlined_css(&mut self, css: &str, out: &mut String) {
        if css.len() > self.budget.css_bytes {
            return;
        }
        let saved_data = self.budget.data_bytes;
        let resolved = self.resolve_file_refs(css);
        let resolved = self.resolve_css_urls(&resolved);
        if resolved.len() > self.budget.css_bytes {
            // CSS 放不下：回滚这份 CSS 为解析资源预扣的 data 预算，也不输出它。
            self.budget.data_bytes = saved_data;
            return;
        }
        self.budget.css_bytes -= resolved.len();
        out.push_str("<style>");
        out.push_str(&resolved);
        out.push_str("</style>");
    }

    // ────────────────────────────────────────────────────────
    // file:// 引用
    // ────────────────────────────────────────────────────────

    /// 把文本（HTML 或 CSS）里的 `file://<path>` 引用替换为 data URL。
    ///
    /// 每个引用先查 canonical mdx 目录内本地文件，再查 MDD；资源不存在、超过
    /// 大小上限或预算耗尽时保留原始引用（不会崩溃、不会错位）。
    pub(crate) fn resolve_file_refs(&mut self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut remaining = s;
        loop {
            match remaining.find("file://") {
                Some(pos) => {
                    out.push_str(&remaining[..pos]);
                    let after = &remaining[pos + "file://".len()..];
                    let end = after
                        .find(|c: char| {
                            matches!(c, '"' | '\'' | ')' | '<' | '>' | ' ' | '\n' | '\r' | '\t')
                        })
                        .unwrap_or(after.len());
                    let ref_str = &after[..end];
                    let raw = &remaining[pos..pos + "file://".len() + end];
                    match self.data_url_for_ref(raw, cap_for_ref(ref_str)) {
                        Some(url) => out.push_str(&url),
                        None => {
                            out.push_str("file://");
                            out.push_str(ref_str);
                        }
                    }
                    remaining = &after[end..];
                }
                None => {
                    out.push_str(remaining);
                    break;
                }
            }
        }
        out
    }

    // ────────────────────────────────────────────────────────
    // 正文相对 <img src>
    // ────────────────────────────────────────────────────────

    /// 处理正文用**相对路径**引用的图片（无 `file://` 协议）。
    ///
    /// 支持单 / 双引号 `src`、带目录的相对路径（LDOCE 6th 的
    /// `src="img/spkr_r.png"`）与 `?query` / `#hash`；每个引用先查 canonical mdx
    /// 目录内本地常规文件，再查 MDD。`data:` / `http:` 等带协议的地址与
    /// protocol-relative `//host/...` 原样保留。
    pub(crate) fn resolve_relative_images(&mut self, s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = String::with_capacity(s.len());
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                let next = s[i..].find('<').map_or(bytes.len(), |p| i + p);
                out.push_str(&s[i..next]);
                i = next;
                continue;
            }
            if s[i..].starts_with("<!--") {
                if let Some(e) = s[i..].find("-->") {
                    out.push_str(&s[i..i + e + 3]);
                    i += e + 3;
                    continue;
                }
                out.push_str(&s[i..]);
                break;
            }
            let Some(end) = find_tag_end(s, i) else {
                out.push_str(&s[i..]);
                break;
            };
            let tag = &s[i..=end];
            let inner = &s[i + 1..end];
            let is_close = inner.trim_start().starts_with('/');
            let name = tag_name(inner);
            if name == "img" && !is_close {
                // 资源内联后 src 变成 data: URL，词典原来基于 src 路径的属性选择器
                // （例如 LDOCE6 的 img[src*="spkr_"]）会失配。把原始引用另存为
                // data-orig-src，供应用自己的兼容样式恢复字号、对齐等规则。
                // ODE Living 的配图只写 `<img base64="data:image/...">`，由原脚本
                // 把属性搬到 src。白名单不允许任意 base64 属性，因此在净化前先
                // 提升为正常的 src；只接受 data:image/，其它值一律不处理。
                let promoted = if attr_value(tag, "src").is_none() {
                    attr_value(tag, "base64")
                        .map(|v| v.trim().to_owned())
                        .filter(|v| {
                            v.get(..11)
                                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:image/"))
                        })
                        .map(|v| append_named_attribute(tag, "src", &v))
                } else {
                    None
                };
                let tag = promoted.as_deref().unwrap_or(tag);
                let mut original: Option<String> = None;
                let rewritten = rewrite_attrs(tag, "src", |val| {
                    let replaced = self.rewrite_img_src(val);
                    if replaced != val && original.is_none() {
                        // data-orig-src 只用于兼容样式，不保存 Collins3 的控制包裹符。
                        original = Some(
                            val.chars()
                                .filter(|c| !matches!(*c, '\u{001e}' | '\u{001f}'))
                                .collect(),
                        );
                    }
                    replaced
                });
                match original {
                    Some(src) => {
                        out.push_str(&append_tag_attribute(&rewritten, "data-orig-src", &src))
                    }
                    None => out.push_str(&rewritten),
                }
                i = end + 1;
            } else if (name == "script" || name == "style") && !is_close {
                // script/style 的原始文本内容不解析标签；整块复制。
                out.push_str(tag);
                let after = end + 1;
                let close_needle = format!("</{name}");
                if let Some(rel) = find_ascii_ci(&s[after..], &close_needle) {
                    let close_start = after + rel;
                    if let Some(close_end) = find_tag_end(s, close_start) {
                        out.push_str(&s[after..=close_end]);
                        i = close_end + 1;
                    } else {
                        out.push_str(&s[after..]);
                        break;
                    }
                } else {
                    out.push_str(&s[after..]);
                    break;
                }
            } else {
                out.push_str(tag);
                i = end + 1;
            }
        }
        out
    }

    fn rewrite_img_src(&mut self, val: &str) -> String {
        let t = val.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with("//") || t.contains(':') {
            return val.to_owned();
        }
        match self.data_url_for_ref(t, MAX_IMAGE_BYTES) {
            Some(url) => url.to_string(),
            None => val.to_owned(),
        }
    }

    // ────────────────────────────────────────────────────────
    // CSS url(...)（含 @font-face 字体），正文 style 属性 / <style> 也走这里
    // ────────────────────────────────────────────────────────

    /// 处理整段 HTML：`<style>` 块内容与标签的 `style="…"` 属性都经
    /// [`Self::resolve_css_urls`]；其余原样。`<script>`/`<style>` 的原始文本不
    /// 会被当成标签解析。
    pub(crate) fn resolve_css_in_html(&mut self, html: &str) -> String {
        let bytes = html.as_bytes();
        let mut out = String::with_capacity(html.len());
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                let next = html[i..].find('<').map_or(bytes.len(), |p| i + p);
                out.push_str(&html[i..next]);
                i = next;
                continue;
            }
            if html[i..].starts_with("<!--") {
                if let Some(e) = html[i..].find("-->") {
                    out.push_str(&html[i..i + e + 3]);
                    i += e + 3;
                    continue;
                }
                out.push_str(&html[i..]);
                break;
            }
            let Some(end) = find_tag_end(html, i) else {
                out.push_str(&html[i..]);
                break;
            };
            let tag = &html[i..=end];
            let inner = &html[i + 1..end];
            let is_close = inner.trim_start().starts_with('/');
            let name = tag_name(inner);
            if name == "style" && !is_close {
                out.push_str(tag);
                let after = end + 1;
                match find_ascii_ci(&html[after..], "</style") {
                    Some(rel) => {
                        let close_start = after + rel;
                        let css = &html[after..close_start];
                        let resolved = self.resolve_css_urls(css);
                        out.push_str(&resolved);
                        i = close_start;
                    }
                    None => {
                        let resolved = self.resolve_css_urls(&html[after..]);
                        out.push_str(&resolved);
                        break;
                    }
                }
            } else if name == "script" && !is_close {
                out.push_str(tag);
                let after = end + 1;
                match find_ascii_ci(&html[after..], "</script") {
                    Some(rel) => {
                        let close_start = after + rel;
                        if let Some(close_end) = find_tag_end(html, close_start) {
                            out.push_str(&html[after..=close_end]);
                            i = close_end + 1;
                        } else {
                            out.push_str(&html[after..]);
                            break;
                        }
                    }
                    None => {
                        out.push_str(&html[after..]);
                        break;
                    }
                }
            } else {
                let rewritten = rewrite_attrs(tag, "style", |val| self.resolve_css_urls(val));
                out.push_str(&rewritten);
                i = end + 1;
            }
        }
        out
    }

    /// 把 CSS 里的 `url(...)` 引用转成 data URL（本地常规文件优先，其次 MDD）。
    ///
    /// * 图片 / 字体 / 任何相对引用都会尝试解析；`@font-face` 字体不再有 256KB
    ///   硬上限，只受单条 8MB 与总预算约束；
    /// * `data:` / `http(s):` / `blob:` 等已有协议、`#fragment`、protocol-relative
    ///   `//host/...` 原样保留；
    /// * 相对 / `file://` 引用解析失败或超限时，整个 `url(...)` token 替换为
    ///   `none`，**不留下悬空的相对路径**（内联 CSS 的基准 URL 已变成应用 origin）。
    pub(crate) fn resolve_css_urls(&mut self, css: &str) -> String {
        let mut out = String::with_capacity(css.len());
        let mut i = 0usize;
        while let Some(rel) = find_ascii_ci(&css[i..], "url(") {
            let start = i + rel;
            // 函数名边界：`myurl(` / `--url(` 不是 url() 函数。
            let prev_ok = start == 0 || {
                let b = css.as_bytes()[start - 1];
                !(b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80)
            };
            if !prev_ok {
                out.push_str(&css[i..start + 4]);
                i = start + 4;
                continue;
            }
            let Some(close_off) = css_url_close(&css[start + 4..]) else {
                out.push_str(&css[i..]);
                return out;
            };
            let close = start + 4 + close_off;
            let token = &css[start..=close];
            let inner = &css[start + 4..close];
            let trimmed = inner.trim();
            let value = if trimmed.len() >= 2
                && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
                    || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
            {
                &trimmed[1..trimmed.len() - 1]
            } else {
                trimmed
            };
            out.push_str(&css[i..start]);

            let is_file = value
                .as_bytes()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"file://"));
            if value.is_empty() || value.starts_with('#') || value.starts_with("//") {
                out.push_str(token);
            } else if is_file || !value.contains(':') {
                match self.data_url_for_ref(value, cap_for_ref(value)) {
                    Some(url) => {
                        // 输出为无引号 url(data:...)：base64 / MIME 字符都合法，且
                        // 放进 style="…" 属性时不会因引号嵌套截断 HTML 属性。
                        out.push_str("url(");
                        out.push_str(&url);
                        out.push(')');
                    }
                    // 解析失败 / 单条超限 / 预算耗尽：不能把相对路径留在内联 CSS 里。
                    None => out.push_str("none"),
                }
            } else {
                // data: / http: / https: / blob: 等：原样保留，交给净化层判定。
                out.push_str(token);
            }
            i = close + 1;
        }
        out.push_str(&css[i..]);
        out
    }
}

// ────────────────────────────────────────────────────────────
// HTML / CSS 文本扫描辅助
// ────────────────────────────────────────────────────────────

/// 从 `s[lt] == '<'` 起找到闭合的 `>`（跳过引号里的 `>`）。返回 `>` 的字节下标。
fn find_tag_end(s: &str, lt: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = lt + 1;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => {
                if c == b'"' || c == b'\'' {
                    quote = Some(c);
                } else if c == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

/// ASCII 大小写无关的子串查找，返回字节下标。
fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

/// 从 `url(` 之后扫描到配对的 `)`（尊重引号与反斜杠转义），返回 `)` 的相对下标。
fn css_url_close(after: &str) -> Option<usize> {
    let b = after.as_bytes();
    let mut j = 0usize;
    while j < b.len() && b[j].is_ascii_whitespace() {
        j += 1;
    }
    if j < b.len() && (b[j] == b'"' || b[j] == b'\'') {
        let q = b[j];
        j += 1;
        while j < b.len() {
            let c = b[j];
            if c == b'\\' {
                j = (j + 2).min(b.len());
                continue;
            }
            if c == q {
                j += 1;
                break;
            }
            j += 1;
        }
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b')' {
            return Some(j);
        }
    }
    let mut k = j;
    while k < b.len() {
        if b[k] == b'\\' {
            k = (k + 2).min(b.len());
            continue;
        }
        if b[k] == b')' {
            return Some(k);
        }
        k += 1;
    }
    None
}

/// 在起始标签闭合前追加一个经过属性值转义的静态属性（指定完整属性名）。
fn append_named_attribute(tag: &str, name: &str, value: &str) -> String {
    let Some(gt) = tag.rfind('>') else {
        return tag.to_owned();
    };
    let mut pos = gt;
    if pos > 0 && tag.as_bytes()[pos - 1] == b'/' {
        pos -= 1;
    }
    while pos > 0 && tag.as_bytes()[pos - 1].is_ascii_whitespace() {
        pos -= 1;
    }
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    let mut out = String::with_capacity(tag.len() + name.len() + escaped.len() + 5);
    out.push_str(&tag[..pos]);
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&escaped);
    out.push('"');
    out.push_str(&tag[pos..]);
    out
}

/// 在起始标签闭合前追加一个经过属性值转义的静态 `data-*` 属性。
fn append_tag_attribute(tag: &str, name: &str, value: &str) -> String {
    append_named_attribute(
        tag,
        &format!("data-{}", name.trim_start_matches("data-")),
        value,
    )
}

/// 重写标签里某个属性的值（大小写无关的属性名；支持单/双引号与无引号值）。
///
/// 只替换值本身（保留原引号与属性顺序），`replace` 返回新值；其它字节原样复制。
fn rewrite_attrs(tag: &str, attr: &str, mut replace: impl FnMut(&str) -> String) -> String {
    let bytes = tag.as_bytes();
    if bytes.first() != Some(&b'<') {
        return tag.to_owned();
    }
    let mut out = String::with_capacity(tag.len());
    let mut j = 1usize;
    while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' && bytes[j] != b'/'
    {
        j += 1;
    }
    out.push_str(&tag[..j]);
    let mut i = j;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'>' {
            out.push_str(&tag[i..]);
            return out;
        }
        if c == b'/' || c.is_ascii_whitespace() {
            out.push(c as char);
            i += 1;
            continue;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &tag[name_start..i];
        out.push_str(name);
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            out.push(bytes[i] as char);
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        out.push('=');
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            out.push(bytes[i] as char);
            i += 1;
        }
        if i >= bytes.len() {
            return out;
        }
        let is_target = name.eq_ignore_ascii_case(attr);
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            out.push(q as char);
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            let val = &tag[val_start..i];
            if is_target {
                out.push_str(&replace(val));
            } else {
                out.push_str(val);
            }
            if i < bytes.len() {
                out.push(q as char);
                i += 1;
            }
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            let val = &tag[val_start..i];
            if is_target {
                out.push_str(&replace(val));
            } else {
                out.push_str(val);
            }
        }
    }
    out
}

/// 取标签名（去掉属性、斜杠与 `>`），统一小写。
fn tag_name(tag: &str) -> String {
    let t = tag.trim_start_matches('/').trim();
    let end = t
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(t.len());
    t[..end].to_ascii_lowercase()
}

/// 取标签属性值：兼容 `rel="stylesheet"`、`href='X'`、`href=X`。
fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let name_l = name.to_ascii_lowercase();
    let needle = format!("{name_l}=");
    let mut search = 0usize;
    loop {
        let rel = lower[search..].find(&needle)? + search;
        // 确保属性名前是空白或行首，避免匹配到子串（如 "rel=" 出现在 "data-rel="）
        if rel > 0 {
            let prev = lower.as_bytes()[rel - 1];
            // 属性之间理论上要有空白，但不少词典生成的 HTML 粘连成
            // `rel="stylesheet"href="v.css"`（引号后直接跟下一个属性名），
            // 浏览器容错接受，这里也必须接受——否则整份 CSS 会被当成没有 href 而丢弃。
            if !prev.is_ascii_whitespace() && prev != b'(' && prev != b'"' && prev != b'\'' {
                search = rel + needle.len();
                continue;
            }
        }
        let mut j = rel + needle.len();
        // 跳过 = 后的空白
        while j < lower.len() && lower.as_bytes()[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= lower.len() {
            return None;
        }
        let b = lower.as_bytes()[j];
        return match b {
            b'"' | b'\'' => {
                let quote = b;
                j += 1;
                let start = j;
                while j < lower.len() && lower.as_bytes()[j] != quote {
                    j += 1;
                }
                Some(tag[start..j].to_string())
            }
            _ => {
                let start = j;
                while j < lower.len()
                    && !lower.as_bytes()[j].is_ascii_whitespace()
                    && lower.as_bytes()[j] != b'>'
                {
                    j += 1;
                }
                Some(tag[start..j].to_string())
            }
        };
    }
}

// ────────────────────────────────────────────────────────────
// `.mdd` 资源键 / CSS 取回 / 兜底
// ────────────────────────────────────────────────────────────

/// 把 HTML/CSS 里的资源引用规整成 `.mdd` 资源键（`\COLImg\a.jpg`）。
///
/// 接受 `file://COLImg/a.jpg`、`sound://COLmp3/a.mp3`、`COLImg/a.jpg`、`/COLImg/a.jpg`
/// 等写法，统一去掉 scheme 与首斜杠、把 `/` 换成 `\`，并补上前导 `\`。
pub(crate) fn mdd_key_for_ref(r: &str) -> String {
    let s = r
        .strip_prefix("file://")
        .or_else(|| r.strip_prefix("sound://"))
        .unwrap_or(r);
    // 去掉 `?query` / `#hash`（Windows 资源名不允许这些字符，不可能是真实键）。
    let s = strip_query_hash(s);
    let s = s.trim_start_matches(['/', '\\']);
    let s = s.replace('/', "\\");
    let s = s.trim_start_matches('\\');
    format!("\\{s}")
}

/// 百分号解码。只按 URL 路径语义解码 `%HH` 字节，不把 `+` 当空格。
/// 非法转义原样保留；解码结果不是合法 UTF-8 时返回 `None`。
fn percent_decode(input: &str) -> Option<String> {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high << 4) | low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// 把已按 URL 语义解码的路径规整成 MDD 资源键；与 `mdd_key_for_ref` 不同，
/// 这里不会把解码后得到的 `#` 当作 fragment 截断（例如 `_word#_gbs_1.mp3`）。
fn mdd_key_from_decoded_path(path: &str) -> Option<String> {
    let s = path.trim().trim_start_matches(['/', '\\']);
    if s.is_empty() {
        return None;
    }
    let s = s.replace('/', "\\");
    Some(format!("\\{}", s.trim_start_matches('\\')))
}

/// 声音资源键的候选列表（按尝试顺序）：
/// 1. 原 `mdd_key_for_ref` 结果（保留对多数词典完全兼容）；
/// 2. 去掉 URL 的 query/fragment 后百分号解码的路径（`%23` → 键里的 `#`）；
/// 3. 保留字面 `#` 的百分号解码路径（有些 MDX 不转义资源名里的 `#`）；
/// 4. 前三个候选中以 `.ogg` 结尾的项再补一个 `.mp3` 版本——OALDPE 的示例
///    音频链接写 `.ogg`，但离线 MDD 实际存的是 `.mp3`。
///
/// 调用方按顺序取第一个真正存在于 MDD 的资源即可。
pub(crate) fn sound_resource_candidates(raw_ref: &str) -> Vec<String> {
    fn push_unique(out: &mut Vec<String>, value: String) {
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    let raw = raw_ref.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let stripped = raw
        .strip_prefix("sound://")
        .or_else(|| raw.strip_prefix("audio://"))
        .or_else(|| raw.strip_prefix("file://"))
        .unwrap_or(raw)
        .trim();
    if stripped.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    push_unique(&mut out, mdd_key_for_ref(raw));

    // 标准 URL：query/fragment 不属于文件名；先截断再解码。
    let base = strip_query_hash(stripped);
    if let Some(decoded) = percent_decode(base) {
        if let Some(key) = mdd_key_from_decoded_path(&decoded) {
            push_unique(&mut out, key);
        }
    }
    // 容错：有些词典把字面 # 直接写进资源名而没有编码；若它是真正 fragment，
    // 上面的 base 候选已经先尝试过。
    let no_query = stripped.split_once('?').map_or(stripped, |(path, _)| path);
    if let Some(decoded) = percent_decode(no_query) {
        if let Some(key) = mdd_key_from_decoded_path(&decoded) {
            push_unique(&mut out, key);
        }
    }

    let existing = out.clone();
    for key in existing {
        if key.len() >= 4 && key.as_bytes()[key.len() - 4..].eq_ignore_ascii_case(b".ogg") {
            let mut alt = key[..key.len() - 4].to_owned();
            alt.push_str(".mp3");
            push_unique(&mut out, alt);
        }
    }
    out
}

/// 从 `.mdd` 取回一个 CSS 文本（带大小上限）。
fn mdd_css_for_ref(m: &mut MddSet, href: &str) -> Option<String> {
    let key = mdd_key_for_ref(href);
    let bytes = m.resource(&key).ok().flatten()?;
    if bytes.len() > MAX_CSS_FILE_BYTES {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 词典目录下的 `.css` 兜底：词条 `<link>` 引用的文件名与真实文件不一致时
/// （如 Vocabulary.com 词条引用 `v.css`，磁盘实际是 `Vocabulary.com Dictionary.css`）。
/// 规则：目录里只有一个 `.css` 直接用；多个时优先「与某个 `.mdx` 同 stem」的。
///
/// 每个候选文件都经 [`read_text_contained`] 校验（防止符号链接指到目录外）。
#[must_use]
fn fallback_disk_css(mdx_dir: &Path) -> Option<String> {
    let canon_dir = std::fs::canonicalize(mdx_dir).ok()?;
    let mut css_files: Vec<PathBuf> = std::fs::read_dir(&canon_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("css")))
        .collect();
    if css_files.is_empty() {
        return None;
    }
    css_files.sort();
    let read_css = |p: &Path| -> Option<String> {
        let name = p.file_name()?.to_str()?;
        read_text_contained(&canon_dir, name, MAX_CSS_FILE_BYTES)
    };
    if css_files.len() == 1 {
        return read_css(&css_files[0]);
    }
    // 多个时：优先与某 .mdx 同 stem；其次按文件名顺序取第一个可读的
    let mdx_stems: Vec<String> = std::fs::read_dir(&canon_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mdx")))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .collect();
    for p in &css_files {
        let Some(stem) = p.file_stem() else { continue };
        let stem = stem.to_string_lossy().to_lowercase();
        if mdx_stems.contains(&stem) {
            if let Some(css) = read_css(p) {
                return Some(css);
            }
        }
    }
    css_files.iter().find_map(|p| read_css(p))
}

/// mdd 内的 `.css` 兜底（同名回退失败后）：取第一个 `.css` 资源。
#[must_use]
fn fallback_mdd_css(m: &mut MddSet) -> Option<String> {
    // 只扫主包：CSS 一般就在主包里，不必为列目录去打开 GB 级的音频分卷
    let keys = m.primary_keys()?;
    for k in keys {
        if k.to_ascii_lowercase().ends_with(".css") {
            if let Ok(Some(b)) = m.resource(&k) {
                if b.len() <= MAX_CSS_FILE_BYTES {
                    return Some(String::from_utf8_lossy(&b).into_owned());
                }
            }
        }
    }
    None
}

/// 追加词典目录下的自定义覆盖样式 `pandadict-override.css`（若存在）。
///
/// 该文件由用户放在 `.mdx` 同目录（如 AHD 4th 的排版重写），内容以
/// `<style>` 追加在所有词典样式与 `APP_OVERRIDE_CSS` **之后**，优先级最高，
/// 可完全重写词典默认外观。文件不存在、为空或超出大小上限时原样返回。
/// 读取受目录约束（防符号链接逃逸），内容再经 CSS 净化。
pub(crate) fn append_dir_override(html: &str, dir: Option<&Path>) -> String {
    let Some(d) = dir else {
        return html.to_owned();
    };
    let Ok(canon) = std::fs::canonicalize(d) else {
        return html.to_owned();
    };
    match read_text_contained(&canon, "pandadict-override.css", MAX_OVERRIDE_CSS_BYTES) {
        Some(css) if !css.trim().is_empty() => {
            let css = sanitize::sanitize_css(&css);
            format!("{html}<style>{css}</style>")
        }
        _ => html.to_owned(),
    }
}

// ────────────────────────────────────────────────────────────
// 兼容用的单步自由函数（MDD-only；新代码请用 ResourceResolver）
// ────────────────────────────────────────────────────────────

/// 兼容旧调用点的单步封装：`inline_stylesheets(mdx_dir, mdd, html, budget)`。
#[must_use]
#[allow(dead_code)]
pub(crate) fn inline_stylesheets(
    mdx_dir: &Path,
    mdd: Option<&mut MddSet>,
    html: &str,
    budget: &mut InlineBudget,
) -> String {
    let mut resolver = ResourceResolver::new(Some(mdx_dir), mdd, budget);
    resolver.inline_stylesheets(html)
}

/// 兼容旧调用点的单步封装（没有 mdx 目录参数，只能查 MDD）。
///
/// 渲染管线（`render_entry`）已经改用 [`ResourceResolver`] 来做「本地优先 → MDD」。
#[allow(dead_code)]
pub(crate) fn resolve_file_refs(mdd: &mut MddSet, s: &str, budget: &mut usize) -> String {
    let mut b = InlineBudget {
        css_bytes: 0,
        data_bytes: *budget,
    };
    let out = {
        let mut resolver = ResourceResolver::new(None, Some(mdd), &mut b);
        resolver.resolve_file_refs(s)
    };
    *budget = b.data_bytes;
    out
}

/// 兼容旧调用点的单步封装（没有 mdx 目录参数，只能查 MDD）。
#[allow(dead_code)]
pub(crate) fn resolve_relative_images(mdd: &mut MddSet, s: &str, budget: &mut usize) -> String {
    let mut b = InlineBudget {
        css_bytes: 0,
        data_bytes: *budget,
    };
    let out = {
        let mut resolver = ResourceResolver::new(None, Some(mdd), &mut b);
        resolver.resolve_relative_images(s)
    };
    *budget = b.data_bytes;
    out
}

#[cfg(test)]
mod tests;
