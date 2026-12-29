//! 词条 HTML 的文本修复、重定向、联想去重与白名单净化包装。
//!
//! 只做渲染前的字符串处理；真正的 HTML/CSS 安全白名单在 `crate::sanitize` 中，
//! 本模块不解析、不修改、不放宽其规则，仅调用 `sanitize::sanitize_fragment`
//! 并追加应用兜底样式 `assets/dictionary-overrides.css`。

use crate::sanitize;

/// 剥离私有区（PUA）字符（U+E000..U+F8FF）。
///
/// 词典常用私有区字形做图标（如柯林斯的 icomoon 喇叭图标 `\u{EA27}`）；
/// 应用没有打包这些 web 字体，直接渲染会显示为「方框/乱码」。统一去掉。
fn strip_pua(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0xE000..=0xF8FF))
        .collect()
}

/// 反转「二次编码」摩斯码（**纯防御**：对源头就已损坏的词典生效）。
///
/// 某些第三方词典在制作时把源码 UTF-8 字节按 Latin-1 逐字节解码、再整体按 UTF-8
/// 存回，导致「花朵」→ `è\x8a±æ\x9cµ`、「flaʊəʳ」→ `flaÊ\x8aÉ\x99Ê³`。
///
/// # 为什么不能只看「相邻码位」
///
/// 旧实现只凭「前一个码位 ≥ U+00C0 且后一个码位 ∈ U+0080..=U+00BF」就整条反转，
/// 而中文 + 中点/不换行空格（`卡内基·梅隆`、`广东话·威妥玛`）、IPA `ð` 等都恰好
/// 含这种相邻对——正常文本会被整条错解成 U+FFFD，属于不可接受的假阳性。
///
/// # 严格判据（宁可不修）
///
/// 1. 整条文本先把 ≤ U+00FF 的码位按 Latin-1 还原为单字节、> U+00FF 的码位保留
///    其 UTF-8 字节，然后**严格**按 UTF-8 解码（`str::from_utf8`，不是 lossy）；
///    任何一处非法字节序列都直接放弃。
/// 2. 原文与解码结果都不得含替换字符 U+FFFD；解码结果必须与原文不同。
/// 3. 原文还必须留下「二次编码」留下的硬证据，而不是碰巧能解码的普通外文：
///    * C1 控制字符（U+0080..=U+009F，正常词条不会出现）；或
///    * 典型的 `Â` / `Ã` 开头两字节配对（如 `Ã©`、`Â©`）；或
///    * 完整的 3 / 4 字节伪 UTF-8 序列（如中文乱码 `ä¸`、`è\x8a±`）；或
///    * 至少两个其它 2 字节完整配对（如纯小写西里尔乱码 `Ð°Ð°`）。
///
/// 正常中文夹 `·`、正常重音外文（`café` / `naïve` / `über` / `/ðə/` 等）要么
/// 整条不是合法 UTF-8 字节序列，要么没有可疑证据，因而原样返回 `None`。
pub(crate) fn fix_mojibake(s: &str) -> Option<String> {
    if s.is_empty() || s.contains('\u{FFFD}') {
        return None;
    }
    if !has_mojibake_evidence(s) {
        return None;
    }
    let mut bytes = Vec::with_capacity(s.len());
    for c in s.chars() {
        let cp = c as u32;
        if cp <= 0xFF {
            bytes.push(cp as u8);
        } else {
            let mut buf = [0u8; 4];
            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    // 必须整条严格解码；任何一处非法 UTF-8 都说明这不是「Latin-1 字节被误当 UTF-8」
    // 的二次编码，宁可不修。
    let decoded = std::str::from_utf8(&bytes).ok()?;
    if decoded == s || decoded.contains('\u{FFFD}') {
        return None;
    }
    Some(decoded.to_owned())
}

/// 判断原文是否留有「UTF-8 字节被按 Latin-1 解码」形成的可识别结构。
///
/// 只做形状检查，不负责整条是否合法（真正的闸门是整条 `from_utf8`）。
/// 只认 C1 控制字符、典型 `Â`/`Ã` 配对、完整 3/4 字节序列或多个非典型 2 字节
/// 配对；单个非典型巧合（如 `Å`+NBSP）不算证据，避免误改正常外文。
fn has_mojibake_evidence(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let is_cont = |c: char| (0x80..=0xBF).contains(&(c as u32));
    // C1 控制字符 / 典型 `Â` `Ã` 开头的两字节配对是强证据（正常词条几乎不可能出现）。
    let has_c1 = chars.iter().any(|&c| (0x80..=0x9F).contains(&(c as u32)));
    let mut typical_pair = false;
    let mut other_pair = 0usize;
    let mut wide_sequence = false;

    // 统计完整的「伪 UTF-8 多字节序列」：首字节落在合法 lead 范围，后随的
    // continuation 字节数目也对得上。
    let mut i = 0usize;
    while i < chars.len() {
        let lead = chars[i] as u32;
        let need = match lead {
            0xC2..=0xDF => 1usize,
            0xE0..=0xEF => 2,
            0xF0..=0xF4 => 3,
            _ => {
                i += 1;
                continue;
            }
        };
        if i + need < chars.len() && chars[i + 1..=i + need].iter().all(|&c| is_cont(c)) {
            match need {
                1 if matches!(lead, 0xC2 | 0xC3) => typical_pair = true,
                1 => other_pair += 1,
                _ => wide_sequence = true,
            }
            i += need + 1;
        } else {
            i += 1;
        }
    }

    // 只认这几类硬证据。像 `Å`+NBSP（正常瑞典语排版）这种单个非典型 2 字节
    // 巧合不修；宁可漏修也不误改。
    has_c1 || typical_pair || wide_sequence || other_pair >= 2
}

/// 解析 `@@@LINK=target` 重定向并跟随。
///
/// 部分词典（如 American Heritage Dictionary 4th）把真实词条放在
/// `词头@词典名` 变体下（`flower@AHD4`），普通词头全是 `@@@LINK=xxx@AHD4`
/// 跳转条目。查询命中这类条目时若直接渲染，用户只会看到一行
/// `@@@LINK=flower@AHD4`。
///
/// 跟随规则（在同一部词典内）：
/// 1. 内容以 `@@@LINK=` 开头 → 提取目标词（先原样，含 `@` 后缀；查不到再试
///    去掉 `@` 后缀的普通形式）；
/// 2. 用目标词再查，若命中结果仍是跳转则继续（深度上限 8）；
/// 3. 循环引用（A→B→A）或目标不存在时安全退出，保留最后拿到的内容（不吞错误）。
pub(crate) fn resolve_redirects(
    mut raw: String,
    mut lookup: impl FnMut(&str) -> Option<String>,
) -> String {
    const MAX_DEPTH: usize = 8;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..MAX_DEPTH {
        let trimmed = raw.trim();
        let Some(t) = trimmed.strip_prefix("@@@LINK=") else {
            break;
        };
        let target = t.trim().to_owned();
        if target.is_empty() || !seen.insert(target.clone()) {
            break;
        }
        let mut next = lookup(&target);
        if next.is_none() {
            // AHD 风格目标 `flower@AHD4` 若不存在，试 `flower`
            if let Some(plain) = target.split('@').next().filter(|p| !p.is_empty()) {
                next = lookup(plain);
            }
        }
        match next {
            Some(n) => raw = n,
            None => break, // 目标不存在：保留跳转原文，不 panic
        }
    }
    raw
}

/// 剔除联想结果中形如 `词头@词典名` 的连带形式（AHD 4th 等词典的真实词头
/// 带 `@` 后缀，与普通词头重复出现；若某词只有带 `@` 形式则保留其普通形式）。
///
/// 保留 registry 已按相关性排好的顺序，只做保序去重；不能再次按字符串排序。
#[must_use]
pub(crate) fn tidy_suggestions(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for s in list {
        match s.split_once('@') {
            Some((plain, _)) if !plain.is_empty() => out.push(plain.to_owned()),
            _ => out.push(s),
        }
    }
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    out.retain(|suggestion| seen.insert(suggestion.clone()));
    out
}

/// 追加在词条 HTML 末尾的应用兜底样式（在 Shadow DOM 内生效）。
///
/// 位于词典内联 `<style>` 之后，同优先级下胜出，用于：
/// * 为 IPA 音标提供可靠字体回退；
/// * 例句中文默认隐藏、点击例句/标题切换显示（`.panda-show-cn`）；
/// * 语法/搭配模块默认折叠、点击标题展开（切换 `.folded`）；
/// * 保留并恢复发音按钮（喇叭图标、`.tts_button`）。
const APP_OVERRIDE_CSS: &str = include_str!("assets/dictionary-overrides.css");

/// 净化词条 HTML：`mojibake_fixed=true` 或词条内联了 `@font-face`（比如柯林斯的
/// icomoon 图标字体）时保留私有区字形（靠字体渲染）；否则剥离 PUA（没有配套字体
/// 时避免方框乱码）。随后做白名单净化并追加兜底样式。
pub(crate) fn sanitize_html(html: &str, mojibake_fixed: bool) -> String {
    let html = if mojibake_fixed || html.contains("@font-face") {
        html.to_owned()
    } else {
        strip_pua(html)
    };
    let cleaned = sanitize::sanitize_fragment(&html);
    format!("{cleaned}<style>{APP_OVERRIDE_CSS}</style>")
}

#[cfg(test)]
mod tests;
