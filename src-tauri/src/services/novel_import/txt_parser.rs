//! 本地零 Token TXT 小说解析引擎（支持 UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE / GBK / GB18030）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 6.1.2 节。
//! 性能优化：行扫描前先按 UTF-8 字节长度（`<= 144` 字节，对应 `<= 48` 汉字）短路跳过正文行，
//! 确保 20MB（约 700 万字）超长网文目录索引在 `< 300ms` 内完成且常驻内存可控。

use std::sync::OnceLock;

use encoding_rs::{GB18030, UTF_16BE, UTF_16LE};
use regex::Regex;

use super::{ChapterSlice, ParsedNovel};

const MAX_HEADER_CHARS: usize = 48;
const MAX_HEADER_UTF8_BYTES: usize = 144;
const MIN_REAL_CHAPTER_CHARS: usize = 150;
const VIRTUAL_CHUNK_CHARS: usize = 6_000;
const SNIFF_PREFIX_BYTES: usize = 65_536;

fn volume_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(?:第[零一二三四五六七八九十百千万两0-9]+[卷部集篇]|Volume\s+\d+|卷[零一二三四五六七八九十百千万0-9]+)")
            .expect("valid volume regex")
    })
}

fn chapter_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(?:第[零一二三四五六七八九十百千万两0-9]+[章节回幕]|Chapter\s+\d+|CHAPTER\s+\d+|楔子|序章|引子|终章|尾声)")
            .expect("valid chapter regex")
    })
}

/// 编码嗅探与零乱码解码（BOM 优先 → 严格 UTF-8 → 回退 GB18030，100% 兼容国内 GB2312/GBK 网文精校版）。
pub(crate) fn decode_txt_bytes(bytes: &[u8]) -> (String, String) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let rest = &bytes[3..];
        if let Ok(s) = std::str::from_utf8(rest) {
            return (s.to_string(), "UTF-8-BOM".into());
        }
        let (cow, _) = encoding_rs::UTF_8.decode_without_bom_handling(rest);
        return (cow.into_owned(), "UTF-8-BOM".into());
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && !bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        let (cow, _) = UTF_16LE.decode_without_bom_handling(&bytes[2..]);
        return (cow.into_owned(), "UTF-16LE".into());
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _) = UTF_16BE.decode_without_bom_handling(&bytes[2..]);
        return (cow.into_owned(), "UTF-16BE".into());
    }

    // 检查前 64KB 前缀是否合法 UTF-8（特别处理多字节汉字恰好落在 65536 边界的 Incomplete 截断）
    let prefix_end = bytes.len().min(SNIFF_PREFIX_BYTES);
    let prefix_utf8_ok = match std::str::from_utf8(&bytes[..prefix_end]) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none(),
    };
    if prefix_utf8_ok {
        if let Ok(s) = std::str::from_utf8(bytes) {
            return (s.to_string(), "UTF-8".into());
        }
    }

    // 含非法 UTF-8 字节序列 → 自动回退 GB18030（超集覆盖 GB2312 / GBK）
    let (cow, _) = GB18030.decode_without_bom_handling(bytes);
    (cow.into_owned(), "GB18030".into())
}

/// 解析 TXT 小说字节流，切分卷/章目录并过滤 `< 150` 字的卷首纯目录聚合页；无标题短篇自动按 6,000 字虚拟分节。
pub(crate) fn parse_txt(file_name: &str, bytes: &[u8]) -> Result<ParsedNovel, String> {
    if bytes.is_empty() {
        return Err("TXT 文件内容为空".into());
    }
    let (raw_text, encoding) = decode_txt_bytes(bytes);
    let normalized_text = if raw_text.contains('\r') {
        raw_text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw_text
    };
    let total_chars = normalized_text.chars().count();
    if total_chars == 0 {
        return Err("TXT 文件解码后没有任何正文内容".into());
    }

    let vol_re = volume_regex();
    let ch_re = chapter_regex();

    // 记录每个章节标题在 normalized_text 中的起始字节偏移
    struct RawHeading {
        title: String,
        volume: Option<String>,
        start_byte: usize,
        body_start_byte: usize,
    }

    let mut current_volume: Option<String> = None;
    let mut headings: Vec<RawHeading> = Vec::new();
    let mut offset = 0usize;

    for line in normalized_text.split_inclusive('\n') {
        let line_len = line.len();
        let trimmed = line.trim();
        // 高速字节长度短路：绝大多数正文段落远超 144 字节，无需跑正则
        if !trimmed.is_empty()
            && trimmed.len() <= MAX_HEADER_UTF8_BYTES
            && trimmed.chars().count() <= MAX_HEADER_CHARS
        {
            if ch_re.is_match(trimmed) {
                headings.push(RawHeading {
                    title: trimmed.to_string(),
                    volume: current_volume.clone(),
                    start_byte: offset,
                    body_start_byte: offset + line_len,
                });
            } else if vol_re.is_match(trimmed) {
                current_volume = Some(trimmed.to_string());
            }
        }
        offset += line_len;
    }

    let mut chapters: Vec<ChapterSlice> = Vec::new();
    if !headings.is_empty() {
        // 检查首个标题前是否有较长的序言正文
        let preamble = normalized_text[..headings[0].start_byte].trim();
        let preamble_chars = preamble.chars().count();
        if preamble_chars >= MIN_REAL_CHAPTER_CHARS {
            chapters.push(ChapterSlice {
                index: 1,
                title: "序言 / 开篇".into(),
                volume: None,
                char_count: preamble_chars,
                text: preamble.to_string(),
            });
        }

        let mut raw_slices: Vec<(String, Option<String>, usize, String)> = Vec::with_capacity(headings.len());
        for (idx, h) in headings.iter().enumerate() {
            let end_byte = headings
                .get(idx + 1)
                .map(|next| next.start_byte)
                .unwrap_or(normalized_text.len());
            let body = if h.body_start_byte <= end_byte {
                normalized_text[h.body_start_byte..end_byte].trim()
            } else {
                ""
            };
            let body_chars = body.chars().count();
            raw_slices.push((h.title.clone(), h.volume.clone(), body_chars, body.to_string()));
        }

        // 过滤 `< 150` 字的卷首纯目录聚合页（仅在过滤后仍保留有效章节时过滤，防止极短短篇被清空）
        let substantive_count = raw_slices
            .iter()
            .filter(|(_, _, chars, _)| *chars >= MIN_REAL_CHAPTER_CHARS)
            .count();
        let apply_stub_filter = substantive_count > 0;
        for (title, volume, body_chars, body) in raw_slices {
            if apply_stub_filter && body_chars < MIN_REAL_CHAPTER_CHARS {
                continue;
            }
            let next_idx = chapters.len() + 1;
            chapters.push(ChapterSlice {
                index: next_idx,
                title,
                volume,
                char_count: body_chars,
                text: body,
            });
        }
    }

    // 无章节标题的短篇/散文：按自然段每 6,000 字虚拟分节
    if chapters.is_empty() {
        chapters = split_virtual_sections(&normalized_text, VIRTUAL_CHUNK_CHARS);
    }

    let title_guess = std::path::Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名小说")
        .to_string();

    Ok(ParsedNovel {
        title: title_guess,
        author: None,
        summary: None,
        source_format: "TXT".into(),
        source_encoding: encoding,
        total_chars,
        chapters,
    })
}

fn split_virtual_sections(text: &str, target_chars: usize) -> Vec<ChapterSlice> {
    let mut sections = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0usize;

    for para in text.split("\n\n") {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        let p_chars = p.chars().count();
        if current_chars > 0 && current_chars + p_chars > target_chars {
            let idx = sections.len() + 1;
            sections.push(ChapterSlice {
                index: idx,
                title: format!("第 {idx} 节"),
                volume: None,
                char_count: current_chars,
                text: std::mem::take(&mut current),
            });
            current_chars = 0;
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(p);
        current_chars += p_chars;
    }

    if !current.is_empty() {
        let idx = sections.len() + 1;
        sections.push(ChapterSlice {
            index: idx,
            title: format!("第 {idx} 节"),
            volume: None,
            char_count: current_chars,
            text: current,
        });
    }

    if sections.is_empty() {
        let trimmed = text.trim();
        sections.push(ChapterSlice {
            index: 1,
            title: "第 1 节".into(),
            volume: None,
            char_count: trimmed.chars().count(),
            text: trimmed.to_string(),
        });
    }
    sections
}
