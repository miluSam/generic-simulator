use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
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

    let narrative_snapshot =
        build_narrative_snapshot(&transaction, input.worldbook_id, branch.id, source_node_id)?;
    let state_snapshot =
        build_state_snapshot(&transaction, input.worldbook_id, branch.id, source_state_id)?;
    let graph_snapshot = build_graph_snapshot(&transaction, input.worldbook_id, branch.id)?;
    let memory_snapshot = build_memory_snapshot(&transaction, input.worldbook_id, branch.id)?;

    transaction
    .execute(
      r#"
      INSERT INTO WorldbookSnapshot (
        worldbookId, branchId, sourceNodeId, sourceStateId, saveKind, title, description,
        narrativeSnapshot, stateSnapshot, graphSnapshot, memorySnapshot, createdAt
      )
      VALUES (?1, ?2, ?3, ?4, 'MANUAL', ?5, ?6, ?7, ?8, ?9, ?10, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
        branch.id,
        source_node_id,
        source_state_id,
        title,
        trim_optional_string(input.description),
        serde_json::to_string_pretty(&narrative_snapshot)
          .map_err(|error| format!("序列化叙事快照失败：{error}"))?,
        serde_json::to_string_pretty(&state_snapshot)
          .map_err(|error| format!("序列化状态快照失败：{error}"))?,
        serde_json::to_string_pretty(&graph_snapshot)
          .map_err(|error| format!("序列化图谱快照失败：{error}"))?,
        serde_json::to_string_pretty(&memory_snapshot)
          .map_err(|error| format!("序列化记忆快照失败：{error}"))?,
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
      SELECT worldbookId, branchId, sourceNodeId, sourceStateId, narrativeSnapshot, stateSnapshot, graphSnapshot, memorySnapshot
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
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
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

    if has_frozen_snapshot(&snapshot.4, &snapshot.5, &snapshot.6, &snapshot.7) {
        restore_state_snapshot_to_branch(&transaction, snapshot.0, branch_id, snapshot.5.as_deref())?;
        restore_memory_snapshot_to_branch(&transaction, snapshot.0, branch_id, snapshot.7.as_deref())?;
        restore_graph_snapshot_to_branch(&transaction, snapshot.0, branch_id, snapshot.6.as_deref())?;
        restore_narrative_snapshot_to_branch(&transaction, snapshot.0, branch_id, snapshot.4.as_deref())?;
    } else {
        if let Some(source_state_id) = snapshot.3 {
            clone_state_to_branch(&transaction, snapshot.0, branch_id, source_state_id)?;
        }
        clone_memories_to_branch(&transaction, snapshot.0, snapshot.1, branch_id)?;
        clone_state_graph_to_branch(&transaction, snapshot.0, snapshot.1, branch_id)?;
    }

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
        worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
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

fn has_frozen_snapshot(
    narrative_snapshot: &Option<String>,
    state_snapshot: &Option<String>,
    graph_snapshot: &Option<String>,
    memory_snapshot: &Option<String>,
) -> bool {
    narrative_snapshot.is_some()
        || state_snapshot.is_some()
        || graph_snapshot.is_some()
        || memory_snapshot.is_some()
}

fn build_narrative_snapshot(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    source_node_id: Option<i64>,
) -> Result<Value, String> {
    let Some(node_id) = source_node_id else {
        return Ok(json!({"node": null, "segment": null}));
    };

    let node = connection
        .query_row(
            r#"
            SELECT id, worldbookId, worldbookVersionId, parentId, actorId, nodeType, mode, status,
                   inputText, selectedChoice, choiceSet, planningData, stateDelta, createdAt, updatedAt
            FROM NarrativeNode
            WHERE id = ?1 AND worldbookId = ?2 AND branchId = ?3
            LIMIT 1
            "#,
            params![node_id, worldbook_id, branch_id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "worldbookId": row.get::<_, i64>(1)?,
                    "worldbookVersionId": row.get::<_, Option<i64>>(2)?,
                    "parentId": row.get::<_, Option<i64>>(3)?,
                    "actorId": row.get::<_, Option<i64>>(4)?,
                    "nodeType": row.get::<_, String>(5)?,
                    "mode": row.get::<_, String>(6)?,
                    "status": row.get::<_, String>(7)?,
                    "inputText": row.get::<_, Option<String>>(8)?,
                    "selectedChoice": row.get::<_, Option<String>>(9)?,
                    "choiceSet": parse_json_text(row.get::<_, Option<String>>(10)?),
                    "planningData": parse_json_text(row.get::<_, Option<String>>(11)?),
                    "stateDelta": parse_json_text(row.get::<_, Option<String>>(12)?),
                    "createdAt": row.get::<_, Option<String>>(13)?,
                    "updatedAt": row.get::<_, Option<String>>(14)?,
                }))
            },
        )
        .optional()
        .map_err(|error| format!("读取叙事快照节点失败：{error}"))?;

    let segment = connection
        .query_row(
            r#"
            SELECT prose, structured, createdAt, updatedAt
            FROM NarrativeSegment
            WHERE nodeId = ?1
            LIMIT 1
            "#,
            [node_id],
            |row| {
                Ok(json!({
                    "prose": row.get::<_, String>(0)?,
                    "structured": parse_json_text(row.get::<_, Option<String>>(1)?),
                    "createdAt": row.get::<_, Option<String>>(2)?,
                    "updatedAt": row.get::<_, Option<String>>(3)?,
                }))
            },
        )
        .optional()
        .map_err(|error| format!("读取叙事快照正文失败：{error}"))?;

    Ok(json!({
        "node": node,
        "segment": segment,
    }))
}

fn build_state_snapshot(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    source_state_id: Option<i64>,
) -> Result<Value, String> {
    let Some(state_id) = source_state_id else {
        return Ok(Value::Null);
    };

    connection
        .query_row(
            r#"
            SELECT id, worldbookId, worldbookVersionId, currentScene, currentTask, currentTime,
                   globalState, resourceState, createdAt, updatedAt
            FROM SimulationState
            WHERE id = ?1 AND worldbookId = ?2 AND branchId = ?3
            LIMIT 1
            "#,
            params![state_id, worldbook_id, branch_id],
            |row| {
                Ok(json!({
                    "id": row.get::<_, i64>(0)?,
                    "worldbookId": row.get::<_, i64>(1)?,
                    "worldbookVersionId": row.get::<_, Option<i64>>(2)?,
                    "currentScene": row.get::<_, Option<String>>(3)?,
                    "currentTask": row.get::<_, Option<String>>(4)?,
                    "currentTime": row.get::<_, Option<String>>(5)?,
                    "globalState": parse_json_text(row.get::<_, Option<String>>(6)?),
                    "resourceState": parse_json_text(row.get::<_, Option<String>>(7)?),
                    "createdAt": row.get::<_, Option<String>>(8)?,
                    "updatedAt": row.get::<_, Option<String>>(9)?,
                }))
            },
        )
        .map_err(|error| format!("读取模拟状态快照失败：{error}"))
}

fn build_graph_snapshot(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Value, String> {
    let mut entity_statement = connection
        .prepare(
            r#"
            SELECT id, entityType, entityKey, name, summary, status, payload, sourceNodeId, createdAt, updatedAt
            FROM SimulationEntity
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY id ASC
            "#,
        )
        .map_err(|error| format!("准备图谱实体快照失败：{error}"))?;
    let entities = entity_statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "entityType": row.get::<_, String>(1)?,
                "entityKey": row.get::<_, String>(2)?,
                "name": row.get::<_, String>(3)?,
                "summary": row.get::<_, Option<String>>(4)?,
                "status": row.get::<_, String>(5)?,
                "payload": parse_json_text(Some(row.get::<_, String>(6)?)),
                "sourceNodeId": row.get::<_, Option<i64>>(7)?,
                "createdAt": row.get::<_, Option<String>>(8)?,
                "updatedAt": row.get::<_, Option<String>>(9)?,
            }))
        })
        .map_err(|error| format!("执行图谱实体快照失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取图谱实体快照失败：{error}"))?;

    let mut state_statement = connection
        .prepare(
            r#"
            SELECT id, entityId, nodeId, stateKind, stateLabel, payload, causedBy, createdAt
            FROM SimulationEntityState
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY id ASC
            "#,
        )
        .map_err(|error| format!("准备图谱实体状态快照失败：{error}"))?;
    let entity_states = state_statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "entityId": row.get::<_, i64>(1)?,
                "nodeId": row.get::<_, Option<i64>>(2)?,
                "stateKind": row.get::<_, String>(3)?,
                "stateLabel": row.get::<_, Option<String>>(4)?,
                "payload": parse_json_text(Some(row.get::<_, String>(5)?)),
                "causedBy": row.get::<_, Option<String>>(6)?,
                "createdAt": row.get::<_, Option<String>>(7)?,
            }))
        })
        .map_err(|error| format!("执行图谱实体状态快照失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取图谱实体状态快照失败：{error}"))?;

    let mut relation_statement = connection
        .prepare(
            r#"
            SELECT id, fromEntityId, toEntityId, relationType, status, payload, sourceNodeId, createdAt, updatedAt
            FROM SimulationRelation
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY id ASC
            "#,
        )
        .map_err(|error| format!("准备图谱关系快照失败：{error}"))?;
    let relations = relation_statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "fromEntityId": row.get::<_, i64>(1)?,
                "toEntityId": row.get::<_, i64>(2)?,
                "relationType": row.get::<_, String>(3)?,
                "status": row.get::<_, String>(4)?,
                "payload": parse_json_text(Some(row.get::<_, String>(5)?)),
                "sourceNodeId": row.get::<_, Option<i64>>(6)?,
                "createdAt": row.get::<_, Option<String>>(7)?,
                "updatedAt": row.get::<_, Option<String>>(8)?,
            }))
        })
        .map_err(|error| format!("执行图谱关系快照失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取图谱关系快照失败：{error}"))?;

    Ok(json!({
        "entities": entities,
        "entityStates": entity_states,
        "relations": relations,
    }))
}

fn build_memory_snapshot(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Value, String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT actorId, nodeId, type, memoryKey, content, importance, isCompressed, isPermanent
            FROM MemoryEntry
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY id ASC
            "#,
        )
        .map_err(|error| format!("准备记忆快照失败：{error}"))?;
    let memories = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            Ok(json!({
                "actorId": row.get::<_, Option<i64>>(0)?,
                "nodeId": row.get::<_, Option<i64>>(1)?,
                "type": row.get::<_, String>(2)?,
                "memoryKey": row.get::<_, String>(3)?,
                "content": parse_json_text(Some(row.get::<_, String>(4)?)),
                "importance": row.get::<_, i64>(5)?,
                "isCompressed": row.get::<_, i64>(6)?,
                "isPermanent": row.get::<_, i64>(7)?,
            }))
        })
        .map_err(|error| format!("执行记忆快照失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取记忆快照失败：{error}"))?;

    Ok(json!({ "memories": memories }))
}

fn restore_state_snapshot_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    target_branch_id: i64,
    snapshot_text: Option<&str>,
) -> Result<(), String> {
    let Some(snapshot_text) = snapshot_text else {
        return Ok(());
    };
    let snapshot = parse_required_snapshot(snapshot_text, "状态快照")?;
    if snapshot.is_null() {
        return Ok(());
    }
    connection
        .execute(
            r#"
            INSERT INTO SimulationState (
              worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime,
              globalState, resourceState, createdAt, updatedAt
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            "#,
            params![
                worldbook_id,
                snapshot.get("worldbookVersionId").and_then(Value::as_i64),
                target_branch_id,
                snapshot.get("currentScene").and_then(Value::as_str),
                snapshot.get("currentTask").and_then(Value::as_str),
                snapshot.get("currentTime").and_then(Value::as_str),
                serde_json::to_string_pretty(snapshot.get("globalState").unwrap_or(&json!({})))
                    .map_err(|error| format!("序列化恢复全局状态失败：{error}"))?,
                serde_json::to_string_pretty(snapshot.get("resourceState").unwrap_or(&json!([])))
                    .map_err(|error| format!("序列化恢复资源状态失败：{error}"))?,
            ],
        )
        .map_err(|error| format!("从冻结快照恢复模拟状态失败：{error}"))?;
    Ok(())
}

fn restore_memory_snapshot_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    target_branch_id: i64,
    snapshot_text: Option<&str>,
) -> Result<(), String> {
    let Some(snapshot_text) = snapshot_text else {
        return Ok(());
    };
    let snapshot = parse_required_snapshot(snapshot_text, "记忆快照")?;
    let memories = snapshot
        .get("memories")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let target_prefix = branch_memory_prefix(target_branch_id);
    for memory in memories {
        let memory_type = memory.get("type").and_then(Value::as_str).unwrap_or("CONTEXT");
        let memory_key = memory.get("memoryKey").and_then(Value::as_str).unwrap_or("memory");
        let new_key = format!("{target_prefix}{memory_key}");
        let mut content = memory.get("content").cloned().unwrap_or(Value::Null);
        if let Value::Object(ref mut map) = content {
            map.insert("branchId".to_string(), Value::Number(target_branch_id.into()));
        }
        connection
            .execute(
                r#"
                INSERT OR IGNORE INTO MemoryEntry (
                  worldbookId, branchId, actorId, nodeId, type, memoryKey, content,
                  importance, isCompressed, isPermanent, createdAt, updatedAt
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                "#,
                params![
                    worldbook_id,
                    target_branch_id,
                    memory.get("actorId").and_then(Value::as_i64),
                    memory.get("nodeId").and_then(Value::as_i64),
                    memory_type,
                    new_key,
                    serde_json::to_string_pretty(&content)
                        .map_err(|error| format!("序列化恢复记忆失败：{error}"))?,
                    memory.get("importance").and_then(Value::as_i64).unwrap_or(0),
                    memory.get("isCompressed").and_then(Value::as_i64).unwrap_or(0),
                    memory.get("isPermanent").and_then(Value::as_i64).unwrap_or(0),
                ],
            )
            .map_err(|error| format!("从冻结快照恢复记忆失败：{error}"))?;
    }
    Ok(())
}

fn restore_graph_snapshot_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    target_branch_id: i64,
    snapshot_text: Option<&str>,
) -> Result<(), String> {
    let Some(snapshot_text) = snapshot_text else {
        return Ok(());
    };
    let snapshot = parse_required_snapshot(snapshot_text, "图谱快照")?;
    let mut id_map = std::collections::HashMap::<i64, i64>::new();

    for entity in snapshot
        .get("entities")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let old_id = entity
            .get("id")
            .and_then(Value::as_i64)
            .ok_or_else(|| "图谱快照实体缺少 id".to_string())?;
        connection
            .execute(
                r#"
                INSERT INTO SimulationEntity (
                  worldbookId, branchId, entityType, entityKey, name, summary, status, payload, sourceNodeId, createdAt, updatedAt
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                "#,
                params![
                    worldbook_id,
                    target_branch_id,
                    entity.get("entityType").and_then(Value::as_str).unwrap_or("UNKNOWN"),
                    entity.get("entityKey").and_then(Value::as_str).unwrap_or("unknown"),
                    entity.get("name").and_then(Value::as_str).unwrap_or("未命名实体"),
                    entity.get("summary").and_then(Value::as_str),
                    entity.get("status").and_then(Value::as_str).unwrap_or("ACTIVE"),
                    serde_json::to_string_pretty(entity.get("payload").unwrap_or(&json!({})))
                        .map_err(|error| format!("序列化恢复实体 payload 失败：{error}"))?,
                    entity.get("sourceNodeId").and_then(Value::as_i64),
                ],
            )
            .map_err(|error| format!("从冻结快照恢复实体失败：{error}"))?;
        id_map.insert(old_id, connection.last_insert_rowid());
    }

    for state in snapshot
        .get("entityStates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let old_entity_id = state
            .get("entityId")
            .and_then(Value::as_i64)
            .ok_or_else(|| "图谱快照实体状态缺少 entityId".to_string())?;
        let Some(new_entity_id) = id_map.get(&old_entity_id).copied() else {
            continue;
        };
        connection
            .execute(
                r#"
                INSERT INTO SimulationEntityState (
                  entityId, worldbookId, branchId, nodeId, stateKind, stateLabel, payload, causedBy, createdAt
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP)
                "#,
                params![
                    new_entity_id,
                    worldbook_id,
                    target_branch_id,
                    state.get("nodeId").and_then(Value::as_i64),
                    state.get("stateKind").and_then(Value::as_str).unwrap_or("RESTORED"),
                    state.get("stateLabel").and_then(Value::as_str),
                    serde_json::to_string_pretty(state.get("payload").unwrap_or(&json!({})))
                        .map_err(|error| format!("序列化恢复实体状态 payload 失败：{error}"))?,
                    state.get("causedBy").and_then(Value::as_str),
                ],
            )
            .map_err(|error| format!("从冻结快照恢复实体状态失败：{error}"))?;
    }

    for relation in snapshot
        .get("relations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let old_from_id = relation
            .get("fromEntityId")
            .and_then(Value::as_i64)
            .ok_or_else(|| "图谱快照关系缺少 fromEntityId".to_string())?;
        let old_to_id = relation
            .get("toEntityId")
            .and_then(Value::as_i64)
            .ok_or_else(|| "图谱快照关系缺少 toEntityId".to_string())?;
        let (Some(new_from_id), Some(new_to_id)) =
            (id_map.get(&old_from_id).copied(), id_map.get(&old_to_id).copied())
        else {
            continue;
        };
        connection
            .execute(
                r#"
                INSERT INTO SimulationRelation (
                  worldbookId, branchId, fromEntityId, toEntityId, relationType, status, payload, sourceNodeId, createdAt, updatedAt
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                "#,
                params![
                    worldbook_id,
                    target_branch_id,
                    new_from_id,
                    new_to_id,
                    relation.get("relationType").and_then(Value::as_str).unwrap_or("RELATED_TO"),
                    relation.get("status").and_then(Value::as_str).unwrap_or("ACTIVE"),
                    serde_json::to_string_pretty(relation.get("payload").unwrap_or(&json!({})))
                        .map_err(|error| format!("序列化恢复关系 payload 失败：{error}"))?,
                    relation.get("sourceNodeId").and_then(Value::as_i64),
                ],
            )
            .map_err(|error| format!("从冻结快照恢复关系失败：{error}"))?;
    }

    Ok(())
}

fn restore_narrative_snapshot_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    target_branch_id: i64,
    snapshot_text: Option<&str>,
) -> Result<(), String> {
    let Some(snapshot_text) = snapshot_text else {
        return Ok(());
    };
    let snapshot = parse_required_snapshot(snapshot_text, "叙事快照")?;
    let Some(node) = snapshot.get("node").filter(|value| !value.is_null()) else {
        return Ok(());
    };
    connection
        .execute(
            r#"
            INSERT INTO NarrativeNode (
              worldbookId, worldbookVersionId, parentId, actorId, branchId, nodeType, mode, status,
              inputText, selectedChoice, choiceSet, planningData, stateDelta, idempotencyKey, createdAt, updatedAt
            )
            VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            "#,
            params![
                worldbook_id,
                node.get("worldbookVersionId").and_then(Value::as_i64),
                node.get("actorId").and_then(Value::as_i64),
                target_branch_id,
                node.get("nodeType").and_then(Value::as_str).unwrap_or("SNAPSHOT"),
                node.get("mode").and_then(Value::as_str).unwrap_or("SNAPSHOT"),
                node.get("status").and_then(Value::as_str).unwrap_or("COMPLETED"),
                node.get("inputText").and_then(Value::as_str),
                node.get("selectedChoice").and_then(Value::as_str),
                serde_json::to_string_pretty(node.get("choiceSet").unwrap_or(&json!([])))
                    .map_err(|error| format!("序列化恢复选项失败：{error}"))?,
                serde_json::to_string_pretty(node.get("planningData").unwrap_or(&json!({})))
                    .map_err(|error| format!("序列化恢复规划数据失败：{error}"))?,
                serde_json::to_string_pretty(node.get("stateDelta").unwrap_or(&json!({})))
                    .map_err(|error| format!("序列化恢复状态变化失败：{error}"))?,
                format!("snapshot-restore:{worldbook_id}:{target_branch_id}:{}", current_millis()),
            ],
        )
        .map_err(|error| format!("从冻结快照恢复叙事节点失败：{error}"))?;
    let new_node_id = connection.last_insert_rowid();

    if let Some(segment) = snapshot.get("segment").filter(|value| !value.is_null()) {
        connection
            .execute(
                r#"
                INSERT INTO NarrativeSegment (nodeId, prose, structured, createdAt, updatedAt)
                VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                "#,
                params![
                    new_node_id,
                    segment.get("prose").and_then(Value::as_str).unwrap_or(""),
                    serde_json::to_string_pretty(segment.get("structured").unwrap_or(&json!({})))
                        .map_err(|error| format!("序列化恢复叙事结构失败：{error}"))?,
                ],
            )
            .map_err(|error| format!("从冻结快照恢复叙事正文失败：{error}"))?;
    }

    connection
        .execute(
            r#"UPDATE NarrativeBranch SET headNodeId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
            params![target_branch_id, new_node_id],
        )
        .map_err(|error| format!("更新恢复分支头节点失败：{error}"))?;

    Ok(())
}

fn parse_json_text(text: Option<String>) -> Value {
    text.and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .unwrap_or(Value::Null)
}

fn parse_required_snapshot(snapshot_text: &str, label: &str) -> Result<Value, String> {
    serde_json::from_str::<Value>(snapshot_text)
        .map_err(|error| format!("解析{label}失败：{error}"))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_branch_from_frozen_snapshot_without_later_source_pollution() {
        let connection = Connection::open_in_memory().expect("创建内存数据库");
        create_minimal_schema(&connection);
        seed_snapshot_fixture(&connection);

        let narrative_snapshot =
            build_narrative_snapshot(&connection, 1, 1, Some(10)).expect("创建叙事快照");
        let state_snapshot =
            build_state_snapshot(&connection, 1, 1, Some(20)).expect("创建状态快照");
        let graph_snapshot = build_graph_snapshot(&connection, 1, 1).expect("创建图谱快照");
        let memory_snapshot = build_memory_snapshot(&connection, 1, 1).expect("创建记忆快照");

        pollute_source_branch_after_snapshot(&connection);

        connection
            .execute(
                "INSERT INTO NarrativeBranch (id, worldbookId, key, name) VALUES (2, 1, 'branch-a', '分支 A')",
                [],
            )
            .expect("创建目标分支");
        restore_state_snapshot_to_branch(
            &connection,
            1,
            2,
            Some(&serde_json::to_string(&state_snapshot).expect("状态快照 JSON")),
        )
        .expect("恢复状态快照");
        restore_memory_snapshot_to_branch(
            &connection,
            1,
            2,
            Some(&serde_json::to_string(&memory_snapshot).expect("记忆快照 JSON")),
        )
        .expect("恢复记忆快照");
        restore_graph_snapshot_to_branch(
            &connection,
            1,
            2,
            Some(&serde_json::to_string(&graph_snapshot).expect("图谱快照 JSON")),
        )
        .expect("恢复图谱快照");
        restore_narrative_snapshot_to_branch(
            &connection,
            1,
            2,
            Some(&serde_json::to_string(&narrative_snapshot).expect("叙事快照 JSON")),
        )
        .expect("恢复叙事快照");

        let restored_scene: String = connection
            .query_row(
                "SELECT currentScene FROM SimulationState WHERE worldbookId = 1 AND branchId = 2 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("读取恢复场景");
        assert_eq!(restored_scene, "旧大厅");

        let polluted_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM SimulationEntity WHERE worldbookId = 1 AND branchId = 2 AND name LIKE '%未来%'",
                [],
                |row| row.get(0),
            )
            .expect("读取污染实体数量");
        assert_eq!(polluted_count, 0);

        let restored_actor_name: String = connection
            .query_row(
                "SELECT name FROM SimulationEntity WHERE worldbookId = 1 AND branchId = 2 AND entityKey = 'actor-1'",
                [],
                |row| row.get(0),
            )
            .expect("读取恢复角色");
        assert_eq!(restored_actor_name, "旧角色");

        let restored_memory_count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM MemoryEntry WHERE worldbookId = 1 AND branchId = 2 AND content LIKE '%旧记忆%'",
                [],
                |row| row.get(0),
            )
            .expect("读取恢复记忆");
        assert_eq!(restored_memory_count, 1);

        let head_node_id: i64 = connection
            .query_row(
                "SELECT headNodeId FROM NarrativeBranch WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .expect("读取恢复头节点");
        assert!(head_node_id > 10);
    }

    fn create_minimal_schema(connection: &Connection) {
        connection
            .execute_batch(
                r#"
                CREATE TABLE NarrativeBranch (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  key TEXT NOT NULL,
                  name TEXT NOT NULL,
                  sourceSnapshotId INTEGER,
                  headNodeId INTEGER,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE NarrativeNode (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  worldbookVersionId INTEGER,
                  parentId INTEGER,
                  actorId INTEGER,
                  branchId INTEGER,
                  nodeType TEXT NOT NULL,
                  mode TEXT NOT NULL,
                  status TEXT NOT NULL DEFAULT 'PENDING',
                  inputText TEXT,
                  selectedChoice TEXT,
                  choiceSet TEXT,
                  planningData TEXT,
                  stateDelta TEXT,
                  idempotencyKey TEXT UNIQUE,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE NarrativeSegment (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  nodeId INTEGER NOT NULL UNIQUE,
                  prose TEXT NOT NULL,
                  structured TEXT,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationState (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  worldbookVersionId INTEGER,
                  branchId INTEGER,
                  currentScene TEXT,
                  currentTask TEXT,
                  currentTime TEXT,
                  globalState TEXT,
                  resourceState TEXT,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationEntity (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  entityType TEXT NOT NULL,
                  entityKey TEXT NOT NULL,
                  name TEXT NOT NULL,
                  summary TEXT,
                  status TEXT NOT NULL DEFAULT 'ACTIVE',
                  payload TEXT NOT NULL DEFAULT '{}',
                  sourceNodeId INTEGER,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  UNIQUE(worldbookId, branchId, entityType, entityKey)
                );
                CREATE TABLE SimulationEntityState (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  entityId INTEGER NOT NULL,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  nodeId INTEGER,
                  stateKind TEXT NOT NULL,
                  stateLabel TEXT,
                  payload TEXT NOT NULL DEFAULT '{}',
                  causedBy TEXT,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE SimulationRelation (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER NOT NULL,
                  fromEntityId INTEGER NOT NULL,
                  toEntityId INTEGER NOT NULL,
                  relationType TEXT NOT NULL,
                  status TEXT NOT NULL DEFAULT 'ACTIVE',
                  payload TEXT NOT NULL DEFAULT '{}',
                  sourceNodeId INTEGER,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE MemoryEntry (
                  id INTEGER PRIMARY KEY AUTOINCREMENT,
                  worldbookId INTEGER NOT NULL,
                  branchId INTEGER,
                  actorId INTEGER,
                  nodeId INTEGER,
                  type TEXT NOT NULL,
                  memoryKey TEXT NOT NULL,
                  content TEXT NOT NULL,
                  importance INTEGER NOT NULL DEFAULT 0,
                  isCompressed INTEGER NOT NULL DEFAULT 0,
                  isPermanent INTEGER NOT NULL DEFAULT 0,
                  createdAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  updatedAt TEXT DEFAULT CURRENT_TIMESTAMP,
                  UNIQUE(worldbookId, type, memoryKey)
                );
                "#,
            )
            .expect("创建测试表");
    }

    fn seed_snapshot_fixture(connection: &Connection) {
        connection
            .execute(
                "INSERT INTO NarrativeBranch (id, worldbookId, key, name, headNodeId) VALUES (1, 1, 'main', '主线', 10)",
                [],
            )
            .expect("插入主分支");
        connection
            .execute(
                r#"INSERT INTO NarrativeNode (
                  id, worldbookId, worldbookVersionId, actorId, branchId, nodeType, mode, status,
                  selectedChoice, choiceSet, planningData, stateDelta, idempotencyKey
                ) VALUES (10, 1, 100, 1, 1, 'CHOICE', 'CHOICE', 'COMPLETED', '旧选择', '[]', '{}', '{}', 'old-node')"#,
                [],
            )
            .expect("插入旧节点");
        connection
            .execute(
                "INSERT INTO NarrativeSegment (nodeId, prose, structured) VALUES (10, '旧剧情', '{\"currentScene\":\"旧大厅\"}')",
                [],
            )
            .expect("插入旧正文");
        connection
            .execute(
                "INSERT INTO SimulationState (id, worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState) VALUES (20, 1, 100, 1, '旧大厅', '旧任务', '上午', '{}', '[]')",
                [],
            )
            .expect("插入旧状态");
        connection
            .execute(
                "INSERT INTO SimulationEntity (id, worldbookId, branchId, entityType, entityKey, name, payload) VALUES (30, 1, 1, 'ACTOR', 'actor-1', '旧角色', '{}')",
                [],
            )
            .expect("插入旧实体");
        connection
            .execute(
                "INSERT INTO SimulationEntityState (entityId, worldbookId, branchId, nodeId, stateKind, payload) VALUES (30, 1, 1, 10, 'ACTOR_RUNTIME', '{}')",
                [],
            )
            .expect("插入旧实体状态");
        connection
            .execute(
                "INSERT INTO MemoryEntry (worldbookId, branchId, actorId, nodeId, type, memoryKey, content, importance) VALUES (1, 1, 1, 10, 'RECENT_CONTEXT', 'branch-1-node-10', '{\"text\":\"旧记忆\"}', 80)",
                [],
            )
            .expect("插入旧记忆");
    }

    fn pollute_source_branch_after_snapshot(connection: &Connection) {
        connection
            .execute(
                "UPDATE SimulationEntity SET name = '未来污染角色' WHERE id = 30",
                [],
            )
            .expect("污染旧实体");
        connection
            .execute(
                "INSERT INTO SimulationEntity (worldbookId, branchId, entityType, entityKey, name, payload) VALUES (1, 1, 'ACTOR', 'actor-future', '未来新增角色', '{}')",
                [],
            )
            .expect("插入未来实体");
        connection
            .execute(
                "INSERT INTO SimulationState (worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState) VALUES (1, 100, 1, '未来地点', '未来任务', '下午', '{}', '[]')",
                [],
            )
            .expect("插入未来状态");
        connection
            .execute(
                "INSERT INTO MemoryEntry (worldbookId, branchId, actorId, nodeId, type, memoryKey, content, importance) VALUES (1, 1, 1, 11, 'RECENT_CONTEXT', 'branch-1-node-11', '{\"text\":\"未来记忆\"}', 80)",
                [],
            )
            .expect("插入未来记忆");
    }
}
