//! 数据块的解压与校验。
//!
//! MDX 中每个数据块（key block / record block）都有独立的压缩类型标记：
//!
//! | 值 | 算法 | 支持情况 |
//! |---|---|---|
//! | `0` | 未压缩 | 支持 |
//! | `1` | LZO1X | 支持（`lzo1x_decompress`，minilzo 兼容） |
//! | `2` | zlib (deflate) | 支持 |
//!
//! 真实词典样本中 key block 与 record block 既有 zlib 也有 LZO1X，
//! 统一由 [`decompress`] 按压缩类型分发。

use crate::mdict::header::MdxError;
use crate::mdict::MAX_DECOMPRESSED;
use flate2::read::ZlibDecoder;
use std::io::Read;

/// 计算 Adler-32 校验和。
///
/// MDX 在每个数据块头部记录了解压后数据的 adler32，可用于验证
/// 解压结果是否正确——同时也是判断"注册码是否正确"的手段之一：
/// 密钥错误时解压会产出垃圾数据，校验和几乎必然不匹配。
#[must_use]
pub fn adler32(data: &[u8]) -> u32 {
    // Adler-32 的定义要求每累计 NMAX 字节就取一次模，
    // 否则 b 会溢出 u32。NMAX 取 5552 是 zlib 使用的经典值。
    const NMAX: usize = 5552;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for chunk in data.chunks(NMAX) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// 把一块压缩数据解压成 `decomp_size` 字节。
///
/// * `block` —— 块序号，仅用于错误信息定位。
/// * `compression` —— 压缩类型（0/1/2）。
/// * `payload` —— 压缩数据本体（**不含**块头）。
/// * `decomp_size` —— 期望的解压后长度，用于预分配与一致性检查。
pub fn decompress(
    block: usize,
    compression: u8,
    payload: &[u8],
    decomp_size: usize,
) -> Result<Vec<u8>, MdxError> {
    // 不管调用方是解析器还是外部 API，都不允许声明一个超过全局上限的输出长度：
    // 否则 `Vec::with_capacity` 会按攻击者给的数字直接申请内存。
    if decomp_size as u64 > MAX_DECOMPRESSED {
        return Err(MdxError::BadSize {
            field: "解压后长度",
            value: decomp_size as u64,
            limit: MAX_DECOMPRESSED,
        });
    }
    match compression {
        0 => {
            if payload.len() != decomp_size {
                return Err(MdxError::Decompress {
                    block,
                    reason: format!(
                        "未压缩块长度 {} 与声明的 {} 不符",
                        payload.len(),
                        decomp_size
                    ),
                });
            }
            let mut out = Vec::new();
            out.try_reserve_exact(decomp_size)
                .map_err(|_| MdxError::Allocation {
                    field: "未压缩块输出",
                    requested: decomp_size,
                })?;
            out.extend_from_slice(payload);
            Ok(out)
        }
        2 => {
            // 输出上限：多读 1 个字节以便发现「实际解压结果比声明值长」的
            // zip-bomb / 畸形流。`take` 保证最多只产出 decomp_size + 1 字节，
            // 不会像原先的 `read_to_end` 那样无限扩张。
            let mut out = Vec::new();
            let initial = decomp_size.min(1 << 20);
            out.try_reserve_exact(initial)
                .map_err(|_| MdxError::Allocation {
                    field: "zlib 解压输出",
                    requested: initial,
                })?;
            let limit = (decomp_size as u64).saturating_add(1);
            ZlibDecoder::new(payload)
                .take(limit)
                .read_to_end(&mut out)
                .map_err(|e| MdxError::Decompress {
                    block,
                    reason: format!("zlib 解压失败：{e}"),
                })?;
            if out.len() > decomp_size {
                return Err(MdxError::Decompress {
                    block,
                    reason: format!(
                        "zlib 解压输出超过声明的 {decomp_size} 字节上限（疑似压缩炸弹或长度字段错误）"
                    ),
                });
            }
            if out.len() != decomp_size {
                return Err(MdxError::Decompress {
                    block,
                    reason: format!("解压得到 {} 字节，期望 {}", out.len(), decomp_size),
                });
            }
            Ok(out)
        }
        1 => {
            let out = lzo1x_decompress(payload, decomp_size)
                .map_err(|reason| MdxError::Decompress { block, reason })?;
            // LZO 的结束标记可以比声明的输出缓冲区更早出现。只按实际写入
            // 字节数截断会让调用方把「少解出来的数据」当成完整数据；
            // 这里必须要求实际输出长度与声明长度严格相等。
            if out.len() != decomp_size {
                return Err(MdxError::Decompress {
                    block,
                    reason: format!("LZO 解压得到 {} 字节，期望 {decomp_size}", out.len()),
                });
            }
            Ok(out)
        }
        other => Err(MdxError::Decompress {
            block,
            reason: format!("未知的压缩类型 {other}"),
        }),
    }
}

/// LZO1X-1 解压。
///
/// 移植自 MIT 许可的纯 Rust `lzo` crate（github.com/SecurityRonin/lzo，
/// Albert Hui 编写，经 liblzo2 往返测试与 fuzz 加固）——即
/// `lzo1x_decompress_safe` 的标准实现，safe 无 unsafe、带边界检查。
///
/// 算法要点（LZO1X-1 不变量）：
/// * 首字节 > 17：开头一段 `b-17` 字面量；
/// * 字面量段后（或文首）`t < 16`：3 字节 M2 短匹配，
///   距离 `0x801+(t>>2)+(b<<2)`；
/// * `t >= 64`：M2 匹配，长度 `(t>>5)+1`，距离 `1+((t>>2)&7)+(b<<3)`；
/// * `32 <= t < 64`：M3 匹配，长度 `(t&31)+2`（0 扩展），距离取自 LE16；
/// * `16 <= t < 32`：M4 匹配 / 流结束标记（`hi==0 && dist==0`）；
/// * 其余 `t < 16`（紧接匹配之后）：M1 匹配（2 字节）。
pub(crate) fn lzo1x_decompress(input: &[u8], out_len: usize) -> Result<Vec<u8>, String> {
    let mut dst = Vec::new();
    dst.try_reserve_exact(out_len)
        .map_err(|_| "LZO1X：无法分配输出缓冲区".to_owned())?;
    dst.resize(out_len, 0);
    let n = lzo1x_decompress_into(input, &mut dst).map_err(|e| e.to_string())?;
    dst.truncate(n);
    Ok(dst)
}

/// 解压到 `dst`，返回实际写入的字节数（应等于外部声明的解压长度）。
#[allow(clippy::verbose_bit_mask)] // 位掩码直接对应参考实现，改写会降低可比性
fn lzo1x_decompress_into(src: &[u8], dst: &mut [u8]) -> Result<usize, LzoError> {
    if src.len() < 3 {
        return Err(LzoError::InputOverrun);
    }
    let mut ip = 0usize;
    let mut op = 0usize;
    let mut state: usize;
    let mut t: usize;

    // 首条指令：首字节 > 17 表示开头一段 `b-17` 字面量
    let first = src[0];
    if first > 17 {
        ip = 1;
        t = first as usize - 17;
        copy_literals(src, &mut ip, dst, &mut op, t)?;
        state = if t < 4 { t } else { 4 };
    } else {
        state = 0; // 首字节将作为普通指令在下方读取
    }

    loop {
        t = rd(src, &mut ip)?;
        let (distance, length, next);
        if t < 16 {
            if state == 0 {
                // 字面量段：长度 t+3（t==0 时 0 字节扩展，基 18 = 15+3）
                let len = if t == 0 {
                    length_ext(src, &mut ip)?.saturating_add(18)
                } else {
                    t + 3
                };
                copy_literals(src, &mut ip, dst, &mut op, len)?;
                state = 4;
                continue;
            }
            // state > 0：近距离短匹配
            next = t & 3;
            if state == 4 {
                distance = 1 + 2048 + (t >> 2) + ((rd(src, &mut ip)?) << 2);
                length = 3; // 字面量段后的 M2 短匹配
            } else {
                distance = 1 + (t >> 2) + ((rd(src, &mut ip)?) << 2);
                length = 2; // M1
            }
        } else if t >= 64 {
            // M2：3 位距离在 t 中 + 一个跟随字节
            next = t & 3;
            distance = 1 + ((t >> 2) & 7) + ((rd(src, &mut ip)?) << 3);
            length = (t >> 5) + 1;
        } else if t >= 32 {
            // M3：长度在低 5 位（基 2 / 扩展基 33），LE16 距离
            length = if (t & 31) == 0 {
                length_ext(src, &mut ip)?.saturating_add(33)
            } else {
                (t & 31) + 2
            };
            let d = rd_le16(src, &mut ip)?;
            distance = 1 + (d >> 2);
            next = d & 3;
        } else {
            // M4（16..=31）：长匹配，或流结束标记
            let hi = (t & 8) << 11;
            length = if (t & 7) == 0 {
                length_ext(src, &mut ip)?.saturating_add(9)
            } else {
                (t & 7) + 2
            };
            let d = rd_le16(src, &mut ip)?;
            let dist_part = d >> 2;
            next = d & 3;
            if hi == 0 && dist_part == 0 {
                // 流结束（规范标记 `0x11 0x00 0x00`）
                if length != 3 {
                    return Err(LzoError::Malformed);
                }
                if ip < src.len() {
                    return Err(LzoError::InputNotConsumed);
                }
                return Ok(op);
            }
            distance = hi + dist_part + 0x4000;
        }
        copy_match(dst, &mut op, distance, length)?;
        copy_literals(src, &mut ip, dst, &mut op, next)?;
        state = next;
    }
}

/// LZO1X 解码错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LzoError {
    /// 输入提前结束。
    InputOverrun,
    /// 输出缓冲区不足。
    OutputOverrun,
    /// 回看越过输出起点（损坏）。
    LookbehindOverrun,
    /// 流结束后仍有输入字节。
    InputNotConsumed,
    /// 非法指令。
    Malformed,
}

impl core::fmt::Display for LzoError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let msg = match self {
            Self::InputOverrun => "LZO1X：输入提前结束",
            Self::OutputOverrun => "LZO1X：输出越界",
            Self::LookbehindOverrun => "LZO1X：回看越界",
            Self::InputNotConsumed => "LZO1X：流结束后仍有输入字节",
            Self::Malformed => "LZO1X：非法指令/长度溢出",
        };
        f.write_str(msg)
    }
}

/// 读一个字节并前进。
fn rd(src: &[u8], ip: &mut usize) -> Result<usize, LzoError> {
    let b = *src.get(*ip).ok_or(LzoError::InputOverrun)?;
    *ip += 1;
    Ok(usize::from(b))
}

/// 读小端 u16 并前进。
fn rd_le16(src: &[u8], ip: &mut usize) -> Result<usize, LzoError> {
    let lo = rd(src, ip)?;
    let hi = rd(src, ip)?;
    Ok(lo | (hi << 8))
}

/// 0 字节长度扩展：跳过一串 0x00（每个计 255）再读终止字节。
fn length_ext(src: &[u8], ip: &mut usize) -> Result<usize, LzoError> {
    let mut zeros = 0usize;
    while *src.get(*ip).ok_or(LzoError::InputOverrun)? == 0 {
        *ip += 1;
        zeros += 1;
    }
    let term = rd(src, ip)?;
    Ok(zeros.saturating_mul(255).saturating_add(term))
}

/// 从输入复制 `n` 个字面量字节到输出。
fn copy_literals(
    src: &[u8],
    ip: &mut usize,
    dst: &mut [u8],
    op: &mut usize,
    n: usize,
) -> Result<(), LzoError> {
    if n > dst.len() - *op {
        return Err(LzoError::OutputOverrun);
    }
    if n > src.len() - *ip {
        return Err(LzoError::InputOverrun);
    }
    dst[*op..*op + n].copy_from_slice(&src[*ip..*ip + n]);
    *op += n;
    *ip += n;
    Ok(())
}

/// 复制 `length` 字节的回看引用（逐字节，支持重叠）。
fn copy_match(
    dst: &mut [u8],
    op: &mut usize,
    distance: usize,
    length: usize,
) -> Result<(), LzoError> {
    if distance == 0 || distance > *op {
        return Err(LzoError::LookbehindOverrun);
    }
    if length > dst.len() - *op {
        return Err(LzoError::OutputOverrun);
    }
    let s = *op - distance;
    #[allow(clippy::needless_range_loop)]
    for i in 0..length {
        dst[*op + i] = dst[s + i];
    }
    *op += length;
    Ok(())
}
/// 校验解压结果与头部记录的 adler32 是否一致。
pub fn verify(block: usize, data: &[u8], expected: u32) -> Result<(), MdxError> {
    let actual = adler32(data);
    if actual == expected {
        Ok(())
    } else {
        Err(MdxError::Checksum {
            block,
            expected,
            actual,
        })
    }
}

/// MDX `Encrypted=2` 的索引解密盐（固定值，与注册码无关）。
const KEY_SALT: [u8; 4] = [0x95, 0x36, 0x00, 0x00];

/// 解密 key block info 的压缩载荷。
///
/// MDict 的 `Encrypted=2` **不需要注册码**：密钥由块头里公开的
/// adler32 字段（4 字节）与固定盐 `0x95360000` 经 RIPEMD-128 派生，
/// 再用「半字节交换 + 链式异或」解码载荷。它只是防止直接拷贝的混淆，
/// 不是真正的权限控制——goldendict-ng 正是因此能直接读取这类词典。
///
/// # 参数
///
/// * `adler_field` —— 块头 `[4..8]` 的 4 个字节（解压后数据的 adler32）。
/// * `payload` —— 待解密的压缩载荷（块头之后的部分），**原地修改**。
///
/// 算法（与 goldendict-ng `MdictParser::decryptHeadWordIndex` 一致）：
///
/// ```text
/// key  = RIPEMD128( adler_field || 95 36 00 00 )        // 16 字节
/// prev = 0x36
/// for i in 0..payload.len():
///     b     = payload[i]                                 // 密文字节
///     out   = swap_nibble(b) ^ prev ^ (i & 0xFF) ^ key[i % 16]
///     prev  = b                                          // 注意是**密文**的
///     payload[i] = out
/// ```
///
/// 两个易错点：循环下标 `i` 是**载荷内的相对下标**（不是文件绝对偏移），
/// 且 `prev` 取自**未解密**的前一个字节。
pub fn decrypt_index(adler_field: [u8; 4], payload: &mut [u8]) {
    let mut seed = [0u8; 8];
    seed[..4].copy_from_slice(&adler_field);
    seed[4..].copy_from_slice(&KEY_SALT);
    let key = crate::mdict::ripemd::ripemd128(&seed);

    let mut prev = 0x36u8;
    // 用会自动回绕的 u8 计数器表达 `(i & 0xFF)`，避免 usize->u8 的截断转换。
    let mut idx = 0u8;
    for slot in payload.iter_mut() {
        let cipher = *slot;
        let swapped = cipher.rotate_left(4);
        *slot = swapped ^ prev ^ idx ^ key[usize::from(idx) % 16];
        prev = cipher;
        idx = idx.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LZO1X 官方参考向量：`lzo1x_1` 压缩的 "hello, lzo world!"。
    /// 数据来自 MIT `lzo` crate 的文档示例。
    #[test]
    fn lzo1x_reference_vector() {
        let block = [
            34, 104, 101, 108, 108, 111, 44, 32, 108, 122, 111, 32, 119, 111, 114, 108, 100, 33,
            17, 0, 0,
        ];
        let out = lzo1x_decompress(&block, 64).expect("标准向量应能解压");
        assert_eq!(out, b"hello, lzo world!");
    }

    /// 打开真实的 MDX 1.2 + LZO1X 词典（优词词根）。文件缺失时跳过。
    #[test]
    fn lzo1x_decompresses_real_mdict_block() {
        use crate::mdict::Mdx;
        const YOUCI: &str = r"E:\词典分级\S\优词词根（18677）.mdx";
        if !crate::mdict::real_dict_available(YOUCI) {
            return;
        }
        let mut mdx = Mdx::open(YOUCI).expect("LZO 词典应能打开");
        assert_eq!(mdx.len(), 18_677, "优词词根条目数应与实测一致");
        let html = mdx
            .lookup("abacus")
            .expect("查询出错")
            .expect("应命中 abacus");
        assert!(!html.trim().is_empty(), "释义不应为空");
        let sug = mdx.suggest("ab", 5);
        assert!(
            !sug.is_empty() && sug[0].starts_with("ab"),
            "联想应命中 ab 开头词：{sug:?}"
        );
    }

    #[test]
    fn adler32_matches_reference_vectors() {
        // 标准测试向量：与 zlib 的 adler32 实现一致
        assert_eq!(adler32(b""), 0x0000_0001);
        assert_eq!(adler32(b"a"), 0x0062_0062);
        assert_eq!(adler32(b"abc"), 0x024D_0127);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        // 跨 NMAX 分块边界（5552 字节）后仍与朴素实现一致
        let big: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        let mut a: u32 = 1;
        let mut b: u32 = 0;
        for &byte in &big {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        assert_eq!(adler32(&big), (b << 16) | a);
    }

    #[test]
    fn decompress_rejects_unknown_compression() {
        let err = decompress(7, 9, b"whatever", 8).unwrap_err();
        assert!(
            matches!(err, MdxError::Decompress { block: 7, .. }),
            "应返回 Decompress 错误且保留块序号"
        );
    }

    #[test]
    fn zlib_output_is_capped_by_declared_size() {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        // 1 MiB 全零 → zlib 压缩后只有 ~1 KB，典型 zip bomb 形状。
        let raw = vec![0u8; 1024 * 1024];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw).unwrap();
        let z = enc.finish().unwrap();

        // 声明 1 KiB：解压器最多只能读到 1025 字节，并必须报错。
        let err = decompress(3, 2, &z, 1024).unwrap_err();
        assert!(
            matches!(err, MdxError::Decompress { block: 3, .. }),
            "应为 Decompress 错误：{err:?}"
        );
        // 声明长度超过全局上限：在分配之前就拒绝。
        let err = decompress(3, 2, &z, usize::MAX).unwrap_err();
        assert!(matches!(err, MdxError::BadSize { .. }), "{err:?}");
        // 正确声明时仍能完整解出。
        assert_eq!(decompress(3, 2, &z, raw.len()).unwrap().len(), raw.len());
    }

    #[test]
    fn lzo_output_must_match_declared_length() {
        let block = [
            34, 104, 101, 108, 108, 111, 44, 32, 108, 122, 111, 32, 119, 111, 114, 108, 100, 33,
            17, 0, 0,
        ];
        // 实际输出 17 字节；声明 64 字节必须报错，而不是悄悄截断。
        let err = decompress(5, 1, &block, 64).unwrap_err();
        assert!(
            matches!(err, MdxError::Decompress { block: 5, .. }),
            "{err:?}"
        );
        assert_eq!(decompress(5, 1, &block, 17).unwrap(), b"hello, lzo world!");
        // 声明比实际输出更小：输出缓冲区越界 → 同样报错。
        assert!(decompress(5, 1, &block, 8).is_err());
    }

    #[test]
    fn verify_detects_corruption() {
        assert!(verify(0, b"abc", 0x024D_0127).is_ok());
        assert!(verify(0, b"abd", 0x024D_0127).is_err());
    }

    /// 已知答案测试：取自《Collins COBUILD overhaul V2.30》的 key block info。
    ///
    /// 密文载荷前 8 字节 `a1 86 0d 37 c1 48 30 fb`，
    /// 解密后应为 zlib 魔数开头的 `78 da 7d 97 ed ab 15 45`。
    /// 这段明文经 adler32 校验与文件内记录的 `0x3ffbae2b` 一致，是硬证据。
    #[test]
    fn decrypt_index_matches_known_answer() {
        let adler_field = [0x3f, 0xfb, 0xae, 0x2b];
        let mut payload = [0xa1, 0x86, 0x0d, 0x37, 0xc1, 0x48, 0x30, 0xfb];
        decrypt_index(adler_field, &mut payload);
        assert_eq!(payload, [0x78, 0xda, 0x7d, 0x97, 0xed, 0xab, 0x15, 0x45]);
    }

    /// 解密下标是**载荷内的相对下标**：同一个密文字节位于下标 0 与下标 1 时，
    /// 结果必须不同。当初正是把绝对偏移当成相对下标，导致全部 6 部加密词典解密失败。
    #[test]
    fn decrypt_index_uses_relative_offset() {
        let adler_field = [0x3f, 0xfb, 0xae, 0x2b];
        let cipher = 0xa1u8;
        let mut at_head = [cipher, 0x00];
        decrypt_index(adler_field, &mut at_head);
        let mut at_tail = [0x00u8, cipher];
        decrypt_index(adler_field, &mut at_tail);
        assert_ne!(at_head[0], at_tail[1], "相对下标应当参与密钥流");
        assert_eq!(at_head[0], 0x78, "位于下标 0 时应解出 zlib 魔数");
    }
}
