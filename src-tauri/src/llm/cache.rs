use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use super::ModelCallResult;

/// 生成缓存 key：基于 model_name + messages + params 的稳定哈希
pub fn compute_cache_key(model_name: &str, messages: &[Value], params: &Option<Value>) -> String {
    let mut hasher = DefaultHasher::new();
    model_name.hash(&mut hasher);

    // 对 messages 做规范化序列化后哈希
    let messages_canonical = serde_json::to_string(messages).unwrap_or_default();
    messages_canonical.hash(&mut hasher);

    // params 也参与哈希（排除 stream 字段）
    if let Some(params_value) = params {
        let mut normalized = params_value.clone();
        if let Some(obj) = normalized.as_object_mut() {
            obj.remove("stream");
        }
        let params_canonical = serde_json::to_string(&normalized).unwrap_or_default();
        params_canonical.hash(&mut hasher);
    }

    let hash = hasher.finish();
    format!("{model_name}:{hash:016x}")
}

/// 查询缓存
pub fn lookup_cache(
    database_path: &Path,
    cache_key: &str,
) -> Result<Option<ModelCallResult>, String> {
    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开缓存数据库失败：{error}"))?;

    let result = connection
        .query_row(
            r#"
            SELECT responseContent, promptTokens, completionTokens
            FROM LlmResponseCache
            WHERE cacheKey = ?1
            LIMIT 1
            "#,
            [cache_key],
            |row| {
                Ok(ModelCallResult {
                    content: row.get(0)?,
                    prompt_tokens: row.get(1)?,
                    completion_tokens: row.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|error| format!("查询 LLM 缓存失败：{error}"))?;

    // 更新命中计数
    if result.is_some() {
        let _ = connection.execute(
            r#"
            UPDATE LlmResponseCache
            SET hitCount = hitCount + 1, lastHitAt = CURRENT_TIMESTAMP
            WHERE cacheKey = ?1
            "#,
            [cache_key],
        );
    }

    Ok(result)
}

/// 写入缓存
pub fn store_cache(
    database_path: &Path,
    cache_key: &str,
    model_name: &str,
    skill_key: Option<&str>,
    result: &ModelCallResult,
) -> Result<(), String> {
    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开缓存数据库失败：{error}"))?;

    let byte_size = result.content.len() as i64;
    // 用 cache_key 中的哈希部分作为 requestHash
    let request_hash = cache_key
        .split(':')
        .last()
        .unwrap_or(cache_key)
        .to_string();

    connection
        .execute(
            r#"
            INSERT OR REPLACE INTO LlmResponseCache
              (cacheKey, modelName, skillKey, requestHash, responseContent,
               promptTokens, completionTokens, byteSize, createdAt, lastHitAt)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, NULL)
            "#,
            params![
                cache_key,
                model_name,
                skill_key,
                request_hash,
                result.content,
                result.prompt_tokens,
                result.completion_tokens,
                byte_size,
            ],
        )
        .map_err(|error| format!("写入 LLM 缓存失败：{error}"))?;

    Ok(())
}

/// 获取缓存统计信息
pub fn get_cache_stats(database_path: &Path) -> Result<CacheStats, String> {
    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开缓存数据库失败：{error}"))?;

    let (total_entries, total_hits, total_bytes) = connection
        .query_row(
            r#"
            SELECT
              COUNT(*),
              COALESCE(SUM(hitCount), 0),
              COALESCE(SUM(byteSize), 0)
            FROM LlmResponseCache
            "#,
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(|error| format!("查询缓存统计失败：{error}"))?;

    let estimated_tokens_saved = connection
        .query_row(
            r#"
            SELECT COALESCE(SUM(hitCount * COALESCE(promptTokens + completionTokens, 0)), 0)
            FROM LlmResponseCache
            "#,
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap_or(0);

    Ok(CacheStats {
        total_entries,
        total_hits,
        total_bytes,
        estimated_tokens_saved,
    })
}

/// 清空所有缓存
pub fn clear_all_cache(database_path: &Path) -> Result<i64, String> {
    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开缓存数据库失败：{error}"))?;

    let count = connection
        .query_row(r#"SELECT COUNT(*) FROM LlmResponseCache"#, [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_or(0);

    connection
        .execute(r#"DELETE FROM LlmResponseCache"#, [])
        .map_err(|error| format!("清空 LLM 缓存失败：{error}"))?;

    Ok(count)
}

/// 清理过期缓存（超过指定天数未命中的条目）
pub fn evict_stale_cache(database_path: &Path, max_age_days: i64) -> Result<i64, String> {
    let connection = Connection::open(database_path)
        .map_err(|error| format!("打开缓存数据库失败：{error}"))?;

    let deleted = connection
        .execute(
            r#"
            DELETE FROM LlmResponseCache
            WHERE (lastHitAt IS NULL AND createdAt < datetime('now', ?1))
               OR (lastHitAt IS NOT NULL AND lastHitAt < datetime('now', ?1))
            "#,
            [format!("-{max_age_days} days")],
        )
        .map_err(|error| format!("清理过期缓存失败：{error}"))?;

    Ok(deleted as i64)
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub total_entries: i64,
    pub total_hits: i64,
    pub total_bytes: i64,
    pub estimated_tokens_saved: i64,
}
