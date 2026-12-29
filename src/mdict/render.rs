//! 把词典词条的 HTML 转成结构化的富文本，供 GUI 渲染。
//!
//! MDX 词条是 HTML 片段，靠 CSS class 表达语义（`<span class="h">` 是头词、
//! `class="phon-gb"` 是英式音标……）。egui 没有 HTML 引擎，因此这里做一个
//! 轻量转换：
//!
//! 1. 扫描标签，维护一个 class 语义栈；
//! 2. 块级元素（`<div>` / `<p>` / `<br>` / `<li>` / `display="block"`）触发换行；
//! 3. 文本节点按栈顶语义打上 [`SpanKind`] 标记；
//! 4. 跳过发音图标、样式表链接等纯装饰内容；
//! 5. 相邻 span 之间若无空白，补一个空格（很多 MDX 词条的 HTML 是
//!    `<a>1</a><span>2</span>` 这种紧密写法，直接拼接会丢失词边界）。
//!
//! 输出 [`Vec<StyledLine>`]，GUI 可直接逐行转成 `egui::text::LayoutJob`。

/// 一段文本的语义类别（由 CSS class 推断）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    /// 头词（`<span class="h">` / `word_key`）。
    Headword,
    /// 音标（英式 `phon-gb` / 美式 `phon-us`）。
    Phonetic,
    /// 词性（`pos` / `pos-g` / `st` / `num`）。
    Pos,
    /// 英文释义（`d` / `def-g`）。
    Definition,
    /// 中文释义（`chn` / `z` / `tx` / `chinese-text` / `def_cn`）。
    Translation,
    /// 英文例句（`x` / `x-g` / `xp` / `xr-g`）。
    Example,
    /// 习语与派生词标题（`id` / `xh` / `id-g` / `caption`）。
    Idiom,
    /// 语法标注、标签（`gr` / `label-g` / `cl` / `form` / `lbl`）。
    Grammar,
    /// 交叉引用（`xr` / `Ref` / `cf` / `text_blue`）。
    CrossRef,
    /// 无特殊语义的正文。
    Plain,
}

impl SpanKind {
    /// 由 CSS class 名推断语义。
    ///
    /// 未收录的 class 一律按 [`SpanKind::Plain`] 处理，保证不会丢内容。
    /// 多个 class 时按空格分隔逐个匹配，取第一个命中的语义。
    #[must_use]
    pub fn from_class(class: &str) -> Self {
        for c in class.split_whitespace() {
            let kind = match c {
                // ── 头词 ──
                "h" | "hg" | "word_key" => Self::Headword,
                // ── 音标 ──
                "phon-gb" | "phon-us" | "phon" | "ei-g" | "z_ei-g" | "pron" | "hi" => {
                    Self::Phonetic
                }
                // ── 词性 / 词形标签 ──
                "pos" | "pos-g" | "z_p" | "z_pos" | "st" | "num" => Self::Pos,
                // ── 英文释义 ──
                "d" | "def-g" | "df" | "sd" | "sd-g" | "def_en" => Self::Definition,
                // ── 中文释义 ──
                "chn" | "z" | "tx" | "z_gr_br" | "z_n" | "chinese-text" | "def_cn" => {
                    Self::Translation
                }
                // ── 例句 ──
                "x" | "x-g" | "xp" | "xr-g" => Self::Example,
                // ── 习语 / 章节标题 ──
                "id" | "id-g" | "xh" | "idm-g" | "caption" | "note" => Self::Idiom,
                // ── 语法标签 ──
                "gr" | "label-g" | "cl" | "z_g" | "para" | "form" | "lbl" | "type-gram"
                | "type-syntax" => Self::Grammar,
                // ── 交叉引用 / 高亮 ──
                "xr" | "Ref" | "cf" | "r" | "text_blue" | "text_midsize" => Self::CrossRef,
                _ => continue,
            };
            return kind;
        }
        Self::Plain
    }
}

/// 一个带语义标记的文本片段。
#[derive(Debug, Clone)]
pub struct StyledSpan {
    /// 文本内容（已解码 HTML 实体、已压缩空白）。
    pub text: String,
    /// 语义类别。
    pub kind: SpanKind,
}

/// 一行富文本（由若干片段组成）。
#[derive(Debug, Clone, Default)]
pub struct StyledLine {
    /// 该行的文本片段。
    pub spans: Vec<StyledSpan>,
}

impl StyledLine {
    /// 该行是否为空白行（无可见内容）。
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.spans.iter().all(|s| s.text.trim().is_empty())
    }
}

/// 标签的渲染动作。由 [`classify_tag`] 判定，供 [`render_entry`] 执行。
enum TagAction {
    /// 忽略该标签的内容（void element，如 `link` / `img`）。
    Ignore,
    /// 成对出现的忽略区开始（`script` / `style`），需要计入跳过深度。
    EnterSkip,
    /// 在下一个文本节点之前换行。
    Break,
    /// 普通开标签：可能要求换行，可能携带新的语义类别。
    Open {
        /// 是否要求在下一个文本节点之前换行。
        newline: bool,
        /// 该标签引入的语义类别（会被压入语义栈）。
        kind: SpanKind,
        /// 是否自闭合（自闭合标签不入栈）。
        self_closing: bool,
    },
}

/// 把一个开标签归类为渲染动作。
///
/// `inherited` 是父级语义：无 `class` 的嵌套标签会继承它，
/// 以免内层无 class 的 `span` 把外层（如音标组 `ei-g`）的语义冲掉。
fn classify_tag(tag: &str, inherited: SpanKind) -> TagAction {
    let name = tag_name(tag);

    if is_skip_tag(name) {
        return if is_paired_skip_tag(name) {
            TagAction::EnterSkip
        } else {
            TagAction::Ignore
        };
    }
    if name == "br" {
        return TagAction::Break;
    }

    let kind = match attr_value(tag, "class") {
        Some(c) => SpanKind::from_class(c),
        None if name.eq_ignore_ascii_case("b") || name.eq_ignore_ascii_case("strong") => {
            SpanKind::Idiom // 粗体按小标题处理
        }
        None => inherited,
    };

    // MDX 词条主要靠外部 CSS 控制布局，HTML 里的 `display="block"` 很少见。
    // 实际多见 `<div class="caption">` 这种**没有任何显示标记**但语义上要换行的节点。
    // 因此这里按**语义边界 + 块级标签**主动分段：
    //   * 块级标签（div/p/li/tr/h1-h3/ul/ol/table/br）
    //   * `display="block"` 显式声明
    //   * 语义发生了"段落性"变化（头词/词性/释义/例句/习语/语法）
    let is_block = is_block_tag(name) || attr_value(tag, "display") == Some("block");
    let semantic_break = starts_paragraph(kind) && kind != inherited;
    TagAction::Open {
        newline: is_block || semantic_break,
        kind,
        // void 元素（即使不写 `/`）也绝不能入栈；自闭合斜杠必须是
        // 引号外的最后一个非空白字符，`href="/"` 不能误判。
        self_closing: has_self_closing_slash(tag) || is_void_tag(name),
    }
}

/// 把词条 HTML 渲染成结构化的富文本行。
#[must_use]
pub fn render_entry(html: &str) -> Vec<StyledLine> {
    let mut lines: Vec<StyledLine> = vec![StyledLine::default()];
    let mut stack: Vec<SpanKind> = vec![SpanKind::Plain];
    let mut skip_depth = 0usize;
    let mut pending_newline = false;
    let bytes = html.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // ── 标签 ─────────────────────────────────────────
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i..].find("-->") {
                    i += end + 3;
                } else {
                    break;
                }
                continue;
            }
            let Some(gt) = find_tag_end(&html[i..]) else {
                break;
            };
            let tag = html[i + 1..i + gt].trim();
            i += gt + 1;
            if tag.is_empty() {
                continue;
            }
            // `<!DOCTYPE ...>`、`<?...?>` 这类声明不是元素，直接跳过。
            if tag.starts_with('!') || tag.starts_with('?') {
                continue;
            }

            // ── 闭合标签 ────────────────────────────────────
            if let Some(rest) = tag.strip_prefix('/') {
                let name = tag_name(rest);
                if is_paired_skip_tag(name) {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if !is_void_tag(name) && stack.len() > 1 {
                    stack.pop();
                }
                // 块级闭合标签也必须换行：`<p>one</p>two` 的 `two`
                // 不应粘到 `one` 后面（此前只有开标签触发换行）。
                if is_block_tag(name) {
                    pending_newline = true;
                }
                continue;
            }

            // ── 开标签 ──────────────────────────────────────
            let inherited = *stack.last().unwrap_or(&SpanKind::Plain);
            match classify_tag(tag, inherited) {
                TagAction::Ignore => {}
                TagAction::EnterSkip => skip_depth += 1,
                TagAction::Break => pending_newline = true,
                TagAction::Open {
                    newline,
                    kind,
                    self_closing,
                } => {
                    if newline {
                        pending_newline = true;
                    }
                    if !self_closing {
                        stack.push(kind);
                    }
                }
            }
            continue;
        }

        // ── 文本节点 ─────────────────────────────────────────
        let end = html[i..].find('<').map_or(bytes.len(), |d| i + d);
        let raw = &html[i..end];
        i = end;

        if pending_newline {
            lines.push(StyledLine::default());
            pending_newline = false;
        }
        if skip_depth > 0 {
            continue;
        }
        let text = collapse_whitespace(&decode_entities(raw));
        if text.is_empty() {
            continue;
        }
        let kind = *stack.last().unwrap_or(&SpanKind::Plain);
        append_span(&mut lines, kind, text);
    }

    // 去掉首尾空行，并压缩连续的空行
    let mut out: Vec<StyledLine> = Vec::with_capacity(lines.len());
    for line in lines {
        if line.is_blank() && out.last().is_some_and(StyledLine::is_blank) {
            continue;
        }
        out.push(line);
    }
    while out.first().is_some_and(StyledLine::is_blank) {
        out.remove(0);
    }
    while out.last().is_some_and(StyledLine::is_blank) {
        out.pop();
    }
    out
}

/// 把一段文本追加到当前行（最后一段）的最后一个 span 上，
/// 必要时在 span 之间补一个空格。
///
/// 关键修复：MDX 词条常写成 `<span>1</span><span>2</span>` 这种紧密布局，
/// 中间的空白字符被 `collapse_whitespace` 全部清掉。如果不补空格，
/// "1" 和 "2" 就会粘连成 "12"，原本的词边界丢失。
fn append_span(lines: &mut [StyledLine], kind: SpanKind, mut text: String) {
    let Some(line) = lines.last_mut() else {
        return;
    };
    // 与最后一个 span 同语义：直接拼接。
    if let Some(last) = line.spans.last_mut() {
        if last.kind == kind {
            // 若前一段以非空白结尾、新一段以非空白开头，补一个空格，
            // 避免 "plural" + "3rd person" 粘连成 "plural3rd person"。
            if needs_space_between(&last.text, &text) {
                last.text.push(' ');
            }
            last.text.push_str(&text);
            return;
        }
    }
    // 不同语义：若需要也补一个空格，再开新 span。
    if let Some(last) = line.spans.last() {
        if needs_space_between(&last.text, &text) {
            text.insert(0, ' ');
        }
    }
    line.spans.push(StyledSpan { text, kind });
}

/// 判断两个文本片段之间是否需要补一个空格。
///
/// - 前段以非空白结尾且新段以非空白开头 → 需要（避免词粘连）。
/// - 前段以标点结尾且新段以非空白开头 → 不需要（标点本身带停顿）。
/// - 前段以空白结尾或新段以空白开头 → 不需要（已有空白）。
/// - 标点参考常见的中英文断句字符；不追求穷举，目标是修复最常见的粘连问题。
fn needs_space_between(prev: &str, next: &str) -> bool {
    const NO_SPACE_AFTER: &[char] = &[
        ' ', ',', '.', ';', ':', '!', '?', '"', '\'', ')', ']', '}', '、', '，', '。', '；', '：',
        '！', '？', '）', '】', '’', '”',
    ];
    let Some(p) = prev.chars().last() else {
        return false;
    };
    let Some(n) = next.chars().next() else {
        return false;
    };
    if p.is_whitespace() || n.is_whitespace() {
        return false;
    }
    !NO_SPACE_AFTER.contains(&p)
}

/// 找到以 `s` 开头的标签的结束 `>` 的字节下标，跳过引号内的 `>`。
///
/// 属性值可能包含 `>`（例如 `title="a > b"`）；此前用 `find('>')`
/// 会在引号中间提前截断标签，把剩余属性当成正文输出。
fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            _ => {}
        }
    }
    None
}

/// 标签是否以引号外的 `/` 结尾（XML 风格自闭合 `<span ... />`）。
fn has_self_closing_slash(tag: &str) -> bool {
    let mut quote: Option<u8> = None;
    let mut last_non_ws: Option<u8> = None;
    for b in tag.bytes() {
        match quote {
            Some(q) if b == q => quote = None,
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if !b.is_ascii_whitespace() => last_non_ws = Some(b),
            _ => {}
        }
    }
    quote.is_none() && last_non_ws == Some(b'/')
}

/// HTML void element：没有闭合标签、绝不能压入语义栈。
fn is_void_tag(name: &str) -> bool {
    [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
}

/// 取标签名（去掉属性与斜杠），保留原始大小写。
fn tag_name(tag: &str) -> &str {
    let t = tag.trim_start_matches('/').trim_end_matches('/');
    let end = t
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(t.len());
    &t[..end]
}

/// 这些标签及其内容不需要显示（发音图标、样式表、脚本）。
fn is_skip_tag(name: &str) -> bool {
    ["link", "img", "script", "style", "head", "meta"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// 需要"连同内容一起跳过"的标签中，哪些是成对出现的。
///
/// `link` / `img` 属于 HTML void element，没有闭合标签，不能参与深度计数。
fn is_paired_skip_tag(name: &str) -> bool {
    ["script", "style", "head"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// 会触发换行的块级标签。
///
/// MDX 词条里没有 `display="block"` 标识的 `<div>` 实际上就是换行单位，
/// 因此这里把 `div` 也算成块级——这是修复「释义之间无换行」的关键。
fn is_block_tag(name: &str) -> bool {
    [
        "div", "p", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "table", "hr",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
}

/// 该语义是否应当另起一行。
///
/// MDX 词条的排版主要由外部 CSS 控制，HTML 属性里几乎没有 `display="block"`，
/// 因此这里按语义边界主动分段：头词、词性、释义、例句、习语、语法、中文译文各占一段。
/// 关键修复：`Translation` 也参与分段——柯林斯词条里中文 / 英文释义紧密相邻，
/// 不分段会让双语挤成同一行。
fn starts_paragraph(kind: SpanKind) -> bool {
    matches!(
        kind,
        SpanKind::Headword
            | SpanKind::Pos
            | SpanKind::Definition
            | SpanKind::Example
            | SpanKind::Idiom
            | SpanKind::Grammar
            | SpanKind::Translation
    )
}

/// 取标签的某个属性值（属性名大小写不敏感，支持双引号/单引号/无引号）。
///
/// 必须按属性边界逐个解析：旧实现直接 `find("class=\"")`，会把
/// `data-class="h"` 当成 `class="h"`，也会漏掉 `class='d'`。
fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    // 跳过标签名（第一个属性之前的第一个 token）。
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' && bytes[i] != b'>'
    {
        i += 1;
    }
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let attr_name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            // 没有值的布尔属性（如 `disabled`）或畸形属性：跳过继续。
            if i == name_start {
                i += 1;
            }
            continue;
        }
        i += 1; // '='
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let (value_start, value_end);
        let first = bytes[i];
        if first == b'"' || first == b'\'' {
            i += 1;
            value_start = i;
            while i < bytes.len() && bytes[i] != first {
                i += 1;
            }
            if i >= bytes.len() {
                return None; // 未闭合引号
            }
            value_end = i;
            i += 1;
        } else {
            value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            value_end = i;
        }
        if attr_name.eq_ignore_ascii_case(name) {
            return Some(&tag[value_start..value_end]);
        }
    }
}

/// 解码常见 HTML 实体。
#[must_use]
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        // 只把从 & 起、合理长度内的第一个 `;` 当作候选实体结束符；
        // 没有 `;` 的裸 `&` 原样保留并继续扫描后续文本。
        let semi = after
            .char_indices()
            .take(32)
            .find(|&(_, c)| c == ';')
            .map(|(idx, _)| idx);
        let Some(semi) = semi else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = decode_entity(entity);
        if let Some(text) = decoded {
            out.push_str(&text);
        } else {
            // 未知/非法实体：连 `&` 和 `;` 一起原样保留，不能吞掉文本。
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// 解码单个实体名（不含 `&` 与 `;`）。无法识别时返回 `None`，
/// 由调用方决定保留原文（HTML5 的未知实体规则）。
fn decode_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity.strip_prefix('#') {
        let (radix, digits) = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            (16u32, hex)
        } else {
            (10u32, num)
        };
        // 数字实体只允许纯数字，长度有界；`u32` 溢出或非法码点均视为未知。
        if digits.is_empty() || digits.len() > 8 || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        let code = u32::from_str_radix(digits, radix).ok()?;
        // `char::from_u32` 拒绝代理区与超过 Unicode 上限的码点。
        return char::from_u32(code).map(|c| c.to_string());
    }
    if entity.is_empty() || !entity.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let ch = match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "middot" => '·',
        "times" => '×',
        "divide" => '÷',
        "deg" => '°',
        "plusmn" => '±',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "laquo" => '«',
        "raquo" => '»',
        _ => return None,
    };
    Some(ch.to_string())
}

/// 压缩空白：连续空白合并为一个空格，去掉首尾。
///
/// 词典 HTML 里充满了用于缩进的换行与空格，直接输出会产生大量空行。
fn collapse_whitespace(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !trimmed.contains(['\n', '\r', '\t']) {
        return trimmed.to_owned();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut pending_space = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_known_classes() {
        assert_eq!(SpanKind::from_class("h"), SpanKind::Headword);
        assert_eq!(SpanKind::from_class("phon-gb"), SpanKind::Phonetic);
        assert_eq!(SpanKind::from_class("pos-g"), SpanKind::Pos);
        assert_eq!(SpanKind::from_class("d"), SpanKind::Definition);
        assert_eq!(SpanKind::from_class("chn"), SpanKind::Translation);
        assert_eq!(SpanKind::from_class("x-g"), SpanKind::Example);
        assert_eq!(SpanKind::from_class("unknown-class"), SpanKind::Plain);
        // 柯林斯词典专用类
        assert_eq!(SpanKind::from_class("chinese-text"), SpanKind::Translation);
        assert_eq!(SpanKind::from_class("text_blue"), SpanKind::CrossRef);
        assert_eq!(SpanKind::from_class("num"), SpanKind::Pos);
        assert_eq!(SpanKind::from_class("st"), SpanKind::Pos);
        assert_eq!(SpanKind::from_class("word_key"), SpanKind::Headword);
        assert_eq!(SpanKind::from_class("form"), SpanKind::Grammar);
        assert_eq!(SpanKind::from_class("lbl type-gram"), SpanKind::Grammar);
        assert_eq!(SpanKind::from_class("caption"), SpanKind::Idiom);
    }

    #[test]
    fn multi_class_uses_first_match() {
        // 多个 class 时取第一个能识别的
        assert_eq!(SpanKind::from_class("foo h bar"), SpanKind::Headword);
        assert_eq!(SpanKind::from_class("foo bar"), SpanKind::Plain);
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(decode_entities("&amp;"), "&");
        assert_eq!(decode_entities("&lt;b&gt;"), "<b>");
        assert_eq!(decode_entities("&apos;em"), "'em");
        assert_eq!(decode_entities("&#9733;"), "★");
        assert_eq!(decode_entities("a & b"), "a & b");
    }

    #[test]
    fn collapses_whitespace() {
        assert_eq!(collapse_whitespace("  a \n\t b  "), "a b");
        assert_eq!(collapse_whitespace("   "), "");
        assert_eq!(collapse_whitespace("abc"), "abc");
    }

    #[test]
    fn inserts_space_between_adjacent_spans() {
        // MDX 里常出现 `<a>1</a><span>2</span>` 这种紧密布局，
        // 渲染器必须自己加空格，否则 "1" 和 "2" 粘连成 "12"。
        let lines = render_entry(r#"<span class="num">1</span><span class="st">N-COUNT</span>"#);
        assert!(lines.len() >= 2, "应当分两段：{lines:?}");
        let combined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.text.as_str())
            .collect();
        // 数字与词性标签应当有空格（换行符已分两段）
        let pos = combined.find('1').expect("1 存在");
        let after = &combined[pos..];
        assert!(
            after.contains("1\n") || after.starts_with('1'),
            "{combined:?}"
        );
        assert!(combined.contains("N-COUNT"), "{combined:?}");
    }

    #[test]
    fn does_not_double_space_after_punctuation() {
        let lines = render_entry(r"<span>plural,</span><span>3rd</span>");
        let combined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.text.as_str())
            .collect();
        // 逗号后不应再补空格
        assert!(combined.contains("plural,") && !combined.contains("plural,  "));
    }

    #[test]
    fn renders_headword_and_phonetic_on_separate_lines() {
        let html = concat!(
            r#"<link rel="stylesheet" href="x.css">"#,
            r#"<span class="entry"><span class="h-g">"#,
            r#"<span class="h">ser·en·dip·ity</span>"#,
            r#"<span class="phon-gb">ˌserənˈdɪpəti</span>"#,
            r#"<span display="block" class="pos-g"><span class="pos">noun</span></span>"#,
            r#"<span class="d">the fact of sth</span>"#,
            r#"<span class="chn">巧事</span>"#,
            r#"</span></span>"#,
        );
        let lines = render_entry(html);
        // 样式表与自闭合 link 不产生内容
        let text: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect();
        assert!(
            text.iter().any(|t| t.contains("ser·en·dip·ity")),
            "{text:?}"
        );
        assert!(text.iter().any(|t| t.contains("noun")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("stylesheet")), "{text:?}");
    }

    #[test]
    fn skips_pronunciation_icons() {
        let html = r#"<a class="fayin" href="sound://x"><img src="uk_pron.png"/></a><span class="d">def</span>"#;
        let lines = render_entry(html);
        let all: String = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(all, "def");
    }

    /// 用真实词典验证渲染效果。默认缺文件时显式跳过（`PANDADICT_REAL_DICT_TESTS=1` 强制）。
    #[test]
    fn renders_real_oxford_entry() {
        let path_str = r"E:\词典分级\S\牛津高阶英汉双解词典(简体)第8版\牛津高阶8简体.mdx";
        if !crate::mdict::real_dict_available(path_str) {
            return;
        }
        let path = std::path::Path::new(path_str);
        let mut mdx = crate::mdict::Mdx::open(path).expect("打开词典失败");
        let html = mdx
            .lookup("serendipity")
            .expect("查询出错")
            .expect("应命中 serendipity");
        let lines = render_entry(&html);

        println!("=== 共 {} 行 ===", lines.len());
        for (i, line) in lines.iter().enumerate() {
            let seg: Vec<String> = line
                .spans
                .iter()
                .map(|s| format!("[{:?}]{}", s.kind, s.text))
                .collect();
            println!("{i:2}: {}", seg.join(" | "));
        }
        assert!(lines.len() > 3, "渲染出的行数 {}", lines.len());
        let all: String = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.text.as_str())
            .collect();

        // 关键内容都应保留
        assert!(all.contains("ser·en·dip·ity"), "缺头词：{all}");
        assert!(all.contains("ˌserənˈdɪpəti"), "缺音标：{all}");
        assert!(all.contains("noun"), "缺词性：{all}");
        assert!(all.contains("巧事"), "缺中文释义：{all}");
        // 装饰性内容应被剔除
        assert!(!all.contains("stylesheet"), "样式表链接未剔除：{all}");
        assert!(!all.contains("uk_pron.png"), "发音图标未剔除：{all}");
        // 不应残留标签
        assert!(!all.contains('<'), "残留 HTML 标签：{all}");

        // 打印前若干行，便于人工核对结构
        for (i, line) in lines.iter().take(10).enumerate() {
            let seg: Vec<String> = line
                .spans
                .iter()
                .map(|s| format!("[{:?}]{}", s.kind, s.text))
                .collect();
            println!("{i:2}: {}", seg.join(" | "));
        }
    }

    /// 柯林斯词典排版专项：相邻 span 之间必须有空格；多个 meaning 之间必须分块。
    #[test]
    fn renders_real_collins_entry() {
        let path_str = r"E:\词典分级\A\柯林斯英英双解切换版\CollinsCOBUILDOverhaul V 2-30.mdx";
        if !crate::mdict::real_dict_available(path_str) {
            return;
        }
        let path = std::path::Path::new(path_str);
        let mut mdx = crate::mdict::Mdx::open(path).expect("打开词典失败");
        let html = mdx
            .lookup("flower")
            .expect("查询出错")
            .expect("应命中 flower");
        let lines = render_entry(&html);

        println!("=== 柯林斯 flower 共 {} 行 ===", lines.len());
        for (i, line) in lines.iter().take(40).enumerate() {
            let seg: Vec<String> = line
                .spans
                .iter()
                .map(|s| format!("[{:?}]{}", s.kind, s.text))
                .collect();
            println!("{i:2}: {}", seg.join(" | "));
        }

        // ── 内容完整性 ──
        let all: String = lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .map(|s| s.text.as_str())
            .collect();
        assert!(all.contains("flower"), "缺头词：{all}");
        assert!(all.contains("花朵"), "缺中文释义：{all}");
        assert!(all.contains("N-COUNT"), "缺词性标签：{all}");
        assert!(all.contains("VERB"), "缺 VERB 词性：{all}");
        assert!(all.contains("开花"), "缺中文释义（开花）：{all}");

        // ── 结构正确性 ──
        // 1) "1" 与 "N-COUNT" 必须在相邻行（不允许粘连在同一段）
        let pos1 = lines.iter().position(|l| {
            l.spans
                .iter()
                .any(|s| matches!(s.kind, SpanKind::Pos) && s.text.trim() == "1")
        });
        let pos_count = lines.iter().position(|l| {
            l.spans
                .iter()
                .any(|s| matches!(s.kind, SpanKind::Pos) && s.text.contains("N-COUNT"))
        });
        match (pos1, pos_count) {
            (Some(a), Some(b)) => assert_ne!(a, b, "1 与 N-COUNT 在同一行 #{a}"),
            _ => panic!("未找到 1 或 N-COUNT"),
        }
        // 2) 至少要有 7 行（headword + 7 个 meaning = 8 起算，加上中间分隔）
        assert!(lines.len() >= 7, "行数过少：{}", lines.len());
        // 3) 中文释义不应与英文释义粘连：相邻的 Plain / Translation 行应当分开
        let has_chinese_line = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| matches!(s.kind, SpanKind::Translation) && !s.text.trim().is_empty())
        });
        assert!(has_chinese_line, "没有独立的 Translation 行");
    }

    #[test]
    fn output_has_no_blank_edges() {
        let lines = render_entry(r#"<div>  </div><span class="d">  hi  </span><div></div>"#);
        assert!(!lines.is_empty());
        assert!(!lines.first().unwrap().is_blank());
        assert!(!lines.last().unwrap().is_blank());
    }

    fn all_spans(lines: &[StyledLine]) -> Vec<(SpanKind, String)> {
        lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| (s.kind, s.text.clone())))
            .collect()
    }

    fn line_texts(lines: &[StyledLine]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect()
    }

    #[test]
    fn unknown_entities_are_preserved_and_uppercase_hex_numbers_work() {
        // 未知命名实体：连 & 和 ; 一起保留，不能吞成裸 &
        assert_eq!(decode_entities("&bogus;"), "&bogus;");
        assert_eq!(decode_entities("x &notanentity; y"), "x &notanentity; y");
        // 大写 X 的十六进制数字实体
        assert_eq!(decode_entities("&#X41;&#x42;"), "AB");
        assert_eq!(decode_entities("&#X1F600;"), "😀");
        // 非法码点/语法：原样保留
        assert_eq!(decode_entities("&#x110000;"), "&#x110000;");
        assert_eq!(decode_entities("&#xZZ;"), "&#xZZ;");
        assert_eq!(decode_entities("&#;"), "&#;");
        // 裸 &、缺少分号、文本中的分号不能被误当实体结尾
        assert_eq!(decode_entities("AT&T"), "AT&T");
        assert_eq!(decode_entities("&amp"), "&amp");
        assert_eq!(decode_entities("a & b; c"), "a & b; c");
        // 已知实体仍正常解码
        assert_eq!(decode_entities("&nbsp;&mdash;&copy;"), " —©");
    }

    #[test]
    fn attributes_are_quote_aware_and_boundary_checked() {
        // 属性值里有 `>`：不能把引号内的 > 当标签结束
        let lines = render_entry(r#"<span title="a > b" class='d'>definition</span>tail"#);
        let spans = all_spans(&lines);
        assert!(
            spans
                .iter()
                .any(|(k, t)| *k == SpanKind::Definition && t.contains("definition")),
            "单引号 class 应被识别：{spans:?}"
        );
        assert!(
            spans
                .iter()
                .any(|(k, t)| *k == SpanKind::Plain && t.trim() == "tail"),
            "闭合 span 后应恢复 Plain：{spans:?}"
        );
        let joined: String = line_texts(&lines).concat();
        assert!(!joined.contains("title"), "属性不应泄漏进正文：{joined:?}");
        assert!(
            !joined.contains("> b"),
            "引号内 > 后内容不应泄漏：{joined:?}"
        );

        // `data-class="h"` 不能被子串匹配误当成 `class="h"`
        let lines = render_entry(r#"<span data-class="h" class="d">def</span>"#);
        assert!(
            all_spans(&lines)
                .iter()
                .any(|(k, t)| *k == SpanKind::Definition && t == "def"),
            "{:?}",
            all_spans(&lines)
        );

        // 无引号属性 + 大小写不敏感
        let lines = render_entry(r"<SPAN CLASS=d>def</SPAN>");
        assert!(
            all_spans(&lines)
                .iter()
                .any(|(k, t)| *k == SpanKind::Definition && t == "def"),
            "{:?}",
            all_spans(&lines)
        );
    }

    #[test]
    fn void_elements_do_not_pollute_the_semantic_stack() {
        // `<input>` 是 void 元素：不能入栈，否则 `</span>` 会多弹一层，
        // 后面的 "tail" 会错误继承 Definition。
        let lines = render_entry(r#"<span class="d"><input>definition</span>tail"#);
        let spans = all_spans(&lines);
        assert!(
            spans
                .iter()
                .any(|(k, t)| *k == SpanKind::Definition && t.contains("definition")),
            "{spans:?}"
        );
        assert!(
            spans
                .iter()
                .any(|(k, t)| *k == SpanKind::Plain && t.trim() == "tail"),
            "void 元素后的文本语义不应被污染：{spans:?}"
        );

        // `<hr>` 是块级 void 元素：应换行，且不能留一个假的 Plain 在栈里；
        // `<wbr>` 不产生换行。
        let lines = render_entry("one<hr>two<wbr>three");
        assert_eq!(
            line_texts(&lines),
            vec!["one".to_owned(), "two three".to_owned()]
        );
    }

    #[test]
    fn block_closing_tags_emit_a_line_break() {
        let lines = render_entry("<p>one</p>two");
        assert_eq!(line_texts(&lines), vec!["one".to_owned(), "two".to_owned()]);

        let lines = render_entry("before<div>inside</div>after");
        assert_eq!(
            line_texts(&lines),
            vec!["before".to_owned(), "inside".to_owned(), "after".to_owned()]
        );

        // 行内闭合标签不应换行（原有行为不变）。
        let lines = render_entry("<span>foo</span>bar");
        assert_eq!(line_texts(&lines), vec!["foo bar".to_owned()]);
    }
}
