//! TXT / EPUB 小说拆解一键建世界核心服务（`services/novel_import`）。
//!
//! 职责划分：
//! - `txt_parser`：UTF-8 / UTF-8 BOM / UTF-16LE / UTF-16BE / GBK / GB18030 零乱码解析与 20MB `<300ms` 卷章切分；
//! - `epub_parser`：防 Zip Bomb（单条目 32MB / 整包 200MB）与路径穿越护栏、`quick-xml` 流式纯文本提取；
//! - `budget`：四道防爆账单门控（默认前 20 章 / 50 万字红线 / 预算确认 / 115% 实时熔断）与 12,000 字重叠切片；
//! - `merger`：Union-Find 实体聚类、按切入章截断的秘密马甲防剧透物理分流与 6 表暂存模型；
//! - `extractor`：块级事务落库与断点续跑抽取器（已跑 `DONE` 块 0 重复计费）；
//! - `synthesizer`：复用 `mergedKnowledgeJson` 的三视角开局合成器 + 秘密马甲硬校验 + 统一核验建库闭环。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) mod budget;
pub(crate) mod epub_parser;
pub(crate) mod extractor;
pub(crate) mod merger;
pub(crate) mod synthesizer;
pub(crate) mod txt_parser;

#[cfg(test)]
#[path = "novel_import_tests.rs"]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChapterSlice {
    pub index: usize,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    pub char_count: usize,
    pub text: String,
}

/// 持久化在 `NovelImportJob.tocJson` 中的轻量目录项（不携带正文，仅保留标题与字数索引）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TocEntry {
    pub index: usize,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    pub char_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedNovel {
    pub title: String,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub source_format: String,
    pub source_encoding: String,
    pub total_chars: usize,
    pub chapters: Vec<ChapterSlice>,
}

impl ParsedNovel {
    pub(crate) fn toc(&self) -> Vec<TocEntry> {
        self.chapters
            .iter()
            .map(|c| TocEntry {
                index: c.index,
                title: c.title.clone(),
                volume: c.volume.clone(),
                char_count: c.char_count,
            })
            .collect()
    }
}

/// 仅保留文件名 basename（绝不持久化 `C:\Users\...` 或 `/Users/...` 本机绝对路径，防触发导出密钥/路径扫描）。
pub(crate) fn sanitize_file_basename(raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    let base = trimmed
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(trimmed)
        .trim();
    if base.is_empty() {
        "novel.txt".into()
    } else {
        base.to_string()
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 自动识别 TXT 或 EPUB 并执行本地 0 Token 解析。
pub(crate) fn parse_novel_bytes(file_name: &str, bytes: &[u8]) -> Result<ParsedNovel, String> {
    let base = sanitize_file_basename(file_name);
    let lower = base.to_ascii_lowercase();
    let looks_zip = bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04";
    if lower.ends_with(".epub") || looks_zip {
        epub_parser::parse_epub(&base, bytes)
    } else if lower.ends_with(".txt") || !looks_zip {
        txt_parser::parse_txt(&base, bytes)
    } else {
        Err("仅支持 .txt 或 .epub 格式的小说文件".into())
    }
}
