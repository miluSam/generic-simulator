use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use tauri::State;

use crate::{
    app_state::AppState,
    commands::state_machine::graph::clone_state_graph_to_branch,
    commands::state_machine::memory::branch_memory_prefix,
    models::{
        BranchSummaryDto, CreateBranchFromSnapshotInput, CreateSnapshotInput, SnapshotSummaryDto,
    },
};

#[tauri::command]
pub fn list_branches(state: State<'_, AppState>) -> Result<Vec<BranchSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT id, worldbookId, key, name, sourceSnapshotId, headNodeId, createdAt
      FROM NarrativeBranch
      ORDER BY createdAt DESC, id DESC
      "#,
        )
        .map_err(|error| format!("准备分支查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(BranchSummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                key: row.get(2)?,
                name: row.get(3)?,
                source_snapshot_id: row.get(4)?,
                head_node_id: row.get(5)?,
                created_at: row.get(6)?,
            })
        })
        .map_err(|error| format!("执行分支查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取分支列表失败：{error}"))
}

#[tauri::command]
pub fn list_snapshots(state: State<'_, AppState>) -> Result<Vec<SnapshotSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT id, worldbookId, branchId, sourceNodeId, sourceStateId, title, description, createdAt
      FROM WorldbookSnapshot
      ORDER BY createdAt DESC, id DESC
      "#,
        )
        .map_err(|error| format!("准备快照查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(SnapshotSummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                branch_id: row.get(2)?,
                source_node_id: row.get(3)?,
                source_state_id: row.get(4)?,
                title: row.get(5)?,
                description: row.get(6)?,
                created_at: row.get(7)?,
            })
        })
        .map_err(|error| format!("执行快照查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取快照列表失败：{error}"))
}

#[tauri::command]
pub fn create_snapshot(
    state: State<'_, AppState>,
    input: CreateSnapshotInput,
) -> Result<SnapshotSummaryDto, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("快照标题不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let branch = resolve_branch(&connection, input.worldbook_id, input.branch_id)?;
    let source_node_id = connection
        .query_row(
            r#"
      SELECT id
      FROM NarrativeNode
      WHERE worldbookId = ?1 AND branchId = ?2
      ORDER BY createdAt DESC, id DESC
      LIMIT 1
      "#,
            params![input.worldbook_id, branch.id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取分支头节点失败：{error}"))?;
    let source_state_id = connection
        .query_row(
            r#"
      SELECT id
      FROM SimulationState
      WHERE worldbookId = ?1 AND branchId = ?2
      ORDER BY createdAt DESC, id DESC
      LIMIT 1
      "#,
            params![input.worldbook_id, branch.id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取分支状态快照失败：{error}"))?;

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启快照事务失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO WorldbookSnapshot (worldbookId, branchId, sourceNodeId, sourceStateId, title, description, createdAt)
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
        branch.id,
        source_node_id,
        source_state_id,
        title,
        trim_optional_string(input.description),
      ],
    )
    .map_err(|error| format!("创建世界快照失败：{error}"))?;
    let snapshot_id = transaction.last_insert_rowid();

    transaction
        .commit()
        .map_err(|error| format!("提交快照事务失败：{error}"))?;

    get_snapshot_summary(&connection, snapshot_id)
}

#[tauri::command]
pub fn create_branch_from_snapshot(
    state: State<'_, AppState>,
    input: CreateBranchFromSnapshotInput,
) -> Result<BranchSummaryDto, String> {
    let key = input.key.trim().to_string();
    let name = input.name.trim().to_string();
    if key.is_empty() || name.is_empty() {
        return Err("分支 Key 和名称不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let snapshot = connection
        .query_row(
            r#"
      SELECT worldbookId, branchId, sourceNodeId, sourceStateId
      FROM WorldbookSnapshot
      WHERE id = ?1
      LIMIT 1
      "#,
            [input.snapshot_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取快照失败：{error}"))?
        .ok_or_else(|| "快照不存在".to_string())?;

    let duplicate = connection
        .query_row(
            r#"SELECT id FROM NarrativeBranch WHERE worldbookId = ?1 AND key = ?2 LIMIT 1"#,
            params![snapshot.0, key.as_str()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("检查分支 Key 冲突失败：{error}"))?;

    if duplicate.is_some() {
        return Err("分支 Key 已存在".to_string());
    }

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启派生分支事务失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO NarrativeBranch (worldbookId, key, name, sourceSnapshotId, headNodeId, createdAt, updatedAt)
      VALUES (?1, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![snapshot.0, key.as_str(), name.as_str(), input.snapshot_id, snapshot.2],
    )
    .map_err(|error| format!("创建派生分支失败：{error}"))?;
    let branch_id = transaction.last_insert_rowid();

    if let Some(source_state_id) = snapshot.3 {
        clone_state_to_branch(&transaction, snapshot.0, branch_id, source_state_id)?;
    }
    clone_memories_to_branch(&transaction, snapshot.0, snapshot.1, branch_id)?;
    clone_state_graph_to_branch(&transaction, snapshot.0, snapshot.1, branch_id)?;

    transaction
        .execute(
            r#"
      UPDATE Worldbook
      SET activeBranchId = ?2, updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![snapshot.0, branch_id],
        )
        .map_err(|error| format!("更新世界活动分支失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交派生分支事务失败：{error}"))?;

    get_branch_summary(&connection, branch_id)
}

#[tauri::command]
pub fn switch_active_branch(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<BranchSummaryDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let exists = connection
        .query_row(
            r#"SELECT 1 FROM NarrativeBranch WHERE id = ?1 AND worldbookId = ?2 LIMIT 1"#,
            params![branch_id, worldbook_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| format!("检查活动分支失败：{error}"))?;

    if exists.is_none() {
        return Err("目标分支不存在".to_string());
    }

    connection
    .execute(
      r#"UPDATE Worldbook SET activeBranchId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      params![worldbook_id, branch_id],
    )
    .map_err(|error| format!("切换活动分支失败：{error}"))?;

    get_branch_summary(&connection, branch_id)
}

#[derive(Clone)]
struct BranchContext {
    id: i64,
}

fn resolve_branch(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<BranchContext, String> {
    let id = match branch_id {
        Some(id) => id,
        None => connection
            .query_row(
                r#"SELECT activeBranchId FROM Worldbook WHERE id = ?1 LIMIT 1"#,
                [worldbook_id],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map_err(|error| format!("读取世界活动分支失败：{error}"))?
            .flatten()
            .ok_or_else(|| "世界活动分支不存在".to_string())?,
    };

    Ok(BranchContext { id })
}

fn clone_state_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    target_branch_id: i64,
    source_state_id: i64,
) -> Result<(), String> {
    let state = connection
    .query_row(
      r#"
      SELECT worldbookId, worldbookVersionId, currentScene, currentTask, currentTime, globalState, resourceState
      FROM SimulationState
      WHERE id = ?1
      LIMIT 1
      "#,
      [source_state_id],
      |row| {
        Ok((
          row.get::<_, Option<i64>>(0)?,
          row.get::<_, Option<i64>>(1)?,
          row.get::<_, Option<String>>(2)?,
          row.get::<_, Option<String>>(3)?,
          row.get::<_, Option<String>>(4)?,
          row.get::<_, Option<String>>(5)?,
          row.get::<_, Option<String>>(6)?,
        ))
      },
    )
    .map_err(|error| format!("读取快照状态失败：{error}"))?;

    connection
    .execute(
      r#"
      INSERT INTO SimulationState (
        worldbookId, worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
        state.0,
        state.1,
        target_branch_id,
        state.2,
        state.3,
        state.4,
        state.5.unwrap_or_else(|| "{}".to_string()),
        state.6.unwrap_or_else(|| "[]".to_string()),
      ],
    )
    .map_err(|error| format!("复制快照状态到新分支失败：{error}"))?;

    Ok(())
}

fn clone_memories_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    source_branch_id: i64,
    target_branch_id: i64,
) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            r#"
      SELECT actorId, nodeId, type, memoryKey, content, importance, isCompressed, isPermanent
      FROM MemoryEntry
      WHERE worldbookId = ?1 AND (
        branchId = ?2 OR (branchId IS NULL AND ?3 = 1)
      )
      ORDER BY updatedAt DESC, id DESC
      LIMIT 20
      "#,
        )
        .map_err(|error| format!("准备复制记忆查询失败：{error}"))?;

    let rows = statement
        .query_map(
            params![
                worldbook_id,
                source_branch_id,
                if source_branch_id > 0 { 0 } else { 1 }
            ],
            |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            },
        )
        .map_err(|error| format!("执行复制记忆查询失败：{error}"))?;

    let target_prefix = branch_memory_prefix(target_branch_id);
    for row in rows {
        let (
            actor_id,
            node_id,
            memory_type,
            memory_key,
            content,
            importance,
            is_compressed,
            is_permanent,
        ) = row.map_err(|error| format!("读取待复制记忆失败：{error}"))?;
        let new_key = remap_memory_key(
            memory_key.as_str(),
            source_branch_id,
            target_branch_id,
            target_prefix.as_str(),
        );
        connection
      .execute(
        r#"
        INSERT OR IGNORE INTO MemoryEntry (
          worldbookId, branchId, actorId, nodeId, type, memoryKey, content, importance, isCompressed, isPermanent, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
        "#,
        params![
          worldbook_id,
          target_branch_id,
          actor_id,
          node_id,
          memory_type,
          new_key,
          normalize_memory_content_branch(content.as_str(), target_branch_id)?,
          importance,
          is_compressed,
          is_permanent,
        ],
      )
      .map_err(|error| format!("复制记忆到新分支失败：{error}"))?;
    }

    Ok(())
}

fn remap_memory_key(
    source_key: &str,
    source_branch_id: i64,
    _target_branch_id: i64,
    target_prefix: &str,
) -> String {
    let source_prefix = branch_memory_prefix(source_branch_id);
    if source_key.starts_with(source_prefix.as_str()) {
        return source_key.replacen(source_prefix.as_str(), target_prefix, 1);
    }
    if source_key.starts_with("node-") {
        return format!("{target_prefix}{source_key}");
    }
    if source_key.starts_with("world-core-") || source_key.starts_with("playable-actor-") {
        return format!("{target_prefix}{source_key}");
    }
    if source_key.starts_with("summary-") {
        return format!("{target_prefix}{source_key}");
    }
    format!("{target_prefix}{source_key}")
}

fn normalize_memory_content_branch(content: &str, target_branch_id: i64) -> Result<String, String> {
    let mut value = serde_json::from_str::<Value>(content)
        .unwrap_or_else(|_| Value::String(content.to_string()));
    if let Value::Object(ref mut map) = value {
        map.insert(
            "branchId".to_string(),
            Value::Number(target_branch_id.into()),
        );
    }
    serde_json::to_string_pretty(&value).map_err(|error| format!("序列化分支记忆内容失败：{error}"))
}

fn get_snapshot_summary(
    connection: &Connection,
    snapshot_id: i64,
) -> Result<SnapshotSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT id, worldbookId, branchId, sourceNodeId, sourceStateId, title, description, createdAt
      FROM WorldbookSnapshot
      WHERE id = ?1
      "#,
            [snapshot_id],
            |row| {
                Ok(SnapshotSummaryDto {
                    id: row.get(0)?,
                    worldbook_id: row.get(1)?,
                    branch_id: row.get(2)?,
                    source_node_id: row.get(3)?,
                    source_state_id: row.get(4)?,
                    title: row.get(5)?,
                    description: row.get(6)?,
                    created_at: row.get(7)?,
                })
            },
        )
        .map_err(|error| format!("读取快照详情失败：{error}"))
}

fn get_branch_summary(connection: &Connection, branch_id: i64) -> Result<BranchSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT id, worldbookId, key, name, sourceSnapshotId, headNodeId, createdAt
      FROM NarrativeBranch
      WHERE id = ?1
      "#,
            [branch_id],
            |row| {
                Ok(BranchSummaryDto {
                    id: row.get(0)?,
                    worldbook_id: row.get(1)?,
                    key: row.get(2)?,
                    name: row.get(3)?,
                    source_snapshot_id: row.get(4)?,
                    head_node_id: row.get(5)?,
                    created_at: row.get(6)?,
                })
            },
        )
        .map_err(|error| format!("读取分支详情失败：{error}"))
}

fn trim_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

#[allow(dead_code)]
fn current_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}
