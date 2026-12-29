//! `render::resources` 的单元测试（原 `commands::render` 的测试原样迁移）。

use super::*;
use std::sync::atomic::Ordering;

use crate::test_support::{tmp_dir, TEST_SEQ};
use base64::Engine;

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// 合成一个带主包与（可选）分卷的 MddSet；返回 (mdx_path, MddSet)。
fn mdd_set(tmp: &std::path::Path, stem: &str, packs: &[Vec<u8>]) -> MddSet {
    let mdx = tmp.join(format!("{stem}.mdx"));
    std::fs::write(&mdx, b"").unwrap();
    for (i, bytes) in packs.iter().enumerate() {
        let name = if i == 0 {
            format!("{stem}.mdd")
        } else {
            format!("{stem}.{i}.mdd")
        };
        std::fs::write(tmp.join(name), bytes).unwrap();
    }
    MddSet::discover(&mdx)
}

fn budget() -> InlineBudget {
    InlineBudget::new()
}

#[test]
fn tag_name_strips_attrs_and_case() {
    assert_eq!(tag_name("link rel=\"stylesheet\" href=\"O8C.css\""), "link");
    assert_eq!(tag_name("/head"), "head");
    assert_eq!(tag_name("/body>"), "body");
    assert_eq!(tag_name("span class=\"h\""), "span");
    assert_eq!(tag_name("BR"), "br");
}

#[test]
fn attr_value_handles_quotes_and_unquoted() {
    assert_eq!(
        attr_value("rel=\"stylesheet\"", "rel"),
        Some("stylesheet".into())
    );
    assert_eq!(attr_value("href='O8C.css'", "href"), Some("O8C.css".into()));
    assert_eq!(
        attr_value("href=plain.css", "href"),
        Some("plain.css".into())
    );
    assert_eq!(
        attr_value("type=\"text/css\"", "type"),
        Some("text/css".into())
    );
    // 不应匹配子串属性（如 data-rel）
    assert_eq!(
        attr_value("data-rel=\"x\" rel=\"stylesheet\"", "rel"),
        Some("stylesheet".into())
    );
    assert_eq!(attr_value("class=\"h\"", "rel"), None);
}

#[test]
fn inline_stylesheets_replaces_link_with_style() {
    // 造一个临时"词典目录"，里面放一个 x.css
    let tmp = tmp_dir("inline_test");
    std::fs::write(tmp.join("x.css"), ".pos{color:red;}").unwrap();
    let html =
        r#"<link rel="stylesheet" type="text/css" href="x.css"><span class="pos">noun</span>"#;
    let out = inline_stylesheets(&tmp, None, html, &mut budget());
    assert!(out.contains("<style>"), "应内联成 style：{out}");
    assert!(out.contains(".pos{color:red;}"), "应包含 css 内容：{out}");
    assert!(!out.contains("x.css"), "不应再残留 link：{out}");
    assert!(out.contains("noun"), "词条内容应保留：{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_stylesheets_rejects_path_traversal() {
    let tmp = tmp_dir("inline_traversal");
    let secret = tmp.parent().unwrap().join(format!(
        "pandadict_secret_{}_{}.css",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&secret, ".secret-token{color:red}").unwrap();
    let secret_name = secret.file_name().unwrap().to_string_lossy().into_owned();
    // 目录里也放一个正常 css，确认回退逻辑不会因此误读外部文件
    std::fs::write(tmp.join("ok.css"), ".ok{color:blue}").unwrap();
    let html = format!(
        r#"<link rel="stylesheet" href="../{secret_name}"><span>x</span>"#,
        secret_name = secret_name
    );
    let out = inline_stylesheets(&tmp, None, &html, &mut budget());
    assert!(!out.contains("secret-token"), "不得读取目录外文件：{out}");
    // 绝对路径 / UNC / 盘符 / 反斜杠穿越都不行
    for href in [
        secret.display().to_string(),
        format!(r"..\{}", secret_name),
        format!("/{}", secret_name),
        format!(r"\\server\share\{}", secret_name),
    ] {
        let html = format!(r#"<link rel="stylesheet" href="{href}">"#);
        let out = inline_stylesheets(&tmp, None, &html, &mut budget());
        assert!(!out.contains("secret-token"), "不得读取 {href}: {out}");
    }
    let _ = std::fs::remove_file(&secret);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_stylesheets_ignores_oversized_and_symlinked_css() {
    let tmp = tmp_dir("inline_caps");
    let big = vec![b'a'; MAX_CSS_FILE_BYTES + 1];
    std::fs::write(tmp.join("big.css"), &big).unwrap();
    let html = r#"<link rel="stylesheet" href="big.css">"#;
    // 没有其它 css 可回退时，不应把超大 css 内联
    let out = inline_stylesheets(&tmp, None, html, &mut budget());
    assert!(
        !out.contains("<style>"),
        "超大 css 不应被内联：{}",
        out.len()
    );

    // 小预算时也拒绝内联
    std::fs::write(tmp.join("small.css"), ".small{color:red}").unwrap();
    let mut b = InlineBudget {
        css_bytes: 4,
        data_bytes: 0,
    };
    let out2 = inline_stylesheets(
        &tmp,
        None,
        r#"<link rel="stylesheet" href="small.css">"#,
        &mut b,
    );
    assert!(!out2.contains("small"), "预算不足时不应内联：{out2}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_stylesheets_drops_scripts_and_wrappers() {
    let tmp = tmp_dir("inline_drop");
    let html = r#"<head><link rel="stylesheet" href="missing.css"><script src="a.js"></script></head><div class="collinsbody">hi</div>"#;
    let out = inline_stylesheets(&tmp, None, html, &mut budget());
    assert!(!out.contains("<script"), "脚本应被剔除：{out}");
    assert!(!out.contains("<head"), "head 包裹应被剥离：{out}");
    assert!(!out.contains("a.js"), "脚本 src 应被剔除：{out}");
    // 缺失的 css：link 应被丢弃
    assert!(
        !out.contains("missing.css"),
        "缺失 css 的 link 应被丢弃：{out}"
    );
    assert!(out.contains("collinsbody"), "正文应保留：{out}");
    assert!(out.contains("hi"), "内容应保留：{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_stylesheets_keeps_unmatched_tags() {
    let tmp = tmp_dir("inline_keep");
    let html = r#"<span class="h">word</span><br><span class="d">def</span>"#;
    let out = inline_stylesheets(&tmp, None, html, &mut budget());
    assert!(out.contains(r#"<span class="h">"#), "{out}");
    assert!(out.contains("<br>"), "{out}");
    assert!(out.contains("word"), "{out}");
    assert!(out.contains("def"), "{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mdd_key_for_ref_normalizes_scheme_and_slashes() {
    assert_eq!(
        mdd_key_for_ref("file://COLImg/flower.jpg"),
        r"\COLImg\flower.jpg"
    );
    assert_eq!(mdd_key_for_ref("sound://COLmp3/a.mp3"), r"\COLmp3\a.mp3");
    assert_eq!(
        mdd_key_for_ref("colcobuildstyle.css"),
        r"\colcobuildstyle.css"
    );
    assert_eq!(mdd_key_for_ref("/COLImg/a.jpg"), r"\COLImg\a.jpg");
    // 已带反斜杠的不受影响
    assert_eq!(mdd_key_for_ref(r"\COLImg\a.jpg"), r"\COLImg\a.jpg");
    // LDOCE 6th 用带目录的相对路径引用图片（`img/spkr_r.png`）：
    // `/`→`\` 归一化后应得到 mdd 资源键 `\img\spkr_r.png`。
    assert_eq!(mdd_key_for_ref("img/spkr_r.png"), r"\img\spkr_r.png");
    assert_eq!(mdd_key_for_ref("img/ldoce_112.png"), r"\img\ldoce_112.png");
    assert_eq!(mdd_key_for_ref("snda4.png"), r"\snda4.png");
    // query / hash 清理（词典常用 `?v=1`、`#iefix`）。
    assert_eq!(
        mdd_key_for_ref("img/spkr_r.png?v=2#hash"),
        r"\img\spkr_r.png"
    );
    assert_eq!(
        mdd_key_for_ref("file://COLImg/flower.jpg?x=1#frag"),
        r"\COLImg\flower.jpg"
    );
}

#[test]
fn sound_resource_candidates_decode_hash_and_fallback_ogg_to_mp3() {
    let candidates = sound_resource_candidates("sound://_word%23_gbs_1.ogg");
    for expected in [
        r"\_word%23_gbs_1.ogg",
        r"\_word#_gbs_1.ogg",
        r"\_word%23_gbs_1.mp3",
        r"\_word#_gbs_1.mp3",
    ] {
        assert!(
            candidates.contains(&expected.to_owned()),
            "缺少候选 {expected}: {candidates:?}"
        );
    }
    assert!(
        candidates
            .iter()
            .position(|value| value == r"\_word%23_gbs_1.ogg")
            < candidates
                .iter()
                .position(|value| value == r"\_word#_gbs_1.mp3"),
        "原始键必须先于离线 mp3 回退：{candidates:?}"
    );

    let direct = sound_resource_candidates("sound://word__gb_1.mp3");
    assert!(direct.contains(&r"\word__gb_1.mp3".to_owned()));
    assert!(direct.iter().all(|value| !value.ends_with(".ogg")));

    let spaced = sound_resource_candidates("sound://a%20b.mp3");
    assert!(spaced.contains(&r"\a b.mp3".to_owned()));
    assert!(spaced.contains(&r"\a%20b.mp3".to_owned()));

    let literal_hash = sound_resource_candidates("sound://track#1.mp3");
    assert!(literal_hash.contains(&r"\track#1.mp3".to_owned()));

    let audio_scheme = sound_resource_candidates("audio://a%23b.ogg");
    assert!(audio_scheme.contains(&r"\a#b.mp3".to_owned()));

    assert!(sound_resource_candidates("").is_empty());
    assert!(sound_resource_candidates("sound://").is_empty());
}

#[test]
fn leading_dot_slash_in_relative_image_resolves_and_preserves_original_ref() {
    let tmp = tmp_dir("dot_slash_resource");
    std::fs::create_dir_all(tmp.join("oa10simp")).unwrap();
    let img = b"JPEGDATA";
    std::fs::write(tmp.join("oa10simp").join("thumb_flowers.jpg"), img).unwrap();
    let mut b = InlineBudget::new();
    let mut r = ResourceResolver::new(Some(&tmp), None, &mut b);
    let out = r.resolve_relative_images(r#"<img src="./oa10simp/thumb_flowers.jpg">"#);
    assert!(
        out.contains(&format!("data:image/jpeg;base64,{}", b64(img))),
        "./ 开头的本地资源应正常内联：{out}"
    );
    assert!(
        out.contains(r#"data-orig-src="./oa10simp/thumb_flowers.jpg""#),
        "原始引用应保留给 CSS 兼容选择器：{out}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn collins3_control_wrapped_image_refs_resolve_after_normalization() {
    let tmp = tmp_dir("collins3_control_wrapped_images");
    let img = b"PNGDATA";
    std::fs::write(tmp.join("8CB0DC57.png"), img).unwrap();
    let mut b = InlineBudget::new();
    let mut r = ResourceResolver::new(Some(&tmp), None, &mut b);
    let out = r.resolve_relative_images("<img src=\"\u{001e}8CB0DC57.png\u{001f}\">");
    assert!(
        out.contains(&format!("data:image/png;base64,{}", b64(img))),
        "Collins3 的控制字符包裹路径应命中真实资源：{out:?}"
    );
    assert!(
        !out.contains('\u{001e}') && !out.contains('\u{001f}'),
        "{out:?}"
    );
    assert_eq!(
        normalize_resource_ref("\u{001e}8CB0DC57.png\u{001f}"),
        Some("8CB0DC57.png".into())
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn ode_living_legacy_base64_attribute_is_promoted_to_src_before_sanitizing() {
    let tmp = tmp_dir("ode_living_base64_image");
    let mut b = InlineBudget::new();
    let mut r = ResourceResolver::new(Some(&tmp), None, &mut b);
    let raw = "<img class=\"ode3img\" base64=\"data:image/png;base64,AAAA\"/>";
    let resolved = r.resolve_relative_images(raw);
    assert!(
        resolved.contains("<img class=\"ode3img\" base64=\"data:image/png;base64,AAAA\" src=\"data:image/png;base64,AAAA\"/>"),
        "ODE Living 的 base64 属性应提升为 src：{resolved:?}"
    );
    let clean = sanitize::sanitize_fragment(&resolved);
    assert!(
        clean.contains("src=\"data:image/png;base64,AAAA\""),
        "{clean}"
    );
    assert!(!clean.contains(" base64=\""), "{clean}");
    // 只提升真正的图片 data URL，不接受 text/html / javascript 等值。
    let bad = r.resolve_relative_images("<img base64=\"javascript:alert(1)\">");
    assert!(!bad.contains("src="), "{bad}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn audit_override_style_css_is_sanitized_and_capped() {
    let tmp = tmp_dir("override_css");
    std::fs::write(
        tmp.join("pandadict-override.css"),
        "@import url(https://evil.example/a.css); HEADER{color:red;}",
    )
    .unwrap();
    let out = append_dir_override("<HEADER>hi</HEADER>", Some(&tmp));
    assert!(!out.contains("@import"), "{out}");
    assert!(!out.contains("evil.example"), "{out}");
    assert!(out.contains("HEADER{color:red;}"), "{out}");
    // 超大覆盖文件被丢弃
    std::fs::write(
        tmp.join("pandadict-override.css"),
        vec![b'x'; MAX_OVERRIDE_CSS_BYTES + 1],
    )
    .unwrap();
    let out2 = append_dir_override("<HEADER>hi</HEADER>", Some(&tmp));
    assert_eq!(out2, "<HEADER>hi</HEADER>");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inline_stylesheets_preserves_utf8_content() {
    let tmp = tmp_dir("inline_utf8");
    let html = "fla\u{028A}\u{0259}\u{02B3} 花朵 \u{EA27} <span class=\"h\">hi</span>";
    let out = inline_stylesheets(&tmp, None, html, &mut budget());
    assert!(out.contains("flaʊəʳ"), "音标应原样保留：{out:?}");
    assert!(out.contains("花朵"), "中文应原样保留：{out:?}");
    assert!(out.contains('\u{EA27}'), "PUA 图标应原样保留：{out:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn append_dir_override_injects_when_file_exists() {
    let tmp = tmp_dir("override_test");
    std::fs::write(tmp.join("pandadict-override.css"), "HEADER{color:red;}\n").unwrap();
    let out = append_dir_override("<HEADER>hi</HEADER>", Some(&tmp));
    assert!(out.contains("HEADER{color:red;}"), "应追加覆盖样式：{out}");
    // 空文件 → 原样
    std::fs::write(tmp.join("pandadict-override.css"), "  \n").unwrap();
    let out2 = append_dir_override("<HEADER>hi</HEADER>", Some(&tmp));
    assert_eq!(out2, "<HEADER>hi</HEADER>");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn append_dir_override_skips_when_missing() {
    let tmp = tmp_dir("override_none");
    let out = append_dir_override("<HEADER>hi</HEADER>", Some(&tmp));
    assert_eq!(out, "<HEADER>hi</HEADER>");
    assert_eq!(append_dir_override("<b>x</b>", None), "<b>x</b>");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fallback_disk_css_picks_single_file() {
    let tmp = tmp_dir("fb_css");
    std::fs::write(tmp.join("Vocabulary.com Dictionary.css"), "body{color:red}").unwrap();
    let out = fallback_disk_css(&tmp).unwrap_or_default();
    assert!(
        out.contains("body{color:red}"),
        "单 css 文件应被取用：{out}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fallback_disk_css_prefers_mdx_stem_match() {
    let tmp = tmp_dir("fb_css2");
    std::fs::write(tmp.join("a-styles.css"), "/* a */").unwrap();
    std::fs::write(tmp.join("b-main.css"), "/* b */").unwrap();
    std::fs::write(tmp.join("b-main.mdx"), "").unwrap();
    let out = fallback_disk_css(&tmp).unwrap_or_default();
    assert!(out.contains("b"), "应优先与 mdx 同 stem 的 css：{out}");
    // 无目录 → None
    assert!(fallback_disk_css(&std::env::temp_dir().join("pandadict_no_such_dir_zzz")).is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}

// ────────────────────────────────────────────────────────────
// ResourceResolver：统一本地优先 → MDD、预算、去重、缓存
// ────────────────────────────────────────────────────────────

#[test]
fn resolver_prefers_local_regular_files_then_mdd_for_img_css_and_fonts() {
    let tmp = tmp_dir("resolver_priority");
    std::fs::create_dir_all(tmp.join("img")).unwrap();
    std::fs::create_dir_all(tmp.join("fonts")).unwrap();
    std::fs::write(tmp.join("img").join("a.png"), b"LOCAL-IMG").unwrap();
    // 300KB > 旧的 256KB 字体硬上限，必须仍能内联。
    let big_font = {
        let mut v = b"wOF2".to_vec();
        v.extend(std::iter::repeat_n(b'f', 300_000));
        v
    };
    std::fs::write(tmp.join("fonts").join("main.woff2"), &big_font).unwrap();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'></svg>";
    let mdd_bytes = crate::render::tests::build_mdd_v2(
        "Book",
        &[
            (r"\img\a.png", b"MDD-IMG"),
            (r"\img\only-mdd.png", b"MDD-ONLY"),
            (r"\fonts\main.woff2", b"MDD-FONT"),
            (r"\img\dir\sub.svg", svg),
        ],
    );
    let mut set = mdd_set(&tmp, "Book", &[mdd_bytes]);
    let html = concat!(
        r#"<img src="img/a.png">"#,
        r#"<img src='img/only-mdd.png?v=1#frag'>"#,
        r#"<img src="img/a.png?v=9">"#,
        r#"<p style="background:url('img/a.png?x#y')"></p>"#,
        r#"<style>@font-face{font-family:'x';src:url("fonts/main.woff2") format('woff2')}</style>"#,
        r#"<style>.q{background:url(img/dir/sub.svg#icon)}</style>"#,
    );
    let mut budget = InlineBudget::new();
    let (out, encodes) = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set), &mut budget);
        let out = r.inline_stylesheets(html);
        let out = r.resolve_css_in_html(&out);
        let out = r.resolve_relative_images(&out);
        (out, r.encode_count())
    };

    let local_png = format!("data:image/png;base64,{}", b64(b"LOCAL-IMG"));
    assert!(out.contains(&local_png), "本地图片应被内联：{out}");
    assert!(
        !out.contains(&b64(b"MDD-IMG")),
        "同名资源本地文件必须优先于 MDD：{out}"
    );
    assert!(
        out.contains(&format!("data:image/png;base64,{}", b64(b"MDD-ONLY"))),
        "本地缺失时应回退 MDD：{out}"
    );
    assert!(
        out.contains(&format!("data:image/svg+xml;base64,{}", b64(svg))),
        "MDD 里的 svg 应以 image/svg+xml 内联：{out}"
    );
    assert!(
        out.contains("data:font/woff2;base64,") && !out.contains(&b64(b"MDD-FONT")),
        "本地 300KB 字体应被内联（不再受 256KB 限制）且优先于 MDD：{out}"
    );
    let local_font_b64 = b64(&big_font);
    assert!(
        out.contains(&local_font_b64[..64]),
        "内联字体应为本地文件内容"
    );
    assert!(
        !out.contains("url(img/dir/sub.svg"),
        "不应残留相对 url：{out}"
    );
    assert!(!out.contains("url('img/a.png"), "不应残留相对 url：{out}");
    // 4 个不同资源各编码一次：a.png（3 处引用，含 query/hash 变体）、only-mdd、
    // main.woff2、sub.svg。
    assert_eq!(encodes, 4, "同一资源只应 base64 一次");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn css_unresolvable_relative_url_becomes_none_and_schemes_are_kept() {
    let tmp = tmp_dir("resolver_css_none");
    let css = concat!(
        ".a{background:url(img/missing.png)}",
        ".b{background:url('http://example.com/y.png')}",
        ".c{background:url(data:image/png;base64,AAAA)}",
        ".d{background:url(#frag)}",
        ".e{background:url(//cdn.example/x.png)}",
        r#".f{background:url("data:image/svg+xml;utf8,<svg>(x)</svg>")}"#,
        ".g{background:URL( img/missing2.png )}",
    );
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut budget);
        r.resolve_css_urls(css)
    };
    assert!(
        out.contains(".a{background:none}"),
        "缺失相对 url 应置 none：{out}"
    );
    assert!(
        out.contains(".g{background:none}"),
        "大写 URL( 也应处理：{out}"
    );
    assert!(!out.contains("missing.png"), "不得残留悬空相对路径：{out}");
    assert!(!out.contains("missing2.png"), "{out}");
    assert!(
        out.contains("url('http://example.com/y.png')"),
        "http 原样保留：{out}"
    );
    assert!(out.contains("url(data:image/png;base64,AAAA)"), "{out}");
    assert!(out.contains("url(#frag)"), "{out}");
    assert!(out.contains("url(//cdn.example/x.png)"), "{out}");
    assert!(
        out.contains(r#"url("data:image/svg+xml;utf8,<svg>(x)</svg>")"#),
        "带引号 data URL 内的括号不应破坏 token：{out}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn font_over_256kb_is_inlined_only_within_budget_else_none() {
    let tmp = tmp_dir("resolver_font_budget");
    let font = {
        let mut v = b"wOF2".to_vec();
        v.extend(std::iter::repeat_n(b'x', 300_000));
        v
    };
    std::fs::write(tmp.join("big.woff2"), &font).unwrap();
    let css = "@font-face{font-family:x;src:url(big.woff2) format('woff2')}";

    // 预算充足：300KB 字体完整内联。
    let mut ok_budget = InlineBudget::new();
    let (ok, encodes) = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut ok_budget);
        let out = r.resolve_css_urls(css);
        (out, r.encode_count())
    };
    assert_eq!(encodes, 1);
    assert!(ok.contains("data:font/woff2;base64,"), "应内联字体：{ok}");
    assert!(!ok.contains("big.woff2"), "不应残留相对字体路径：{ok}");
    let font_url = format!("data:font/woff2;base64,{}", b64(&font));
    assert!(ok.contains(&font_url));
    assert_eq!(ok_budget.data_bytes, MAX_INLINE_DATA_BYTES - font_url.len());

    // 预算不足：显式 none，且不扣 data 预算。
    let mut tiny = InlineBudget {
        css_bytes: 0,
        data_bytes: 32,
    };
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut tiny);
        r.resolve_css_urls(css)
    };
    assert_eq!(out, "@font-face{font-family:x;src:none format('woff2')}");
    assert_eq!(tiny.data_bytes, 32, "未内联不应扣预算");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn same_resource_repeated_558_times_is_encoded_once_and_budgeted_per_occurrence() {
    let tmp = tmp_dir("resolver_dedupe");
    std::fs::create_dir_all(tmp.join("img")).unwrap();
    let mut img = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    img.extend(std::iter::repeat_n(b'i', 26 * 1024));
    std::fs::write(tmp.join("img").join("good.png"), &img).unwrap();
    let expected = format!("data:image/png;base64,{}", b64(&img));

    let mut html = String::new();
    for i in 0..558 {
        html.push_str(&format!("<img src=\"img/good.png?v={i}#x\">"));
    }
    let mut budget = InlineBudget::new();
    let (out, encodes) = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut budget);
        let out = r.resolve_relative_images(&html);
        (out, r.encode_count())
    };
    assert_eq!(encodes, 1, "同一词条内同一图片应只 base64 一次");
    assert_eq!(
        out.matches(&expected).count(),
        558,
        "558 处引用都应输出（复用的）完整 data URL"
    );
    assert!(
        !out.contains(" src=\"img/good.png"),
        "不应残留相对 src（原始引用只允许保存在 data-orig-src）：{out}"
    );
    assert_eq!(
        out.matches("data-orig-src=").count(),
        558,
        "每个被内联的图片都应记录原始引用：{out}"
    );
    let url_len = expected.len();
    assert_eq!(
        budget.data_bytes,
        MAX_INLINE_DATA_BYTES - url_len * 558,
        "预算应按每次出现扣减，而不是只扣一次"
    );

    // 预算只够两次时：缓存（这次已有跨词条命中）只省编码，不绕过预算统计。
    budget.data_bytes = url_len * 2;
    let (out2, encodes2) = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut budget);
        let out = r.resolve_relative_images(&html);
        (out, r.encode_count())
    };
    assert!(encodes2 <= 1, "同一资源最多编码一次");
    assert_eq!(out2.matches(&expected).count(), 2, "预算只允许内联两处");
    assert_eq!(budget.data_bytes, 0);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn shared_readonly_cache_reuses_url_across_entries_but_deducts_each_budget() {
    let tmp = tmp_dir("resolver_shared");
    std::fs::create_dir_all(tmp.join("img")).unwrap();
    let img = b"\x89PNG\r\n\x1a\nshared-image-bytes";
    std::fs::write(tmp.join("img").join("s.png"), img).unwrap();
    let expected = format!("data:image/png;base64,{}", b64(img));

    let mut b1 = InlineBudget::new();
    let out1 = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut b1);
        let out = r.resolve_relative_images("<img src=\"img/s.png\">");
        assert_eq!(r.encode_count(), 1, "首次应实际编码");
        assert_eq!(r.shared_hit_count(), 0);
        out
    };
    assert!(out1.contains(&expected), "{out1}");
    assert_eq!(b1.data_bytes, MAX_INLINE_DATA_BYTES - expected.len());

    let mut b2 = InlineBudget::new();
    let out2 = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut b2);
        let out = r.resolve_relative_images("<img src='img/s.png?x=1'>");
        assert_eq!(r.encode_count(), 0, "第二条词条应命中跨词条只读缓存");
        assert_eq!(r.shared_hit_count(), 1);
        out
    };
    assert!(out2.contains(&expected), "{out2}");
    assert_eq!(
        b2.data_bytes,
        MAX_INLINE_DATA_BYTES - expected.len(),
        "缓存命中也必须扣本次词条的预算"
    );

    // 本次预算不足：即使命中缓存也不得内联（不绕过预算统计）。
    let mut b3 = InlineBudget {
        css_bytes: 0,
        data_bytes: expected.len() - 1,
    };
    let out3 = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut b3);
        r.resolve_relative_images("<img src=\"img/s.png\">")
    };
    assert_eq!(out3, "<img src=\"img/s.png\">", "预算不足不应内联：{out3}");
    assert_eq!(b3.data_bytes, expected.len() - 1);

    // 本地文件变更（mtime/len 变化）后缓存自然失效，读到新内容。
    let changed = b"\x89PNG\r\n\x1a\nCHANGED-BYTES-NEW";
    std::fs::write(tmp.join("img").join("s.png"), changed).unwrap();
    let changed_expected = format!("data:image/png;base64,{}", b64(changed));
    let mut b4 = InlineBudget::new();
    let out4 = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut b4);
        r.resolve_relative_images("<img src=\"img/s.png\">")
    };
    assert!(
        out4.contains(&changed_expected),
        "文件变更后应读到新内容：{out4}"
    );
    assert!(!out4.contains(&expected), "{out4}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn resolver_rejects_traversal_for_img_css_and_file_refs() {
    let tmp = tmp_dir("resolver_escape");
    let secret = tmp.parent().unwrap().join(format!(
        "pandadict_secret_render_{}_{}.png",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&secret, b"TOP-SECRET-BYTES").unwrap();
    let name = secret.file_name().unwrap().to_string_lossy().into_owned();
    let html = format!(
        "<img src='../{name}'><img src=\"file://../{name}\"><p style=\"background:url('../{name}')\"></p>"
    );
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut budget);
        let out = r.resolve_file_refs(&html);
        let out = r.resolve_css_in_html(&out);
        r.resolve_relative_images(&out)
    };
    let secret_b64 = b64(b"TOP-SECRET-BYTES");
    assert!(!out.contains(&secret_b64), "不得读取目录外文件：{out}");
    assert!(out.contains("none"), "CSS 越界引用应置 none：{out}");
    assert!(!out.contains(&secret_b64), "{out}");
    let _ = std::fs::remove_file(&secret);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn file_refs_and_more_font_mimes_resolve_local_first_then_mdd() {
    let tmp = tmp_dir("resolver_mimes");
    std::fs::write(tmp.join("local.svg"), b"<svg/>").unwrap();
    let mdd_bytes = crate::render::tests::build_mdd_v2(
        "Book",
        &[
            (r"\f.woff2", b"WOFF2DATA"),
            (r"\f.woff", b"WOFFDATA"),
            (r"\f.ttf", b"TTFDATA"),
            (r"\f.otf", b"OTFDATA"),
            (r"\f.eot", b"EOTDATA"),
            (r"\mdd.svg", b"<svg/>"),
            (r"\local.svg", b"<svg>MDD-SHADOW</svg>"),
            (r"\p.png", b"PNGDATA"),
        ],
    );
    let mut set = mdd_set(&tmp, "Book", &[mdd_bytes]);
    let html = concat!(
        "<style>@font-face{src:url(f.woff2) format('woff2'),url('f.woff') format('woff'),",
        "url(\"f.ttf\") format('truetype'),url(f.otf),url(f.eot)}",
        " .a{background:url(file://mdd.svg)}</style>",
        "<img src='file://local.svg'><img src=\"file://p.png\">",
    );
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set), &mut budget);
        let out = r.inline_stylesheets(html);
        let out = r.resolve_file_refs(&out);
        let out = r.resolve_css_in_html(&out);
        r.resolve_relative_images(&out)
    };
    for (mime, data) in [
        ("font/woff2", "WOFF2DATA"),
        ("font/woff", "WOFFDATA"),
        ("font/ttf", "TTFDATA"),
        ("font/otf", "OTFDATA"),
        ("application/vnd.ms-fontobject", "EOTDATA"),
        ("image/png", "PNGDATA"),
    ] {
        let needle = format!("data:{mime};base64,{}", b64(data.as_bytes()));
        assert!(out.contains(&needle), "应以 {mime} 内联 {data}：{out}");
    }
    let svg = format!("data:image/svg+xml;base64,{}", b64(b"<svg/>"));
    assert_eq!(
        out.matches(&svg).count(),
        2,
        "本地 svg 与 mdd svg 都应内联：{out}"
    );
    assert!(
        !out.contains(&b64(b"<svg>MDD-SHADOW</svg>")),
        "file:// 引用同样应本地文件优先于 MDD：{out}"
    );
    assert!(!out.contains("file://"), "file:// 引用应全部被内联：{out}");
    assert!(!out.contains("url(f.woff2"), "{out}");
    assert!(!out.contains("url(f.otf"), "{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn resolve_css_in_html_handles_style_blocks_and_attributes_but_skips_scripts() {
    let tmp = tmp_dir("resolver_css_html");
    std::fs::write(tmp.join("a.png"), b"APNG").unwrap();
    std::fs::write(tmp.join("b.png"), b"BPNG").unwrap();
    let html = concat!(
        r#"<style>.x{background:url(a.png?v=1)}</style>"#,
        r#"<div style="background:url('b.png#h')">t</div>"#,
        r#"<script>var s="<style>.y{background:url(a.png)}</style>";</script>"#,
        r#"<style>.z{background:url(missing.png)}</style>"#,
    );
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), None, &mut budget);
        r.resolve_css_in_html(html)
    };
    let a = format!("url(data:image/png;base64,{})", b64(b"APNG"));
    let b = format!("url(data:image/png;base64,{})", b64(b"BPNG"));
    assert!(out.contains(&a), "style 块 / style 属性应内联：{out}");
    assert!(out.contains(&b), "style 属性应内联：{out}");
    assert!(
        out.contains(".z{background:none}"),
        "缺失 url 应置 none：{out}"
    );
    assert!(!out.contains("missing.png"), "{out}");
    assert!(
        out.contains(r#"<script>var s="<style>.y{background:url(a.png)}</style>";</script>"#),
        "script 内容不应被改写：{out}"
    );
    // style 属性里插入的 data URL 不得含裸双引号破坏属性。
    assert!(
        out.contains(&format!(r#"<div style="background:{b}">t</div>"#)),
        "style 属性应保持完整：{out}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn main_mdd_pack_wins_over_volume_for_same_key() {
    let tmp = tmp_dir("resolver_main_pack");
    let main = crate::render::tests::build_mdd_v2("Main", &[(r"\x.png", b"MAIN")]);
    let vol = crate::render::tests::build_mdd_v2("Vol1", &[(r"\x.png", b"VOL1")]);
    let mut set = mdd_set(&tmp, "Book", &[main, vol]);
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set), &mut budget);
        r.resolve_relative_images("<img src=\"x.png\">")
    };
    assert!(
        out.contains(&format!("data:image/png;base64,{}", b64(b"MAIN"))),
        "{out}"
    );
    assert!(!out.contains(&b64(b"VOL1")), "主包应优先：{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn shared_mdd_cache_does_not_mix_two_dictionaries_in_same_dir() {
    let tmp = tmp_dir("resolver_two_dicts");
    let a = crate::render::tests::build_mdd_v2("A", &[(r"\img\x.png", b"AAA")]);
    let b = crate::render::tests::build_mdd_v2("B", &[(r"\img\x.png", b"BBB")]);
    std::fs::write(tmp.join("A.mdd"), a).unwrap();
    std::fs::write(tmp.join("B.mdd"), b).unwrap();
    std::fs::write(tmp.join("A.mdx"), b"").unwrap();
    std::fs::write(tmp.join("B.mdx"), b"").unwrap();
    let mut set_a = MddSet::discover(&tmp.join("A.mdx"));
    let mut set_b = MddSet::discover(&tmp.join("B.mdx"));
    let mut ba = InlineBudget::new();
    let out_a = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set_a), &mut ba);
        r.resolve_relative_images("<img src=\"img/x.png\">")
    };
    let mut bb = InlineBudget::new();
    let out_b = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set_b), &mut bb);
        r.resolve_relative_images("<img src=\"img/x.png\">")
    };
    assert!(out_a.contains(&b64(b"AAA")), "{out_a}");
    assert!(
        out_b.contains(&b64(b"BBB")),
        "第二部词典不得命中第一部词典的缓存：{out_b}"
    );
    assert!(!out_b.contains(&b64(b"AAA")), "{out_b}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn volumes_are_probed_in_fixed_number_order_not_by_file_size() {
    let tmp = tmp_dir("resolver_volume_order");
    // 故意让 .1 比 .2 大：旧实现按体积排序会把 .2 排在前面。
    let vol1 = crate::render::tests::build_mdd_v2(
        "Vol1",
        &[
            (r"\filler.bin", &vec![b'x'; 8192]),
            (r"\img\x.png", b"VOL1"),
        ],
    );
    let vol2 = crate::render::tests::build_mdd_v2("Vol2", &[(r"\img\x.png", b"VOL2")]);
    let main = crate::render::tests::build_mdd_v2("Main", &[(r"\main.png", b"MAIN")]);
    let mut set = mdd_set(&tmp, "Book", &[main, vol1, vol2]);
    let mut budget = InlineBudget::new();
    let out = {
        let mut r = ResourceResolver::new(Some(&tmp), Some(&mut set), &mut budget);
        r.resolve_relative_images("<img src=\"img/x.png\">")
    };
    assert!(
        out.contains(&b64(b"VOL1")),
        ".1 分卷应优先于 .2 分卷（与文件体积无关）：{out}"
    );
    assert!(!out.contains(&b64(b"VOL2")), "{out}");
    let _ = std::fs::remove_dir_all(&tmp);
}
