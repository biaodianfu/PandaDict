//! MDict (.mdx) 词典查询示例。
//!
//! 运行（需要 `mdict` feature）：
//!
//! ```bat
//! cargo run --features mdict --example mdict_query -- "E:\词典分级\S\牛津高阶英汉双解词典(简体)第8版\牛津高阶8简体.mdx"
//! ```
//!
//! 不带参数时，会依次探测 `E:\词典分级` 下所有 `.mdx` 并报告各自状态
//! （可直接解析 / 需要注册码 / 格式不支持）。

use panda_dict::mdict::Mdx;
use std::env;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() > 1 {
        query_one(Path::new(&args[1]));
    } else {
        scan_dir(Path::new(r"E:\词典分级"));
    }
}

/// 打开单个词典并查询若干示例词。
fn query_one(path: &Path) {
    println!("打开：{}", path.display());
    let t0 = Instant::now();
    let mut mdx = match Mdx::open(path) {
        Ok(m) => m,
        Err(e) => {
            println!("  ✗ 打开失败：{e}\n");
            return;
        }
    };
    println!(
        "  ✓ {}（{} 条原始记录 / {} 个不同词头），索引耗时 {:?}",
        mdx.title(),
        mdx.len(),
        mdx.unique_len(),
        t0.elapsed()
    );

    for word in [
        "hello",
        "serendipity",
        "ephemeral",
        "plethora",
        "zzz_not_a_word",
    ] {
        let t = Instant::now();
        match mdx.lookup(word) {
            Ok(Some(html)) => {
                let plain = strip_tags(&html);
                let preview: String = plain.chars().take(90).collect();
                println!("  [{word}] {:?}  ({:?})", preview, t.elapsed());
            }
            Ok(None) => println!("  [{word}] (未收录)"),
            Err(e) => println!("  [{word}] 查询出错：{e}"),
        }
        if let Ok(all) = mdx.lookup_all(word) {
            if all.len() > 1 {
                println!("      ↳ 同词头共 {} 条记录（lookup_all）", all.len());
            }
        }
    }
    println!("  联想 'zoo'：{:?}\n", mdx.suggest("zoo", 6));
}

/// 扫描目录下所有 .mdx，报告各自可解析性。
fn scan_dir(root: &Path) {
    if !root.exists() {
        println!("目录不存在：{}\n改用手动指定：cargo run --features mdict --example mdict_query -- <文件路径>", root.display());
        return;
    }
    let mut files = Vec::new();
    collect_mdx(root, &mut files);
    files.sort();
    println!(
        "在 {} 下找到 {} 个 .mdx 文件\n",
        root.display(),
        files.len()
    );
    let table_header = format!("{:<44} {:<28}", "词典", "状态");
    println!("{table_header}");
    println!("{}", "-".repeat(74));
    for f in files {
        let name = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let name: String = name.chars().take(42).collect();
        let t0 = Instant::now();
        match Mdx::open(&f) {
            Ok(mut m) => {
                // 不能把查询错误静默当作“未命中”：解析/解压失败要如实显示。
                let probe = match m.lookup("the") {
                    Ok(Some(_)) => "命中".to_owned(),
                    Ok(None) => "未收录".to_owned(),
                    Err(e) => format!("查询出错：{e}"),
                };
                println!(
                    "{name:<44} ✓ 已建立索引，{} 条原始记录 / {} 个不同词头，耗时 {:?}，抽样查询 'the'：{probe}",
                    m.len(),
                    m.unique_len(),
                    t0.elapsed()
                );
            }
            Err(e) => {
                let msg = format!("{e}");
                let first = msg.lines().next().unwrap_or("");
                println!("{name:<44} ✗ {first}");
            }
        }
    }
}

fn collect_mdx(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut visited = std::collections::HashSet::new();
    collect_mdx_inner(dir, out, &mut visited);
}

fn collect_mdx_inner(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    visited: &mut std::collections::HashSet<PathBuf>,
) {
    // 与 Registry::scan 一致：跳过符号链接/junction，并用真实路径去重防环。
    let Ok(canonical) = std::fs::canonicalize(dir) else {
        return;
    };
    if !visited.insert(canonical) {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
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
}

/// 极简 HTML 去标签：把 `<...>` 换成空格并压缩空白，用于终端预览。
///
/// 仅用于命令行展示，GUI 里会保留原始 HTML 结构。
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
