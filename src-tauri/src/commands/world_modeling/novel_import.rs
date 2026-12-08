//! TXT / EPUB 小说拆解一键建世界 Tauri 命令层（`commands/world_modeling/novel_import.rs`）。
//!
//! 特点：
//! - `novel_import_parse_bytes` 使用 Tauri 2 Raw Binary IPC（`tauri::ipc::Request`）零 Base64 拷贝接收 20–30MB TXT/EPUB；
//! - `novel_import_parse_path` 支持拖放/测试直接按本地路径读取，并严格仅持久化文件 basename；
//! - 严格区分 `novel_import_clear_cache`（清理本地拆解暂存缓存，不影响已建世界）与删除已建世界。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

use crate::app_state::AppState;
use crate::services::novel_import::budget::{
    build_chunks, default_selected_chapters, estimate_budget, pick_selected_slices,
    validate_confirmed_budget, BudgetEstimate,
};
use crate::services::novel_import::extractor::{run_extraction_job, ExtractionRunResult};
use crate::services::novel_import::merger::MergedNovelKnowledge;
use crate::services::novel_import::synthesizer::{
    synthesize_and_create_world, NovelEntryConfig, SynthesizeResult,
};
use crate::services::novel_import::{
    parse_novel_bytes, sanitize_file_basename, sha256_hex, ParsedNovel, TocEntry,
};
use crate::services::world_runtime::load_default_chat_model;

pub(crate) const NOVEL_IMPORT_PROGRESS_EVENT: &str = "novel-import-progress";
const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
const MAX_CACHED_PARSED_BOOKS: usize = 3;

fn parsed_book_cache() -> &'static Mutex<HashMap<i64, ParsedNovel>> {
    static CACHE: OnceLock<Mutex<HashMap<i64, ParsedNovel>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_parsed_book(job_id: i64, parsed: ParsedNovel) {
    if let Ok(mut guard) = parsed_book_cache().lock() {
        if guard.len() >= MAX_CACHED_PARSED_BOOKS && !guard.contains_key(&job_id) {
            if let Some(oldest_key) = guard.keys().min().copied() {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(job_id, parsed);
    }
}

fn get_cached_parsed_book(job_id: i64) -> Option<ParsedNovel> {
    parsed_book_cache()
        .lock()
        .ok()
        .and_then(|guard| guard.get(&job_id).cloned())
}

fn evict_cached_parsed_book(job_id: i64) {
    if let Ok(mut guard) = parsed_book_cache().lock() {
        guard.remove(&job_id);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NovelImportParseResponse {
    pub job_id: i64,
    pub resumed_existing_job: bool,
    pub source_file_name: String,
    pub source_format: String,
    pub source_encoding: String,
    pub source_sha256: String,
    pub title: String,
    pub author: Option<String>,
    pub total_chars: usize,
    pub toc: Vec<TocEntry>,
    pub default_selected_chapters: Vec<usize>,
    pub default_budget: BudgetEstimate,
    pub status: String,
    pub completed_chunks: usize,
    pub total_chunks: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NovelImportJobSummary {
    pub id: i64,
    pub source_file_name: String,
    pub source_format: String,
    pub source_encoding: String,
    pub source_sha256: String,
    pub total_chars: usize,
    pub status: String,
    pub max_token_budget: i64,
    pub used_input_tokens: i64,
    pub used_output_tokens: i64,
    pub completed_chunks: usize,
    pub total_chunks: usize,
    pub has_merged_knowledge: bool,
    pub created_worldbook_id: Option<i64>,
    pub last_error: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NovelImportJobDetail {
    pub summary: NovelImportJobSummary,
    pub toc: Vec<TocEntry>,
    pub selected_chapters: Vec<usize>,
    pub entry_config: Option<NovelEntryConfig>,
    pub merged_knowledge: Option<MergedNovelKnowledge>,
    pub has_parsed_source_in_memory: bool,
}

/// 解析字节流并登记/匹配断点续跑 `NovelImportJob`（纯本地 0 Token，支持单元测试直接调用）。
pub(crate) fn parse_and_register_job(
    conn: &Connection,
    raw_file_name: &str,
    bytes: &[u8],
) -> Result<NovelImportParseResponse, String> {
    if bytes.is_empty() {
        return Err("文件内容为空".into());
    }
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err("文件体积超过 64MB 安全上限，请拆分后导入".into());
    }
    let safe_name = sanitize_file_basename(raw_file_name);
    let sha256 = sha256_hex(bytes);
    let parsed = parse_novel_bytes(&safe_name, bytes)?;
    let toc = parsed.toc();
    let default_selected = default_selected_chapters(&parsed.chapters);
    let default_budget = estimate_budget(&parsed.chapters, &default_selected)?;
    let toc_json = serde_json::to_string(&toc).map_err(|e| format!("序列化目录失败：{e}"))?;

    // 基于 sourceSha256 查找未完成或已有归并缓存的断点任务，便于无缝续跑
    let existing: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, status FROM NovelImportJob WHERE sourceSha256=?1 ORDER BY updatedAt DESC LIMIT 1",
            [&sha256],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| format!("查询历史拆解任务失败：{e}"))?;

    let (job_id, status, resumed_existing_job) = if let Some((id, st)) = existing {
        (id, st, true)
    } else {
        conn.execute(
            "INSERT INTO NovelImportJob \
             (sourceFileName, sourceFormat, sourceEncoding, sourceSha256, totalChars, tocJson, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'PARSED')",
            params![
                safe_name,
                parsed.source_format,
                parsed.source_encoding,
                sha256,
                parsed.total_chars as i64,
                toc_json,
            ],
        )
        .map_err(|e| format!("创建小说拆解任务失败：{e}"))?;
        (conn.last_insert_rowid(), "PARSED".to_string(), false)
    };

    let (completed_chunks, total_chunks) = chunk_counts(conn, job_id)?;
    let title = parsed.title.clone();
    let author = parsed.author.clone();
    let source_format = parsed.source_format.clone();
    let source_encoding = parsed.source_encoding.clone();
    let total_chars = parsed.total_chars;

    cache_parsed_book(job_id, parsed);

    Ok(NovelImportParseResponse {
        job_id,
        resumed_existing_job,
        source_file_name: safe_name,
        source_format,
        source_encoding,
        source_sha256: sha256,
        title,
        author,
        total_chars,
        toc,
        default_selected_chapters: default_selected,
        default_budget,
        status,
        completed_chunks,
        total_chunks,
    })
}

fn chunk_counts(conn: &Connection, job_id: i64) -> Result<(usize, usize), String> {
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM NovelImportChunk WHERE jobId=?1", [job_id], |r| r.get(0))
        .map_err(|e| format!("统计分块总数失败：{e}"))?;
    let done: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM NovelImportChunk WHERE jobId=?1 AND status='DONE'",
            [job_id],
            |r| r.get(0),
        )
        .map_err(|e| format!("统计已完成分块失败：{e}"))?;
    Ok((done as usize, total as usize))
}

/// 原始二进制 IPC 入口（零 Base64 膨胀）：前端 `invoke("novel_import_parse_bytes", arrayBuffer, { headers: { "x-file-name": ... } })`。
#[tauri::command]
pub fn novel_import_parse_bytes(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<NovelImportParseResponse, String> {
    let raw_name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode_header)
        .unwrap_or_else(|| "novel.txt".into());
    let bytes: &[u8] = match request.body() {
        tauri::ipc::InvokeBody::Raw(raw) => raw.as_slice(),
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("请以原始二进制流（ArrayBuffer）上传小说文件".into());
        }
    };
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    parse_and_register_job(&conn, &raw_name, bytes)
}

fn percent_decode_header(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

#[tauri::command]
pub fn novel_import_parse_path(
    state: State<'_, AppState>,
    file_path: String,
) -> Result<NovelImportParseResponse, String> {
    let path = Path::new(file_path.trim());
    let meta = std::fs::metadata(path).map_err(|e| format!("无法读取小说文件：{e}"))?;
    if meta.len() as usize > MAX_UPLOAD_BYTES {
        return Err("文件体积超过 64MB 安全上限，请拆分后导入".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("读取小说文件失败：{e}"))?;
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    parse_and_register_job(&conn, &file_path, &bytes)
}

#[tauri::command]
pub fn novel_import_list_jobs(state: State<'_, AppState>) -> Result<Vec<NovelImportJobSummary>, String> {
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    list_jobs_with_conn(&conn)
}

pub(crate) fn list_jobs_with_conn(conn: &Connection) -> Result<Vec<NovelImportJobSummary>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, sourceFileName, sourceFormat, sourceEncoding, sourceSha256, totalChars, \
             status, maxTokenBudget, usedInputTokens, usedOutputTokens, \
             mergedKnowledgeJson IS NOT NULL AND mergedKnowledgeJson != '', \
             createdWorldbookId, lastError, updatedAt \
             FROM NovelImportJob ORDER BY updatedAt DESC LIMIT 20",
        )
        .map_err(|e| format!("查询拆解任务列表失败：{e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)? as usize,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, bool>(10)?,
                r.get::<_, Option<i64>>(11)?,
                r.get::<_, Option<String>>(12)?,
                r.get::<_, String>(13)?,
            ))
        })
        .map_err(|e| format!("读取拆解任务列表失败：{e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("解析拆解任务列表失败：{e}"))?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let (done, total) = chunk_counts(conn, row.0)?;
        out.push(NovelImportJobSummary {
            id: row.0,
            source_file_name: row.1,
            source_format: row.2,
            source_encoding: row.3,
            source_sha256: row.4,
            total_chars: row.5,
            status: row.6,
            max_token_budget: row.7,
            used_input_tokens: row.8,
            used_output_tokens: row.9,
            completed_chunks: done,
            total_chunks: total,
            has_merged_knowledge: row.10,
            created_worldbook_id: row.11,
            last_error: row.12,
            updated_at: row.13,
        });
    }
    Ok(out)
}

#[tauri::command]
pub fn novel_import_get_job(state: State<'_, AppState>, job_id: i64) -> Result<NovelImportJobDetail, String> {
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    get_job_detail_with_conn(&conn, job_id)
}

pub(crate) fn get_job_detail_with_conn(conn: &Connection, job_id: i64) -> Result<NovelImportJobDetail, String> {
    let (
        id,
        source_file_name,
        source_format,
        source_encoding,
        source_sha256,
        total_chars,
        toc_json,
        selected_range_json,
        entry_config_json,
        status,
        max_token_budget,
        used_input_tokens,
        used_output_tokens,
        merged_knowledge_json,
        created_worldbook_id,
        last_error,
        updated_at,
    ): (
        i64,
        String,
        String,
        String,
        String,
        i64,
        String,
        Option<String>,
        Option<String>,
        String,
        i64,
        i64,
        i64,
        Option<String>,
        Option<i64>,
        Option<String>,
        String,
    ) = conn
        .query_row(
            "SELECT id, sourceFileName, sourceFormat, sourceEncoding, sourceSha256, totalChars, \
             tocJson, selectedRangeJson, entryConfigJson, status, maxTokenBudget, usedInputTokens, \
             usedOutputTokens, mergedKnowledgeJson, createdWorldbookId, lastError, updatedAt \
             FROM NovelImportJob WHERE id=?1",
            [job_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                    r.get(14)?,
                    r.get(15)?,
                    r.get(16)?,
                ))
            },
        )
        .map_err(|e| format!("读取拆解任务详情失败：{e}"))?;

    let (done, total) = chunk_counts(conn, id)?;
    let toc: Vec<TocEntry> = serde_json::from_str(&toc_json).unwrap_or_default();
    let selected_chapters: Vec<usize> = selected_range_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let entry_config: Option<NovelEntryConfig> = entry_config_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let merged_knowledge: Option<MergedNovelKnowledge> = merged_knowledge_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());

    Ok(NovelImportJobDetail {
        summary: NovelImportJobSummary {
            id,
            source_file_name,
            source_format,
            source_encoding,
            source_sha256,
            total_chars: total_chars as usize,
            status,
            max_token_budget,
            used_input_tokens,
            used_output_tokens,
            completed_chunks: done,
            total_chunks: total,
            has_merged_knowledge: merged_knowledge.is_some(),
            created_worldbook_id,
            last_error,
            updated_at,
        },
        toc,
        selected_chapters,
        entry_config,
        merged_knowledge,
        has_parsed_source_in_memory: get_cached_parsed_book(id).is_some(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateBudgetInput {
    pub job_id: i64,
    pub selected_chapters: Vec<usize>,
}

#[tauri::command]
pub fn novel_import_estimate_budget(
    state: State<'_, AppState>,
    input: EstimateBudgetInput,
) -> Result<BudgetEstimate, String> {
    if let Some(parsed) = get_cached_parsed_book(input.job_id) {
        return estimate_budget(&parsed.chapters, &input.selected_chapters);
    }
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    let toc_json: String = conn
        .query_row("SELECT tocJson FROM NovelImportJob WHERE id=?1", [input.job_id], |r| r.get(0))
        .map_err(|e| format!("读取任务目录失败：{e}"))?;
    let toc: Vec<TocEntry> = serde_json::from_str(&toc_json).unwrap_or_default();
    let pseudo_slices = toc
        .into_iter()
        .map(|t| crate::services::novel_import::ChapterSlice {
            index: t.index,
            title: t.title,
            volume: t.volume,
            char_count: t.char_count,
            text: "测".repeat(t.char_count.min(1)),
        })
        .collect::<Vec<_>>();
    // 按目录字数直接估算
    let picked = pick_selected_slices(&pseudo_slices, &input.selected_chapters)?;
    let selected_chars: usize = picked.iter().map(|c| c.char_count).sum();
    let chunk_count = ((selected_chars + 11_999) / 12_000).max(1);
    let est_in = ((selected_chars as f64) * 1.45).ceil() as i64 + (chunk_count as i64) * 1_200 + 24_000;
    let est_out = (chunk_count as i64) * 1_800 + 12_000;
    let est_total = est_in + est_out;
    let blocked = selected_chars > crate::services::novel_import::budget::HARD_MAX_CHARS;
    let (risk_tier, risk_message) = if blocked {
        (
            crate::services::novel_import::budget::RangeRiskTier::RedBlocked,
            format!("已选 {selected_chars} 字，超出单次建世界 50 万字硬上限，请缩小选章范围。"),
        )
    } else if selected_chars > crate::services::novel_import::budget::YELLOW_MAX_CHARS {
        (
            crate::services::novel_import::budget::RangeRiskTier::Orange,
            format!("已选 {selected_chars} 字，预计消耗较高，请确认预算上限。"),
        )
    } else if selected_chars > crate::services::novel_import::budget::GREEN_MAX_CHARS {
        (
            crate::services::novel_import::budget::RangeRiskTier::Yellow,
            format!("已选 {selected_chars} 字。"),
        )
    } else {
        (
            crate::services::novel_import::budget::RangeRiskTier::Green,
            format!("已选 {selected_chars} 字（推荐范围）。"),
        )
    };
    Ok(BudgetEstimate {
        selected_chapter_count: picked.len(),
        selected_chars,
        chunk_count,
        estimated_llm_calls: chunk_count + 3,
        est_input_tokens: est_in,
        est_output_tokens: est_out,
        est_total_tokens: est_total,
        recommended_budget_tokens: est_total,
        estimated_seconds: (chunk_count as i64) * 8 + 25,
        risk_tier,
        risk_message,
        blocked,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartExtractionInput {
    pub job_id: i64,
    #[serde(default)]
    pub selected_chapters: Vec<usize>,
    #[serde(default)]
    pub entry_chapter_index: Option<usize>,
    /// 门控二强制参数：未提供或 <= 0 时 100% 拒止
    pub confirmed_budget_tokens: Option<i64>,
}

/// 准备或恢复分块缓存（门控一 + 门控二校验；已有相同范围分块时保留已完成的 `DONE` 块 0 重跑）。
pub(crate) fn prepare_chunks_for_extraction(
    conn: &mut Connection,
    input: &StartExtractionInput,
) -> Result<usize, String> {
    let (existing_range_json, existing_budget): (Option<String>, i64) = conn
        .query_row(
            "SELECT selectedRangeJson, maxTokenBudget FROM NovelImportJob WHERE id=?1",
            [input.job_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| format!("读取小说拆解任务失败：{e}"))?;
    let (_, existing_chunks) = chunk_counts(conn, input.job_id)?;

    // 若是在断点续跑且客户端未改动章节范围（已有分块缓存），校验预算并直接保留 DONE 块！
    let incoming_sorted = {
        let mut v = input.selected_chapters.clone();
        v.sort_unstable();
        v.dedup();
        v
    };
    let existing_selected: Vec<usize> = existing_range_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let is_resuming_same_range = existing_chunks > 0
        && (incoming_sorted.is_empty() || incoming_sorted == existing_selected);

    if is_resuming_same_range {
        let effective_budget = input.confirmed_budget_tokens.unwrap_or(existing_budget);
        if effective_budget <= 0 {
            return Err("必须先由玩家确认 Token 预算上限（confirmedBudgetTokens > 0）才允许发起拆解".into());
        }
        if effective_budget > existing_budget {
            conn.execute(
                "UPDATE NovelImportJob SET maxTokenBudget=?2, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                params![input.job_id, effective_budget],
            )
            .map_err(|e| format!("更新任务预算失败：{e}"))?;
        }
        let entry_idx = input
            .entry_chapter_index
            .or_else(|| existing_selected.last().copied())
            .unwrap_or(1);
        return Ok(entry_idx);
    }

    // 全新切分（或重新调整选章范围）：必须持有已解析文本，过门控一 & 门控二，重建分块表
    let parsed = get_cached_parsed_book(input.job_id)
        .ok_or("内存中已无该小说正文缓存（可能重启过应用），请重新选择该 TXT/EPUB 文件后再切分范围")?;
    let estimate = estimate_budget(&parsed.chapters, &incoming_sorted)?;
    let budget = validate_confirmed_budget(&estimate, input.confirmed_budget_tokens)?;
    let selected_slices = pick_selected_slices(&parsed.chapters, &incoming_sorted)?;
    let built = build_chunks(&selected_slices);
    if built.is_empty() {
        return Err("所选章节正文为空，无法切分".into());
    }

    let range_json = serde_json::to_string(&incoming_sorted).unwrap_or_else(|_| "[]".into());
    let tx = conn.transaction().map_err(|e| format!("开启分块写入事务失败：{e}"))?;
    tx.execute("DELETE FROM NovelImportChunk WHERE jobId=?1", [input.job_id])
        .map_err(|e| format!("清理旧分块失败：{e}"))?;
    for chunk in &built {
        tx.execute(
            "INSERT INTO NovelImportChunk(jobId, chunkIndex, chapterRangeLabel, charCount, chunkText, status) \
             VALUES(?1, ?2, ?3, ?4, ?5, 'PENDING')",
            params![
                input.job_id,
                chunk.chunk_index as i64,
                chunk.chapter_range_label,
                chunk.char_count as i64,
                chunk.text,
            ],
        )
        .map_err(|e| format!("写入小说分块失败：{e}"))?;
    }
    tx.execute(
        "UPDATE NovelImportJob SET selectedRangeJson=?2, maxTokenBudget=?3, usedInputTokens=0, usedOutputTokens=0, \
         mergedKnowledgeJson=NULL, draftJson=NULL, status='PARSED', lastError=NULL, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
        params![input.job_id, range_json, budget],
    )
    .map_err(|e| format!("更新任务预算与范围失败：{e}"))?;
    tx.commit().map_err(|e| format!("提交分块写入事务失败：{e}"))?;

    let entry_idx = input
        .entry_chapter_index
        .or_else(|| incoming_sorted.last().copied())
        .unwrap_or(1);
    Ok(entry_idx)
}

#[tauri::command]
pub async fn novel_import_start_extraction(
    app: AppHandle,
    state: State<'_, AppState>,
    input: StartExtractionInput,
) -> Result<ExtractionRunResult, String> {
    let paths = state.current_paths()?;
    let (entry_idx, model) = {
        let mut conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let entry_idx = prepare_chunks_for_extraction(&mut conn, &input)?;
        let model = load_default_chat_model(&conn)
            .ok()
            .flatten()
            .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?;
        (entry_idx, model)
    };

    run_extraction_job(
        &paths.database_path,
        input.job_id,
        entry_idx,
        &model,
        &paths.encryption_key_path,
        &mut |ev| {
            let _ = app.emit(NOVEL_IMPORT_PROGRESS_EVENT, &ev);
        },
    )
    .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaiseBudgetInput {
    pub job_id: i64,
    pub new_max_token_budget: i64,
}

#[tauri::command]
pub fn novel_import_raise_budget(
    state: State<'_, AppState>,
    input: RaiseBudgetInput,
) -> Result<NovelImportJobSummary, String> {
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    raise_budget_with_conn(&conn, input.job_id, input.new_max_token_budget)
}

pub(crate) fn raise_budget_with_conn(
    conn: &Connection,
    job_id: i64,
    new_max_token_budget: i64,
) -> Result<NovelImportJobSummary, String> {
    let (used_in, used_out): (i64, i64) = conn
        .query_row(
            "SELECT usedInputTokens, usedOutputTokens FROM NovelImportJob WHERE id=?1",
            [job_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| format!("读取任务消耗失败：{e}"))?;
    let total_used = used_in + used_out;
    if new_max_token_budget <= total_used {
        return Err(format!(
            "新预算上限（{new_max_token_budget}）必须大于已消耗 Token 总量（{total_used}）"
        ));
    }
    conn.execute(
        "UPDATE NovelImportJob SET maxTokenBudget=?2, lastError=NULL, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
        params![job_id, new_max_token_budget],
    )
    .map_err(|e| format!("上调预算失败：{e}"))?;
    Ok(get_job_detail_with_conn(conn, job_id)?.summary)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStagedKnowledgeInput {
    pub job_id: i64,
    pub knowledge: MergedNovelKnowledge,
}

#[tauri::command]
pub fn novel_import_update_staged_knowledge(
    state: State<'_, AppState>,
    input: UpdateStagedKnowledgeInput,
) -> Result<MergedNovelKnowledge, String> {
    let paths = state.current_paths()?;
    let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    let serialized =
        serde_json::to_string(&input.knowledge).map_err(|e| format!("序列化暂存设定失败：{e}"))?;
    let updated = conn
        .execute(
            "UPDATE NovelImportJob SET mergedKnowledgeJson=?2, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![input.job_id, serialized],
        )
        .map_err(|e| format!("保存暂存设定修改失败：{e}"))?;
    if updated == 0 {
        return Err("找不到对应的小说拆解任务".into());
    }
    Ok(input.knowledge)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SynthesizeWorldInput {
    pub job_id: i64,
    pub entry_config: NovelEntryConfig,
}

#[tauri::command]
pub async fn novel_import_synthesize_world(
    app: AppHandle,
    state: State<'_, AppState>,
    input: SynthesizeWorldInput,
) -> Result<SynthesizeResult, String> {
    let paths = state.current_paths()?;
    let model = {
        let conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        load_default_chat_model(&conn)
            .ok()
            .flatten()
            .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?
    };
    let job_id = input.job_id;
    synthesize_and_create_world(
        &paths.database_path,
        job_id,
        &input.entry_config,
        &model,
        &paths.encryption_key_path,
        &mut |phase| {
            let label = match phase {
                "synthesizing" => "正在按所选视角合成标准世界模型…",
                "local_fix" => "正在自动修正结构与可达性细节…",
                "reviewing" | "world_review" => "正在执行统一作者核验与马甲防剧透终审…",
                "world_repair" => "正在微调核验指出的措辞片段…",
                "creating" => "正在原子创建可玩世界并应用初始锁定…",
                _ => "正在推进世界合成…",
            };
            let _ = app.emit(
                NOVEL_IMPORT_PROGRESS_EVENT,
                json!({
                    "jobId": job_id,
                    "status": phase.to_ascii_uppercase(),
                    "message": label,
                }),
            );
        },
    )
    .await
}

/// 清理本地小说拆解暂存缓存（删 `NovelImportJob`/`NovelImportChunk`，绝不触碰任何已建世界）。
#[tauri::command]
pub fn novel_import_clear_cache(
    state: State<'_, AppState>,
    job_id: Option<i64>,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let mut conn = Connection::open(&paths.database_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    let deleted = clear_cache_with_conn(&mut conn, job_id)?;
    if let Some(id) = job_id {
        evict_cached_parsed_book(id);
    } else if let Ok(mut guard) = parsed_book_cache().lock() {
        guard.clear();
    }
    Ok(json!({ "deletedJobs": deleted }))
}

pub(crate) fn clear_cache_with_conn(conn: &mut Connection, job_id: Option<i64>) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| format!("开启清理缓存事务失败：{e}"))?;
    let deleted = if let Some(id) = job_id {
        tx.execute("DELETE FROM NovelImportChunk WHERE jobId=?1", [id])
            .map_err(|e| format!("清理分块缓存失败：{e}"))?;
        tx.execute("DELETE FROM NovelImportJob WHERE id=?1", [id])
            .map_err(|e| format!("清理拆解任务缓存失败：{e}"))?
    } else {
        tx.execute("DELETE FROM NovelImportChunk", [])
            .map_err(|e| format!("清理全部分块缓存失败：{e}"))?;
        tx.execute("DELETE FROM NovelImportJob", [])
            .map_err(|e| format!("清理全部拆解任务缓存失败：{e}"))?
    };
    tx.commit().map_err(|e| format!("提交清理缓存事务失败：{e}"))?;
    Ok(deleted)
}
