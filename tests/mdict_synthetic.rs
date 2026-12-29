//! MDict 专项集成测试：全部使用**合成的** MDX / MDD 夹具，不依赖本机
//! `E:\词典分级` 下的真实词典。
//!
//! 覆盖：V1/V2 读取、UTF-16 编码别名、不支持的编码、畸形头部/越界偏移、
//! `open_from_index` 范围校验、MDD 标题/键顺序/多卷坏包处理、
//! Registry 缓存/启用/排序在 rescan 后的保留、详细查询错误 API、
//! 以及符号链接/junction 目录环防护。
//!
//! 运行：`cargo test --features mdict --test mdict_synthetic`
#![cfg(feature = "mdict")]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flate2::write::ZlibEncoder;
use flate2::Compression;
use panda_dict::mdict::{
    adler32, index_cache, registry::Registry, Mdd, MddSet, Mdx, MdxError, TextEncoding,
};

// ─────────────────────────────────────────────────────────────
// 临时目录
// ─────────────────────────────────────────────────────────────

static DIR_SEQ: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pandadict_mdict_it_{tag}_{}_{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ─────────────────────────────────────────────────────────────
// 合成 MDX / MDD 夹具构造器
// ─────────────────────────────────────────────────────────────

fn encode_text(s: &str, encoding: TextEncoding) -> Vec<u8> {
    encoding.encode(s)
}

/// 词头长度前缀里的“基本单元数”：UTF-8/旧多字节编码是字节数，UTF-16 是 16 位单元数。
fn unit_len(s: &str, encoding: TextEncoding) -> usize {
    match encoding {
        TextEncoding::Utf16Le | TextEncoding::Utf16Be => s.encode_utf16().count(),
        _ => encoding.encode(s).len(),
    }
}

fn null_width(encoding: TextEncoding) -> usize {
    encoding.terminator_width()
}

fn zlib_bytes(raw: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw).unwrap();
    enc.finish().unwrap()
}

/// 8 字节块头（[2,0,0,0] 的 zlib 类型 + 解压后 adler32） + zlib 载荷。
fn compress_block(raw: &[u8]) -> Vec<u8> {
    let mut block = vec![2, 0, 0, 0];
    block.extend_from_slice(&adler32(raw).to_be_bytes());
    block.extend_from_slice(&zlib_bytes(raw));
    block
}

/// 合成 MDX 1.x 文件。
///
/// * `label` —— 写进头部 `Encoding` 属性的原始字符串（用于别名/不支持编码测试）。
/// * `encoding` —— 实际写 key / 释义所用的编码。
/// * `record_blocks` —— 把释义拆成多少个 record block（测 LRU 多块）。
/// * `corrupt_first_offset` —— 把第一条 key_id 写成 1_000_000（打开成功、查询报错）。
#[allow(clippy::cast_possible_truncation)]
fn build_v1_ex(
    label: &str,
    encoding: TextEncoding,
    entries: &[(&str, &str)],
    record_blocks: usize,
    corrupt_first_offset: bool,
) -> Vec<u8> {
    build_v1_full(
        label,
        encoding,
        entries,
        record_blocks,
        corrupt_first_offset,
        "",
    )
}

/// 与 [`build_v1_ex`] 相同，但允许在 `<Dictionary ...>` 里追加额外属性
/// （例如 `KeyCaseSensitive="Yes"` 或 `StyleSheet="..."`）。
#[allow(clippy::cast_possible_truncation)]
fn build_v1_with_attrs(
    label: &str,
    encoding: TextEncoding,
    entries: &[(&str, &str)],
    extra_attrs: &str,
) -> Vec<u8> {
    build_v1_full(label, encoding, entries, 1, false, extra_attrs)
}

#[allow(clippy::cast_possible_truncation)]
fn build_v1_full(
    label: &str,
    encoding: TextEncoding,
    entries: &[(&str, &str)],
    record_blocks: usize,
    corrupt_first_offset: bool,
    extra_attrs: &str,
) -> Vec<u8> {
    let xml = format!(
        r#"<Dictionary GeneratedByEngineVersion="1.2" Encrypted="No" Encoding="{label}" Title="合成 V1 词典"{extra_attrs}/>"#
    );
    let xml_bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut data = Vec::new();
    data.extend_from_slice(&(xml_bytes.len() as u32).to_be_bytes());
    data.extend_from_slice(&xml_bytes);
    data.extend_from_slice(&adler32(&xml_bytes).to_le_bytes());

    // 1) 释义拼接 + 每条释义起点。
    let mut record_data: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for (_, def) in entries {
        starts.push(record_data.len());
        record_data.extend_from_slice(&encode_text(def, encoding));
        record_data.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    }
    let ends: Vec<usize> = (0..entries.len())
        .map(|i| {
            if i + 1 < entries.len() {
                starts[i + 1]
            } else {
                record_data.len()
            }
        })
        .collect();

    // 按释义边界拆 record blocks。
    let mut raw_blocks: Vec<&[u8]> = Vec::new();
    if entries.is_empty() {
        raw_blocks.push(&[]);
    } else {
        let wanted = record_blocks.max(1);
        let per = entries.len().div_ceil(wanted);
        let mut s = 0usize;
        while s < entries.len() {
            let e = (s + per).min(entries.len());
            raw_blocks.push(&record_data[starts[s]..ends[e - 1]]);
            s = e;
        }
    }
    let rec_blocks: Vec<Vec<u8>> = raw_blocks.iter().map(|raw| compress_block(raw)).collect();

    // 2) key block：key_id(u32) + key + NUL。
    let mut key_raw: Vec<u8> = Vec::new();
    for (i, (key, _)) in entries.iter().enumerate() {
        let mut key_id = starts[i] as u64;
        if corrupt_first_offset && i == 0 {
            key_id = 1_000_000;
        }
        key_raw.extend_from_slice(&(key_id as u32).to_be_bytes());
        key_raw.extend_from_slice(&encode_text(key, encoding));
        key_raw.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    }
    let key_block = compress_block(&key_raw);

    // 3) key block info（V1 未压缩）：count + first + last + comp + decomp。
    let first = entries.first().map_or("", |e| e.0);
    let last = entries.last().map_or("", |e| e.0);
    let mut info = Vec::new();
    info.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    info.push(unit_len(first, encoding) as u8);
    info.extend_from_slice(&encode_text(first, encoding));
    info.push(unit_len(last, encoding) as u8);
    info.extend_from_slice(&encode_text(last, encoding));
    info.extend_from_slice(&(key_block.len() as u32).to_be_bytes());
    info.extend_from_slice(&(key_raw.len() as u32).to_be_bytes());

    // 4) key block info 段头 + info + key block。
    data.extend_from_slice(&1u32.to_be_bytes()); // key block 数
    data.extend_from_slice(&(entries.len() as u32).to_be_bytes()); // 条目数
    data.extend_from_slice(&(info.len() as u32).to_be_bytes());
    data.extend_from_slice(&(key_block.len() as u32).to_be_bytes());
    data.extend_from_slice(&info);
    data.extend_from_slice(&key_block);

    // 5) record 段头 + info 表 + 数据块。
    let r_info_size = 8 * rec_blocks.len();
    let r_data_size: usize = rec_blocks.iter().map(Vec::len).sum();
    data.extend_from_slice(&(rec_blocks.len() as u32).to_be_bytes());
    data.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    data.extend_from_slice(&(r_info_size as u32).to_be_bytes());
    data.extend_from_slice(&(r_data_size as u32).to_be_bytes());
    for (raw, block) in raw_blocks.iter().zip(&rec_blocks) {
        data.extend_from_slice(&(block.len() as u32).to_be_bytes());
        data.extend_from_slice(&(raw.len() as u32).to_be_bytes());
    }
    for block in &rec_blocks {
        data.extend_from_slice(block);
    }
    data
}

fn build_v1(label: &str, encoding: TextEncoding, entries: &[(&str, &str)]) -> Vec<u8> {
    build_v1_ex(label, encoding, entries, 1, false)
}

/// key block info 段在文件中的起始偏移（V1/V2 通用：4 字节长度 + XML + 4 字节校验/占位）。
fn info_offset(bytes: &[u8]) -> usize {
    8 + u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

/// 合成 MDX 2.0 文件（单个 key block、一个 record block）。
#[allow(clippy::cast_possible_truncation)]
fn build_v2_ex(
    label: &str,
    encoding: TextEncoding,
    entries: &[(&str, &str)],
    corrupt_first_offset: bool,
) -> Vec<u8> {
    let xml = format!(
        r#"<Dictionary GeneratedByEngineVersion="2.0" Encrypted="No" Encoding="{label}" Title="合成 V2 词典"/>"#
    );
    let xml_bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut data = Vec::new();
    data.extend_from_slice(&(xml_bytes.len() as u32).to_be_bytes());
    data.extend_from_slice(&xml_bytes);
    data.extend_from_slice(&adler32(&xml_bytes).to_le_bytes());

    let mut record_data: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for (_, def) in entries {
        starts.push(record_data.len());
        record_data.extend_from_slice(&encode_text(def, encoding));
        record_data.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    }
    let rec_block = compress_block(&record_data);

    let mut key_raw: Vec<u8> = Vec::new();
    for (i, (key, _)) in entries.iter().enumerate() {
        let mut key_id = starts[i] as u64;
        if corrupt_first_offset && i == 0 {
            key_id = 1_000_000;
        }
        key_raw.extend_from_slice(&key_id.to_le_bytes()); // 占位，下面会替换为大端
        let at = key_raw.len() - 8;
        key_raw[at..].copy_from_slice(&key_id.to_be_bytes());
        key_raw.extend_from_slice(&encode_text(key, encoding));
        key_raw.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    }
    let key_block = compress_block(&key_raw);

    // V2 key block info：count u64，词头长度 u16（不含 NUL），词头后跟终止符。
    let first = entries.first().map_or("", |e| e.0);
    let last = entries.last().map_or("", |e| e.0);
    let mut info = Vec::new();
    info.extend_from_slice(&(entries.len() as u64).to_be_bytes());
    info.extend_from_slice(&(unit_len(first, encoding) as u16).to_be_bytes());
    info.extend_from_slice(&encode_text(first, encoding));
    info.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    info.extend_from_slice(&(unit_len(last, encoding) as u16).to_be_bytes());
    info.extend_from_slice(&encode_text(last, encoding));
    info.extend(std::iter::repeat_n(0u8, null_width(encoding)));
    info.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    info.extend_from_slice(&(key_raw.len() as u64).to_be_bytes());

    let mut blob = vec![2, 0, 0, 0];
    blob.extend_from_slice(&adler32(&info).to_be_bytes());
    blob.extend_from_slice(&zlib_bytes(&info));

    let mut header = Vec::new();
    header.extend_from_slice(&1u64.to_be_bytes()); // key block 数
    header.extend_from_slice(&(entries.len() as u64).to_be_bytes());
    header.extend_from_slice(&(info.len() as u64).to_be_bytes());
    header.extend_from_slice(&(blob.len() as u64).to_be_bytes());
    header.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    assert_eq!(header.len(), 40);
    data.extend_from_slice(&header);
    data.extend_from_slice(&adler32(&header).to_be_bytes()); // 校验和只覆盖前 40 字节
    data.extend_from_slice(&blob);
    data.extend_from_slice(&key_block);

    // record 段头（4×u64）+ info 表（16 字节）+ record block。
    data.extend_from_slice(&1u64.to_be_bytes());
    data.extend_from_slice(&(entries.len() as u64).to_be_bytes());
    data.extend_from_slice(&16u64.to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u64).to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u64).to_be_bytes());
    data.extend_from_slice(&(record_data.len() as u64).to_be_bytes());
    data.extend_from_slice(&rec_block);
    data
}

fn build_v2(label: &str, encoding: TextEncoding, entries: &[(&str, &str)]) -> Vec<u8> {
    build_v2_ex(label, encoding, entries, false)
}

/// 合成 MDD 2.0 文件。键恒为 UTF-16LE，记录是**不带终止符**的原始字节。
fn build_mdd_v2(title: &str, resources: &[(&str, &[u8])]) -> Vec<u8> {
    let xml = format!(
        r#"<Library_Data GeneratedByEngineVersion="2.0" Encrypted="No" Encoding="UTF-16" Title="{title}"/>"#
    );
    let xml_bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut data = Vec::new();
    data.extend_from_slice(&(xml_bytes.len() as u32).to_be_bytes());
    data.extend_from_slice(&xml_bytes);
    data.extend_from_slice(&adler32(&xml_bytes).to_le_bytes());

    let mut record_data: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for (_, bytes) in resources {
        starts.push(record_data.len());
        record_data.extend_from_slice(bytes);
    }
    let rec_block = compress_block(&record_data);

    let encoding = TextEncoding::Utf16Le;
    let mut key_raw: Vec<u8> = Vec::new();
    for (i, (key, _)) in resources.iter().enumerate() {
        key_raw.extend_from_slice(&(starts[i] as u64).to_be_bytes());
        key_raw.extend_from_slice(&encode_text(key, encoding));
        key_raw.extend_from_slice(&[0u8, 0u8]);
    }
    let key_block = compress_block(&key_raw);

    let first = resources.first().map_or("", |r| r.0);
    let last = resources.last().map_or("", |r| r.0);
    let mut info = Vec::new();
    info.extend_from_slice(&(resources.len() as u64).to_be_bytes());
    info.extend_from_slice(&(unit_len(first, encoding) as u16).to_be_bytes());
    info.extend_from_slice(&encode_text(first, encoding));
    info.extend_from_slice(&[0u8, 0u8]);
    info.extend_from_slice(&(unit_len(last, encoding) as u16).to_be_bytes());
    info.extend_from_slice(&encode_text(last, encoding));
    info.extend_from_slice(&[0u8, 0u8]);
    info.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    info.extend_from_slice(&(key_raw.len() as u64).to_be_bytes());

    let mut blob = vec![2, 0, 0, 0];
    blob.extend_from_slice(&adler32(&info).to_be_bytes());
    blob.extend_from_slice(&zlib_bytes(&info));

    let mut header = Vec::new();
    header.extend_from_slice(&1u64.to_be_bytes());
    header.extend_from_slice(&(resources.len() as u64).to_be_bytes());
    header.extend_from_slice(&(info.len() as u64).to_be_bytes());
    header.extend_from_slice(&(blob.len() as u64).to_be_bytes());
    header.extend_from_slice(&(key_block.len() as u64).to_be_bytes());
    assert_eq!(header.len(), 40);
    data.extend_from_slice(&header);
    data.extend_from_slice(&adler32(&header).to_be_bytes());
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

/// 合成 MDD 1.2 文件：键恒为 UTF-16LE，长度字段为 4 字节（u32）。
#[allow(clippy::cast_possible_truncation)]
fn build_mdd_v1(title: &str, resources: &[(&str, &[u8])]) -> Vec<u8> {
    let xml = format!(
        r#"<Library_Data GeneratedByEngineVersion="1.2" Encrypted="No" Encoding="UTF-16" Title="{title}"/>"#
    );
    let xml_bytes: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut data = Vec::new();
    data.extend_from_slice(&(xml_bytes.len() as u32).to_be_bytes());
    data.extend_from_slice(&xml_bytes);
    data.extend_from_slice(&adler32(&xml_bytes).to_le_bytes());

    let mut record_data: Vec<u8> = Vec::new();
    let mut starts: Vec<usize> = Vec::new();
    for (_, bytes) in resources {
        starts.push(record_data.len());
        record_data.extend_from_slice(bytes);
    }
    let rec_block = compress_block(&record_data);

    let encoding = TextEncoding::Utf16Le;
    let mut key_raw: Vec<u8> = Vec::new();
    for (i, (key, _)) in resources.iter().enumerate() {
        key_raw.extend_from_slice(&(starts[i] as u32).to_be_bytes());
        key_raw.extend_from_slice(&encode_text(key, encoding));
        key_raw.extend_from_slice(&[0u8, 0u8]);
    }
    let key_block = compress_block(&key_raw);

    // V1 key block info 未压缩：条目数 u32 + 首/尾词（1 字节长度 + 字节，无 NUL）
    // + 压缩长/解压长 u32。
    let first = resources.first().map_or("", |r| r.0);
    let last = resources.last().map_or("", |r| r.0);
    let mut info = Vec::new();
    info.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    info.push(unit_len(first, encoding) as u8);
    info.extend_from_slice(&encode_text(first, encoding));
    info.push(unit_len(last, encoding) as u8);
    info.extend_from_slice(&encode_text(last, encoding));
    info.extend_from_slice(&(key_block.len() as u32).to_be_bytes());
    info.extend_from_slice(&(key_raw.len() as u32).to_be_bytes());

    // key block info 段头（4×u32，无校验和）+ info + key block。
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    data.extend_from_slice(&(info.len() as u32).to_be_bytes());
    data.extend_from_slice(&(key_block.len() as u32).to_be_bytes());
    data.extend_from_slice(&info);
    data.extend_from_slice(&key_block);

    // record 段头（4×u32）+ info 表（u32+u32）+ record block。
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    data.extend_from_slice(&8u32.to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u32).to_be_bytes());
    data.extend_from_slice(&(rec_block.len() as u32).to_be_bytes());
    data.extend_from_slice(&(record_data.len() as u32).to_be_bytes());
    data.extend_from_slice(&rec_block);
    data
}

fn write_file(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap_or_else(|e| panic!("写 {} 失败：{e}", path.display()));
}

// ─────────────────────────────────────────────────────────────
// MDX：基本读写 / 缓存路径 / 编码
// ─────────────────────────────────────────────────────────────

#[test]
fn v1_utf8_open_lookup_and_open_from_index_roundtrip() {
    let dir = TempDir::new("v1_utf8");
    let path = dir.path().join("v1.mdx");
    write_file(
        &path,
        &build_v1(
            "UTF-8",
            TextEncoding::Utf8,
            &[
                ("alpha", "hello alpha"),
                ("beta", "hello beta"),
                ("gamma", "a longer definition"),
            ],
        ),
    );
    let mut mdx = Mdx::open(&path).expect("V1 UTF-8 合成词典应能打开");
    assert_eq!(mdx.title(), "合成 V1 词典");
    assert_eq!(mdx.len(), 3);
    assert!(mdx.contains("beta"));
    assert_eq!(mdx.lookup("alpha").unwrap().as_deref(), Some("hello alpha"));
    assert_eq!(
        mdx.lookup("gamma").unwrap().as_deref(),
        Some("a longer definition")
    );
    assert!(mdx.lookup("missing").unwrap().is_none());
    assert_eq!(mdx.suggest("a", 8), vec!["alpha"]);
    let exported = mdx.export_index();
    assert_eq!(
        exported,
        vec![
            ("alpha".to_owned(), 0u64),
            ("beta".to_owned(), 12u64),
            ("gamma".to_owned(), 23u64),
        ]
    );

    // 缓存路径：同样的词条偏移应得到同样的查询结果。
    let mut warm = Mdx::open_from_index(&path, exported.clone()).expect("open_from_index 应成功");
    assert_eq!(warm.len(), mdx.len());
    for word in ["alpha", "beta", "gamma", "missing"] {
        assert_eq!(warm.lookup(word).unwrap(), mdx.lookup(word).unwrap());
    }
    assert_eq!(warm.suggest("a", 8), mdx.suggest("a", 8));

    // 越界 key_id（超过总解压长度）必须被 open_from_index 拒绝。
    let mut bad = exported.clone();
    bad[0].1 = 1_000_000;
    assert!(matches!(
        Mdx::open_from_index(&path, bad),
        Err(MdxError::Format(_))
    ));
    // 恰好等于总解压长度（12 + 11 + 20 = 43）也不是合法起点。
    let mut boundary = exported.clone();
    boundary[0].1 = 43;
    assert!(matches!(
        Mdx::open_from_index(&path, boundary),
        Err(MdxError::Format(_))
    ));
}

#[test]
fn v1_utf16_aliases_and_unicode_keys_roundtrip() {
    let entries = [("café", "定义 café"), ("zeta", "last entry")];
    for label in ["UTF-16", "utf-16le", "Unicode", "UTF16"] {
        let dir = TempDir::new("v1_utf16");
        let path = dir.path().join("v1_utf16.mdx");
        write_file(&path, &build_v1(label, TextEncoding::Utf16Le, &entries));
        let mut mdx = Mdx::open(&path).unwrap_or_else(|e| panic!("编码别名 {label} 应被识别：{e}"));
        assert_eq!(mdx.len(), 2, "编码 {label}");
        assert_eq!(
            mdx.lookup("café").unwrap().as_deref(),
            Some("定义 café"),
            "编码 {label}"
        );
        assert_eq!(mdx.lookup("zeta").unwrap().as_deref(), Some("last entry"));
        assert_eq!(mdx.suggest("ca", 4), vec!["café"]);
        // UTF-16 下 open_from_index 同样可用。
        let entries_index = mdx.export_index();
        let mut warm = Mdx::open_from_index(&path, entries_index).expect("UTF-16 缓存路径");
        assert_eq!(warm.lookup("café").unwrap().as_deref(), Some("定义 café"));
    }

    // UTF-8 别名
    for label in ["UTF-8", "utf8", "UTF_8"] {
        let dir = TempDir::new("v1_utf8_alias");
        let path = dir.path().join("v1_utf8_alias.mdx");
        write_file(
            &path,
            &build_v1(label, TextEncoding::Utf8, &[("alpha", "hello")]),
        );
        let mut mdx = Mdx::open(&path).unwrap_or_else(|e| panic!("UTF-8 别名 {label}：{e}"));
        assert_eq!(mdx.lookup("alpha").unwrap().as_deref(), Some("hello"));
    }
}

#[test]
fn legacy_encodings_decode_keys_and_articles() {
    // `GBK` 标签映射到 GB18030；整条 key block / record block 都是按该编码
    // 编码的真实字节，验证 key 长度按字节、释义解码都正确。
    let cases: &[(&str, TextEncoding, &str, &str)] = &[
        ("GBK", TextEncoding::Gb18030, "中文", "中文释义"),
        ("GB2312", TextEncoding::Gb18030, "词典", "词典内容"),
        ("GB18030", TextEncoding::Gb18030, "中文", "词典释义"),
        ("Big5", TextEncoding::Big5, "中文", "詞典釋義"),
        ("Shift_JIS", TextEncoding::ShiftJis, "日本語", "辞書の説明"),
        ("EUC-JP", TextEncoding::EucJp, "日本語", "辞書の説明"),
        ("EUC-KR", TextEncoding::EucKr, "한국어", "사전 설명"),
        (
            "windows-1252",
            TextEncoding::Windows1252,
            "café",
            "définition",
        ),
        (
            "UTF-16BE",
            TextEncoding::Utf16Be,
            "café 中文",
            "big-endian 定义",
        ),
    ];
    for &(label, encoding, key, definition) in cases {
        let dir = TempDir::new("legacy_enc");
        let path = dir.path().join("legacy.mdx");
        write_file(&path, &build_v1(label, encoding, &[(key, definition)]));
        let mut mdx =
            Mdx::open(&path).unwrap_or_else(|e| panic!("编码 {label} 的合成词典应能打开：{e}"));
        assert_eq!(mdx.len(), 1, "编码 {label}");
        assert_eq!(
            mdx.lookup(key).unwrap().as_deref(),
            Some(definition),
            "编码 {label} 的释义"
        );
        assert_eq!(
            mdx.suggest(&key.chars().take(1).collect::<String>(), 4),
            vec![key]
        );
        let mut warm = Mdx::open_from_index(&path, mdx.export_index()).expect("缓存路径也应能打开");
        assert_eq!(warm.lookup(key).unwrap().as_deref(), Some(definition));
    }
}

#[test]
fn unknown_encodings_are_still_rejected() {
    for label in ["UTF-32", "EBCDIC-CP-US", "x-made-up"] {
        let dir = TempDir::new("unsupported_enc");
        let path = dir.path().join("unsupported.mdx");
        write_file(
            &path,
            &build_v1(label, TextEncoding::Utf8, &[("alpha", "hello")]),
        );
        let err = Mdx::open(&path).expect_err(&format!("编码 {label} 不应按 UTF-8 打开"));
        assert!(
            matches!(err, MdxError::Unsupported { .. }),
            "编码 {label} 应返回 Unsupported，实际 {err:?}"
        );
    }
}

#[test]
fn unsupported_engine_version_is_reported_as_unsupported() {
    let dir = TempDir::new("unsupported_version");
    let mut bytes = build_v1("UTF-8", TextEncoding::Utf8, &[("alpha", "hello")]);
    let needle: Vec<u8> = "1.2".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let replacement: Vec<u8> = "3.0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle.as_slice())
        .expect("头部应含 1.2 版本号");
    bytes[pos..pos + needle.len()].copy_from_slice(&replacement);
    let path = dir.path().join("v3.mdx");
    write_file(&path, &bytes);
    let err = Mdx::open(&path).expect_err("3.x 应返回 Unsupported");
    assert!(
        matches!(err, MdxError::Unsupported { .. }),
        "3.x 应返回 Unsupported，实际 {err:?}"
    );
}

// ─────────────────────────────────────────────────────────────
// MDX：重复词头、折叠查词、StyleSheet
// ─────────────────────────────────────────────────────────────

#[test]
fn duplicate_headwords_keep_every_record_in_order_and_through_cache() {
    let dir = TempDir::new("dup_keys");
    let path = dir.path().join("dup.mdx");
    let entries = [
        ("dup", "first def"),
        ("other", "other def"),
        ("dup", "second def"),
        ("dup", "third def"),
    ];
    write_file(&path, &build_v1("UTF-8", TextEncoding::Utf8, &entries));
    let mut mdx = Mdx::open(&path).expect("含重复词头的合成词典应能打开");
    assert_eq!(mdx.len(), 4, "len() 是原始记录总数");
    assert_eq!(mdx.unique_len(), 2, "只有 dup 与 other 两个不同词头");
    assert_eq!(mdx.lookup("dup").unwrap().as_deref(), Some("first def"));
    assert_eq!(
        mdx.lookup_all("dup").unwrap(),
        vec![
            "first def".to_owned(),
            "second def".to_owned(),
            "third def".to_owned()
        ],
        "lookup_all 按原始记录顺序返回全部记录"
    );
    assert!(mdx.lookup_all("missing").unwrap().is_empty());
    assert_eq!(mdx.lookup("other").unwrap().as_deref(), Some("other def"));

    // 导出按词条字典序排列，但同一词头的所有记录（含各自偏移）都保留。
    let exported = mdx.export_index();
    assert_eq!(exported.len(), 4);
    assert_eq!(
        exported,
        vec![
            ("dup".to_owned(), 0u64),
            ("dup".to_owned(), 20u64),
            ("dup".to_owned(), 31u64),
            ("other".to_owned(), 10u64),
        ]
    );
    let mut warm = Mdx::open_from_index(&path, exported.clone()).expect("缓存路径应打开");
    assert_eq!(warm.len(), 4);
    assert_eq!(warm.unique_len(), 2);
    assert_eq!(warm.lookup("dup").unwrap().as_deref(), Some("first def"));
    assert_eq!(
        warm.lookup_all("dup").unwrap(),
        mdx.lookup_all("dup").unwrap()
    );
    assert_eq!(warm.export_index(), exported, "缓存往返后重复记录不丢");

    // 重复记录的偏移也必须参与缓存路径的范围校验，不能只校验首次偏移。
    let mut bad_duplicate = exported.clone();
    bad_duplicate[1].1 = 1_000_000;
    assert!(matches!(
        Mdx::open_from_index(&path, bad_duplicate),
        Err(MdxError::Format(_))
    ));

    // 相同 key_id 的重复记录在 lookup_all 中只返回一次，但 len/export 仍
    // 保留原始记录数（缓存不能悄悄改变 len() 语义）。
    let with_shared_id = vec![
        ("dup".to_owned(), 0u64),
        ("dup".to_owned(), 0u64),
        ("dup".to_owned(), 20u64),
        ("other".to_owned(), 10u64),
    ];
    let mut shared = Mdx::open_from_index(&path, with_shared_id.clone()).expect("缓存路径应打开");
    assert_eq!(shared.len(), 4);
    assert_eq!(shared.unique_len(), 2);
    assert_eq!(
        shared.lookup_all("dup").unwrap(),
        vec!["first def".to_owned(), "second def".to_owned()]
    );
    assert_eq!(shared.export_index(), with_shared_id);
}

#[test]
fn v2_duplicate_headwords_are_also_preserved() {
    let dir = TempDir::new("dup_keys_v2");
    let path = dir.path().join("dup_v2.mdx");
    let entries = [
        ("word", "v2 first"),
        ("word", "v2 second"),
        ("word", "v2 third"),
    ];
    write_file(&path, &build_v2("UTF-8", TextEncoding::Utf8, &entries));
    let mut mdx = Mdx::open(&path).expect("V2 重复词头词典应能打开");
    assert_eq!(mdx.len(), 3);
    assert_eq!(mdx.unique_len(), 1);
    assert_eq!(mdx.lookup("word").unwrap().as_deref(), Some("v2 first"));
    assert_eq!(
        mdx.lookup_all("word").unwrap(),
        vec!["v2 first", "v2 second", "v2 third"]
    );
    let exported = mdx.export_index();
    assert_eq!(exported.len(), 3);
    let mut warm = Mdx::open_from_index(&path, exported).expect("V2 缓存路径");
    assert_eq!(warm.len(), 3);
    assert_eq!(warm.lookup_all("word").unwrap().len(), 3);
}

#[test]
fn lookup_folds_case_diacritics_punctuation_and_whitespace_with_exact_priority() {
    let dir = TempDir::new("fold_lookup");
    let path = dir.path().join("fold.mdx");
    let entries = [
        ("SAT", "upper one"),
        ("sat", "lower one"),
        ("Sévigné", "accent def"),
        ("New York", "city def"),
        ("new-york", "hyphen def"),
        ("CAFÉ", "caps def"),
        ("SAT", "upper two"),
    ];
    write_file(&path, &build_v1("UTF-8", TextEncoding::Utf8, &entries));
    let mut mdx = Mdx::open(&path).unwrap();
    assert_eq!(mdx.len(), 7);
    assert_eq!(mdx.unique_len(), 6);

    // 精确原文优先：小写 sat 命中自己的记录，而不是折叠到 SAT。
    assert_eq!(mdx.lookup("SAT").unwrap().as_deref(), Some("upper one"));
    assert_eq!(mdx.lookup("sat").unwrap().as_deref(), Some("lower one"));
    // 第三种大小写没有原文记录，折叠后命中有序索引里的第一个原始词头 SAT。
    assert_eq!(mdx.lookup("SaT").unwrap().as_deref(), Some("upper one"));
    assert_eq!(
        mdx.lookup_all("SaT").unwrap(),
        vec!["upper one".to_owned(), "upper two".to_owned()],
        "折叠命中也应返回该词头的全部不同记录"
    );
    assert_eq!(mdx.lookup_all("sat").unwrap(), vec!["lower one".to_owned()]);
    // 常见变音符号：重音/大小写不同的输入都折叠到同一个键。
    assert_eq!(
        mdx.lookup("Sévigné").unwrap().as_deref(),
        Some("accent def")
    );
    assert_eq!(
        mdx.lookup("sevigne").unwrap().as_deref(),
        Some("accent def")
    );
    assert_eq!(
        mdx.lookup("SEVIGNE").unwrap().as_deref(),
        Some("accent def")
    );
    assert_eq!(mdx.lookup("cafe").unwrap().as_deref(), Some("caps def"));
    // 多词短语的空白与标点归一：精确的带连字符词头仍优先。
    assert_eq!(
        mdx.lookup("new-york").unwrap().as_deref(),
        Some("hyphen def")
    );
    assert_eq!(mdx.lookup("New York").unwrap().as_deref(), Some("city def"));
    assert_eq!(mdx.lookup("new york").unwrap().as_deref(), Some("city def"));
    assert_eq!(mdx.lookup("NEW YORK").unwrap().as_deref(), Some("city def"));
    assert!(mdx.lookup("not-a-word").unwrap().is_none());
    // suggest 仍返回展示用的原始词头（不做折叠变形）。
    assert_eq!(mdx.suggest("New", 4), vec!["New York"]);
    assert_eq!(mdx.suggest("Sév", 4), vec!["Sévigné"]);
}

#[test]
fn key_case_sensitive_yes_disables_fold_fallback() {
    let dir = TempDir::new("case_sensitive");
    let path = dir.path().join("case.mdx");
    let entries = [("SAT", "upper"), ("sat", "lower"), ("Sévigné", "accent")];
    write_file(
        &path,
        &build_v1_with_attrs(
            "UTF-8",
            TextEncoding::Utf8,
            &entries,
            r#" KeyCaseSensitive="Yes""#,
        ),
    );
    let mut mdx = Mdx::open(&path).expect("KeyCaseSensitive=Yes 的词典应能打开");
    assert_eq!(mdx.lookup("SAT").unwrap().as_deref(), Some("upper"));
    assert_eq!(mdx.lookup("sat").unwrap().as_deref(), Some("lower"));
    assert!(mdx.lookup("SaT").unwrap().is_none());
    assert!(mdx.lookup("Sévigné").unwrap().as_deref() == Some("accent"));
    assert!(mdx.lookup("sevigne").unwrap().is_none());
    assert!(mdx.lookup_all("SaT").unwrap().is_empty());
}

#[test]
fn stylesheet_placeholders_are_applied_and_redirects_stay_untouched() {
    let dir = TempDir::new("stylesheet");
    let path = dir.path().join("style.mdx");
    let entries = [
        ("styled", "a `1`bold `2`italic"),
        ("unknown", "x `1`b `9`plain"),
        ("plain", "no markers"),
        ("redirect", "@@@LINK=target `1`"),
        ("target", "T `1`t"),
    ];
    let attrs = " StyleSheet=\"1\n&lt;b&gt;\n&lt;/b&gt;\n2\n&lt;i&gt;\n&lt;/i&gt;\"";
    write_file(
        &path,
        &build_v1_with_attrs("UTF-8", TextEncoding::Utf8, &entries, attrs),
    );
    let mut mdx = Mdx::open(&path).expect("带 StyleSheet 的词典应能打开");
    assert_eq!(
        mdx.lookup("styled").unwrap().as_deref(),
        Some("a <b>bold </b><i>italic</i>"),
        "状态机应在新前缀前补齐上一个后缀，并在末尾补齐最后一个后缀"
    );
    assert_eq!(
        mdx.lookup("unknown").unwrap().as_deref(),
        Some("x <b>b </b>plain"),
        "未知 id 只闭合上一个样式并丢弃占位符"
    );
    assert_eq!(
        mdx.lookup("plain").unwrap().as_deref(),
        Some("no markers"),
        "没有占位符的正文不得被改动"
    );
    assert_eq!(
        mdx.lookup("redirect").unwrap().as_deref(),
        Some("@@@LINK=target `1`"),
        "重定向正文必须先保持原样，不能被样式替换污染"
    );
    assert_eq!(
        mdx.lookup("target").unwrap().as_deref(),
        Some("T <b>t</b>"),
        "拿到最终正文后仍要应用样式"
    );

    // 缓存路径解析同一个头部，样式行为必须一致。
    let exported = mdx.export_index();
    let mut warm = Mdx::open_from_index(&path, exported).expect("缓存路径应打开");
    assert_eq!(
        warm.lookup("styled").unwrap().as_deref(),
        Some("a <b>bold </b><i>italic</i>")
    );
    assert_eq!(
        warm.lookup("redirect").unwrap().as_deref(),
        Some("@@@LINK=target `1`")
    );
}

// ─────────────────────────────────────────────────────────────
// MDX：畸形/边界声明
// ─────────────────────────────────────────────────────────────

#[test]
fn v1_absurd_declared_entries_and_blocks_are_rejected() {
    let dir = TempDir::new("v1_absurd");
    let base = build_v1(
        "UTF-8",
        TextEncoding::Utf8,
        &[("alpha", "hello"), ("beta", "world")],
    );
    let info = info_offset(&base);

    // num_entries = u32::MAX → BadSize（在预分配之前）。
    let mut huge_entries = base.clone();
    huge_entries[info + 4..info + 8].copy_from_slice(&u32::MAX.to_be_bytes());
    let p1 = dir.path().join("huge_entries.mdx");
    write_file(&p1, &huge_entries);
    let err = Mdx::open(&p1).expect_err("u32::MAX 条目数应被拒绝");
    assert!(
        matches!(
            err,
            MdxError::BadSize {
                field: "词典条目数",
                ..
            }
        ),
        "{err:?}"
    );

    // num_key_blocks = u32::MAX → BadSize。
    let mut huge_blocks = base.clone();
    huge_blocks[info..info + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let p2 = dir.path().join("huge_blocks.mdx");
    write_file(&p2, &huge_blocks);
    let err = Mdx::open(&p2).expect_err("u32::MAX 块数应被拒绝");
    assert!(
        matches!(
            err,
            MdxError::BadSize {
                field: "key block 数量",
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn v1_large_but_plausible_declared_entry_count_does_not_drive_preallocation() {
    let dir = TempDir::new("v1_clamped_prealloc");
    let mut bytes = build_v1(
        "UTF-8",
        TextEncoding::Utf8,
        &[("alpha", "hello"), ("beta", "world")],
    );
    let info = info_offset(&bytes);
    // 5000 万 < MAX_ENTRIES，因此不应被当作“损坏”拒绝；但预分配容量必须
    // 被实际 key 数据大小（几十字节）钳制，否则这一步会申请数 GB 内存而失败。
    bytes[info + 4..info + 8].copy_from_slice(&50_000_000u32.to_be_bytes());
    let path = dir.path().join("large_declared.mdx");
    write_file(&path, &bytes);
    let mut mdx = Mdx::open(&path).expect("声明值在合理上限内时应打开成功（预分配被钳制）");
    assert_eq!(mdx.len(), 2);
    assert_eq!(mdx.lookup("alpha").unwrap().as_deref(), Some("hello"));
    assert_eq!(mdx.lookup("beta").unwrap().as_deref(), Some("world"));
}

#[test]
fn truncated_and_corrupted_v1_files_return_errors() {
    let dir = TempDir::new("v1_truncated");
    let good = build_v1("UTF-8", TextEncoding::Utf8, &[("alpha", "hello")]);
    for cut in [0usize, 3, 7, 20, good.len() / 2, good.len() - 1] {
        let path = dir.path().join(format!("trunc_{cut}.mdx"));
        write_file(&path, &good[..cut]);
        assert!(Mdx::open(&path).is_err(), "截断到 {cut} 字节应报错");
    }
    // 错误的压缩类型（key block 首字节改成 9）。
    let mut bad_ctype = good.clone();
    let info = info_offset(&bad_ctype);
    let header_len = u32::from_be_bytes([
        bad_ctype[info + 8],
        bad_ctype[info + 9],
        bad_ctype[info + 10],
        bad_ctype[info + 11],
    ]) as usize;
    let key_block_start = info + 16 + header_len;
    bad_ctype[key_block_start] = 9;
    let path = dir.path().join("bad_ctype.mdx");
    write_file(&path, &bad_ctype);
    let err = Mdx::open(&path).expect_err("未知压缩类型应报错");
    assert!(matches!(err, MdxError::Decompress { .. }), "{err:?}");
}

#[test]
fn multiple_record_blocks_stay_consistent_with_open_from_index() {
    let dir = TempDir::new("v1_multiblock");
    let path = dir.path().join("multi.mdx");
    let entries = [
        ("a", "entry a"),
        ("b", "entry b is longer"),
        ("c", "entry c"),
        ("d", "entry d"),
        ("e", "entry e"),
    ];
    let bytes = build_v1_ex("UTF-8", TextEncoding::Utf8, &entries, 3, false);
    write_file(&path, &bytes);
    let mut mdx = Mdx::open(&path).expect("多 record block 合成词典应能打开");
    assert_eq!(mdx.len(), 5);
    // 交替查询，覆盖不同 record block，触发 LRU 换入换出。
    for _ in 0..3 {
        for (word, def) in entries {
            assert_eq!(mdx.lookup(word).unwrap().as_deref(), Some(def));
        }
    }
    let exported = mdx.export_index();
    let mut warm = Mdx::open_from_index(&path, exported).expect("多块缓存路径");
    for (word, def) in entries {
        assert_eq!(warm.lookup(word).unwrap().as_deref(), Some(def));
    }
}

// ─────────────────────────────────────────────────────────────
// MDX 2.0 合成夹具
// ─────────────────────────────────────────────────────────────

#[test]
fn v2_utf8_open_lookup_and_cache_path_roundtrip() {
    let dir = TempDir::new("v2_utf8");
    let path = dir.path().join("v2.mdx");
    write_file(
        &path,
        &build_v2(
            "UTF-8",
            TextEncoding::Utf8,
            &[
                ("alpha", "v2 alpha"),
                ("beta", "v2 beta"),
                ("gamma", "v2 gamma"),
            ],
        ),
    );
    let mut mdx = Mdx::open(&path).expect("V2 UTF-8 合成词典应能打开（含段头 adler32 校验）");
    assert_eq!(mdx.title(), "合成 V2 词典");
    assert_eq!(mdx.len(), 3);
    assert_eq!(mdx.lookup("alpha").unwrap().as_deref(), Some("v2 alpha"));
    assert_eq!(mdx.lookup("gamma").unwrap().as_deref(), Some("v2 gamma"));
    assert!(mdx.lookup("missing").unwrap().is_none());
    let exported = mdx.export_index();
    let mut warm = Mdx::open_from_index(&path, exported).expect("V2 open_from_index");
    for word in ["alpha", "beta", "gamma"] {
        assert_eq!(warm.lookup(word).unwrap(), mdx.lookup(word).unwrap());
    }
}

#[test]
fn v2_utf16_and_encrypted_key_index_roundtrip() {
    let dir = TempDir::new("v2_utf16");
    let path = dir.path().join("v2_utf16.mdx");
    write_file(
        &path,
        &build_v2(
            "UTF-16LE",
            TextEncoding::Utf16Le,
            &[("café", "定义"), ("zeta", "z")],
        ),
    );
    let mut mdx = Mdx::open(&path).expect("V2 UTF-16 合成词典应能打开");
    assert_eq!(mdx.len(), 2);
    assert_eq!(mdx.lookup("café").unwrap().as_deref(), Some("定义"));
    assert_eq!(mdx.lookup("zeta").unwrap().as_deref(), Some("z"));
    let exported = mdx.export_index();
    let mut warm = Mdx::open_from_index(&path, exported).expect("V2 UTF-16 缓存路径");
    assert_eq!(warm.lookup("café").unwrap().as_deref(), Some("定义"));

    // key block info 的 adler32 / 段头校验必须真的生效：篡改一个字节应报错。
    let mut bad = build_v2("UTF-8", TextEncoding::Utf8, &[("alpha", "a")]);
    let info = info_offset(&bad);
    // info 段头 40 字节后的 4 字节是段头校验和（大端）。
    bad[info + 40] ^= 0xff;
    let bad_path = dir.path().join("v2_bad_header_checksum.mdx");
    write_file(&bad_path, &bad);
    assert!(matches!(
        Mdx::open(&bad_path),
        Err(MdxError::Checksum { .. })
    ));
}

// ─────────────────────────────────────────────────────────────
// 索引缓存（经由公开 API）
// ─────────────────────────────────────────────────────────────

#[test]
fn index_cache_roundtrip_and_invalidation_with_real_fixture() {
    let dir = TempDir::new("index_cache");
    let cache = dir.path().join("cache");
    let path = dir.path().join("v1.mdx");
    let good = build_v1(
        "UTF-8",
        TextEncoding::Utf8,
        &[("alpha", "hello"), ("beta", "world")],
    );
    write_file(&path, &good);
    let mdx = Mdx::open(&path).unwrap();
    let exported = mdx.export_index();
    index_cache::save(&cache, &path, &exported).expect("保存缓存");
    assert_eq!(index_cache::load(&cache, &path), Some(exported));
    assert!(index_cache::cache_path(&cache, &path).is_file());

    // 同大小不同内容（改动释义文字的最后字节）→ 缓存必须失效。
    let mut changed = good.clone();
    let last = changed.len() - 1;
    changed[last] ^= 0xff;
    write_file(&path, &changed);
    assert_eq!(index_cache::load(&cache, &path), None);
}

// ─────────────────────────────────────────────────────────────
// Registry：rescan 保留设置、详细错误 API
// ─────────────────────────────────────────────────────────────

#[test]
fn registry_rescan_preserves_cache_dir_enabled_flags_and_order() {
    let dir = TempDir::new("registry_rescan");
    let root = dir.path().join("dicts");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&root).unwrap();
    let a = root.join("a.mdx");
    let b = root.join("b.mdx");
    let c = root.join("c.mdx");
    write_file(
        &a,
        &build_v1(
            "UTF-8",
            TextEncoding::Utf8,
            &[("alpha", "A alpha"), ("common", "a")],
        ),
    );
    write_file(
        &b,
        &build_v1(
            "UTF-8",
            TextEncoding::Utf8,
            &[("beta", "B beta"), ("common", "b")],
        ),
    );

    let mut reg = Registry::scan_cached(root.clone(), &cache);
    assert_eq!(reg.dicts().len(), 2);
    assert!(reg.dicts().iter().all(|d| d.state.is_ready()));
    assert_eq!(reg.cache_dir(), Some(cache.as_path()));
    // 缓存目录里应至少生成了两个 .idx 文件。
    let idx_count = fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "idx"))
        .count();
    assert_eq!(idx_count, 2, "两部词典都应写入索引缓存");

    assert!(reg.set_enabled(&a, false));
    reg.reorder_by(&[b.clone(), a.clone()]);
    let roots_before = reg.roots().to_vec();

    reg.rescan();
    assert_eq!(reg.roots(), roots_before.as_slice(), "rescan 应保留 roots");
    assert_eq!(
        reg.cache_dir(),
        Some(cache.as_path()),
        "rescan 应保留 cache_dir"
    );
    let paths: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
    assert_eq!(paths, vec![b.clone(), a.clone()], "rescan 应保留原排序");
    let entry_a = reg.dicts().iter().find(|d| d.path == a).unwrap();
    let entry_b = reg.dicts().iter().find(|d| d.path == b).unwrap();
    assert!(!entry_a.enabled, "rescan 应保留禁用状态");
    assert!(entry_b.enabled);
    // 禁用状态必须真的影响查询。
    let hits = reg.lookup_all("common");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, 0, "只有排在首位的 b 启用并命中");

    // 新增词典后再次 rescan：旧顺序/启用状态保留，新词典追加到末尾。
    write_file(
        &c,
        &build_v1("UTF-8", TextEncoding::Utf8, &[("gamma", "C gamma")]),
    );
    reg.rescan();
    let paths: Vec<PathBuf> = reg.dicts().iter().map(|d| d.path.clone()).collect();
    assert_eq!(paths, vec![b.clone(), a.clone(), c.clone()]);
    assert!(!reg.dicts().iter().find(|d| d.path == a).unwrap().enabled);
    assert_eq!(reg.cache_dir(), Some(cache.as_path()));
}

#[test]
fn registry_lookup_all_detailed_reports_parse_errors_without_breaking_legacy_api() {
    let dir = TempDir::new("registry_errors");
    let root = dir.path().join("dicts");
    fs::create_dir_all(&root).unwrap();
    // 文件名保证扫描后的排序为 [a_good, z_broken]（下标 0/1）。
    let good = root.join("a_good.mdx");
    let broken = root.join("z_broken.mdx");
    write_file(
        &good,
        &build_v1("UTF-8", TextEncoding::Utf8, &[("alpha", "good definition")]),
    );
    // 打开成功（key block / record 元数据都合法），但第一条 key_id 越界，
    // 查询时才返回解析错误。旧 lookup_all 会静默丢掉它。
    write_file(
        &broken,
        &build_v1_ex(
            "UTF-8",
            TextEncoding::Utf8,
            &[("alpha", "broken definition")],
            1,
            true,
        ),
    );
    let mut reg = Registry::scan(root.as_path());
    assert_eq!(reg.ready_count(), 2);

    let legacy = reg.lookup_all("alpha");
    assert_eq!(legacy.len(), 1, "旧 API 只返回命中");
    assert_eq!(legacy[0].0, 0);
    assert!(legacy[0].1.contains("good"));

    let detailed = reg.lookup_all_detailed("alpha");
    assert!(detailed.has_failures());
    assert_eq!(detailed.hits.len(), 1);
    assert_eq!(detailed.hits[0].path, good);
    assert!(detailed.hits[0].html.contains("good"));
    assert_eq!(detailed.failures.len(), 1);
    assert_eq!(detailed.failures[0].index, 1);
    assert_eq!(detailed.failures[0].path, broken);
    assert!(matches!(detailed.failures[0].error, MdxError::Format(_)));

    // 未收录的词：既无命中也不应有错误。
    let missing = reg.lookup_all_detailed("__definitely_absent__");
    assert!(missing.hits.is_empty());
    assert!(missing.failures.is_empty());

    // 禁用坏词典后，不再报告它的错误。
    assert!(reg.set_enabled(&broken, false));
    let detailed = reg.lookup_all_detailed("alpha");
    assert!(detailed.failures.is_empty());
    assert_eq!(detailed.hits.len(), 1);
}

#[test]
fn registry_lookup_all_exposes_every_record_of_the_same_dictionary() {
    let dir = TempDir::new("registry_dups");
    let root = dir.path().join("dicts");
    let cache = dir.path().join("cache");
    fs::create_dir_all(&root).unwrap();
    let path = root.join("dup.mdx");
    write_file(
        &path,
        &build_v1(
            "UTF-8",
            TextEncoding::Utf8,
            &[
                ("dup", "first record"),
                ("other", "other record"),
                ("dup", "second record"),
                ("dup", "third record"),
            ],
        ),
    );
    let mut reg = Registry::scan_cached(root.as_path(), &cache);
    assert_eq!(reg.dicts().len(), 1);
    let hits = reg.lookup_all("dup");
    assert_eq!(hits.len(), 3, "同一词典的每条不同记录都应是命中");
    assert!(
        hits.iter().all(|(idx, _)| *idx == 0),
        "命中的 dict_index 应相同"
    );
    assert_eq!(
        hits.iter()
            .map(|(_, html)| html.as_str())
            .collect::<Vec<_>>(),
        vec!["first record", "second record", "third record"]
    );
    let detailed = reg.lookup_all_detailed("dup");
    assert!(!detailed.has_failures());
    assert_eq!(detailed.hits.len(), 3);
    assert!(detailed.hits.iter().all(|hit| hit.index == 0));
    assert_eq!(
        detailed
            .hits
            .iter()
            .map(|hit| hit.html.as_str())
            .collect::<Vec<_>>(),
        vec!["first record", "second record", "third record"]
    );
    // lookup_in（跳转跟随路径）保持取首条。
    assert_eq!(
        reg.lookup_in(0, "dup").unwrap().as_deref(),
        Some("first record")
    );
    // 首次扫描已写缓存；rescan 走缓存路径后仍然保留全部重复记录。
    reg.rescan();
    let after = reg.lookup_all("dup");
    assert_eq!(after.len(), 3);
    assert_eq!(after[2].1, "third record");
}

// ─────────────────────────────────────────────────────────────
// 目录扫描：符号链接 / junction 环
// ─────────────────────────────────────────────────────────────

#[cfg(windows)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    // 普通用户权限也能创建 junction。
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn make_dir_link(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(not(any(windows, unix)))]
fn make_dir_link(_link: &Path, _target: &Path) -> bool {
    false
}

#[test]
fn directory_scan_ignores_symlink_and_junction_cycles() {
    let dir = TempDir::new("scan_loop");
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    write_file(
        &root.join("a.mdx"),
        &build_v1("UTF-8", TextEncoding::Utf8, &[("alpha", "hello")]),
    );
    let sub = root.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let link = sub.join("loop");
    if !make_dir_link(&link, &root) {
        eprintln!("SKIP(symlink/junction)：当前环境无法创建目录链接，跳过环检测");
        return;
    }

    // 旧实现会沿链接无限递归（栈溢出）；即使只看结果，也不应重复收录。
    let reg = Registry::scan(root.as_path());
    assert_eq!(reg.dicts().len(), 1, "目录环不应导致重复收录或无限递归");
    assert_eq!(reg.dicts()[0].path, root.join("a.mdx"));
    // 清理链接本身，避免 TempDir 删除目录树时受链接影响（Drop 里忽略错误）。
    let _ = fs::remove_dir(&link);
}

// ─────────────────────────────────────────────────────────────
// MDD / MddSet
// ─────────────────────────────────────────────────────────────

#[test]
fn mdd_title_keys_and_binary_resource_bytes_match_documented_behavior() {
    let dir = TempDir::new("mdd_basic");
    let path = dir.path().join("res.mdd");
    write_file(
        &path,
        &build_mdd_v2(
            "Res Pack",
            &[
                (r"\z.png", b"\x00\x01z-bytes"),
                (r"\a.css", b"body{}"),
                (r"\m.bin", b"\x00\x00m\x00"),
            ],
        ),
    );
    let mut m = Mdd::open(&path).expect("合成 MDD 应能打开");
    assert_eq!(m.title(), "Res Pack", "title 应来自头部，而不是空串");
    assert_eq!(m.len(), 3);
    // 文档承诺：按 MDD 内的存放顺序（偏移升序），而不是名称字典序。
    assert_eq!(
        m.keys(),
        vec![
            r"\z.png".to_owned(),
            r"\a.css".to_owned(),
            r"\m.bin".to_owned()
        ]
    );
    assert!(m.contains(r"\a.css"));
    assert_eq!(
        m.resource(r"\a.css").unwrap().as_deref(),
        Some(b"body{}".as_slice())
    );
    assert_eq!(
        m.resource(r"\m.bin").unwrap().as_deref(),
        Some(b"\x00\x00m\x00".as_slice()),
        "资源是原始字节，不能按 C 字符串截断"
    );
    assert_eq!(m.resource(r"\nope.png").unwrap(), None);
}

#[test]
fn mdd_v1_opens_and_extracts_resources() {
    let dir = TempDir::new("mdd_v1");
    let path = dir.path().join("old.mdd");
    write_file(
        &path,
        &build_mdd_v1(
            "Old Res",
            &[
                (r"\a.css", b"body{}"),
                (r"\z.bin", b"\x00\x01\x00binary"),
                (r"\m.png", b"\x89PNG\r\n\x1a\n"),
            ],
        ),
    );
    let mut m = Mdd::open(&path).expect("MDD 1.x 合成资源包应能打开");
    assert_eq!(m.title(), "Old Res");
    assert_eq!(m.len(), 3);
    assert_eq!(
        m.keys(),
        vec![
            r"\a.css".to_owned(),
            r"\z.bin".to_owned(),
            r"\m.png".to_owned()
        ],
        "keys 仍按记录存放顺序"
    );
    assert_eq!(
        m.resource(r"\a.css").unwrap().as_deref(),
        Some(b"body{}".as_slice())
    );
    assert_eq!(
        m.resource(r"\z.bin").unwrap().as_deref(),
        Some(b"\x00\x01\x00binary".as_slice()),
        "资源字节不能按 NUL 截断"
    );
    assert_eq!(
        m.resource(r"\m.png").unwrap().as_deref(),
        Some(b"\x89PNG\r\n\x1a\n".as_slice())
    );
    assert_eq!(m.resource(r"\missing.bin").unwrap(), None);
}

#[test]
fn mdd_set_volume_probe_order_is_numeric_and_primary_stays_first() {
    let dir = TempDir::new("mdd_order");
    let mdx = dir.path().join("Book.mdx");
    write_file(&mdx, &build_v1("UTF-8", TextEncoding::Utf8, &[("x", "y")]));
    let p_main = dir.path().join("Book.mdd");
    let p1 = dir.path().join("Book.1.mdd");
    let p2 = dir.path().join("Book.2.mdd");
    let p3 = dir.path().join("Book.3.mdd");
    // 让 .1 的分卷体积明显大于 .2/.3：旧实现按体积升序会把 .1 排到最后。
    let mut state = 0x1234_5678u32;
    let mut big = vec![0u8; 65_536];
    for b in &mut big {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *b = (state & 0xff) as u8;
    }
    write_file(&p_main, &build_mdd_v2("Main", &[(r"\main.css", b"main")]));
    write_file(&p1, &build_mdd_v2("Vol1", &[(r"\one.bin", &big)]));
    write_file(&p2, &build_mdd_v2("Vol2", &[(r"\two.bin", b"two")]));
    write_file(&p3, &build_mdd_v2("Vol3", &[(r"\three.bin", &[7u8; 4096])]));
    assert!(
        fs::metadata(&p1).unwrap().len() > fs::metadata(&p2).unwrap().len(),
        "夹具需要 .1 比 .2 大，才能区分按编号与按体积排序"
    );

    let mut set = MddSet::discover(&mdx);
    assert_eq!(
        set.paths(),
        [p_main.clone(), p1.clone(), p2.clone(), p3.clone()].as_slice(),
        "主包最前，其余严格按 .1/.2/.3 编号升序"
    );
    assert!(!set.any_opened(), "discover/paths 不应打开任何包");
    assert_eq!(set.primary_keys(), Some(vec![r"\main.css".to_owned()]));

    // 资源仍可跨卷找到，且主包优先保持不变。
    let mut set = MddSet::discover(&mdx);
    assert_eq!(
        set.resource(r"\one.bin").unwrap().as_deref(),
        Some(big.as_slice())
    );
}

#[test]
fn mdd_set_skips_bad_packs_records_failure_and_continues() {
    let dir = TempDir::new("mdd_set_badpack");
    let mdx = dir.path().join("Book.mdx");
    write_file(&mdx, &build_v1("UTF-8", TextEncoding::Utf8, &[("x", "y")]));
    write_file(
        &dir.path().join("Book.mdd"),
        &build_mdd_v2("Main", &[(r"\main.css", b"main-css")]),
    );
    write_file(
        &dir.path().join("Book.1.mdd"),
        &build_mdd_v2("Vol1", &[(r"\small.svg", b"<svg/>")]),
    );
    // 坏包：根本打不开（损坏的头部）。
    write_file(&dir.path().join("Book.2.mdd"), b"this is not an mdd file");
    write_file(
        &dir.path().join("Book.3.mdd"),
        &build_mdd_v2("Vol3", &[(r"\audio.mp3", b"mp3data")]),
    );

    let mut set = MddSet::discover(&mdx);
    assert!(!set.is_empty());
    assert_eq!(set.pack_count(), 4);
    assert_eq!(
        set.paths(),
        [
            dir.path().join("Book.mdd"),
            dir.path().join("Book.1.mdd"),
            dir.path().join("Book.2.mdd"),
            dir.path().join("Book.3.mdd"),
        ]
        .as_slice(),
        "含坏包时 paths() 仍按主包 + 分卷编号顺序列出"
    );
    assert!(!set.any_opened());
    assert!(set.failed_packs().is_empty());

    // 主包存在：primary_keys 应打开主包并返回它的键。
    assert_eq!(set.primary_keys(), Some(vec![r"\main.css".to_owned()]));
    assert!(set.any_opened());

    // 分卷里的资源仍可取得；坏包被跳过并记录原因。
    assert_eq!(
        set.resource(r"\small.svg").unwrap().as_deref(),
        Some(b"<svg/>".as_slice())
    );
    assert_eq!(
        set.resource(r"\audio.mp3").unwrap().as_deref(),
        Some(b"mp3data".as_slice())
    );
    assert!(set.resource(r"\missing.bin").unwrap().is_none());
    assert_eq!(set.failed_packs().len(), 1, "只有 Book.2.mdd 一个坏包");
    assert!(set.failed_packs()[0].0.ends_with("Book.2.mdd"));
    assert!(!set.failed_packs()[0].1.is_empty(), "失败原因不应为空");

    // 再次查询缺失资源：坏包不得被重复尝试（failed_packs 不增长）。
    assert!(set.resource(r"\missing.bin").unwrap().is_none());
    assert_eq!(set.failed_packs().len(), 1, "坏包只尝试打开一次");
}

#[test]
fn mdd_set_without_main_pack_does_not_treat_first_volume_as_primary() {
    let dir = TempDir::new("mdd_set_no_main");
    let mdx = dir.path().join("Solo.mdx");
    write_file(&mdx, &build_v1("UTF-8", TextEncoding::Utf8, &[("x", "y")]));
    write_file(
        &dir.path().join("Solo.1.mdd"),
        &build_mdd_v2("Vol1", &[(r"\x.png", b"x")]),
    );
    write_file(
        &dir.path().join("Solo.2.mdd"),
        &build_mdd_v2("Vol2", &[(r"\y.png", b"y")]),
    );

    let mut set = MddSet::discover(&mdx);
    assert_eq!(set.pack_count(), 2);
    assert_eq!(
        set.primary_keys(),
        None,
        "没有 xx.mdd 主包时不能把体积最小的分卷当成主包"
    );
    assert!(
        !set.any_opened(),
        "没有主包时 primary_keys 不应打开任何分卷"
    );
    // 但按需取资源仍然会打开分卷。
    assert_eq!(
        set.resource(r"\x.png").unwrap().as_deref(),
        Some(b"x".as_slice())
    );
    assert_eq!(
        set.resource(r"\y.png").unwrap().as_deref(),
        Some(b"y".as_slice())
    );
}

#[test]
fn mdd_set_records_a_broken_main_pack_and_still_uses_volumes() {
    let dir = TempDir::new("mdd_set_bad_main");
    let mdx = dir.path().join("Solo.mdx");
    write_file(&mdx, &build_v1("UTF-8", TextEncoding::Utf8, &[("x", "y")]));
    write_file(&dir.path().join("Solo.mdd"), b"broken main pack");
    write_file(
        &dir.path().join("Solo.1.mdd"),
        &build_mdd_v2("Vol1", &[(r"\x.png", b"x")]),
    );

    let mut set = MddSet::discover(&mdx);
    assert_eq!(set.pack_count(), 2);
    assert_eq!(set.primary_keys(), None, "主包损坏时应返回 None");
    assert_eq!(set.failed_packs().len(), 1, "主包失败应被记录");
    assert!(set.failed_packs()[0].0.ends_with("Solo.mdd"));
    assert!(!set.any_opened());

    assert_eq!(
        set.resource(r"\x.png").unwrap().as_deref(),
        Some(b"x".as_slice())
    );
    assert!(set.any_opened());
    assert_eq!(set.failed_packs().len(), 1, "主包损坏不应被重复尝试");
    // 再次调用 primary_keys 也不应重试坏主包。
    assert_eq!(set.primary_keys(), None);
    assert_eq!(set.failed_packs().len(), 1);
}
