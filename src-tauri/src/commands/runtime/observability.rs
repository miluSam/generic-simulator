use rusqlite::{params, Connection};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{AsyncTaskSummaryDto, RuntimeLogSummaryDto, TokenUsageByModelDto, TokenUsageSummaryDto},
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
pub fn get_token_usage_summary(state: State<'_, AppState>) -> Result<TokenUsageSummaryDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let total = connection
        .query_row(
            r#"
      SELECT
        COUNT(*),
        SUM(CASE WHEN errorType IS NULL THEN 1 ELSE 0 END),
        SUM(CASE WHEN errorType IS NOT NULL THEN 1 ELSE 0 END),
        COALESCE(SUM(inputTokens), 0),
        COALESCE(SUM(outputTokens), 0),
        AVG(latencyMs),
        MAX(createdAt)
      FROM LlmCallLog
      "#,
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                    row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            },
        )
        .map_err(|error| format!("统计 Token 消耗失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        modelName,
        providerName,
        COUNT(*),
        COALESCE(SUM(inputTokens), 0),
        COALESCE(SUM(outputTokens), 0)
      FROM LlmCallLog
      GROUP BY modelName, providerName
      ORDER BY COALESCE(SUM(inputTokens), 0) + COALESCE(SUM(outputTokens), 0) DESC, COUNT(*) DESC
      LIMIT 8
      "#,
        )
        .map_err(|error| format!("准备模型 Token 统计失败：{error}"))?;

    let by_model = statement
        .query_map([], |row| {
            let input_tokens = row.get::<_, i64>(3)?;
            let output_tokens = row.get::<_, i64>(4)?;
            Ok(TokenUsageByModelDto {
                model_name: row.get(0)?,
                provider_name: row.get(1)?,
                call_count: row.get(2)?,
                input_tokens,
                output_tokens,
                total_tokens: input_tokens + output_tokens,
            })
        })
        .map_err(|error| format!("执行模型 Token 统计失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取模型 Token 统计失败：{error}"))?;

    Ok(TokenUsageSummaryDto {
        call_count: total.0,
        success_count: total.1,
        error_count: total.2,
        input_tokens: total.3,
        output_tokens: total.4,
        total_tokens: total.3 + total.4,
        avg_latency_ms: total.5.map(|value| value.round() as i64),
        last_call_at: total.6,
        by_model,
    })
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
