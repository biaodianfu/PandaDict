//! `render_entry` 的整合测试：验证固定管线顺序、内联预算与 `.mdd` 锁回退。

use std::sync::Mutex;

use panda_dict::mdict::MddSet;

use super::*;
use crate::test_support::tmp_dir;

// ────────────────────────────────────────────────────────────
// 合成 MDD 2.0 夹具（未压缩块，无需额外依赖）
// ────────────────────────────────────────────────────────────

/// 未压缩块：`[4]压缩类型=0 + [4]adler32(解压数据) + 原始载荷`。
fn raw_block(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8, 0, 0, 0];
    out.extend_from_slice(&panda_dict::mdict::adler32(raw).to_be_bytes());
    out.extend_from_slice(raw);
    out
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// 合成 MDD 2.0 文件：键恒 UTF-16LE，记录是原始字节（不带终止符）。
pub(super) fn build_mdd_v2(title: &str, resources: &[(&str, &[u8])]) -> Vec<u8> {
    let xml = format!(
        r#"<Library_Data GeneratedByEngineVersion="2.0" Encrypted="No" Encoding="UTF-16" Title="{title}"/>"#
    );
    let xml_bytes = utf16le(&xml);
    let mut data = Vec::new();
    data.extend_from_slice(&(xml_bytes.len() as u32).to_be_bytes());
    data.extend_from_slice(&xml_bytes);
    data.extend_from_slice(&panda_dict::mdict::adler32(&xml_bytes).to_le_bytes());

    let mut record_data: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for (_, bytes) in resources {
        starts.push(record_data.len());
        record_data.extend_from_slice(bytes);
    }
    let rec_block = raw_block(&record_data);

    let mut key_raw: Vec<u8> = Vec::new();
    for (i, (key, _)) in resources.iter().enumerate() {
        key_raw.extend_from_slice(&(starts[i] as u64).to_be_bytes());
        key_raw.extend_from_slice(&utf16le(key));
        key_raw.extend_from_slice(&[0u8, 0u8]);
    }
    let key_block = raw_block(&key_raw);

    let first = resources.first().map_or("", |r| r.0);
    let last = resources.last().map_or("", |r| r.0);
    let units = |s: &str| s.encode_utf16().count();
    let mut info = Vec::new();
    info.extend_from_slice(&(resources.len() as u64).to_be_bytes());
    info.extend_from_slice(&(units(first) as u16).to_be_bytes());
    info.extend_from_slice(&utf16le(first));
    info.extend_from_slice(&[0u8, 0u8]);
    info.extend_from_slice(&(units(last) as u16).to_be_bytes());
    info.extend_from_slice(&utf16le(last));
    info.extend_from_slice(&[0u8, 0u8]);
    info.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    info.extend_from_slice(&(key_raw.len() as u64).to_be_bytes());
    let mut blob = vec![0u8, 0, 0, 0];
    blob.extend_from_slice(&panda_dict::mdict::adler32(&info).to_be_bytes());
    blob.extend_from_slice(&info);

    let mut header = Vec::new();
    header.extend_from_slice(&1u64.to_be_bytes());
    header.extend_from_slice(&(resources.len() as u64).to_be_bytes());
    header.extend_from_slice(&(info.len() as u64).to_be_bytes());
    header.extend_from_slice(&(blob.len() as u64).to_be_bytes());
    header.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    data.extend_from_slice(&header);
    data.extend_from_slice(&panda_dict::mdict::adler32(&header).to_be_bytes());
    data.extend_from_slice(&blob);
    data.extend_from_slice(&key_block);

    data.extend_from_slice(&1u64.to_be_bytes());
    data.extend_from_slice(&(resources.len() as u64).to_be_bytes());
    data.extend_from_slice(&16u64.to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u64).to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u64).to_be_bytes());
    data.extend_from_slice(&(record_data.len() as u64).to_be_bytes());
    data.extend_from_slice(&rec_block);
    data
}

#[test]
fn render_entry_runs_mojibake_inline_sanitize_then_override() {
    let tmp = tmp_dir("render_entry_order");
    std::fs::write(tmp.join("entry.css"), ".pos{color:red;}").unwrap();
    std::fs::write(tmp.join("pandadict-override.css"), "HEADER{color:blue;}").unwrap();

    // 「花朵」被二次编码后的形式（UTF-8 字节被逐字节按 Latin-1 解码再按 UTF-8 存回）。
    let mojibake_cn = "\u{E8}\u{8A}\u{B1}\u{E6}\u{9C}\u{B5}";
    let html = format!(
        "<link rel=\"stylesheet\" href=\"entry.css\"><script>alert(1)</script><span class=\"pos\">{mojibake_cn}{pua}</span><img src=\"x.png\" onclick=\"playSound(1)\">",
        pua = '\u{EA27}'
    );
    let out = render_entry(html, Some(&tmp), None);

    // 1) 先做 mojibake 修复：二次编码被还原，命中后 PUA 字形交还给内联字体渲染。
    assert!(out.contains("花朵"), "应修复二次编码：{out}");
    assert!(!out.contains('\u{8A}'), "不应残留 C1 控制字符：{out}");
    assert!(out.contains('\u{EA27}'), "mojibake 命中时应保留 PUA：{out}");

    // 2) 再做磁盘 CSS 内联：link 被替换为 <style>。
    assert!(out.contains(".pos{color:red;}"), "应内联 CSS：{out}");
    assert!(!out.contains("entry.css"), "link 应被丢弃：{out}");

    // 3) 资源内联之后才做白名单净化：脚本/事件被清除，内联样式与应用兜底样式保留。
    assert!(!out.contains("<script"), "{out}");
    assert!(!out.contains("alert(1)"), "{out}");
    assert!(!out.contains("onclick"), "{out}");
    assert!(out.contains(r#"data-pd-pronounce="1""#), "{out}");
    assert!(out.contains("tts_button"), "应追加应用兜底样式：{out}");

    // 4) 目录 override 最后追加：位于应用兜底样式之后，且是输出末尾。
    let app_style_pos = out.rfind("tts_button").unwrap();
    let override_pos = out.rfind("HEADER{color:blue;}").unwrap();
    assert!(
        override_pos > app_style_pos,
        "目录 override 应在应用兜底样式之后：{out}"
    );
    assert!(
        out.ends_with("<style>HEADER{color:blue;}</style>"),
        "目录 override 应在最后：{out}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn render_entry_respects_css_budget_and_resets_it_per_entry() {
    let tmp = tmp_dir("render_entry_budget");
    std::fs::write(tmp.join("x.css"), ".pos{color:red;}").unwrap();
    let html = r#"<link rel="stylesheet" href="x.css"><span class="pos">noun</span>"#.to_owned();

    // 预算不足：即使磁盘上有可读 CSS 也不内联，link 被丢弃。
    let mut tiny = InlineBudget {
        css_bytes: 4,
        data_bytes: 0,
    };
    let starved = render_entry_with_budget(html.clone(), Some(&tmp), None, &mut tiny);
    assert!(
        !starved.contains(".pos{color:red;}"),
        "预算不足不应内联 CSS：{starved}"
    );
    assert!(
        !starved.contains("x.css"),
        "未内联的 link 应被丢弃：{starved}"
    );
    assert!(starved.contains("noun"), "正文应保留：{starved}");

    // 每条词条都新建一份完整预算：上一次调用耗尽预算不影响下一次。
    let fed = render_entry(html, Some(&tmp), None);
    assert!(
        fed.contains(".pos{color:red;}"),
        "新词条应重新获得完整预算：{fed}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn render_entry_locks_mdd_for_inlining_and_falls_back_when_poisoned() {
    let tmp = tmp_dir("render_entry_mdd");
    std::fs::write(tmp.join("x.css"), ".pos{color:red;}").unwrap();
    let html = r#"<link rel="stylesheet" href="x.css"><span class="pos">noun</span>"#;

    // 正常的 Some(&Mutex<MddSet>) 路径（空资源集）：锁可获取，磁盘 CSS 仍内联。
    let mdd = Mutex::new(MddSet::empty());
    let ok = render_entry(html.to_owned(), Some(&tmp), Some(&mdd));
    assert!(ok.contains(".pos{color:red;}"), "{ok}");
    assert!(mdd.lock().is_ok(), "渲染返回后 mdd 锁应已释放且未中毒");

    // 锁中毒时与旧行为一致：退化为「无 mdd」的磁盘内联，不 panic、不丢磁盘 CSS。
    let poisoned = Mutex::new(MddSet::empty());
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = poisoned.lock().expect("首次加锁");
        panic!("故意毒化 mdd 锁");
    }));
    assert!(poisoned.is_poisoned());
    let fallback = render_entry(html.to_owned(), Some(&tmp), Some(&poisoned));
    assert!(fallback.contains(".pos{color:red;}"), "{fallback}");
    assert!(fallback.contains("noun"), "{fallback}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn render_entry_resolves_local_first_then_mdd_for_all_resource_kinds() {
    let tmp = tmp_dir("render_entry_resources");
    std::fs::create_dir_all(tmp.join("img")).unwrap();
    std::fs::write(tmp.join("img").join("local.png"), b"LOCALPNG").unwrap();
    // OALD 风格：外链 CSS 与 280KB 正文字体都在 MDD 里；字体不受旧 256KB 限制。
    let big_font = {
        let mut v = b"wOF2".to_vec();
        v.extend(std::iter::repeat_n(b'z', 280_000));
        v
    };
    let css = concat!(
        ".p{color:red;background:url(img/mdd.png?v=1)}",
        " @font-face{font-family:x;src:url(fonts/big.woff2?#iefix) format('woff2')}",
        " .bad{background:url(img/missing.png)}",
    );
    let mdd_bytes = build_mdd_v2(
        "Book",
        &[
            (r"\style.css", css.as_bytes()),
            (r"\img\local.png", b"MDD-SHADOWED"),
            (r"\img\mdd.png", b"MDDPNG"),
            (r"\fonts\big.woff2", &big_font),
        ],
    );
    std::fs::write(tmp.join("Book.mdd"), mdd_bytes).unwrap();
    std::fs::write(tmp.join("Book.mdx"), b"").unwrap();
    let set = Mutex::new(MddSet::discover(&tmp.join("Book.mdx")));
    let html = concat!(
        r#"<link rel="stylesheet" href="style.css"><p class="p">word</p>"#,
        r#"<img src="img/local.png"><img src='img/mdd.png?x#y'><img src="img/local.png">"#,
        r#"<img src="data:image/png;base64,AAAA">"#,
        r#"<img src="https://evil.example/x.png" onerror="x()"><script>alert(1)</script>"#,
    );
    let out = render_entry(html.to_owned(), Some(&tmp), Some(&set));

    let local = format!("data:image/png;base64,{}", b64(b"LOCALPNG"));
    let from_mdd = format!("data:image/png;base64,{}", b64(b"MDDPNG"));
    assert!(out.contains(&local), "本地图片应内联：{out}");
    assert_eq!(
        out.matches(&local).count(),
        2,
        "重复图片两处都应输出：{out}"
    );
    assert!(out.contains(&from_mdd), "本地缺失时 img 应回退 MDD：{out}");
    assert!(
        !out.contains(&b64(b"MDD-SHADOWED")),
        "本地同名文件应优先于 MDD：{out}"
    );
    assert!(
        out.contains("data:font/woff2;base64,") && !out.contains("fonts/big.woff2"),
        "MDD 外链 CSS 里的 280KB 字体应被内联：{out}"
    );
    assert!(
        out.contains(&b64(&big_font)[..64]),
        "内联字体应来自 MDD 的完整内容"
    );
    assert!(
        !out.contains("url(img/mdd.png") && !out.contains("url('img/mdd.png"),
        "MDD CSS 里的相对 url 不应残留：{out}"
    );
    assert_eq!(
        out.matches("data-orig-src=").count(),
        3,
        "只有实际被内联的三张相对路径图片才应记录原始引用：{out}"
    );
    assert!(
        out.contains(r#"data-orig-src="img/local.png""#),
        "应保留本地图片的原始 src，供基于 src 路径的 CSS 规则兼容：{out}"
    );
    assert!(
        out.contains(r#"data-orig-src="img/mdd.png?x#y""#),
        "应保留带 query/hash 的 MDD 资源原始引用：{out}"
    );
    assert!(
        !out.contains("img/missing.png"),
        "缺失的相对 url 不应残留：{out}"
    );
    assert!(
        out.contains(".bad{background:none}"),
        "超限/缺失的 url 应显式 none：{out}"
    );
    assert!(out.contains("color:red"), "CSS 应内联进 style：{out}");
    assert!(!out.contains("style.css"), "link 应被替换掉：{out}");
    assert!(!out.contains("evil.example"), "远程 img 应被净化：{out}");
    assert!(!out.contains("alert(1)"), "脚本应被剥离：{out}");
    assert!(!out.contains("onerror"), "{out}");
    assert!(
        out.contains("data:image/png;base64,AAAA"),
        "已有 data URL 应原样保留：{out}"
    );
    assert!(out.contains("tts_button"), "应用兜底样式应存在：{out}");
    assert!(set.lock().is_ok(), "mdd 锁应已释放");

    let _ = std::fs::remove_dir_all(&tmp);
}

/// 测试用的 base64 编码（与实现同一标准字母表）。
fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
