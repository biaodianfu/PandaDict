//! 词典 DTO 与查询 / 联想 / 发音 / 列表 / 根目录 / 版本 / 自启动查询相关命令。

use std::path::{Path, PathBuf};

use base64::Engine;
use panda_dict::mdict::registry::{DictEntry, DictState};
use serde::Serialize;

use crate::render::{
    mdd_key_for_ref, render_entry, resolve_redirects, sound_resource_candidates, tidy_suggestions,
};
use crate::state::AppState;

use super::blocking::run_blocking;
use super::cache::{get_mdds, refresh_icons};

// 资源大小上限（字节）

/// 单个音频资源上限（32 MiB）。
const MAX_AUDIO_BYTES: usize = 32 * 1024 * 1024;
/// 单条命中 HTML 的上限。
const MAX_HIT_HTML_BYTES: usize = 32 * 1024 * 1024;
/// 一次 lookup 返回的所有命中 HTML 总上限。
const MAX_LOOKUP_OUTPUT_BYTES: usize = 48 * 1024 * 1024;
/// 查询词最大字符数。
const MAX_WORD_CHARS: usize = 256;
/// suggest 一次最多返回多少条。
const MAX_SUGGEST_LIMIT: usize = 50;

/// 一部词典的描述（供前端展示）。
#[derive(Debug, Serialize)]
pub struct DictInfo {
    pub name: String,
    pub path: String,
    /// `"ready"` / `"passcode"` / `"unsupported"` / `"failed"`
    pub status: String,
    pub detail: String,
    /// 仅 `ready` 时有值
    pub entries: Option<usize>,
    /// 是否参与查询（用户可在设置里开关）
    pub enabled: bool,
    /// 词典图标（data URL）；未找到同目录同名图片时为 `None`。
    pub icon: Option<String>,
}

impl From<&DictEntry> for DictInfo {
    fn from(d: &DictEntry) -> Self {
        let (status, detail, entries) = match &d.state {
            DictState::Ready { entries } => ("ready", format!("{entries} 条词条"), Some(*entries)),
            DictState::NeedPasscode { register_by } => (
                "passcode",
                format!("已加密，需注册码（{register_by}）"),
                None,
            ),
            DictState::Unsupported { reason } => {
                ("unsupported", format!("暂不支持：{reason}"), None)
            }
            DictState::Failed { message } => ("failed", format!("打开失败：{message}"), None),
        };
        Self {
            name: d.name.clone(),
            path: d.path.display().to_string(),
            status: status.to_owned(),
            detail,
            entries,
            enabled: d.enabled,
            icon: None,
        }
    }
}

/// 一条查询结果。
#[derive(Debug, Serialize)]
pub struct LookupHit {
    /// 来自哪部词典（用 registry 中的下标）。
    pub dict_index: usize,
    pub dict_name: String,
    /// 已按白名单净化、可直接插入 Shadow DOM 的词典 HTML。
    pub html: String,
}

/// 获取当前词典列表（不重新扫描；图标文件变化时惰性刷新图标缓存）。
pub(super) fn list_dicts_impl(state: &AppState) -> Result<Vec<DictInfo>, String> {
    let rows: Vec<(PathBuf, DictInfo)> = {
        let reg = state.lock_registry()?;
        reg.dicts()
            .iter()
            .map(|d| (d.path.clone(), DictInfo::from(d)))
            .collect()
    };
    let paths: Vec<PathBuf> = rows.iter().map(|(p, _)| p.clone()).collect();
    refresh_icons(state, &paths);
    let icons = state.lock_icons()?;
    Ok(rows
        .into_iter()
        .map(|(p, mut info)| {
            info.icon = icons.get(&p).and_then(|e| e.data_url.clone());
            info
        })
        .collect())
}

struct RawLookupHit {
    index: usize,
    name: String,
    path: PathBuf,
    html: String,
}

/// 查询一个词条（阻塞实现；由 async 命令放进 spawn_blocking）。
fn lookup_impl(state: &AppState, word: &str) -> Result<Vec<LookupHit>, String> {
    if word.chars().count() > MAX_WORD_CHARS {
        return Err(format!("查询词过长（上限 {MAX_WORD_CHARS} 字符）"));
    }
    // 阶段 1：只持 registry 锁拿到原始命中 + 跟随 @@@LINK 重定向（字典内部读盘），
    // 随后立即释放。HTML 的样式内联/资源解码/净化全部在锁外做。
    let raw: Vec<RawLookupHit> = {
        let mut registry = state.lock_registry()?;
        let hits = registry.lookup_all(word);
        let dicts: Vec<(String, PathBuf)> = registry
            .dicts()
            .iter()
            .map(|d| (d.name.clone(), d.path.clone()))
            .collect();
        let mut raw = Vec::with_capacity(hits.len());
        for (idx, html) in hits {
            let Some((name, path)) = dicts.get(idx) else {
                continue;
            };
            let html = resolve_redirects(html, |t| registry.lookup_in(idx, t).ok().flatten());
            raw.push(RawLookupHit {
                index: idx,
                name: name.clone(),
                path: path.clone(),
                html,
            });
        }
        raw
    };

    let mut out = Vec::with_capacity(raw.len());
    let mut remaining_output = MAX_LOOKUP_OUTPUT_BYTES;
    for RawLookupHit {
        index,
        name,
        path,
        html,
    } in raw
    {
        let dir = path.parent().map(Path::to_path_buf);
        // `.mdd` 资源集：按 mdx 路径缓存，文件签名变化时自动失效重建。
        let mdd_set = get_mdds(state, &path);
        // 完整词条渲染管线（mojibake 修复 → CSS/图片/字体资源内联 → 白名单净化
        // → 目录 override）封装在 `crate::render::render_entry`；mdd 锁只覆盖资源
        // 读取/解码，不跨净化。
        let html = render_entry(html, dir.as_deref(), mdd_set.as_deref());

        // 输出总量限制：单条过大直接跳过；总量耗尽后停止追加。
        if html.len() > MAX_HIT_HTML_BYTES {
            continue;
        }
        if html.len() > remaining_output {
            break;
        }
        remaining_output -= html.len();
        out.push(LookupHit {
            dict_index: index,
            dict_name: name,
            html,
        });
    }
    Ok(out)
}

/// 音频 data URL 编码（带大小上限）。
fn audio_data_url(res_key: &str, bytes: &[u8], limit: usize) -> Result<String, String> {
    if bytes.len() > limit {
        return Err(format!(
            "音频资源过大（{} 字节，上限 {limit} 字节）",
            bytes.len()
        ));
    }
    let ext = res_key
        .rsplit('.')
        .next()
        .unwrap_or("mp3")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "wav" => "audio/wav",
        "ogg" | "spx" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        _ => "audio/mpeg",
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}

/// 把 16-bit PCM 数据包成标准 WAV，供 WebView `<audio>` 播放。
fn pcm_s16le_to_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let block_align = channels.saturating_mul(2);
    let byte_rate = sample_rate.saturating_mul(u32::from(block_align));
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32.saturating_add(data_len)).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

/// Ogg Speex（如韦氏第11版带图音版、Collins Cobuild Audio 的 `.spx`）-> PCM WAV。
/// Chromium/WebView2 原生不支持 Speex 解码（canPlayType 为空），因此必须在后端转换。
fn ogg_speex_to_wav(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use oxideav_speex::{SpeexHeader, SpeexStreamDecoder};
    use soundkit::ogg::{OggPacket, OggPacketParser};

    struct StreamState {
        decoder: SpeexStreamDecoder,
        serial: u32,
        sample_rate: u32,
        channels: u16,
        headers_to_skip: usize,
    }

    fn decode_packets(
        packets: Vec<OggPacket>,
        state: &mut Option<StreamState>,
        pcm: &mut Vec<u8>,
    ) -> Result<(), String> {
        for packet in packets {
            if packet.data.is_empty() {
                continue;
            }
            if state.is_none() {
                if !packet.first_in_stream {
                    return Err("Speex 流头不是 Ogg 流的第一个包".to_owned());
                }
                let header =
                    SpeexHeader::parse(&packet.data).map_err(|e| format!("Speex 流头无效：{e}"))?;
                if !header.is_known_mode() {
                    return Err(format!("不支持的 Speex mode {}", header.mode));
                }
                if header.nb_channels == 0 || header.nb_channels > 2 {
                    return Err(format!("不支持的 Speex 声道数：{}", header.nb_channels));
                }
                let decoder = SpeexStreamDecoder::for_header(&header)
                    .map_err(|e| format!("Speex 解码器初始化失败：{e}"))?;
                // 保留词典头声明的播放采样率（例如韦氏是 11025 Hz）；
                // 头里为 0 时才退回编码模式的标准采样率。
                let sample_rate = if header.rate == 0 {
                    decoder.output_rate_hz()
                } else {
                    header.rate
                };
                *state = Some(StreamState {
                    decoder,
                    serial: packet.serial,
                    sample_rate,
                    channels: header.nb_channels as u16,
                    headers_to_skip: 1 + header.extra_headers as usize,
                });
                continue;
            }
            let stream = state.as_mut().expect("Speex 流状态已初始化");
            if packet.serial != stream.serial {
                return Err("不支持包含多个 Ogg 逻辑流的 Speex".to_owned());
            }
            if stream.headers_to_skip > 0 {
                stream.headers_to_skip -= 1;
                continue;
            }
            // 新版 oxideav-speex 支持 NB/WB/UWB (mode 0/1/2)。
            // 双声道（Collins 的 32 kHz UWB）要按 intensity-stereo 解码，
            // 不能像旧封装那样把单声道简单复制成左右声道。
            let samples = if stream.channels == 2 {
                stream.decoder.decode_packet_stereo_i16(&packet.data)
            } else {
                stream.decoder.decode_packet_pcm_i16(&packet.data)
            }
            .map_err(|e| format!("Speex 音频包解码失败：{e}"))?;
            pcm.reserve(samples.len().saturating_mul(2));
            for sample in samples {
                pcm.extend_from_slice(&sample.to_le_bytes());
            }
        }
        Ok(())
    }

    let mut parser = OggPacketParser::new();
    let mut state = None;
    let mut pcm = Vec::new();
    decode_packets(parser.add(bytes)?, &mut state, &mut pcm)?;
    decode_packets(parser.finish()?, &mut state, &mut pcm)?;
    let Some(stream) = state else {
        return Err("Speex 缺少有效的流头".to_owned());
    };
    if pcm.is_empty() || stream.sample_rate == 0 || stream.channels == 0 {
        return Err("Speex 解码后没有 PCM 音频".to_owned());
    }
    Ok(pcm_s16le_to_wav(&pcm, stream.sample_rate, stream.channels))
}

/// 取指定词典 `.mdd` 内的一个声音资源，返回 audio data URL（阻塞实现）。
fn sound_data_impl(state: &AppState, index: usize, key: &str) -> Result<String, String> {
    let mdx_path = {
        let registry = state.lock_registry()?;
        registry
            .dicts()
            .get(index)
            .map(|d| d.path.clone())
            .ok_or_else(|| format!("词典序号越界：{index}"))?
    };
    let Some(set) = get_mdds(state, &mdx_path) else {
        return Err(format!("{} 没有 .mdd 资源文件", mdx_path.display()));
    };
    let candidates = sound_resource_candidates(key);
    let (res_key, bytes) = {
        let mut mdd = set.lock().map_err(|e| e.to_string())?;
        if mdd.is_empty() {
            return Err(format!("{} 没有 .mdd 资源文件", mdx_path.display()));
        }
        let mut found = None;
        let mut first_error = None;
        for candidate in &candidates {
            match mdd.resource(candidate) {
                Ok(Some(bytes)) => {
                    found = Some((candidate.clone(), bytes));
                    break;
                }
                Ok(None) => {}
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.to_string());
                    }
                }
            }
        }
        match found {
            Some(found) => found,
            None => {
                return Err(first_error
                    .unwrap_or_else(|| format!("声音资源不存在：{}", mdd_key_for_ref(key))));
            }
        }
    };
    // MW11 Pic&Sound、Collins Cobuild Audio 的 .spx 实际是 Ogg Speex，
    // WebView2/Chromium 不支持原生解码。
    // 检测到 Speex 后转成标准 PCM WAV data URL，再交给前端 Audio 播放。
    if bytes.starts_with(b"OggS") && bytes.windows(8).any(|w| w == b"Speex   ") {
        let wav = ogg_speex_to_wav(&bytes).map_err(|e| format!("Speex 音频解码失败：{e}"))?;
        return audio_data_url("speex-decoded.wav", &wav, MAX_AUDIO_BYTES);
    }
    audio_data_url(&res_key, &bytes, MAX_AUDIO_BYTES)
}

/// 前缀联想（阻塞实现）。
fn suggest_impl(state: &AppState, prefix: &str, limit: usize) -> Result<Vec<String>, String> {
    if prefix.chars().count() > 128 {
        return Err("前缀过长".to_owned());
    }
    let limit = limit.min(MAX_SUGGEST_LIMIT);
    let registry = state.lock_registry()?;
    let list = registry.suggest_all(prefix, limit);
    // AHD 4th 等词典的词头是 `词头@词典名`（`flower@AHD4`），联想时显示普通形式
    Ok(tidy_suggestions(list))
}

/// 自启动查询环境变量的输入防护：去首尾空白、限长 64、禁止控制字符。
pub(crate) fn sanitize_demo_query(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > 64 {
        return None;
    }
    if t.chars().any(char::is_control) {
        return None;
    }
    Some(t.to_owned())
}

/// Tauri 命令：获取当前词典列表（不重新扫描）。
#[tauri::command]
pub(crate) async fn list_dicts(state: tauri::State<'_, AppState>) -> Result<Vec<DictInfo>, String> {
    let st = state.inner().clone();
    run_blocking(move || list_dicts_impl(&st)).await?
}

/// Tauri 命令：查询一个词条，在所有 ready 词典中查。
///
/// 返回 `Vec<LookupHit>`：每条命中的 MDX 记录对应一项（同一部词典可有多条，
/// `dict_index` 相同）；前端保留全部记录，并按 `dict_index` 归并为一张词典卡片。
/// 每条命中的完整渲染统一交给 [`render_entry`]：mojibake 探测/修复、CSS/图片/字体
/// 资源内联（磁盘 / `.mdd`）、白名单净化（含把安全 onclick 改写为 data-pd-*）、
/// 应用兜底样式与词典目录 override。
/// 声音资源不内联（体积大），由前端点击时经 `sound_data` 懒加载。
#[tauri::command]
pub(crate) async fn lookup(
    state: tauri::State<'_, AppState>,
    word: String,
) -> Result<Vec<LookupHit>, String> {
    let st = state.inner().clone();
    run_blocking(move || lookup_impl(&st, &word)).await?
}

/// Tauri 命令：取指定词典 `.mdd` 内的一个声音资源，返回 audio data URL。
///
/// 前端点击发音按钮时按需调用（懒加载），避免把音频 base64 塞进每次查询结果。
/// `key` 接受词典 HTML 里的原始引用（`sound://COLmp3/21609.mp3`、
/// `COLmp3/21609.mp3` 等），内部会规整成 `.mdd` 资源键。
#[tauri::command]
pub(crate) async fn sound_data(
    state: tauri::State<'_, AppState>,
    index: usize,
    key: String,
) -> Result<String, String> {
    let st = state.inner().clone();
    run_blocking(move || sound_data_impl(&st, index, &key)).await?
}

/// Tauri 命令：前缀联想（跨启用词典取候选并经共识/自然度排序）。
#[tauri::command]
pub(crate) async fn suggest(
    state: tauri::State<'_, AppState>,
    prefix: String,
    limit: usize,
) -> Result<Vec<String>, String> {
    let st = state.inner().clone();
    run_blocking(move || suggest_impl(&st, &prefix, limit)).await?
}

/// Tauri 命令：获取当前词典根目录（首个，兼容旧 UI）。
#[tauri::command]
pub(crate) fn get_dict_root(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let root = state
        .prefs_snapshot()?
        .roots
        .first()
        .cloned()
        .unwrap_or_default();
    Ok(root.display().to_string())
}

/// Tauri 命令：查询版本号。
#[tauri::command]
pub(crate) fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Tauri 命令：返回自启动查询（仅 debug 构建可由 `PANDA_DEMO_QUERY` 注入）。
/// 前端 init 时调用；非 None 时自动触发查询，便于自动化截图验证 MDX 渲染。
#[tauri::command]
pub(crate) fn get_demo_query(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    state.demo_query()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::commands::tests::test_state;

    #[test]
    fn suggest_and_sound_data_validate_bounds() {
        let state = test_state();
        assert_eq!(suggest_impl(&state, "fl", 8).unwrap(), Vec::<String>::new());
        let too_long = "a".repeat(129);
        assert!(suggest_impl(&state, &too_long, 8).is_err());
        let err = sound_data_impl(&state, 0, "sound://a.mp3").unwrap_err();
        assert!(err.contains("越界"), "{err}");
        assert!(
            lookup_impl(&state, &"a".repeat(300)).is_err(),
            "超长查询词应拒绝"
        );
        assert!(lookup_impl(&state, "hello").unwrap().is_empty());
    }

    #[test]
    fn audio_size_cap_is_enforced() {
        let small = audio_data_url(r"\a.mp3", &[0u8; 8], 16).unwrap();
        assert!(small.starts_with("data:audio/mpeg;base64,"), "{small}");
        let err = audio_data_url(r"\a.mp3", &[0u8; 17], 16).unwrap_err();
        assert!(err.contains("音频资源过大"), "{err}");
        let wav = audio_data_url(r"\a.wav", &[0u8; 4], 16).unwrap();
        assert!(wav.starts_with("data:audio/wav;base64,"), "{wav}");
    }

    #[test]
    fn pcm_is_wrapped_in_riff_wave_header() {
        let wav = pcm_s16le_to_wav(&[0, 0, 1, 0, 2, 0, 3, 0], 11025, 1);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 11025);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(&wav[44..], &[0, 0, 1, 0, 2, 0, 3, 0]);
    }

    #[test]
    fn mw_picsound_ogg_speex_is_decoded_to_playable_wav() {
        let path = std::path::PathBuf::from(
            r"E:\英语词典\01_英语词典\02_英英原版词典\韦氏\韦氏大学英语词典 第11版（带图音版 Pic&Sound）\Merriam-Webster's Collegiate Dictionary 11th(Pic&Sound).mdd",
        );
        if !path.exists() {
            return;
        }
        let mut mdd = panda_dict::mdict::Mdd::open(&path).unwrap();
        let spx = mdd.resource(r"\flower01.spx").unwrap().unwrap();
        assert!(spx.starts_with(b"OggS"));
        assert!(spx.windows(8).any(|w| w == b"Speex   "));
        let wav = ogg_speex_to_wav(&spx).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 11025);
        assert!(wav.len() > 1000);
        assert!(wav[44..].iter().any(|b| *b != 0));
        let url = audio_data_url("speex-decoded.wav", &wav, MAX_AUDIO_BYTES).unwrap();
        assert!(url.starts_with("data:audio/wav;base64,"));
    }

    #[test]
    fn collins_cobuild_uwb_stereo_speex_is_decoded_to_playable_wav() {
        let path = std::path::PathBuf::from(
            r"E:\英语词典\01_英语词典\03_专项英语词典\10_发音与音频\柯林斯COBUILD发音词典（Collins Cobuild Audio）\Collins Cobuild Audio.mdd",
        );
        if !path.exists() {
            return;
        }
        let mut mdd = panda_dict::mdict::Mdd::open(&path).unwrap();
        // flower / flowers / flowering / flowered：同为 mode 2(UWB), 32 kHz,
        // 双声道 intensity stereo。旧 decoder 遇到 mode>1 会在首包直接报错。
        for key in [r"\21609.spx", r"\21618.spx", r"\21615.spx", r"\21614.spx"] {
            let spx = mdd.resource(key).unwrap().unwrap();
            assert!(spx.starts_with(b"OggS"));
            assert!(spx.windows(8).any(|w| w == b"Speex   "));
            let wav = ogg_speex_to_wav(&spx).unwrap();
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 32_000);
            assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 2);
            assert!(wav.len() > 10_000, "{key} WAV 过短：{} 字节", wav.len());
            assert!(wav[44..].iter().any(|b| *b != 0), "{key} 解码为静音");
            let samples = &wav[44..];
            let mut left_energy = 0u64;
            let mut right_energy = 0u64;
            for frame in samples.chunks_exact(4) {
                let left = i16::from_le_bytes([frame[0], frame[1]]) as i64;
                let right = i16::from_le_bytes([frame[2], frame[3]]) as i64;
                left_energy += (left * left) as u64;
                right_energy += (right * right) as u64;
            }
            assert!(left_energy > 0 && right_energy > 0, "{key} 有声道为静音");
            let url = audio_data_url("speex-decoded.wav", &wav, MAX_AUDIO_BYTES).unwrap();
            assert!(url.starts_with("data:audio/wav;base64,"));
        }
    }

    #[test]
    fn demo_query_sanitizer_rejects_control_and_long_input() {
        assert_eq!(sanitize_demo_query("  flower  ").as_deref(), Some("flower"));
        assert_eq!(
            sanitize_demo_query("hello world").as_deref(),
            Some("hello world")
        );
        assert!(sanitize_demo_query("flower\nalert(1)").is_none());
        assert!(sanitize_demo_query("a\u{0}b").is_none());
        assert!(sanitize_demo_query("   ").is_none());
        assert!(sanitize_demo_query(&"a".repeat(65)).is_none());
        assert!(sanitize_demo_query(&"a".repeat(64)).is_some());
    }
}
