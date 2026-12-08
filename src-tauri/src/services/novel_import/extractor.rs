//! 分块断点续跑抽取器（`extractor.rs`）。
//!
//! 设计铁律：
//! 1. **零跨 `.await` 持锁**：每跑完 1 个文本块独立短开 SQLite 连接落库 `COMMIT`（绝不在 `.await` 期间持 `Connection`）；
//! 2. **已跑分块 0 重复计费**：恢复续跑时只查询 `status != 'DONE'` 的分块，跳过所有 `status = 'DONE'`；
//! 3. **115% 实时预算熔断**：每块执行前与提交后双重核对 `usedInputTokens + usedOutputTokens > ceil(maxTokenBudget * 1.15)`
//!    （若模型未返回 usage，按字符数确定性保守估算，防绕过熔断），超限立即置为 `PAUSED_BUDGET` 并安全挂起；
//! 4. **同任务防重入并发锁**：原位 CAS `status = 'EXTRACTING'` 防双击启动两条并发抽取循环。

use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::llm::{
    call_openai_compatible_model_observed, extract_json_payload, worldbuilding_json_params,
    ResolvedModelConfig,
};
use crate::services::support::{apply_gemini_low_thinking_default, gemini_output_budget};

use super::budget::exceeds_budget_breaker;
use super::merger::{merge_chunk_extractions, ChunkExtraction, MergedNovelKnowledge};

const EXTRACT_SKILL_KEY: &str = "novel_import.extract_chunk";

const CHUNK_EXTRACT_SYSTEM_PROMPT: &str = r#"你是互动叙事世界观拆解专家。请从这段小说节选中提取结构化世界设定，只输出严格 JSON，不要写任何解释。
JSON 结构：
{
  "summary": "2-4 句概括本段发生的公开剧情（不超过 180 字）",
  "characters": [
    {
      "name": "人物公开称呼（最常用名）",
      "role": "身份/职业简述",
      "description": "外貌与公开印象（绝不写未揭晓的秘密马甲）",
      "publicAliases": ["日常称呼或头衔，如小克、老陈"],
      "secretIdentities": [
        {
          "alias": "隐藏马甲/真实秘密身份（如愚者、厉飞雨假名、幕后黑手）",
          "revealChapterIndex": 12,
          "evidenceQuote": "原文简短依据",
          "isCovertDisguise": true
        }
      ],
      "agenda": "该人物的暗中打算或核心目标",
      "firstLocation": "首次或主要出现地点名",
      "isProtagonistCandidate": false
    }
  ],
  "locations": [
    {"name": "地点名", "description": "一句话场景氛围", "connectedTo": ["相连地点名"]}
  ],
  "items": [
    {"name": "关键物品/法宝/线索名", "description": "用途与外观", "holderOrLocation": "持有者或地点名", "category": "物品类别"}
  ],
  "plotEvents": [
    {"title": "事件标题", "chapterIndex": 1, "summary": "发生了什么", "isCrisisOrSecret": false, "involvedActors": ["人物名"]}
  ],
  "powerSystem": {
    "genreHint": "如 修仙/诡秘悬疑/武侠/推理/校园日常",
    "tiers": ["境界或序列名"],
    "abilities": ["功法/法术/非凡能力名"],
    "currencies": ["货币单位名"],
    "vitals": ["核心生命/精神/灵力/理智条名"]
  }
}
硬要求：
- 严格区分 publicAliases（日常公开称呼）与 secretIdentities（隐秘马甲/伪装/后期才揭晓的身份）；
- 每块人物不超过 10 人、地点不超过 8 处、物品不超过 8 件、事件不超过 6 件，聚焦主要角色与核心舞台。"#;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExtractionProgressEvent {
    pub job_id: i64,
    pub status: String,
    pub completed_chunks: usize,
    pub total_chunks: usize,
    pub current_chunk_label: Option<String>,
    pub used_input_tokens: i64,
    pub used_output_tokens: i64,
    pub max_token_budget: i64,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExtractionRunResult {
    pub job_id: i64,
    pub status: String,
    pub completed_chunks: usize,
    pub total_chunks: usize,
    pub llm_calls_made: usize,
    pub used_input_tokens: i64,
    pub used_output_tokens: i64,
    pub max_token_budget: i64,
    pub paused_for_budget: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_knowledge: Option<MergedNovelKnowledge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

struct PendingChunkRow {
    id: i64,
    chunk_index: usize,
    chapter_range_label: String,
    char_count: usize,
    chunk_text: String,
}

/// 执行或断点续跑一个 `NovelImportJob` 的分块抽取与归并；单块提交，超 115% 预算自动挂起为 `PAUSED_BUDGET`。
pub(crate) async fn run_extraction_job(
    db_path: &Path,
    job_id: i64,
    entry_chapter_index: usize,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    on_progress: &mut (dyn FnMut(ExtractionProgressEvent) + Send),
) -> Result<ExtractionRunResult, String> {
    // 1. 原子抢占任务状态为 EXTRACTING，防同任务重入并发
    let (book_title, max_budget, mut used_in, mut used_out, total_chunks, pending_chunks) = {
        let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let updated = conn
            .execute(
                "UPDATE NovelImportJob SET status='EXTRACTING', lastError=NULL, updatedAt=CURRENT_TIMESTAMP \
                 WHERE id=?1 AND status IN ('PARSED', 'PAUSED_BUDGET', 'FAILED', 'READY_PREVIEW')",
                [job_id],
            )
            .map_err(|e| format!("更新任务状态失败：{e}"))?;
        if updated == 0 {
            return Err("该拆解任务当前正在执行中或不存在，请勿重复启动".into());
        }
        let (title, max_b, u_in, u_out): (String, i64, i64, i64) = conn
            .query_row(
                "SELECT sourceFileName, maxTokenBudget, usedInputTokens, usedOutputTokens FROM NovelImportJob WHERE id=?1",
                [job_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(|e| format!("读取小说拆解任务失败：{e}"))?;
        if max_b <= 0 {
            let _ = conn.execute(
                "UPDATE NovelImportJob SET status='PARSED', lastError='缺少预算确认', updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                [job_id],
            );
            return Err("该任务尚未确认 Token 预算上限，请先确认预算后再开始拆解".into());
        }
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM NovelImportChunk WHERE jobId=?1", [job_id], |r| r.get(0))
            .map_err(|e| format!("统计分块总数失败：{e}"))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, chunkIndex, chapterRangeLabel, charCount, chunkText \
                 FROM NovelImportChunk WHERE jobId=?1 AND status != 'DONE' ORDER BY chunkIndex ASC",
            )
            .map_err(|e| format!("查询待抽取分块失败：{e}"))?;
        let pending = stmt
            .query_map([job_id], |r| {
                Ok(PendingChunkRow {
                    id: r.get(0)?,
                    chunk_index: r.get::<_, i64>(1)? as usize,
                    chapter_range_label: r.get(2)?,
                    char_count: r.get::<_, i64>(3)? as usize,
                    chunk_text: r.get(4)?,
                })
            })
            .map_err(|e| format!("遍历待抽取分块失败：{e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("解析待抽取分块失败：{e}"))?;
        (title, max_b, u_in, u_out, total as usize, pending)
    };

    let mut completed_chunks = total_chunks.saturating_sub(pending_chunks.len());
    let mut llm_calls_made = 0usize;

    // 2. 逐块调用模型并事务落库（零跨 .await 持锁）
    for chunk in pending_chunks {
        if exceeds_budget_breaker(used_in, used_out, max_budget) {
            mark_job_paused_budget(db_path, job_id, used_in, used_out, max_budget)?;
            on_progress(ExtractionProgressEvent {
                job_id,
                status: "PAUSED_BUDGET".into(),
                completed_chunks,
                total_chunks,
                current_chunk_label: Some(chunk.chapter_range_label.clone()),
                used_input_tokens: used_in,
                used_output_tokens: used_out,
                max_token_budget: max_budget,
                message: format!("实耗 Token 超出预算 115% 熔断线，已安全暂停于第 {} 块前", chunk.chunk_index + 1),
            });
            return Ok(ExtractionRunResult {
                job_id,
                status: "PAUSED_BUDGET".into(),
                completed_chunks,
                total_chunks,
                llm_calls_made,
                used_input_tokens: used_in,
                used_output_tokens: used_out,
                max_token_budget: max_budget,
                paused_for_budget: true,
                merged_knowledge: None,
                last_error: Some("已触发 115% Token 预算熔断并安全挂起，可上调预算后从断点继续。".into()),
            });
        }

        on_progress(ExtractionProgressEvent {
            job_id,
            status: "EXTRACTING".into(),
            completed_chunks,
            total_chunks,
            current_chunk_label: Some(chunk.chapter_range_label.clone()),
            used_input_tokens: used_in,
            used_output_tokens: used_out,
            max_token_budget: max_budget,
            message: format!(
                "正在拆解第 {}/{} 块（{}）…",
                chunk.chunk_index + 1,
                total_chunks,
                chunk.chapter_range_label
            ),
        });

        let user_prompt = format!(
            "书名：《{book_title}》\n当前分块：第 {}/{} 块（{}）\n\n正文：\n{}",
            chunk.chunk_index + 1,
            total_chunks,
            chunk.chapter_range_label,
            chunk.chunk_text
        );
        let messages = vec![
            json!({"role": "system", "content": CHUNK_EXTRACT_SYSTEM_PROMPT}),
            json!({"role": "user", "content": user_prompt}),
        ];
        let prompt_str = serde_json::to_string(&messages).unwrap_or_default();
        let max_tokens = gemini_output_budget(model, 2_400, 8_192);
        let params = worldbuilding_json_params(model, Some(json!({"max_tokens": max_tokens})))
            .map(|p| apply_gemini_low_thinking_default(model, p))?;

        let started = Instant::now();
        let call_res = call_openai_compatible_model_observed(model, messages, params, encryption_key_path).await;
        let latency_ms = started.elapsed().as_millis() as i64;
        llm_calls_made += 1;

        match call_res {
            Err(err) => {
                let err_msg = format!("第 {} 块拆解失败：{}", chunk.chunk_index + 1, err.message);
                let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
                let _ = log_novel_llm_call(
                    &conn,
                    EXTRACT_SKILL_KEY,
                    model,
                    &prompt_str,
                    err.response.as_ref().map(|r| r.content.as_str()),
                    err.response.as_ref().and_then(|r| r.prompt_tokens),
                    err.response.as_ref().and_then(|r| r.completion_tokens),
                    latency_ms,
                    Some(("PROVIDER_CALL_FAILED", &err_msg)),
                );
                let _ = conn.execute(
                    "UPDATE NovelImportChunk SET status='FAILED', updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                    [chunk.id],
                );
                let _ = conn.execute(
                    "UPDATE NovelImportJob SET status='FAILED', lastError=?2, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                    params![job_id, err_msg],
                );
                return Ok(ExtractionRunResult {
                    job_id,
                    status: "FAILED".into(),
                    completed_chunks,
                    total_chunks,
                    llm_calls_made,
                    used_input_tokens: used_in,
                    used_output_tokens: used_out,
                    max_token_budget: max_budget,
                    paused_for_budget: false,
                    merged_knowledge: None,
                    last_error: Some(err_msg),
                });
            }
            Ok(result) => {
                // 若供应商未回传 usage，按字符数做保守估算，防止绕过 115% 熔断器
                let fallback_in = ((chunk.char_count as f64) * 1.45).ceil() as i64 + 800;
                let fallback_out = ((result.content.chars().count() as f64) * 1.2).ceil() as i64;
                let in_tok = result.prompt_tokens.unwrap_or(fallback_in).max(0);
                let out_tok = result.completion_tokens.unwrap_or(fallback_out).max(0);

                let extracted = parse_chunk_extraction(&result.content);
                let extracted_json = serde_json::to_string(&extracted).unwrap_or_else(|_| "{}".into());

                used_in = used_in.saturating_add(in_tok);
                used_out = used_out.saturating_add(out_tok);
                completed_chunks += 1;

                // 单块原子事务提交（断点落库）
                let mut conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
                let tx = conn.transaction().map_err(|e| format!("开启分块提交事务失败：{e}"))?;
                let call_id = log_novel_llm_call(
                    &tx,
                    EXTRACT_SKILL_KEY,
                    model,
                    &prompt_str,
                    Some(&result.content),
                    Some(in_tok),
                    Some(out_tok),
                    latency_ms,
                    None,
                )?;
                tx.execute(
                    "UPDATE NovelImportChunk SET status='DONE', extractedJson=?2, inputTokens=?3, outputTokens=?4, llmCallId=?5, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                    params![chunk.id, extracted_json, in_tok, out_tok, call_id],
                )
                .map_err(|e| format!("保存分块抽取结果失败：{e}"))?;
                tx.execute(
                    "UPDATE NovelImportJob SET usedInputTokens=?2, usedOutputTokens=?3, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
                    params![job_id, used_in, used_out],
                )
                .map_err(|e| format!("累计任务 Token 消耗失败：{e}"))?;
                tx.commit().map_err(|e| format!("提交分块抽取事务失败：{e}"))?;
            }
        }
    }

    // 3. 全部分块完成 -> 执行实体聚类与秘密马甲防剧透物理分流，落库 mergedKnowledgeJson
    on_progress(ExtractionProgressEvent {
        job_id,
        status: "MERGING".into(),
        completed_chunks,
        total_chunks,
        current_chunk_label: None,
        used_input_tokens: used_in,
        used_output_tokens: used_out,
        max_token_budget: max_budget,
        message: "全部分块已完成，正在执行多别名归并与秘密马甲防剧透隔离…".into(),
    });

    let merged = {
        let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
        let mut stmt = conn
            .prepare("SELECT extractedJson FROM NovelImportChunk WHERE jobId=?1 AND status='DONE' ORDER BY chunkIndex ASC")
            .map_err(|e| format!("读取已完成分块失败：{e}"))?;
        let extractions = stmt
            .query_map([job_id], |r| r.get::<_, Option<String>>(0))
            .map_err(|e| format!("遍历分块结果失败：{e}"))?
            .filter_map(Result::ok)
            .flatten()
            .filter_map(|raw| serde_json::from_str::<ChunkExtraction>(&raw).ok())
            .collect::<Vec<_>>();
        let title_stem = Path::new(&book_title)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&book_title);
        let merged = merge_chunk_extractions(title_stem, entry_chapter_index, &extractions);
        let merged_json = serde_json::to_string(&merged).map_err(|e| format!("序列化归并设定失败：{e}"))?;
        conn.execute(
            "UPDATE NovelImportJob SET status='READY_PREVIEW', mergedKnowledgeJson=?2, lastError=NULL, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
            params![job_id, merged_json],
        )
        .map_err(|e| format!("保存归并设定失败：{e}"))?;
        merged
    };

    on_progress(ExtractionProgressEvent {
        job_id,
        status: "READY_PREVIEW".into(),
        completed_chunks,
        total_chunks,
        current_chunk_label: None,
        used_input_tokens: used_in,
        used_output_tokens: used_out,
        max_token_budget: max_budget,
        message: "拆解与归并完成！请在 6 张暂存表中预览、微调并选择开局角色视角。".into(),
    });

    Ok(ExtractionRunResult {
        job_id,
        status: "READY_PREVIEW".into(),
        completed_chunks,
        total_chunks,
        llm_calls_made,
        used_input_tokens: used_in,
        used_output_tokens: used_out,
        max_token_budget: max_budget,
        paused_for_budget: false,
        merged_knowledge: Some(merged),
        last_error: None,
    })
}

fn mark_job_paused_budget(
    db_path: &Path,
    job_id: i64,
    used_in: i64,
    used_out: i64,
    max_budget: i64,
) -> Result<(), String> {
    let conn = Connection::open(db_path).map_err(|e| format!("打开数据库失败：{e}"))?;
    conn.execute(
        "UPDATE NovelImportJob SET status='PAUSED_BUDGET', usedInputTokens=?2, usedOutputTokens=?3, \
         lastError=?4, updatedAt=CURRENT_TIMESTAMP WHERE id=?1",
        params![
            job_id,
            used_in,
            used_out,
            format!("实耗 {} tokens 超出确认预算 {} tokens 的 115% 熔断线", used_in + used_out, max_budget)
        ],
    )
    .map_err(|e| format!("挂起超预算任务失败：{e}"))?;
    Ok(())
}

fn parse_chunk_extraction(raw: &str) -> ChunkExtraction {
    extract_json_payload(raw)
        .ok()
        .and_then(|val| serde_json::from_value::<ChunkExtraction>(val).ok())
        .unwrap_or_else(| | ChunkExtraction {
            summary: raw.trim().chars().take(180).collect(),
            ..Default::default()
        })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn log_novel_llm_call(
    conn: &Connection,
    skill_key: &str,
    model: &ResolvedModelConfig,
    prompt: &str,
    response: Option<&str>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    latency_ms: i64,
    error: Option<(&str, &str)>,
) -> Result<i64, String> {
    conn.execute(
        "INSERT INTO LlmCallLog(worldbookId,branchId,skillKey,skillVersion,worldSkillModuleKey,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage) \
         VALUES(NULL,NULL,?1,1,'NOVEL_IMPORT',?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            skill_key,
            model.name,
            model.provider,
            prompt,
            response,
            input_tokens,
            output_tokens,
            latency_ms,
            error.map(|e| e.0),
            error.map(|e| e.1),
        ],
    )
    .map_err(|e| format!("写入 LlmCallLog 失败：{e}"))?;
    Ok(conn.last_insert_rowid())
}
