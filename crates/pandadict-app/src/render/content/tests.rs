//! `render::content` 的单元测试（原 `commands::render` 的测试原样迁移）。

use super::*;

#[test]
fn strip_pua_removes_icon_glyphs_keeps_text() {
    assert_eq!(strip_pua("flaʊəʳ\u{EA27}"), "flaʊəʳ");
    assert_eq!(strip_pua("flower"), "flower");
    assert_eq!(strip_pua("每一朵花\u{EA27}。"), "每一朵花。");
}

#[test]
fn sanitize_html_strips_pua_unless_mojibake_fixed() {
    let out = sanitize_html("<span class=\"pron\">\u{EA27}</span>", false);
    assert!(!out.contains('\u{EA27}'), "无字体时应剥离 PUA：{out:?}");
    // 词条内联了 @font-face（如柯林斯 icomoon）时保留 PUA，交给字体渲染
    let with_font = sanitize_html(
            "<style>@font-face{font-family:'icomoon';src:url(data:font/truetype;base64,AA==)}</style><span class=\"icon-speak-uk\">\u{EA27}</span>",
            false,
        );
    assert!(
        with_font.contains('\u{EA27}'),
        "有 @font-face 应保留 PUA：{with_font:?}"
    );
    let keep = sanitize_html("<span class=\"pron\">\u{EA27}</span>", true);
    assert!(
        keep.contains('\u{EA27}'),
        "修正二次编码后 PUA 应保留：{keep:?}"
    );
    assert!(keep.contains("<style>"), "应追加兜底样式：{keep}");
    assert!(keep.contains("tts_button"), "应包含发音按钮规则：{keep}");
    assert!(keep.contains("folded"), "应包含折叠规则：{keep}");
}

#[test]
fn sanitize_html_strips_xss_but_keeps_style_and_data_attrs() {
    let html = r#"<style>.h{color:red}</style><span class="h" onclick="v0r.h(this,0)">word</span><img src="p.png" onclick="playSound(1)"><script>alert(1)</script><a href="javascript:alert(2)">x</a>"#;
    let out = sanitize_html(html, false);
    assert!(!out.contains("<script"), "{out}");
    assert!(!out.contains("javascript:"), "{out}");
    assert!(!out.contains("onclick"), "{out}");
    assert!(!out.contains("playSound"), "{out}");
    assert!(
        out.contains(r#"data-pd-vocab-click="v0r.h(this,0)""#),
        "{out}"
    );
    assert!(out.contains(r#"data-pd-pronounce="1""#), "{out}");
    assert!(out.contains(".h{color:red}"), "{out}");
}

#[test]
fn fix_mojibake_reverses_double_encoding() {
    // 柯林斯社区版把「flaʊəʳ」存成二次编码的「Ê\x8aÉ\x99Ê³」
    let ipa = "\u{CA}\u{8A}\u{C9}\u{99}\u{CA}\u{B3}"; // "Ê\x8aÉ\x99Ê³"（ʊəʳ 的二次编码）
    assert_eq!(
        fix_mojibake(&format!("fla{ipa}")).as_deref(),
        Some("flaʊəʳ")
    );
    // 「花朵」→「è\x8a±æ\x9cµ」；「鲜花」同理
    let cn = "\u{E8}\u{8A}\u{B1}\u{E6}\u{9C}\u{B5}"; // "è\x8a±æ\x9cµ"
    assert_eq!(fix_mojibake(cn).as_deref(), Some("花朵"));
    // 喇叭图标 U+EA27 →「î¨§」
    let icon = "\u{EE}\u{A8}\u{A7}"; // "î¨§"
    let fixed = fix_mojibake(icon).expect("含 C1 控制字符应命中");
    assert_eq!(fixed.chars().next(), Some('\u{EA27}'));
    // 修复后再次调用不再命中
    assert!(fix_mojibake("flaʊəʳ").is_none());
}

#[test]
fn fix_mojibake_ignores_normal_utf8() {
    assert!(fix_mojibake("flower /ˈflaʊəʳ/ 花朵").is_none());
    assert!(fix_mojibake("纯 ASCII <b>hello</b>").is_none());
    assert!(fix_mojibake("").is_none());
}

/// 探测阶段（probe）发现的假阳性回归：正常中文 + 中点 / 不换行空格、IPA `ð`、
/// 正常带重音外文都不应被当成「二次编码」。
#[test]
fn fix_mojibake_keeps_normal_text_with_latin1_lookalike_pairs() {
    for normal in [
        "卡内基·梅隆",
        "广东话·威妥玛",
        "/ðə/",
        "café",
        "naïve",
        "résumé",
        "über",
        "señor",
        "façade",
        "Ångström",
        "«Bonjour»",
        "¿Cómo estás?",
        "São Paulo",
        "a\u{00A0}b",
        "中文 · 正常文本",
        "中文«引号»正常",
        "ÀÉÎÔÛ àéîôû ç",
        "co-operate – test",
        "中文混排 café résumé",
        "cœur",
        "Škoda",
        "Å\u{00A0}ng",
        "ÆØÅ",
    ] {
        assert_eq!(
            fix_mojibake(normal),
            None,
            "{normal:?} 是正常文本，不应被当成乱码改写"
        );
    }
}

/// 把 UTF-8 字节逐个按 Latin-1 解码（模拟第三方词典的「二次编码」）。
fn mojibake_of(s: &str) -> String {
    s.as_bytes().iter().map(|&b| b as char).collect()
}

#[test]
fn fix_mojibake_reverses_true_double_encoding_variants() {
    for original in [
        "花朵",
        "卡内基·梅隆",
        "广东话·威妥玛",
        "中",
        "© 2024",
        "café",
        "naïve",
        "Über",
        "中文English混排",
        "привет",
    ] {
        let broken = mojibake_of(original);
        assert_ne!(broken, original, "样例应真的被二次编码");
        assert_eq!(
            fix_mojibake(&broken).as_deref(),
            Some(original),
            "真乱码应被还原：{original:?}"
        );
    }
    // 真乱码片段混在正常中文里：typical `Ã©` 配对是可靠证据，整条严格解码成立才修。
    let mixed = format!("正常中文 {} 正常", mojibake_of("café"));
    assert_eq!(fix_mojibake(&mixed).as_deref(), Some("正常中文 café 正常"));
    // 已含替换字符：无法无损还原，宁可不修。
    assert!(fix_mojibake(&format!("{broken}\u{FFFD}", broken = mojibake_of("花朵"))).is_none());
    // 只含一个孤立的高位字节：不是合法 UTF-8，宁可不修。
    assert!(fix_mojibake("Ã").is_none());
    assert!(fix_mojibake("\u{00C3}\u{0020}").is_none());
}

#[test]
fn resolve_redirects_follows_ahd_style_link() {
    // AHD 4th：普通词头 `flower` → `@@@LINK=flower@AHD4`，真身在同名 `@` 词头
    let mut store = std::collections::HashMap::new();
    store.insert(
        "flower@AHD4".to_owned(),
        "<HEADER><b>flow·er</b> <font>n.</font> 花</HEADER>".to_owned(),
    );
    let raw = "@@@LINK=flower@AHD4\r\n";
    let out = resolve_redirects(raw.to_owned(), |t| store.get(t).cloned());
    assert!(out.contains("flow·er"), "应跟随到真实释义：{out}");
    assert!(!out.contains("@@@LINK="), "不应残留跳转标记：{out}");
}

#[test]
fn resolve_redirects_falls_back_to_plain_target() {
    // 目标 `foo@X` 不存在时尝试 `foo`
    let mut store = std::collections::HashMap::new();
    store.insert("foo".to_owned(), "<div>foo 释义</div>".to_owned());
    let out = resolve_redirects("@@@LINK=foo@X\r\n".to_owned(), |t| store.get(t).cloned());
    assert!(out.contains("foo 释义"), "应回退到普通形式目标：{out}");
}

#[test]
fn resolve_redirects_breaks_on_cycle_and_missing() {
    // 循环引用 A→B→A：安全退出，不 panic，停留在某一层内容
    let mut store = std::collections::HashMap::new();
    store.insert("b".to_owned(), "@@@LINK=a".to_owned());
    store.insert("a".to_owned(), "@@@LINK=b".to_owned());
    let out = resolve_redirects("@@@LINK=a\r\n".to_owned(), |t| store.get(t).cloned());
    assert!(out.starts_with("@@@LINK="), "循环时保留跳转原文：{out}");
    // 目标不存在：保留原文
    let miss = resolve_redirects("@@@LINK=nope@X\r\n".to_owned(), |_| None);
    assert!(miss.contains("@@@LINK=nope@X"), "目标缺失应保留：{miss}");
}

#[test]
fn resolve_redirects_passes_through_normal_html() {
    let out = resolve_redirects("<div>正常释义</div>".to_owned(), |_| None);
    assert_eq!(out, "<div>正常释义</div>");
}

#[test]
fn tidy_suggestions_strips_dict_suffix() {
    let list = vec![
        "flower".to_owned(),
        "flower@AHD4".to_owned(),
        "flour".to_owned(),
        "flour@AHD4".to_owned(),
        "α-β@X".to_owned(),
    ];
    let out = tidy_suggestions(list);
    assert_eq!(out, vec!["flower", "flour", "α-β"]);
}

#[test]
fn tidy_suggestions_keeps_plain_only_input() {
    let out = tidy_suggestions(vec!["apple".to_owned(), "banana".to_owned()]);
    assert_eq!(out, vec!["apple", "banana"]);
}
