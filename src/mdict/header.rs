//! MDict `.mdx` 词典文件的头部解析。
//!
//! MDX 文件的开头是一段 **UTF-16LE 编码的 XML**，以属性形式描述词典元信息：
//!
//! ```text
//! <Dictionary GeneratedByEngineVersion="2.0" RequiredEngineVersion="2.0"
//!             Format="Html" KeyCaseSensitive="No" Encrypted="0"
//!             RegisterBy="EMail" Title="..." Encoding="UTF-8" .../>
//! ```
//!
//! 这里的 `Encrypted` 决定后续数据是否需要解密，是本模块最重要的字段。
//! 另外还会解析 `KeyCaseSensitive`、`StyleSheet` 与 `Encoding`：前者影响
//! 查词是否启用折叠匹配，后两者决定正文里的样式替换与文本解码。

use std::fmt;
use std::path::{Path, PathBuf};

/// 词典头部信息。
#[derive(Debug, Clone)]
pub struct MdxHeader {
    /// `GeneratedByEngineVersion`，例如 `"2.0"`。决定索引部分的字段宽度。
    pub version: String,
    /// `Encrypted`：`0` 或 `No` 表示未加密；`1`/`2`/`3` 表示加密（见 [`Encryption`]）。
    pub encrypted: Encryption,
    /// `Encoding`：决定 key 文本与释义的解码方式（UTF-8/UTF-16/GB18030 等）。
    pub encoding: TextEncoding,
    /// `Title`，词典全名（可能为空）。
    pub title: String,
    /// `RegisterBy`：注册方式（`EMail` / `DeviceID`）。加密词典据此派生密钥。
    pub register_by: String,
    /// `Format`：词条内容格式，通常是 `"Html"`。
    pub format: String,
    /// `KeyCaseSensitive`：是否区分大小写（缺省 `No`）。
    ///
    /// 为 `true` 时查词只做原文精确匹配；为 `false` 时精确匹配未命中后
    /// 还会尝试大小写/变音符号/标点空白折叠匹配。
    pub key_case_sensitive: bool,
    /// 头部 `StyleSheet` 属性解析出的替换规则（按出现顺序，重复 id 以后者为准）。
    pub stylesheets: Vec<StyleSheet>,
}

/// 一条件随正文的样式替换规则。
///
/// MDict 头部 `StyleSheet` 属性每 3 行一组：`id` / `prefix` / `suffix`。
/// 正文中的 `` `id` `` 会被替换成前缀，并在下一个占位符出现时先补上上一个
/// 样式留下的后缀（与 Goldendict-ng 的 `substituteStylesheet` 状态机一致）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSheet {
    /// 占位符编号（正文中的 `` `id` ``）。
    pub id: u32,
    /// 进入该样式时插入的前缀（已经过 HTML 反转义）。
    pub prefix: String,
    /// 切换样式或正文结束时补齐的后缀（已经过 HTML 反转义）。
    pub suffix: String,
}

/// 加密模式。
///
/// MDict 的 `Encrypted` 字段语义：
///
/// | 值 | 含义 |
/// |---|---|
/// | `0` / `No` | 未加密，可直接解压 |
/// | `1` | record block 加密 |
/// | `2` | key block info 与 key block 加密 |
/// | `3` | 以上全部加密 |
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    /// 未加密。
    None,
    /// record block 加密。
    RecordBlock,
    /// key block info 与 key block 加密（**这是本仓库 9 部词典中 7 部的模式**）。
    KeyBlock,
    /// 全部加密。
    All,
}

impl Encryption {
    /// 是否需要注册码才能读取。
    ///
    /// **只有 `Encrypted=1` 与 `3` 需要**——它们加密的是 record block（释义正文），
    /// 密钥由用户注册码派生，无法从文件本身推出。
    ///
    /// `Encrypted=2` 加密的是 key block info，但密钥由**文件内公开的 adler32
    /// 字段 + 固定盐**派生（见 `crate::mdict::block::decrypt_index`），
    /// 属于防拷贝混淆而非权限控制，因此**不需要注册码**。
    /// goldendict-ng 也正是据此直接读取这类词典。
    #[must_use]
    pub const fn needs_passcode(self) -> bool {
        matches!(self, Self::RecordBlock | Self::All)
    }

    /// 该词典的 key block info 段是否经过混淆（需要解密）。
    #[must_use]
    pub const fn obfuscates_key_index(self) -> bool {
        matches!(self, Self::KeyBlock | Self::All)
    }
}

/// MDX 格式主版本。
///
/// 由头部 `GeneratedByEngineVersion` 的数值主版本决定（`1.x` / `2.x`；其它版本不支持）：
/// * `1.x`：长度/计数/偏移均为 **4 字节**（u32），key block info 不压缩、
///   无段头校验和，词头长度前缀 1 字节；
/// * `2.x`：均为 **8 字节**（u64），key block info 经 zlib 压缩
///   （可能先混淆解密）并带段头 Adler-32，词头长度前缀 2 字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdxFormat {
    /// MDX 1.x（4 字节字段）。
    V1,
    /// MDX 2.x（8 字节字段）。
    V2,
}

impl MdxFormat {
    /// 整数/偏移字段的字节宽度。
    #[must_use]
    pub const fn int_width(self) -> usize {
        match self {
            Self::V1 => 4,
            Self::V2 => 8,
        }
    }

    /// key block info 段头的字节数（V1=4×u32，V2=5×u64）不含 4 字节校验和。
    #[must_use]
    pub const fn info_header_len(self) -> usize {
        match self {
            Self::V1 => 16,
            Self::V2 => 40,
        }
    }

    /// key block info 是否压缩存储（V2 是，V1 否）。
    #[must_use]
    pub const fn info_compressed(self) -> bool {
        matches!(self, Self::V2)
    }

    /// 段头是否带 Adler-32 校验和（V2 带，V1 不带）。
    #[must_use]
    pub const fn header_has_checksum(self) -> bool {
        matches!(self, Self::V2)
    }

    /// 从 `GeneratedByEngineVersion` 解析格式。
    ///
    /// 按**数值主版本**判断：`1.x` → [`MdxFormat::V1`]，`2.x` → [`MdxFormat::V2`]。
    /// 其它版本（包括 `3.x`、`10.x` 和无法解析的字符串）返回
    /// [`MdxError::Unsupported`]，而不是按首字符猜测。
    pub fn from_version(version: &str) -> Result<Self, MdxError> {
        match version_major(version) {
            Some(1) => Ok(Self::V1),
            Some(2) => Ok(Self::V2),
            _ => Err(MdxError::Unsupported {
                feature: format!("MDX {version} 格式"),
                detail: "仅支持 MDX 1.x 与 2.x（长度字段分别为 4 / 8 字节）".to_owned(),
            }),
        }
    }
}

/// 取版本号的数值主版本（`"2.0.1"` → `Some(2)`）。
///
/// 只接受以 ASCII 数字开头、由数字与 `.` 组成的版本号；非数字前缀
/// （如 `"v2.0"`）返回 `None`，由调用方按不支持处理。
fn version_major(version: &str) -> Option<u32> {
    let head = version.trim().split('.').next()?;
    if head.is_empty() || !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    head.parse().ok()
}

/// 文本编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    /// UTF-8（多数现代词典）。
    Utf8,
    /// UTF-16LE（部分老词典，如《美国传统英英 4th》）。
    Utf16Le,
    /// UTF-16BE（较少见，长度前缀与终止符的宽度同 UTF-16LE，但字节序相反）。
    Utf16Be,
    /// GB18030。头部的 `GBK` 与 `GB2312` 也归入此类（与 Goldendict-ng 一致）。
    Gb18030,
    /// Big5（繁体中文）。
    Big5,
    /// Shift_JIS（日文）。
    ShiftJis,
    /// EUC-JP（日文）。
    EucJp,
    /// EUC-KR（韩文）。
    EucKr,
    /// Windows-1252（西欧语言；`ISO-8859-1`/`Latin1` 也按 WHATWG 规范归入此类）。
    Windows1252,
}

/// 词典解析错误。
#[derive(Debug)]
pub enum MdxError {
    /// 文件无法打开或读取。
    Io {
        /// 文件路径。
        path: PathBuf,
        /// 底层 IO 错误。
        source: std::io::Error,
    },
    /// 文件结构不符合 MDX 规范（截断、字段越界、魔数不符等）。
    Format(&'static str),
    /// 使用了本实现尚未支持的 MDX 特性（如 3.x 版本）。
    Unsupported {
        /// 不支持的特性。
        feature: String,
        /// 补充说明。
        detail: String,
    },
    /// 长度字段超出合理范围：文件损坏，或把 1.x 文件当成 2.0 解析时字段错位。
    BadSize {
        /// 出问题的字段。
        field: &'static str,
        /// 读到的值。
        value: u64,
        /// 允许的上限。
        limit: u64,
    },
    /// 块解压失败（zlib 数据损坏，或压缩类型不受支持）。
    Decompress {
        /// 块序号，便于定位。
        block: usize,
        /// 具体原因。
        reason: String,
    },
    /// 块校验和不匹配：adler32 校验失败，说明数据损坏或解密密钥错误。
    Checksum {
        /// 块序号。
        block: usize,
        /// 头部记录的校验和。
        expected: u32,
        /// 实际计算出的校验和。
        actual: u32,
    },
    /// 词典已加密且未提供（或提供了错误的）注册码。
    NeedsPasscode {
        /// 词典名。
        title: String,
        /// 注册方式（`EMail` / `DeviceID`）。
        register_by: String,
    },
    /// 为索引或解压结果预留内存失败（`try_reserve` 失败或容量溢出）。
    ///
    /// 这是可恢复错误：不会像普通 `Vec` 扩容失败那样直接中止进程。
    Allocation {
        /// 正在分配的数据结构。
        field: &'static str,
        /// 请求的容量（元素数或字节数）。
        requested: usize,
    },
}

impl fmt::Display for MdxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "无法读取词典文件 {}: {source}", path.display())
            }
            Self::Format(msg) => write!(f, "MDX 格式错误：{msg}"),
            Self::Unsupported { feature, detail } => {
                write!(f, "暂不支持：{feature}（{detail}）")
            }
            Self::BadSize {
                field,
                value,
                limit,
            } => write!(
                f,
                "字段 {field} 的值 {value} 超出合理上限 {limit}；\
                 文件可能已损坏，或是把 MDX 1.x 当成 2.0 解析导致字段错位"
            ),
            Self::Decompress { block, reason } => {
                write!(f, "第 {block} 个数据块解压失败：{reason}")
            }
            Self::Checksum {
                block,
                expected,
                actual,
            } => write!(
                f,
                "第 {block} 个数据块校验失败：期望 {expected:#010x}，实际 {actual:#010x}\n  \
                 （若该词典已加密，通常是注册码不正确）"
            ),
            Self::NeedsPasscode { title, register_by } => write!(
                f,
                "词典「{title}」已加密，需要注册码才能读取（注册方式：{register_by}）\n  \
                 请在「设置」页填写注册码后重试"
            ),
            Self::Allocation { field, requested } => write!(
                f,
                "为 {field} 预留 {requested} 个单元的内存失败：内存不足或容量溢出"
            ),
        }
    }
}

impl std::error::Error for MdxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl TextEncoding {
    /// 解析头部的 `Encoding` 属性。
    ///
    /// 识别大小写、连字符与下划线不敏感的常见写法：
    /// `UTF-8`、`UTF-16`/`UTF-16LE`、`UTF-16BE`、`GBK`/`GB2312`/`GB18030`、
    /// `Big5`、`Shift_JIS`、`EUC-JP`、`EUC-KR`、`Windows-1252` 等。
    /// 其中 `GBK` 与 `GB2312` 统一按 `GB18030` 解码（与 Goldendict-ng 一致），
    /// 属性缺失时沿用历史默认值 UTF-8。
    ///
    /// 本实现不认识的编码（如 `UTF-32`）返回 [`MdxError::Unsupported`]，
    /// 而不是当作 UTF-8 解出乱码或错误词头。
    fn from_attr(value: Option<&str>) -> Result<Self, MdxError> {
        let Some(raw) = value else {
            return Ok(Self::Utf8);
        };
        let normalized: String = raw
            .trim()
            .trim_matches('"')
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
            .collect::<String>()
            .to_ascii_uppercase();
        match normalized.as_str() {
            "" | "UTF8" => Ok(Self::Utf8),
            "UTF16" | "UTF16LE" | "UNICODE" | "UCS2" | "UCS2LE" => Ok(Self::Utf16Le),
            "UTF16BE" | "UCS2BE" | "UNICODEFFFE" => Ok(Self::Utf16Be),
            "GBK" | "GB2312" | "GB18030" | "GB231280" | "EUCCN" => Ok(Self::Gb18030),
            "BIG5" | "BIG5HKSCS" => Ok(Self::Big5),
            "SHIFTJIS" | "SJIS" | "MS932" | "WINDOWS31J" | "CP932" => Ok(Self::ShiftJis),
            "EUCJP" | "EUCJPMS" => Ok(Self::EucJp),
            "EUCKR" | "KSC5601" | "CP949" | "WINDOWS949" => Ok(Self::EucKr),
            "WINDOWS1252" | "CP1252" | "ISO88591" | "LATIN1" | "LATIN" => Ok(Self::Windows1252),
            _ => Err(MdxError::Unsupported {
                feature: format!("文本编码 {raw}"),
                detail: "支持 UTF-8、UTF-16LE/BE、GB18030(GBK/GB2312)、Big5、Shift_JIS、EUC-JP、EUC-KR、Windows-1252".to_owned(),
            }),
        }
    }

    /// 长度前缀中「一个基本单元」的字节宽度。
    ///
    /// UTF-8 与各字节编码为 1；UTF-16LE/BE 为 2（长度前缀记录的是 16 位单元数）。
    #[must_use]
    pub const fn unit_width(self) -> usize {
        match self {
            Self::Utf16Le | Self::Utf16Be => 2,
            Self::Utf8
            | Self::Gb18030
            | Self::Big5
            | Self::ShiftJis
            | Self::EucJp
            | Self::EucKr
            | Self::Windows1252 => 1,
        }
    }

    /// 字符串末尾 NUL 终止符占用的字节数。
    #[must_use]
    pub const fn terminator_width(self) -> usize {
        self.unit_width()
    }

    /// 把一段该编码的字节解码为字符串（非法序列以 U+FFFD 替换，不 panic）。
    #[must_use]
    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Self::Utf16Le => decode_utf16(bytes, false),
            Self::Utf16Be => decode_utf16(bytes, true),
            Self::Gb18030 => encoding_rs::GB18030.decode(bytes).0.into_owned(),
            Self::Big5 => encoding_rs::BIG5.decode(bytes).0.into_owned(),
            Self::ShiftJis => encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned(),
            Self::EucJp => encoding_rs::EUC_JP.decode(bytes).0.into_owned(),
            Self::EucKr => encoding_rs::EUC_KR.decode(bytes).0.into_owned(),
            Self::Windows1252 => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
        }
    }

    /// 把字符串编码为该编码的字节（无法表示的字符按 encoding_rs 规则替换）。
    ///
    /// 主要用于构造合成夹具与测试编码往返；解析词典本身不需要调用。
    #[must_use]
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Self::Gb18030 => encoding_rs::GB18030.encode(text).0.into_owned(),
            Self::Big5 => encoding_rs::BIG5.encode(text).0.into_owned(),
            Self::ShiftJis => encoding_rs::SHIFT_JIS.encode(text).0.into_owned(),
            Self::EucJp => encoding_rs::EUC_JP.encode(text).0.into_owned(),
            Self::EucKr => encoding_rs::EUC_KR.encode(text).0.into_owned(),
            Self::Windows1252 => encoding_rs::WINDOWS_1252.encode(text).0.into_owned(),
        }
    }
}

/// 按字节序解码 UTF-16；末尾不足 2 字节的残余会被忽略，非法代理项替换为 U+FFFD。
fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if big_endian {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// 从 `name="value"` 形式的 XML 属性中取值。
///
/// 头部 XML 结构固定且简单，因此用字符串查找即可，无需引入 XML 解析依赖。
#[must_use]
pub fn xml_attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let value_start = xml.find(&needle)? + needle.len();
    let value_end = xml[value_start..].find('"')? + value_start;
    Some(&xml[value_start..value_end])
}

/// 把 `StyleSheet` 属性的原始值拆成 id / 前缀 / 后缀三元组。
///
/// 与 Goldendict-ng 一致：每 3 行一组，id 为十进制整数，前缀/后缀做 HTML
/// 反转义。行尾兼容 `\n`、`\r\n`、`\r`；末尾不足 3 行的残组会被忽略，
/// 非数字 id 的组也会被跳过。
fn parse_style_sheets(raw: Option<&str>) -> Vec<StyleSheet> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    if raw.is_empty() {
        return Vec::new();
    }
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut sheets: Vec<StyleSheet> = Vec::new();
    let mut i = 0usize;
    while i + 2 < lines.len() {
        if let Ok(id) = lines[i].trim().parse::<u32>() {
            let sheet = StyleSheet {
                id,
                prefix: html_unescape(lines[i + 1]),
                suffix: html_unescape(lines[i + 2]),
            };
            if let Some(existing) = sheets.iter_mut().find(|s| s.id == id) {
                *existing = sheet;
            } else {
                sheets.push(sheet);
            }
        }
        i += 3;
    }
    sheets
}

/// 解码一个 HTML 字符引用（`&amp;`、`&#60;`、`&#x3C;` 等）；不认识的返回 `None`。
fn decode_html_entity(entity: &str) -> Option<String> {
    let ch = if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)?
    } else if let Some(dec) = entity.strip_prefix('#') {
        dec.parse::<u32>().ok().and_then(char::from_u32)?
    } else {
        match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{00A0}',
            "copy" => '©',
            "reg" => '®',
            "trade" => '™',
            "mdash" => '—',
            "ndash" => '–',
            "hellip" => '…',
            "lsquo" => '‘',
            "rsquo" => '’',
            "ldquo" => '“',
            "rdquo" => '”',
            "times" => '×',
            "divide" => '÷',
            "middot" => '·',
            "bull" => '•',
            _ => return None,
        }
    };
    Some(ch.to_string())
}

/// 反转义字符串中的 HTML 字符引用；不认识的实体（或没有分号的 `&`）原样保留。
fn html_unescape(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after_amp = &rest[pos + 1..];
        if let Some(semi) = after_amp.find(';') {
            if let Some(decoded) = decode_html_entity(&after_amp[..semi]) {
                out.push_str(&decoded);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

/// 解析 MDX 头部。
///
/// 文件布局（紧接在文件最开头）：
///
/// ```text
/// [4] header_len  大端 u32，头部 XML 的**字节**数
/// [n] header_xml  UTF-16LE 编码的 XML
/// [4] adler32     头部 XML 的校验和
/// ```
///
/// `cursor` 会前进到头部之后（即索引段起点）。
pub fn parse_header(bytes: &[u8], cursor: &mut usize, _path: &Path) -> Result<MdxHeader, MdxError> {
    if bytes.len() < 8 {
        return Err(MdxError::Format("文件过短，不足 8 字节"));
    }
    let len = read_u32(bytes, cursor)? as usize;
    let end = cursor
        .checked_add(len)
        .ok_or(MdxError::Format("头部长度溢出"))?;
    let checksum_end = end.checked_add(4).ok_or(MdxError::Format("头部长度溢出"))?;
    if checksum_end > bytes.len() {
        return Err(MdxError::Format("头部长度超出文件范围"));
    }

    // 头部是 UTF-16LE；末尾有 \r\n\0 之类的填充，解码后裁掉空字符即可。
    let xml_raw = &bytes[*cursor..end];
    if xml_raw.len() % 2 != 0 {
        return Err(MdxError::Format("头部字节数为奇数，不是合法 UTF-16LE"));
    }
    let xml = String::from_utf16_lossy(
        &xml_raw
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<u16>>(),
    );
    // 头部 XML 的 Adler-32 校验和，**小端** u32（goldendict-ng 在此处
    // 把 QDataStream 切到 LittleEndian 读取）。此前本实现直接跳过这 4 字节，
    // 导致头部损坏时无法在第一时间发现，错误会推迟到后续字段错位才暴露。
    //
    // **注意：只有 MDX 2.x 才有这段校验和。** MDX 1.x 的 XML 之后直接就是
    // key block info 段头（首字段即块数），多跳 4 字节会把整个索引段错位。
    let version = xml_attr(&xml, "GeneratedByEngineVersion")
        .unwrap_or("1.0")
        .to_owned();
    // 头部之后固定有 4 个字节（V2 是可校验的 Adler-32，V1 只是占位）。
    // 实测 V1 文件该字段不一定等于 adler32(xml)，因此仅对 2.x 校验。
    if version_major(&version) == Some(2) {
        let checksum =
            u32::from_le_bytes([bytes[end], bytes[end + 1], bytes[end + 2], bytes[end + 3]]);
        if crate::mdict::block::adler32(xml_raw) != checksum {
            return Err(MdxError::Format("头部 XML 的 Adler-32 校验和不匹配"));
        }
    }
    *cursor = end + 4; // 跳过头部后的 4 字节（校验和/占位）

    let encoding = TextEncoding::from_attr(xml_attr(&xml, "Encoding"))?;
    let key_case_sensitive = xml_attr(&xml, "KeyCaseSensitive")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("yes") || v.trim() == "1");
    let stylesheets = parse_style_sheets(xml_attr(&xml, "StyleSheet"));

    Ok(MdxHeader {
        version,
        // `Encrypted` 缺失或写作 "No"（MDX 1.x 的常见写法）时都视为未加密，
        // 因此这两类取值统一归入兜底分支。
        encrypted: match xml_attr(&xml, "Encrypted").unwrap_or("0") {
            "1" => Encryption::RecordBlock,
            "2" => Encryption::KeyBlock,
            "3" => Encryption::All,
            _ => Encryption::None,
        },
        encoding,
        title: xml_attr(&xml, "Title").unwrap_or("(未命名词典)").to_owned(),
        register_by: xml_attr(&xml, "RegisterBy").unwrap_or("").to_owned(),
        format: xml_attr(&xml, "Format").unwrap_or("Html").to_owned(),
        key_case_sensitive,
        stylesheets,
    })
}

/// 读取大端 u32，并推进游标。
pub(crate) fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, MdxError> {
    let end = cursor
        .checked_add(4)
        .ok_or(MdxError::Format("读取 u32 时游标溢出"))?;
    if end > bytes.len() {
        return Err(MdxError::Format("读取 u32 时超出文件末尾"));
    }
    let v = u32::from_be_bytes([
        bytes[*cursor],
        bytes[*cursor + 1],
        bytes[*cursor + 2],
        bytes[*cursor + 3],
    ]);
    *cursor = end;
    Ok(v)
}

/// 按指定宽度（1/2/4/8 字节）读取大端无符号整数，并推进游标。
pub(crate) fn read_uint(bytes: &[u8], cursor: &mut usize, width: usize) -> Result<u64, MdxError> {
    let end = cursor
        .checked_add(width)
        .ok_or(MdxError::Format("读取整数时游标溢出"))?;
    if end > bytes.len() {
        return Err(MdxError::Format("读取整数时超出文件末尾"));
    }
    let mut buf = [0u8; 8];
    buf[8 - width..].copy_from_slice(&bytes[*cursor..end]);
    *cursor = end;
    Ok(u64::from_be_bytes(buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdict::block::adler32;

    fn header_bytes(xml: &str) -> Vec<u8> {
        let xml_u16: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&u32::try_from(xml_u16.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(&xml_u16);
        bytes.extend_from_slice(&adler32(&xml_u16).to_le_bytes());
        bytes
    }

    fn parse(xml: &str) -> Result<MdxHeader, MdxError> {
        let bytes = header_bytes(xml);
        let mut cursor = 0usize;
        parse_header(&bytes, &mut cursor, Path::new("synthetic.mdx"))
    }

    #[test]
    fn utf16_aliases_are_recognized() {
        for enc in [
            "UTF-16", "utf-16", "UTF16", "utf-16le", "UTF_16LE", "Unicode", "UCS-2",
        ] {
            let xml = format!(
                r#"<Dictionary GeneratedByEngineVersion="1.2" Encoding="{enc}" Title="T"/>"#
            );
            let header = parse(&xml).unwrap_or_else(|e| panic!("编码 {enc} 应被识别：{e}"));
            assert_eq!(header.encoding, TextEncoding::Utf16Le, "编码 {enc}");
        }
    }

    #[test]
    fn utf8_aliases_and_missing_default_are_recognized() {
        for enc in ["UTF-8", "utf8", "UTF_8", ""] {
            let xml = format!(
                r#"<Dictionary GeneratedByEngineVersion="1.2" Encoding="{enc}" Title="T"/>"#
            );
            assert_eq!(
                parse(&xml).unwrap().encoding,
                TextEncoding::Utf8,
                "编码 {enc}"
            );
        }
        let xml = r#"<Dictionary GeneratedByEngineVersion="1.2" Title="T"/>"#;
        assert_eq!(parse(xml).unwrap().encoding, TextEncoding::Utf8);
    }

    #[test]
    fn legacy_encodings_are_recognized() {
        let cases: &[(&str, TextEncoding)] = &[
            ("GBK", TextEncoding::Gb18030),
            ("GB2312", TextEncoding::Gb18030),
            ("GB18030", TextEncoding::Gb18030),
            ("gb_18030", TextEncoding::Gb18030),
            ("Big5", TextEncoding::Big5),
            ("Shift_JIS", TextEncoding::ShiftJis),
            ("ShiftJIS", TextEncoding::ShiftJis),
            ("EUC-JP", TextEncoding::EucJp),
            ("EUC-KR", TextEncoding::EucKr),
            ("UTF-16BE", TextEncoding::Utf16Be),
            ("windows-1252", TextEncoding::Windows1252),
            ("ISO-8859-1", TextEncoding::Windows1252),
        ];
        for (enc, expected) in cases {
            let xml = format!(
                r#"<Dictionary GeneratedByEngineVersion="1.2" Encoding="{enc}" Title="T"/>"#
            );
            let header = parse(&xml).unwrap_or_else(|e| panic!("编码 {enc} 应被识别：{e}"));
            assert_eq!(header.encoding, *expected, "编码 {enc}");
        }
    }

    #[test]
    fn unknown_encodings_are_rejected_not_misread_as_utf8() {
        for enc in ["UTF-32", "EBCDIC-CP-US", "x-made-up", "ISO-2022-JP"] {
            let xml = format!(
                r#"<Dictionary GeneratedByEngineVersion="1.2" Encoding="{enc}" Title="T"/>"#
            );
            let err = parse(&xml).expect_err(&format!("编码 {enc} 不应被当作 UTF-8"));
            assert!(
                matches!(err, MdxError::Unsupported { .. }),
                "编码 {enc} 应返回 Unsupported，实际 {err:?}"
            );
        }
    }

    #[test]
    fn legacy_encodings_roundtrip_and_widths() {
        let cases = [
            (TextEncoding::Gb18030, "中文词典"),
            (TextEncoding::Big5, "中文詞典"),
            (TextEncoding::ShiftJis, "日本語"),
            (TextEncoding::EucJp, "日本語"),
            (TextEncoding::EucKr, "한국어"),
            (TextEncoding::Windows1252, "café"),
            (TextEncoding::Utf16Be, "café 中文"),
        ];
        for (encoding, text) in cases {
            assert_eq!(
                encoding.decode(&encoding.encode(text)),
                text,
                "编码往返失败：{encoding:?}"
            );
        }
        // 宽编码的 key 长度前缀按 16 位单元计，其余按字节处理。
        assert_eq!(TextEncoding::Utf16Le.unit_width(), 2);
        assert_eq!(TextEncoding::Utf16Be.unit_width(), 2);
        assert_eq!(TextEncoding::Utf16Be.terminator_width(), 2);
        for enc in [
            TextEncoding::Utf8,
            TextEncoding::Gb18030,
            TextEncoding::Big5,
            TextEncoding::ShiftJis,
            TextEncoding::EucJp,
            TextEncoding::EucKr,
            TextEncoding::Windows1252,
        ] {
            assert_eq!(enc.unit_width(), 1, "{enc:?}");
            assert_eq!(enc.terminator_width(), 1, "{enc:?}");
        }
        // 明确的已知字节：GBK 的“中文”必须是双字节 GB18030 序列，而不是 UTF-8。
        assert_eq!(
            TextEncoding::Gb18030.decode(&[0xD6, 0xD0, 0xCE, 0xC4]),
            "中文"
        );
    }

    #[test]
    fn key_case_sensitive_defaults_to_no() {
        let xml = r#"<Dictionary GeneratedByEngineVersion="1.2" Title="T"/>"#;
        assert!(!parse(xml).unwrap().key_case_sensitive);
        let xml = r#"<Dictionary GeneratedByEngineVersion="1.2" KeyCaseSensitive="No" Title="T"/>"#;
        assert!(!parse(xml).unwrap().key_case_sensitive);
        for value in ["Yes", "yes", "YES", "1"] {
            let xml = format!(
                r#"<Dictionary GeneratedByEngineVersion="1.2" KeyCaseSensitive="{value}" Title="T"/>"#
            );
            assert!(parse(&xml).unwrap().key_case_sensitive, "{value}");
        }
    }

    #[test]
    fn stylesheet_groups_are_unescaped_and_crlf_tolerated() {
        let xml = concat!(
            r#"<Dictionary GeneratedByEngineVersion="1.2" Title="T" StyleSheet=""#,
            "1\r\n&lt;font size=5&gt;\r\n&lt;/font&gt;\r\n",
            "2\r\n&lt;br&gt;\r\n\r\n",
            "3\r\n&lt;font face=&quot;Arial&quot;&gt;\r\n&lt;/font&gt;\r\n",
            r#""/>"#
        );
        let header = parse(xml).unwrap();
        assert_eq!(
            header.stylesheets,
            vec![
                StyleSheet {
                    id: 1,
                    prefix: "<font size=5>".to_owned(),
                    suffix: "</font>".to_owned(),
                },
                StyleSheet {
                    id: 2,
                    prefix: "<br>".to_owned(),
                    suffix: String::new(),
                },
                StyleSheet {
                    id: 3,
                    prefix: "<font face=\"Arial\">".to_owned(),
                    suffix: "</font>".to_owned(),
                },
            ]
        );
        // 带空 StyleSheet 的头部不应产生任何规则。
        let header =
            parse(r#"<Dictionary GeneratedByEngineVersion="2.0" StyleSheet="" Title="T"/>"#)
                .unwrap();
        assert_eq!(header.stylesheets, Vec::new());
    }

    #[test]
    fn html_entity_unescape_handles_named_and_numeric_entities() {
        assert_eq!(
            html_unescape("&lt;b&gt;&amp;&quot;&apos;&#65;&#x42;&nbsp;"),
            "<b>&\"'AB\u{00A0}"
        );
        assert_eq!(html_unescape("a &unknown; & b"), "a &unknown; & b");
    }

    #[test]
    fn version_major_is_numeric_and_rejects_other_majors() {
        assert_eq!(MdxFormat::from_version("1.2").unwrap(), MdxFormat::V1);
        assert_eq!(MdxFormat::from_version("2.0").unwrap(), MdxFormat::V2);
        assert_eq!(MdxFormat::from_version("2.0.1").unwrap(), MdxFormat::V2);
        for bad in ["3.0", "10.0", "0.9", "v2.0", ""] {
            assert!(
                matches!(
                    MdxFormat::from_version(bad),
                    Err(MdxError::Unsupported { .. })
                ),
                "版本 {bad:?} 应返回 Unsupported"
            );
        }
    }
}
