use rusqlite::{params, Connection};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{AsyncTaskSummaryDto, RuntimeLogSummaryDto},
};

#[tauri::command]
pub fn list_runtime_logs(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<RuntimeLogSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let limit = limit.unwrap_or(30).clamp(1, 200);

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        id,
        createdAt,
        worldbookId,
        modelName,
        providerName,
        skillKey,
        skillVersion,
        latencyMs,
        inputTokens,
        outputTokens,
        errorType,
        errorMessage,
        branchId
      FROM LlmCallLog
      ORDER BY createdAt DESC, id DESC
      LIMIT ?1
      "#,
        )
        .map_err(|error| format!("准备运行日志查询失败：{error}"))?;

    let rows = statement
        .query_map(params![limit], |row| {
            Ok(RuntimeLogSummaryDto {
                id: row.get(0)?,
                created_at: row.get(1)?,
                worldbook_id: row.get(2)?,
                model_name: row.get(3)?,
                provider_name: row.get(4)?,
                skill_key: row.get(5)?,
                skill_version: row.get(6)?,
                latency_ms: row.get(7)?,
                input_tokens: row.get(8)?,
                output_tokens: row.get(9)?,
                error_type: row.get(10)?,
                error_message: row.get(11)?,
                branch_id: row.get(12)?,
            })
        })
        .map_err(|error| format!("执行运行日志查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取运行日志失败：{error}"))
}

#[tauri::command]
pub fn list_async_tasks(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<AsyncTaskSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let limit = limit.unwrap_or(30).clamp(1, 200);

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        id,
        taskType,
        status,
        worldbookId,
        branchId,
        actorId,
        worldbookVersionId,
        retryCount,
        dedupeKey,
        lastError,
        createdAt,
        startedAt,
        finishedAt
      FROM AsyncTask
      ORDER BY createdAt DESC, id DESC
      LIMIT ?1
      "#,
        )
        .map_err(|error| format!("准备异步任务查询失败：{error}"))?;

    let rows = statement
        .query_map(params![limit], |row| {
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
        })
        .map_err(|error| format!("执行异步任务查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取异步任务失败：{error}"))
}
