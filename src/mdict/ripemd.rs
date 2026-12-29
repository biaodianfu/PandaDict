//! RIPEMD-128 摘要算法。
//!
//! MDict 的 `Encrypted=2` 词典用它从「块自身的 adler32 + 固定盐」派生解密钥。
//! 因为密钥完全来自文件公开字段，**不需要任何注册码**。
//!
//! 移植自 goldendict-ng `src/dict/utils/ripemd.cc`（源自 libavutil，GPL-3.0）。
//! 该实现的核心特征是 `R128_*` 宏的**寄存器轮转**：每 4 步把左右两条线的
//! 寄存器名循环左移一位（`(a,b,c,d) -> (d,a,b,c)`），这一点与教科书伪代码
//! 的写法不同，直译时极易漏掉（漏掉后 8 个标准测试向量全错）。

/// 左线常量（实际生效的是 `[0, KA[0], KA[1], KA[2]]`，`KA[3]` 属于 RIPEMD-160 未用）。
const KA: [u32; 4] = [0x5a82_7999, 0x6ed9_eba1, 0x8f1b_bcdc, 0xa953_fd4e];

/// 右线常量（实际生效的是 `[KB[0], KB[1], KB[2], 0]`）。
const KB: [u32; 4] = [0x50a2_8be6, 0x5c4d_d124, 0x6d70_3ef3, 0x7a6d_76e9];

/// 左线循环左移位数。
const ROTA: [u32; 64] = [
    11, 14, 15, 12, 5, 8, 7, 9, 11, 13, 14, 15, 6, 7, 9, 8, //
    7, 6, 8, 13, 11, 9, 7, 15, 7, 12, 15, 9, 11, 7, 13, 12, //
    11, 13, 6, 7, 14, 9, 13, 15, 14, 8, 13, 6, 5, 12, 7, 5, //
    11, 12, 14, 15, 14, 15, 9, 8, 9, 14, 5, 6, 8, 6, 5, 12,
];

/// 右线循环左移位数。
const ROTB: [u32; 64] = [
    8, 9, 9, 11, 13, 15, 15, 5, 7, 7, 8, 11, 14, 14, 12, 6, //
    9, 13, 15, 7, 12, 8, 9, 11, 7, 7, 12, 7, 6, 15, 13, 11, //
    9, 7, 15, 11, 8, 6, 6, 14, 12, 13, 5, 14, 13, 13, 7, 5, //
    15, 5, 8, 11, 14, 14, 6, 14, 6, 9, 12, 9, 12, 5, 15, 8,
];

/// 左线消息字下标。
const WA: [usize; 64] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, //
    7, 4, 13, 1, 10, 6, 15, 3, 12, 0, 9, 5, 2, 14, 11, 8, //
    3, 10, 14, 4, 9, 15, 8, 1, 2, 7, 0, 6, 13, 11, 5, 12, //
    1, 9, 11, 10, 0, 8, 12, 4, 13, 3, 7, 15, 14, 5, 6, 2,
];

/// 右线消息字下标。
const WB: [usize; 64] = [
    5, 14, 7, 0, 9, 2, 11, 4, 13, 6, 15, 8, 1, 10, 3, 12, //
    6, 11, 3, 7, 0, 13, 5, 10, 14, 15, 8, 12, 4, 9, 1, 2, //
    15, 5, 1, 3, 7, 14, 6, 9, 11, 8, 12, 2, 10, 0, 4, 13, //
    8, 6, 4, 1, 3, 11, 15, 0, 5, 12, 2, 13, 9, 7, 10, 14,
];

/// `R128_*` 宏的寄存器轮转表。
///
/// 每轮 16 步分成 4 组，每组 4 步；组内每一步都把左右两线的寄存器名
/// 循环左移一位：`(a,b,c,d,e,f,g,h)` -> `(d,a,b,c,h,e,f,g)` -> …。
/// 这里用下标表表达同一件事（左线 0..4，右线 4..8）。
const ROT: [[usize; 8]; 4] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 0, 1, 2, 7, 4, 5, 6],
    [2, 3, 0, 1, 6, 7, 4, 5],
    [1, 2, 3, 0, 5, 6, 7, 4],
];

#[inline]
const fn rol(value: u32, bits: u32) -> u32 {
    debug_assert!(bits < 32);
    value.rotate_left(bits)
}

/// 对单个 64 字节分组做压缩。
///
/// 变量名刻意沿用 libavutil/goldendict 的 `a..h`（左线 `a..d`、右线 `e..h`），
/// 便于与上游实现逐行比对——这是哈希实现里最容易出错、也最难自查的部分。
#[allow(clippy::many_single_char_names)]
fn transform(state: &mut [u32; 4], buf: &[u8]) {
    debug_assert!(buf.len() >= 64);

    let mut block = [0u32; 16];
    for (n, word) in block.iter_mut().enumerate() {
        let mut b = [0u8; 4];
        b.copy_from_slice(&buf[4 * n..4 * n + 4]);
        *word = u32::from_le_bytes(b);
    }

    let mut v = [
        state[0], state[1], state[2], state[3], state[0], state[1], state[2], state[3],
    ];
    let mut n = 0usize;

    for group in 0..4u32 {
        for _ in 0..4 {
            for p in ROT {
                let (b, c, d) = (v[p[1]], v[p[2]], v[p[3]]);
                let (f, g, h) = (v[p[5]], v[p[6]], v[p[7]]);
                let (left, right) = match group {
                    0 => (b ^ c ^ d, (((f ^ g) & h) ^ g).wrapping_add(KB[0])),
                    1 => (
                        (((c ^ d) & b) ^ d).wrapping_add(KA[0]),
                        ((!g | f) ^ h).wrapping_add(KB[1]),
                    ),
                    2 => (
                        ((!c | b) ^ d).wrapping_add(KA[1]),
                        (((g ^ h) & f) ^ h).wrapping_add(KB[2]),
                    ),
                    _ => ((((b ^ c) & d) ^ c).wrapping_add(KA[2]), f ^ g ^ h),
                };
                v[p[0]] = rol(
                    v[p[0]].wrapping_add(block[WA[n]]).wrapping_add(left),
                    ROTA[n],
                );
                v[p[4]] = rol(
                    v[p[4]].wrapping_add(block[WB[n]]).wrapping_add(right),
                    ROTB[n],
                );
                n += 1;
            }
        }
    }

    let (a, b, c, d, e, f, g, mut h) = (v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]);
    h = h.wrapping_add(c).wrapping_add(state[1]);
    state[1] = state[2].wrapping_add(d).wrapping_add(e);
    state[2] = state[3].wrapping_add(a).wrapping_add(f);
    state[3] = state[0].wrapping_add(b).wrapping_add(g);
    state[0] = h;
}

/// RIPEMD-128 增量哈希器。
#[derive(Clone)]
pub struct Ripemd128 {
    /// 已吸收的字节数。
    count: u64,
    /// 未满一个分组的残留数据。
    buffer: [u8; 64],
    /// 当前链变量。
    state: [u32; 4],
}

impl Default for Ripemd128 {
    fn default() -> Self {
        Self::new()
    }
}

impl Ripemd128 {
    /// 新建一个哈希器（初始链变量与 RIPEMD-160 系列一致，小端解释）。
    #[must_use]
    pub fn new() -> Self {
        Self {
            count: 0,
            buffer: [0u8; 64],
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
        }
    }

    /// 吸收一段数据。
    pub fn update(&mut self, data: &[u8]) {
        let len = data.len();
        let mut j = (self.count & 63) as usize;
        self.count += len as u64;

        let i = if j + len > 63 {
            let i = 64 - j;
            self.buffer[j..j + i].copy_from_slice(&data[..i]);
            // 缓冲区填满后必须立刻压缩——C++ 原文是 `transform( buffer );`，
            // 漏掉这一句会导致整个哈希结果等于初始链变量。
            transform(&mut self.state, &self.buffer);
            let mut k = i;
            while k + 63 < len {
                transform(&mut self.state, &data[k..k + 64]);
                k += 64;
            }
            j = 0;
            k
        } else {
            0
        };
        self.buffer[j..j + (len - i)].copy_from_slice(&data[i..]);
    }

    /// 收尾并输出 16 字节摘要（小端）。
    #[must_use]
    pub fn digest(mut self) -> [u8; 16] {
        // 位长度必须在追加填充字节**之前**算出。
        let finalcount = self.count.wrapping_shl(3).to_le_bytes();
        self.update(&[0x80]);
        while (self.count & 63) != 56 {
            self.update(&[0]);
        }
        self.update(&finalcount);

        let mut out = [0u8; 16];
        for (i, word) in self.state.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

/// 一次性计算 RIPEMD-128。
#[must_use]
pub(crate) fn ripemd128(data: &[u8]) -> [u8; 16] {
    let mut h = Ripemd128::new();
    h.update(data);
    h.digest()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把 32 个十六进制字符解析成 16 字节。
    fn parse_hex(s: &str) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("向量应为合法 hex");
        }
        out
    }

    /// RIPEMD-128 官方测试向量，取自 **ISO/IEC 10118-3:2004(E)**
    /// （与 Linux 内核 `crypto/testmgr.h` 的 `rmd128_tv_template`、
    /// RIPEMD 作者主页 `homes.esat.kuleuven.be/~bosselae/ripemd160.html` 一致）。
    ///
    /// 注意 62 字符与 80 字符两个向量容易记混：
    /// `d1e959eb…` 对应 62 字符的 `A..Za..z0..9`，`3f45ef19…` 才对应 8×"1234567890"。
    #[test]
    fn standard_vectors() {
        let million = vec![b'a'; 1_000_000];
        let cases: [(&[u8], &str); 11] = [
            (b"", "cdf26213a150dc3ecb610f18f6b38b46"),
            (b"a", "86be7afa339d0fc7cfc785e72f578d33"),
            (b"abc", "c14a12199c66e4ba84636b0f69144c77"),
            (b"message digest", "9e327b3d6e523062afc1132d7df9d1b8"),
            (
                b"abcdefghijklmnopqrstuvwxyz",
                "fd2aa607f71dc8f510714922b371834e",
            ),
            (
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
                "d1e959eb179c911faea4624c60c5c702",
            ),
            (
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890",
                "3f45ef194732c2dbb2c4a2c769795fa3",
            ),
            (
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "a1aa0689d0fafa2ddc22e88b49133a06",
            ),
            (
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno\
                  ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
                "d4ecc913e1df776bf48de9d55b1f2546",
            ),
            (
                b"abcdbcdecdefdefgefghfghighijhijk",
                "13fc13e8efff347de193ff46dbaccfd4",
            ),
            (&million, "4a7f5723f954eba1216c9d8f6320431f"),
        ];
        let mut checked = 0;
        for (input, expect) in cases {
            let got = ripemd128(input);
            assert_eq!(
                got,
                parse_hex(expect),
                "输入长度 {} 字节：got={got:02x?}",
                input.len()
            );
            checked += 1;
        }
        assert_eq!(checked, 11);
    }

    /// 分块吸收与一次性吸收必须等价（覆盖 `update` 的跨分组路径）。
    #[test]
    fn incremental_matches_one_shot() {
        let data: Vec<u8> = (0..200u32).map(|i| (i % 251) as u8).collect();
        let one_shot = ripemd128(&data);

        let mut h = Ripemd128::new();
        for chunk in data.chunks(7) {
            h.update(chunk);
        }
        assert_eq!(h.digest(), one_shot);

        let mut h = Ripemd128::new();
        for chunk in data.chunks(64) {
            h.update(chunk);
        }
        assert_eq!(h.digest(), one_shot);
    }

    /// 空输入与 64 字节整数倍输入恰好落在分组边界上，是填充逻辑的易错点。
    #[test]
    fn block_boundaries() {
        for len in [0usize, 1, 55, 56, 57, 63, 64, 65, 119, 120, 128] {
            let data = vec![b'x'; len];
            let a = ripemd128(&data);
            let mut h = Ripemd128::new();
            for b in &data {
                h.update(&[*b]);
            }
            assert_eq!(h.digest(), a, "长度 {len} 逐字节吸收不一致");
        }
    }
}
