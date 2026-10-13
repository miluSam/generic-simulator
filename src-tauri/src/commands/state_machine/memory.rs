use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

#[path = "memory_compression.rs"]
mod compression;
#[path = "memory_keys.rs"]
pub(crate) mod keys;

use compression::CompressionSource;
#[cfg(test)]
#[path = "memory_audit_tests.rs"]
mod audit_tests;

use crate::{
    app_state::{AppPaths, AppState},
    models::{
        AsyncTaskSummaryDto, CreatePermanentMemoryInput, MemoryCompressionInput,
        MemoryEntrySummaryDto, PromoteToPermanentMemoryInput,
    },
    services::{
        narrative_call_audit::{NarrativeCallAudit, TurnAuditStage},
        world_runtime::{
            execute_prepared_world_runtime_skill_audited, load_default_chat_model,
            prepare_world_runtime_skill, PreparedWorldRuntimeSkill,
        },
    },
};

#[tauri::command]
pub fn enqueue_memory_compression_task(
    state: State<'_, AppState>,
    input: MemoryCompressionInput,
) -> Result<Option<AsyncTaskSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let task_id =
        enqueue_memory_compression_task_internal(&connection, input.worldbook_id, input.branch_id)?;
    match task_id {
        Some(id) => get_async_task_summary(&connection, id).map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub fn process_async_tasks(state: State<'_, AppState>, limit: Option<i64>) -> Result<i64, String> {
    let paths = state.current_paths()?;
    tauri::async_runtime::block_on(process_pending_async_tasks_internal(
        &paths,
        limit.unwrap_or(10).clamp(1, 100),
    ))
}

#[tauri::command]
pub fn create_permanent_memory(
    state: State<'_, AppState>,
    input: CreatePermanentMemoryInput,
) -> Result<MemoryEntrySummaryDto, String> {
    let title = input.title.trim().to_string();
    let content = input.content.trim().to_string();
    if title.is_empty() || content.is_empty() {
        return Err("永久记忆标题和内容不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let branch = resolve_branch_context(&connection, input.worldbook_id, input.branch_id)?;
    let memory_prefix = branch_memory_prefix(branch.id);
    let memory_key = format!("{memory_prefix}permanent-{}", current_millis());

    let memory_content = json!({
        "title": title,
        "content": content,
    });

    connection
        .execute(
            r#"
            INSERT INTO MemoryEntry (
                worldbookId, branchId, nodeId, actorId, type, memoryKey, content,
                importance, isCompressed, isPermanent, createdAt, updatedAt
            )
            VALUES (?1, ?2, ?3, ?4, 'PERMANENT_MEMORY', ?5, ?6, 100, 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            "#,
            params![
                input.worldbook_id,
                branch.id,
                input.node_id,
                input.actor_id,
                memory_key,
                serde_json::to_string_pretty(&memory_content)
                    .map_err(|error| format!("序列化永久记忆失败：{error}"))?,
            ],
        )
        .map_err(|error| format!("写入永久记忆失败：{error}"))?;

    let memory_id = connection.last_insert_rowid();
    get_memory_entry_summary(&connection, memory_id)
}

#[tauri::command]
pub fn promote_to_permanent_memory(
    state: State<'_, AppState>,
    input: PromoteToPermanentMemoryInput,
) -> Result<MemoryEntrySummaryDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let exists = connection
        .query_row(
            r#"SELECT type FROM MemoryEntry WHERE id = ?1 AND worldbookId = ?2 LIMIT 1"#,
            params![input.memory_id, input.worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("检查记忆条目失败：{error}"))?;

    if exists.is_none() {
        return Err("记忆条目不存在".to_string());
    }
    if exists.as_deref() == Some("NPC_EPISODE") {
        return Err("NPC 个人记忆不能提升为玩家的永久记忆".to_string());
    }

    connection
        .execute(
            r#"
            UPDATE MemoryEntry
            SET type = 'PERMANENT_MEMORY', isPermanent = 1, importance = MAX(importance, 100),
                isCompressed = 0, updatedAt = CURRENT_TIMESTAMP
            WHERE id = ?1
            "#,
            [input.memory_id],
        )
        .map_err(|error| format!("提升永久记忆失败：{error}"))?;

    get_memory_entry_summary(&connection, input.memory_id)
}

#[tauri::command]
pub fn list_permanent_memories(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<Vec<MemoryEntrySummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let branch = resolve_branch_context(&connection, worldbook_id, branch_id)?;

    let mut statement = connection
        .prepare(
            r#"
            SELECT id, worldbookId, branchId, type, memoryKey, content, importance, isCompressed, isPermanent, createdAt
            FROM MemoryEntry
            WHERE worldbookId = ?1 AND isPermanent = 1 AND type != 'NPC_EPISODE'
              AND (branchId = ?2 OR branchId IS NULL)
            ORDER BY importance DESC, createdAt DESC, id DESC
            "#,
        )
        .map_err(|error| format!("准备永久记忆查询失败：{error}"))?;

    let rows = statement
        .query_map(params![worldbook_id, branch.id], |row| {
            let content_text: String = row.get(5)?;
            Ok(MemoryEntrySummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                branch_id: row.get(2)?,
                memory_type: row.get(3)?,
                memory_key: row.get(4)?,
                content: serde_json::from_str(&content_text)
                    .unwrap_or_else(|_| Value::String(content_text)),
                importance: row.get(6)?,
                is_compressed: row.get::<_, i64>(7)? != 0,
                is_permanent: row.get::<_, i64>(8)? != 0,
                created_at: row.get(9)?,
            })
        })
        .map_err(|error| format!("执行永久记忆查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取永久记忆列表失败：{error}"))
}

fn get_memory_entry_summary(
    connection: &Connection,
    memory_id: i64,
) -> Result<MemoryEntrySummaryDto, String> {
    connection
        .query_row(
            r#"
            SELECT id, worldbookId, branchId, type, memoryKey, content, importance, isCompressed, isPermanent, createdAt
            FROM MemoryEntry
            WHERE id = ?1
            "#,
            [memory_id],
            |row| {
                let content_text: String = row.get(5)?;
                Ok(MemoryEntrySummaryDto {
                    id: row.get(0)?,
                    worldbook_id: row.get(1)?,
                    branch_id: row.get(2)?,
                    memory_type: row.get(3)?,
                    memory_key: row.get(4)?,
                    content: serde_json::from_str(&content_text)
                        .unwrap_or_else(|_| Value::String(content_text)),
                    importance: row.get(6)?,
                    is_compressed: row.get::<_, i64>(7)? != 0,
                    is_permanent: row.get::<_, i64>(8)? != 0,
                    created_at: row.get(9)?,
                })
            },
        )
        .map_err(|error| format!("读取记忆条目详情失败：{error}"))
}

/// 在叙事推进后自动检测并提升重要记忆。
/// Only summaries may be promoted automatically. A mutable STORY_STATE is not
/// a permanent fact: changing its type also prevents the next upsert replacing it.
pub(crate) fn auto_promote_important_memories(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<i64, String> {
    let promoted = connection
        .execute(
            r#"
            UPDATE MemoryEntry
            SET type = 'PERMANENT_MEMORY', isPermanent = 1, importance = MAX(importance, 100),
                updatedAt = CURRENT_TIMESTAMP
            WHERE worldbookId = ?1
              AND (branchId = ?2 OR branchId IS NULL)
              AND isPermanent = 0
              AND isCompressed = 0
              AND importance >= 95
              AND type = 'SUMMARY_MEMORY'
            "#,
            params![worldbook_id, branch_id],
        )
        .map_err(|error| format!("自动提升永久记忆失败：{error}"))?;

    Ok(promoted as i64)
}

pub(crate) fn enqueue_memory_compression_task_internal(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<Option<i64>, String> {
    let branch = resolve_branch_context(connection, worldbook_id, branch_id)?;
    let actor_id = load_playable_actor_id(connection, worldbook_id)?;
    let worldbook_version_id =
        load_latest_worldbook_version_id(connection, worldbook_id, branch.id)?;

    let recent_entries = load_recent_context_entries(
        connection,
        worldbook_id,
        branch.id,
        actor_id,
        branch.include_legacy,
    )?;
    if recent_entries.len() <= 4 {
        return Ok(None);
    }

    let dedupe_key = format!("memory-compression:{worldbook_id}:{}", branch.id);
    let existing = connection
        .query_row(
            r#"
      SELECT id
      FROM AsyncTask
      WHERE taskType = 'memory_compression'
        AND dedupeKey = ?1
        AND status IN ('PENDING', 'RUNNING')
      LIMIT 1
      "#,
            [dedupe_key.as_str()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("检查记忆压缩任务去重失败：{error}"))?;

    if existing.is_some() {
        return Ok(None);
    }

    let payload = json!({
      "worldbookId": worldbook_id,
      "branchId": branch.id,
      "actorId": actor_id,
      "worldbookVersionId": worldbook_version_id,
      "branchKey": branch.key,
    });

    connection
    .execute(
      r#"
      INSERT INTO AsyncTask (
        taskType, status, worldbookId, branchId, actorId, worldbookVersionId, dedupeKey, payload, retryCount, createdAt
      )
      VALUES ('memory_compression', 'PENDING', ?1, ?2, ?3, ?4, ?5, ?6, 0, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
        branch.id,
        actor_id,
        worldbook_version_id,
        dedupe_key,
        serde_json::to_string_pretty(&payload).map_err(|error| format!("序列化任务载荷失败：{error}"))?,
      ],
    )
    .map_err(|error| format!("写入记忆压缩任务失败：{error}"))?;

    Ok(Some(connection.last_insert_rowid()))
}

pub(crate) async fn process_pending_async_tasks_internal(
    paths: &AppPaths,
    limit: i64,
) -> Result<i64, String> {
    let tasks = {
        let connection = Connection::open(&paths.database_path)
            .map_err(|error| format!("打开数据库失败：{error}"))?;
        let mut statement = connection
            .prepare(
                r#"
        SELECT id, taskType
        FROM AsyncTask
        WHERE status = 'PENDING'
        ORDER BY createdAt ASC, id ASC
        LIMIT ?1
        "#,
            )
            .map_err(|error| format!("准备待处理任务查询失败：{error}"))?;

        let rows = statement
            .query_map([limit], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| format!("查询待处理任务失败：{error}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("读取待处理任务失败：{error}"))?;
        rows
    };

    let mut processed = 0_i64;
    for (task_id, task_type) in tasks {
        let result = match task_type.as_str() {
            "memory_compression" => process_memory_compression_task(paths, task_id).await,
            _ => Err("暂不支持的任务类型".to_string()),
        };

        match result {
            Ok(()) => {
                processed += 1;
            }
            Err(error) => {
                mark_task_failed(paths, task_id, error)?;
            }
        }
    }

    Ok(processed)
}

async fn process_memory_compression_task(paths: &AppPaths, task_id: i64) -> Result<(), String> {
    let mut audit = NarrativeCallAudit::default();
    let mut scope = None;
    let result =
        process_memory_compression_task_audited(paths, task_id, &mut audit, &mut scope).await;
    // The inner future has returned and dropped its transaction and connections.
    // Failure receipts must survive its rollback, without changing memory/task
    // state or duplicating the existing successful compression log.
    if let Some((worldbook_id, branch_id)) = scope {
        if let Err(audit_error) = audit.flush(paths, worldbook_id, branch_id, result.is_ok()) {
            log::error!("记忆压缩失败调用审计未保存：{audit_error}");
            if let Err(error) = result {
                return Err(format!("{error}；{audit_error}"));
            }
            // A completed compression remains completed. Audit storage failure
            // must not turn it into a retriable paid task.
        }
    }
    result
}

async fn process_memory_compression_task_audited(
    paths: &AppPaths,
    task_id: i64,
    audit: &mut NarrativeCallAudit,
    scope: &mut Option<(i64, i64)>,
) -> Result<(), String> {
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let claimed = connection
        .execute(
            r#"
      UPDATE AsyncTask
      SET status = 'RUNNING', startedAt = CURRENT_TIMESTAMP, lastError = NULL
      WHERE id = ?1 AND status = 'PENDING'
      "#,
            [task_id],
        )
        .map_err(|error| format!("更新记忆压缩任务状态失败：{error}"))?;
    if claimed == 0 {
        return Ok(());
    }

    let payload_text = connection
        .query_row(
            r#"SELECT payload FROM AsyncTask WHERE id = ?1 LIMIT 1"#,
            [task_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|error| format!("读取记忆压缩任务载荷失败：{error}"))?;

    let payload: Value = serde_json::from_str(&payload_text)
        .map_err(|error| format!("解析记忆压缩任务载荷失败：{error}"))?;

    let worldbook_id = payload
        .get("worldbookId")
        .and_then(Value::as_i64)
        .ok_or_else(|| "记忆压缩任务缺少 worldbookId".to_string())?;
    let branch_id = payload
        .get("branchId")
        .and_then(Value::as_i64)
        .ok_or_else(|| "记忆压缩任务缺少 branchId".to_string())?;
    let actor_id = payload.get("actorId").and_then(Value::as_i64);
    let worldbook_version_id = payload.get("worldbookVersionId").and_then(Value::as_i64);
    *scope = Some((worldbook_id, branch_id));
    audit.worldbook_version_id = worldbook_version_id;
    let branch_key = payload
        .get("branchKey")
        .and_then(Value::as_str)
        .unwrap_or("main")
        .to_string();
    let include_legacy = branch_key == "main";

    let recent_entries = load_recent_context_entries(
        &connection,
        worldbook_id,
        branch_id,
        actor_id,
        include_legacy,
    )?;
    if recent_entries.len() <= 4 {
        connection
            .execute(
                r#"
        UPDATE AsyncTask
        SET status = 'COMPLETED', finishedAt = CURRENT_TIMESTAMP
        WHERE id = ?1
        "#,
                [task_id],
            )
            .map_err(|error| format!("更新空压缩任务状态失败：{error}"))?;
        return Ok(());
    }

    let batch = compression::build_batch(&recent_entries)?;

    let worldbook_name =
        load_worldbook_name(&connection, worldbook_id)?.unwrap_or_else(|| "伊甸世界".to_string());
    let actor_name = actor_id
        .and_then(|id| load_actor_name(&connection, id).ok().flatten())
        .unwrap_or_else(|| "主控角色".to_string());

    let runtime_result = {
        let mut variables = std::collections::HashMap::new();
        variables.insert(
            "worldbookName".to_string(),
            Value::String(worldbook_name.clone()),
        );
        variables.insert(
            "playableActorName".to_string(),
            Value::String(actor_name.clone()),
        );
        variables.insert(
            "recentMemories".to_string(),
            Value::Array(batch.records.clone()),
        );
        let prepared = if let Some(version_id) = worldbook_version_id {
            prepare_world_runtime_skill(&connection, version_id, "MEMORY_COMPRESSOR", &variables)?
        } else {
            None
        };
        let prepared = prepared.or_else(|| {
            build_default_compression_skill(
                &connection,
                worldbook_name.as_str(),
                actor_name.as_str(),
                &batch.records,
            )
            .ok()
            .flatten()
        });
        let mut prepared = prepared
            .ok_or_else(|| "无可用记忆压缩技能：未发布世界技能且无可用对话模型".to_string())?;
        compression::append_contract(
            &mut prepared.rendered_system_prompt,
            &mut prepared.rendered_user_prompt,
            &batch,
        );
        execute_prepared_world_runtime_skill_audited(paths, prepared, audit).await?
    };

    audit.stage(TurnAuditStage::Output);
    let summary_content = compression::summary_content(&runtime_result.data, &batch)?;
    let summary_key = format!(
        "{}summary-{}",
        branch_memory_prefix(branch_id),
        current_millis()
    );
    audit.stage(TurnAuditStage::Commit);
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("重新打开数据库失败：{error}"))?;
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| format!("开始记忆压缩保存事务失败：{error}"))?;
    audit.stage(TurnAuditStage::Cas);
    compression::mark_sources_compressed(&transaction, &batch)?;
    audit.stage(TurnAuditStage::Commit);
    transaction
    .execute(
      r#"
      INSERT INTO MemoryEntry (
        worldbookId, branchId, nodeId, actorId, type, memoryKey, content,
        importance, isCompressed, isPermanent, compressionGeneration, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, 'SUMMARY_MEMORY', ?5, ?6, 84, 0, 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
        branch_id,
        batch.sources.last().and_then(|entry| entry.node_id),
        actor_id,
        summary_key,
        serde_json::to_string_pretty(&summary_content).map_err(|error| format!("序列化摘要记忆失败：{error}"))?,
      ],
    )
    .map_err(|error| format!("写入摘要记忆失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO LlmCallLog (
        worldbookId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
        skillKey, skillVersion, modelName, providerName, skill, response,
        inputTokens, outputTokens, latencyMs, errorType, errorMessage,
        generatedFromMetaSkillKey, generatedFromMetaSkillVersion, branchId, createdAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
        worldbook_version_id,
        runtime_result.world_skill_pack_id,
        runtime_result.world_skill_module_key.as_deref(),
        runtime_result.world_skill_module_version_id,
        runtime_result.skill_key.as_str(),
        runtime_result.skill_version,
        runtime_result.model_name.as_str(),
        runtime_result.provider_name.as_deref(),
        format!(
          "{}\n\n{}",
          runtime_result.rendered_system_prompt, runtime_result.rendered_user_prompt
        ),
        runtime_result.raw_content.as_str(),
        runtime_result.input_tokens,
        runtime_result.output_tokens,
        runtime_result.latency_ms,
        runtime_result.error_type.as_deref(),
        runtime_result.error_message.as_deref(),
        runtime_result.generated_from_meta_skill_key.as_deref(),
        runtime_result.generated_from_meta_skill_version,
        branch_id,
      ],
    )
    .map_err(|error| format!("写入记忆压缩日志失败：{error}"))?;

    transaction
        .execute(
            r#"
      UPDATE AsyncTask
      SET status = 'COMPLETED', finishedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            [task_id],
        )
        .map_err(|error| format!("更新记忆压缩任务完成状态失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交记忆压缩事务失败：{error}"))?;

    Ok(())
}

fn mark_task_failed(paths: &AppPaths, task_id: i64, error: String) -> Result<(), String> {
    let connection = Connection::open(&paths.database_path)
        .map_err(|open_error| format!("打开数据库失败：{open_error}"))?;
    connection
    .execute(
      r#"
      UPDATE AsyncTask
      SET status = 'FAILED', lastError = ?2, retryCount = retryCount + 1, finishedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
      params![task_id, error],
    )
    .map_err(|update_error| format!("标记任务失败状态失败：{update_error}"))?;
    Ok(())
}

fn get_async_task_summary(
    connection: &Connection,
    task_id: i64,
) -> Result<AsyncTaskSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT
        id, taskType, status, worldbookId, branchId, actorId, worldbookVersionId,
        retryCount, dedupeKey, lastError, createdAt, startedAt, finishedAt
      FROM AsyncTask
      WHERE id = ?1
      "#,
            [task_id],
            |row| {
                Ok(AsyncTaskSummaryDto {
                    id: row.get(0)?,
                    task_type: row.get(1)?,
                    status: row.get(2)?,
                    worldbook_id: row.get(3)?,
                    branch_id: row.get(4)?,
                    actor_id: row.get(5)?,
                    worldbook_version_id: row.get(6)?,
                    retry_count: row.get(7)?,
                    dedupe_key: row.get(8)?,
                    last_error: row.get(9)?,
                    created_at: row.get(10)?,
                    started_at: row.get(11)?,
                    finished_at: row.get(12)?,
                })
            },
        )
        .map_err(|error| format!("读取异步任务详情失败：{error}"))
}

#[derive(Clone)]
struct BranchContext {
    id: i64,
    key: String,
    include_legacy: bool,
}

fn resolve_branch_context(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<BranchContext, String> {
    let branch = match branch_id {
        Some(id) => connection
            .query_row(
                r#"SELECT id, key FROM NarrativeBranch WHERE id = ?1 AND worldbookId = ?2 LIMIT 1"#,
                params![id, worldbook_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|error| format!("读取指定分支失败：{error}"))?,
        None => connection
            .query_row(
                r#"
        SELECT nb.id, nb.key
        FROM Worldbook wb
        JOIN NarrativeBranch nb ON nb.id = wb.activeBranchId
        WHERE wb.id = ?1
        LIMIT 1
        "#,
                [worldbook_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|error| format!("读取世界活动分支失败：{error}"))?,
    }
    .ok_or_else(|| "世界分支不存在".to_string())?;

    Ok(BranchContext {
        id: branch.0,
        include_legacy: branch.1 == "main",
        key: branch.1,
    })
}

fn load_playable_actor_id(
    connection: &Connection,
    worldbook_id: i64,
) -> Result<Option<i64>, String> {
    connection
        .query_row(
            r#"
      SELECT id
      FROM Actor
      WHERE worldbookId = ?1 AND isPlayable = 1
      ORDER BY updatedAt DESC, id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取主控角色失败：{error}"))
}

fn load_latest_worldbook_version_id(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Option<i64>, String> {
    let branch_state = connection
        .query_row(
            r#"
      SELECT worldbookVersionId
      FROM SimulationState
      WHERE worldbookId = ?1 AND branchId = ?2
      ORDER BY createdAt DESC, id DESC
      LIMIT 1
      "#,
            params![worldbook_id, branch_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .map_err(|error| format!("读取分支世界版本失败：{error}"))?
        .flatten();

    if branch_state.is_some() {
        return Ok(branch_state);
    }

    connection
        .query_row(
            r#"
      SELECT wb.publishedVersionId
      FROM Worldbook wb
      WHERE wb.id = ?1
      ORDER BY wb.updatedAt DESC, wb.id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界已发布版本失败：{error}"))
        .map(|value| value.flatten())
}

fn load_recent_context_entries(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: Option<i64>,
    include_legacy: bool,
) -> Result<Vec<CompressionSource>, String> {
    let mut statement = connection
        .prepare(
            r#"
      SELECT id, nodeId, content, branchId, actorId, memoryKey, createdAt
      FROM MemoryEntry
      WHERE worldbookId = ?1
        AND type = 'RECENT_CONTEXT'
        AND isCompressed = 0
        AND isPermanent = 0
        AND (actorId IS NULL OR actorId = ?3)
        AND (
          branchId = ?2
          OR (?4 = 1 AND branchId IS NULL)
        )
      ORDER BY createdAt DESC, id DESC
      "#,
        )
        .map_err(|error| format!("准备近期记忆查询失败：{error}"))?;

    let rows = statement
        .query_map(
            params![
                worldbook_id,
                branch_id,
                actor_id,
                if include_legacy { 1 } else { 0 },
            ],
            |row| {
                Ok(CompressionSource {
                    id: row.get(0)?,
                    node_id: row.get(1)?,
                    raw_content: row.get(2)?,
                    branch_id: row.get(3)?,
                    actor_id: row.get(4)?,
                    memory_key: row.get(5)?,
                    created_at: row.get(6)?,
                    worldbook_id,
                })
            },
        )
        .map_err(|error| format!("执行近期记忆查询失败：{error}"))?;

    let entries = rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取近期记忆失败：{error}"))?;
    Ok(entries
        .into_iter()
        .filter(|entry| {
            keys::parse_memory_key(&entry.memory_key).is_some_and(|key| {
                keys::key_belongs_to_branch(&key, entry.branch_id)
                    && key
                        .source
                        .strip_prefix("node-")
                        .and_then(keys::positive_id)
                        .is_some_and(|node| entry.node_id == Some(node))
            })
        })
        .collect())
}

fn load_worldbook_name(
    connection: &Connection,
    worldbook_id: i64,
) -> Result<Option<String>, String> {
    connection
        .query_row(
            r#"SELECT name FROM Worldbook WHERE id = ?1 LIMIT 1"#,
            [worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界名称失败：{error}"))
}

fn load_actor_name(connection: &Connection, actor_id: i64) -> Result<Option<String>, String> {
    connection
        .query_row(
            r#"SELECT name FROM Actor WHERE id = ?1 LIMIT 1"#,
            [actor_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取角色名称失败：{error}"))
}

pub(crate) fn branch_memory_prefix(branch_id: i64) -> String {
    format!("branch-{branch_id}-")
}

fn current_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// 当没有已发布的 MEMORY_COMPRESSOR 世界技能模块时，
/// 使用默认对话模型 + 内置 prompt 构建临时 PreparedWorldRuntimeSkill。
fn build_default_compression_skill(
    connection: &Connection,
    worldbook_name: &str,
    actor_name: &str,
    recent_memories: &[Value],
) -> Result<Option<PreparedWorldRuntimeSkill>, String> {
    let model = load_default_chat_model(connection)?;
    let Some(model) = model else {
        return Ok(None);
    };

    let system_prompt = format!(
        "你负责压缩「{worldbook_name}」中 {actor_name} 的近期记忆。\n\
         严格只输出 JSON，格式如下：\n\
         {{\n\
           \"summary\": \"压缩后的一段摘要文本（100-300字）\",\n\
           \"keyFacts\": [{{\"fact\": \"保留说话者、条件和不确定性的历史陈述\", \"category\": \"历史陈述\"}}]\n\
         }}\n\
         要求：保留关键人物、地点、任务进展、重要决策及其归属与不确定性，删除冗余细节；压缩不核实历史陈述。"
    );
    let memories_text = serde_json::to_string(recent_memories)
        .map_err(|error| format!("序列化默认压缩来源失败：{error}"))?;
    let user_prompt =
        format!("以下是需要压缩的近期记忆：\n\n{memories_text}\n\n请压缩为摘要，只输出 JSON。");

    Ok(Some(PreparedWorldRuntimeSkill {
        world_skill_pack_id: 0,
        world_skill_module_key: "MEMORY_COMPRESSOR".to_string(),
        world_skill_module_version_id: 0,
        skill_key: "memory.compression.builtin_default".to_string(),
        skill_version: 1,
        rendered_system_prompt: system_prompt,
        rendered_user_prompt: user_prompt,
        params: None,
        selected_model: Some(model),
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    }))
}

#[cfg(test)]
mod compression_source_tests {
    use super::*;

    #[test]
    fn compression_sources_exclude_private_other_actor_world_branch_and_permanent_rows() {
        let db = crate::db::open_ephemeral_database().unwrap();
        for (world, branch, actor, kind, key, permanent) in [
            (1, Some(2), Some(3), "RECENT_CONTEXT", "branch-2-node-11", 0),
            (1, Some(2), Some(4), "RECENT_CONTEXT", "branch-2-node-12", 0),
            (1, Some(3), Some(3), "RECENT_CONTEXT", "branch-3-node-13", 0),
            (2, Some(2), Some(3), "RECENT_CONTEXT", "branch-2-node-14", 0),
            (1, Some(2), Some(3), "NPC_EPISODE", "branch-2-node-15", 0),
            (1, Some(2), Some(3), "RECENT_CONTEXT", "branch-2-node-16", 1),
            (1, None, Some(3), "RECENT_CONTEXT", "node-17", 0),
        ] {
            let node: i64 = key.rsplit('-').next().unwrap().parse().unwrap();
            db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,actorId,nodeId,type,memoryKey,content,isPermanent) VALUES(?1,?2,?3,?4,?5,?6,'{\"summary\":\"历史陈述\"}',?7)",
                params![world,branch,actor,node,kind,key,permanent]).unwrap();
        }
        let rows = load_recent_context_entries(&db, 1, 2, Some(3), false).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].memory_key, "branch-2-node-11");
        let main_compatible = load_recent_context_entries(&db, 1, 2, Some(3), true).unwrap();
        assert_eq!(main_compatible.len(), 2);
    }

    #[test]
    fn compression_reads_inherited_keys_and_restored_scope_from_frozen_memory() {
        use crate::commands::state_machine::branch::{
            build_memory_snapshot, restore_memory_snapshot_to_branch,
        };
        let db = crate::db::open_ephemeral_database().unwrap();
        for node in 1..=5 {
            db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,actorId,nodeId,type,memoryKey,content) VALUES(1,3,7,?1,'RECENT_CONTEXT',?2,?3)",
                params![node,format!("branch-3-branch-2-branch-1-node-{node}"),json!({"branchId":3,"sourceNodeId":node,"summary":"尚未确认的旧说法"}).to_string()]).unwrap();
        }
        let before = load_recent_context_entries(&db, 1, 3, Some(7), false).unwrap();
        assert_eq!(before.len(), 5);
        let snapshot = build_memory_snapshot(&db, 1, 3).unwrap();
        restore_memory_snapshot_to_branch(&db, 1, 3, 4, Some(&snapshot.to_string())).unwrap();
        let after = load_recent_context_entries(&db, 1, 4, Some(7), false).unwrap();
        assert_eq!(after.len(), 5);
        let batch = compression::build_batch(&after).unwrap();
        assert_eq!(batch.sources.len(), 2);
        assert!(batch
            .records
            .iter()
            .all(|record| record["source"]["branchId"] == 4));
        assert!(batch
            .sources
            .iter()
            .all(|source| source.memory_key.starts_with("branch-4-node-")));
        assert_eq!(
            load_recent_context_entries(&db, 1, 3, Some(7), false)
                .unwrap()
                .len(),
            5
        );
    }
}
