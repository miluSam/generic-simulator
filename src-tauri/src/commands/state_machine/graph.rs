use std::hash::{Hash, Hasher};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    commands::state_machine::schema::{
        validate_entity_status, validate_entity_type, validate_relation_type,
    },
    models::{InteractiveEntitySummaryDto, InteractiveRelationDto, SimulationStateGraphDto},
};

#[tauri::command]
pub fn get_simulation_state_graph(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<SimulationStateGraphDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let resolved_branch_id = resolve_branch_id(&connection, worldbook_id, branch_id)?;

    Ok(SimulationStateGraphDto {
        worldbook_id,
        branch_id: resolved_branch_id,
        entities: load_entities(&connection, worldbook_id, resolved_branch_id)?,
        relations: load_relations(&connection, worldbook_id, resolved_branch_id)?,
    })
}

pub(crate) fn sync_world_state_entities(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    playable_actor_id: i64,
    world_name: &str,
    world_summary: &str,
    playable_actor_name: &str,
    playable_actor_role: &str,
    playable_actor_biography: &str,
    current_scene: &str,
    current_task: &str,
) -> Result<(), String> {
    let world_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "WORLD",
        format!("world-{worldbook_id}"),
        world_name.to_string(),
        Some(world_summary.to_string()),
        "ACTIVE",
        json!({
          "worldbookId": worldbook_id,
          "summary": world_summary,
        }),
        None,
    )?;
    append_state_snapshot(
        connection,
        world_entity_id,
        worldbook_id,
        branch_id,
        None,
        "WORLD_BASELINE",
        Some("世界观初始化".to_string()),
        json!({
          "summary": world_summary,
        }),
        Some("worldbook_created".to_string()),
    )?;

    let actor_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "ACTOR",
        format!("actor-{playable_actor_id}"),
        playable_actor_name.to_string(),
        Some(format!("{playable_actor_role}：{playable_actor_biography}")),
        "ACTIVE",
        json!({
          "actorId": playable_actor_id,
          "role": playable_actor_role,
          "biography": playable_actor_biography,
          "isPlayable": true,
        }),
        None,
    )?;
    append_state_snapshot(
        connection,
        actor_entity_id,
        worldbook_id,
        branch_id,
        None,
        "ACTOR_BASELINE",
        Some("主控角色初始化".to_string()),
        json!({
          "role": playable_actor_role,
          "biography": playable_actor_biography,
        }),
        Some("worldbook_created".to_string()),
    )?;

    let location_entity_id = upsert_location_entity(
        connection,
        worldbook_id,
        branch_id,
        current_scene,
        Some("开场地点".to_string()),
        None,
    )?;
    append_state_snapshot(
        connection,
        location_entity_id,
        worldbook_id,
        branch_id,
        None,
        "LOCATION_BASELINE",
        Some("开场地点".to_string()),
        json!({
          "scene": current_scene,
        }),
        Some("worldbook_created".to_string()),
    )?;

    let task_entity_id = upsert_task_entity(
        connection,
        worldbook_id,
        branch_id,
        current_task,
        Some("开场任务".to_string()),
        None,
    )?;
    append_state_snapshot(
        connection,
        task_entity_id,
        worldbook_id,
        branch_id,
        None,
        "TASK_BASELINE",
        Some("开场任务".to_string()),
        json!({
          "task": current_task,
          "phase": "opening",
        }),
        Some("worldbook_created".to_string()),
    )?;

    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        actor_entity_id,
        "WORLD_CONTAINS",
        "ACTIVE",
        json!({
          "reason": "playable_actor",
        }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        location_entity_id,
        "WORLD_CONTAINS",
        "ACTIVE",
        json!({
          "reason": "initial_scene",
        }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        location_entity_id,
        task_entity_id,
        "LOCATION_HOSTS_TASK",
        "ACTIVE",
        json!({
          "kind": "opening",
        }),
        None,
    )?;
    reset_relation_family(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        "ACTOR_AT",
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        location_entity_id,
        "ACTOR_AT",
        "ACTIVE",
        json!({
          "scene": current_scene,
        }),
        None,
    )?;
    reset_relation_family(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        "ACTOR_FOCUS_ON",
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        task_entity_id,
        "ACTOR_FOCUS_ON",
        "ACTIVE",
        json!({
          "task": current_task,
        }),
        None,
    )?;
    ensure_minimum_interaction_graph(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        actor_entity_id,
        location_entity_id,
        current_scene,
    )?;

    Ok(())
}

fn ensure_minimum_interaction_graph(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    world_entity_id: i64,
    playable_actor_entity_id: i64,
    current_location_entity_id: i64,
    current_scene: &str,
) -> Result<(), String> {
    let nearby_name = build_nearby_location_name(current_scene);
    let nearby_location_id = upsert_location_entity(
        connection,
        worldbook_id,
        branch_id,
        nearby_name.as_str(),
        Some("起始地点附近可探索区域".to_string()),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        nearby_location_id,
        "WORLD_CONTAINS",
        "ACTIVE",
        json!({ "reason": "minimum_interaction_location" }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        current_location_entity_id,
        nearby_location_id,
        "LOCATION_CONNECTS",
        "ACTIVE",
        json!({ "kind": "nearby" }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        nearby_location_id,
        current_location_entity_id,
        "LOCATION_CONNECTS",
        "ACTIVE",
        json!({ "kind": "nearby_return" }),
        None,
    )?;

    let npc = load_first_supporting_actor(connection, worldbook_id)?;
    let (npc_key, npc_name, npc_summary, npc_payload) = match npc {
        Some(actor) => (
            format!("actor-{}", actor.id),
            actor.name,
            Some(format!("{}：{}", actor.role, actor.biography)),
            json!({
              "actorId": actor.id,
              "role": actor.role,
              "biography": actor.biography,
              "visibility": "VISIBLE",
              "interactionTags": ["可交谈"],
            }),
        ),
        None => (
            format!("actor-guide-{worldbook_id}"),
            "附近的人".to_string(),
            Some("一个可以提供当前地点线索的临时交互人物".to_string()),
            json!({
              "role": "线索人物",
              "biography": "系统为保证世界可交互而生成的基础人物",
              "visibility": "VISIBLE",
              "interactionTags": ["可交谈", "线索"],
            }),
        ),
    };
    let npc_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "ACTOR",
        npc_key,
        npc_name,
        npc_summary,
        "ACTIVE",
        npc_payload,
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        npc_entity_id,
        "WORLD_CONTAINS",
        "ACTIVE",
        json!({ "reason": "minimum_interaction_actor" }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        npc_entity_id,
        current_location_entity_id,
        "ACTOR_AT",
        "ACTIVE",
        json!({ "reason": "initial_scene_actor" }),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        playable_actor_entity_id,
        npc_entity_id,
        "ACTOR_RELATION",
        "ACTIVE",
        json!({ "kind": "initial_contact", "label": "可交互" }),
        None,
    )?;
    Ok(())
}

struct SupportingActorSeed {
    id: i64,
    name: String,
    role: String,
    biography: String,
}

fn load_first_supporting_actor(
    connection: &Connection,
    worldbook_id: i64,
) -> Result<Option<SupportingActorSeed>, String> {
    connection
        .query_row(
            r#"
            SELECT id, name, role, biography
            FROM Actor
            WHERE worldbookId = ?1 AND isPlayable = 0
            ORDER BY id ASC
            LIMIT 1
            "#,
            [worldbook_id],
            |row| {
                Ok(SupportingActorSeed {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    role: row.get(2)?,
                    biography: row.get(3)?,
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取配角初始化信息失败：{error}"))
}

fn build_nearby_location_name(current_scene: &str) -> String {
    let scene = current_scene.trim();
    if scene.is_empty() || scene == "主场景" {
        "附近区域".to_string()
    } else {
        format!("{scene}附近")
    }
}

pub(crate) fn sync_narrative_state_entities(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    node_id: i64,
    actor_id: i64,
    actor_name: &str,
    current_scene: &str,
    current_task: &str,
    action_text: &str,
    summary: &str,
) -> Result<(), String> {
    let actor_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "ACTOR",
        format!("actor-{actor_id}"),
        actor_name.to_string(),
        Some(summary.to_string()),
        "ACTIVE",
        json!({
          "actorId": actor_id,
          "lastAction": action_text,
          "lastSummary": summary,
          "currentScene": current_scene,
          "currentTask": current_task,
        }),
        Some(node_id),
    )?;
    append_state_snapshot(
        connection,
        actor_entity_id,
        worldbook_id,
        branch_id,
        Some(node_id),
        "ACTOR_RUNTIME",
        Some("角色状态推进".to_string()),
        json!({
          "lastAction": action_text,
          "currentScene": current_scene,
          "currentTask": current_task,
          "summary": summary,
        }),
        Some("narrative_turn".to_string()),
    )?;

    let location_entity_id = upsert_location_entity(
        connection,
        worldbook_id,
        branch_id,
        current_scene,
        Some(summary.to_string()),
        Some(node_id),
    )?;
    append_state_snapshot(
        connection,
        location_entity_id,
        worldbook_id,
        branch_id,
        Some(node_id),
        "LOCATION_RUNTIME",
        Some("地点状态推进".to_string()),
        json!({
          "scene": current_scene,
          "summary": summary,
          "trigger": action_text,
        }),
        Some("narrative_turn".to_string()),
    )?;

    let task_entity_id = upsert_task_entity(
        connection,
        worldbook_id,
        branch_id,
        current_task,
        Some(summary.to_string()),
        Some(node_id),
    )?;
    append_state_snapshot(
        connection,
        task_entity_id,
        worldbook_id,
        branch_id,
        Some(node_id),
        "TASK_RUNTIME",
        Some("任务状态推进".to_string()),
        json!({
          "task": current_task,
          "summary": summary,
          "trigger": action_text,
        }),
        Some("narrative_turn".to_string()),
    )?;

    reset_relation_family(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        "ACTOR_AT",
        Some(node_id),
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        location_entity_id,
        "ACTOR_AT",
        "ACTIVE",
        json!({
          "scene": current_scene,
          "sourceNodeId": node_id,
        }),
        Some(node_id),
    )?;
    reset_relation_family(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        "ACTOR_FOCUS_ON",
        Some(node_id),
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        task_entity_id,
        "ACTOR_FOCUS_ON",
        "ACTIVE",
        json!({
          "task": current_task,
          "sourceNodeId": node_id,
        }),
        Some(node_id),
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        location_entity_id,
        task_entity_id,
        "LOCATION_HOSTS_TASK",
        "ACTIVE",
        json!({
          "summary": summary,
          "sourceNodeId": node_id,
        }),
        Some(node_id),
    )?;

    Ok(())
}

pub(crate) fn clone_state_graph_to_branch(
    connection: &Connection,
    worldbook_id: i64,
    source_branch_id: i64,
    target_branch_id: i64,
) -> Result<(), String> {
    let entities = load_entities(connection, worldbook_id, source_branch_id)?;
    let relations = load_relations(connection, worldbook_id, source_branch_id)?;

    for entity in entities {
        let new_entity_id = upsert_entity(
            connection,
            worldbook_id,
            target_branch_id,
            entity.entity_type.as_str(),
            entity.entity_key.clone(),
            entity.name.clone(),
            entity.summary.clone(),
            entity.status.as_str(),
            entity.payload.clone(),
            None,
        )?;

        let mut statement = connection
            .prepare(
                r#"
                SELECT stateKind, stateLabel, payload, causedBy
                FROM SimulationEntityState
                WHERE entityId = ?1
                ORDER BY createdAt ASC, id ASC
                "#,
            )
            .map_err(|error| format!("准备复制实体状态查询失败：{error}"))?;
        let rows = statement
            .query_map([entity.id], |row| {
                let payload_text: String = row.get(2)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    serde_json::from_str::<Value>(&payload_text)
                        .unwrap_or_else(|_| Value::String(payload_text)),
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|error| format!("执行复制实体状态查询失败：{error}"))?;

        for row in rows {
            let (state_kind, state_label, payload, caused_by) =
                row.map_err(|error| format!("读取待复制实体状态失败：{error}"))?;
            append_state_snapshot(
                connection,
                new_entity_id,
                worldbook_id,
                target_branch_id,
                None,
                state_kind.as_str(),
                state_label,
                payload,
                caused_by,
            )?;
        }
    }

    for relation in relations {
        let from_entity_key = connection
            .query_row(
                r#"SELECT entityType, entityKey FROM SimulationEntity WHERE id = ?1 LIMIT 1"#,
                [relation.from_entity_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .map_err(|error| format!("读取源关系起点失败：{error}"))?;
        let to_entity_key = connection
            .query_row(
                r#"SELECT entityType, entityKey FROM SimulationEntity WHERE id = ?1 LIMIT 1"#,
                [relation.to_entity_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .map_err(|error| format!("读取源关系终点失败：{error}"))?;
        let new_from_entity_id = find_entity_id(
            connection,
            worldbook_id,
            target_branch_id,
            from_entity_key.0.as_str(),
            from_entity_key.1.as_str(),
        )?
        .ok_or_else(|| "复制关系时缺少起点实体".to_string())?;
        let new_to_entity_id = find_entity_id(
            connection,
            worldbook_id,
            target_branch_id,
            to_entity_key.0.as_str(),
            to_entity_key.1.as_str(),
        )?
        .ok_or_else(|| "复制关系时缺少终点实体".to_string())?;
        upsert_relation(
            connection,
            worldbook_id,
            target_branch_id,
            new_from_entity_id,
            new_to_entity_id,
            relation.relation_type.as_str(),
            relation.status.as_str(),
            relation.payload.clone(),
            None,
        )?;
    }

    Ok(())
}

/// LLM 产出的状态变更提案。由 narrative 或 world runtime 生成，系统校验后落库。
/// 提案包含：实体创建/更新、关系变更、状态转换。
/// 所有提案需经过 WorldStateSchema 校验才能生效。
pub(crate) fn apply_state_change_proposal(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    node_id: i64,
    worldbook_version_id: Option<i64>,
    proposal: &Value,
) -> Result<ApplyProposalResult, String> {
    let mut result = ApplyProposalResult {
        entities_created: 0,
        entities_updated: 0,
        relations_created: 0,
        relations_removed: 0,
        rejected: Vec::new(),
    };

    // 处理实体变更提案
    if let Some(entities) = proposal.get("entities").and_then(Value::as_array) {
        for entity_proposal in entities {
            let entity_type = entity_proposal
                .get("entityType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let entity_key = entity_proposal
                .get("entityKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let name = entity_proposal
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let status = entity_proposal
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("ACTIVE")
                .trim()
                .to_uppercase();

            if entity_type.is_empty() || entity_key.is_empty() || name.is_empty() {
                result
                    .rejected
                    .push("实体提案缺少必要字段 (entityType/entityKey/name)".to_string());
                continue;
            }

            // 校验 entity type
            if !validate_entity_type(connection, worldbook_version_id, &entity_type) {
                result
                    .rejected
                    .push(format!("不合法的实体类型: {entity_type}"));
                continue;
            }

            // 校验 status
            if !validate_entity_status(connection, worldbook_version_id, &entity_type, &status) {
                result
                    .rejected
                    .push(format!("不合法的实体状态: {entity_type}.{status}"));
                continue;
            }

            let summary = entity_proposal
                .get("summary")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string());
            let payload = entity_proposal
                .get("payload")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let existing = find_entity_id(
                connection,
                worldbook_id,
                branch_id,
                &entity_type,
                &entity_key,
            )?;

            let entity_id = upsert_entity(
                connection,
                worldbook_id,
                branch_id,
                &entity_type,
                entity_key,
                name,
                summary.clone(),
                &status,
                payload.clone(),
                Some(node_id),
            )?;

            let state_kind = format!("{entity_type}_RUNTIME");
            append_state_snapshot(
                connection,
                entity_id,
                worldbook_id,
                branch_id,
                Some(node_id),
                &state_kind,
                summary,
                payload,
                Some("llm_proposal".to_string()),
            )?;

            if existing.is_some() {
                result.entities_updated += 1;
            } else {
                result.entities_created += 1;
            }
        }
    }

    // 处理关系变更提案
    if let Some(relations) = proposal.get("relations").and_then(Value::as_array) {
        for relation_proposal in relations {
            let relation_type = relation_proposal
                .get("relationType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let from_key = relation_proposal
                .get("fromEntityKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let from_type = relation_proposal
                .get("fromEntityType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let to_key = relation_proposal
                .get("toEntityKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let to_type = relation_proposal
                .get("toEntityType")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let status = relation_proposal
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("ACTIVE")
                .trim()
                .to_uppercase();

            if relation_type.is_empty() || from_key.is_empty() || to_key.is_empty() {
                result.rejected.push("关系提案缺少必要字段".to_string());
                continue;
            }

            // 校验 relation type
            if !validate_relation_type(connection, worldbook_version_id, &relation_type) {
                result
                    .rejected
                    .push(format!("不合法的关系类型: {relation_type}"));
                continue;
            }

            let from_entity_id =
                find_entity_id(connection, worldbook_id, branch_id, &from_type, &from_key)?;
            let to_entity_id =
                find_entity_id(connection, worldbook_id, branch_id, &to_type, &to_key)?;

            let (Some(from_id), Some(to_id)) = (from_entity_id, to_entity_id) else {
                result.rejected.push(format!(
                    "关系端点实体不存在: {from_type}:{from_key} -> {to_type}:{to_key}"
                ));
                continue;
            };

            let payload = relation_proposal
                .get("payload")
                .cloned()
                .unwrap_or_else(|| json!({}));

            if status == "REMOVED" || status == "INACTIVE" {
                // 删除关系
                connection
                    .execute(
                        r#"
                        UPDATE SimulationRelation
                        SET status = ?6, updatedAt = CURRENT_TIMESTAMP
                        WHERE worldbookId = ?1 AND branchId = ?2
                          AND fromEntityId = ?3 AND toEntityId = ?4 AND relationType = ?5
                        "#,
                        params![
                            worldbook_id,
                            branch_id,
                            from_id,
                            to_id,
                            relation_type,
                            status
                        ],
                    )
                    .map_err(|error| format!("移除关系失败：{error}"))?;
                result.relations_removed += 1;
            } else {
                upsert_relation(
                    connection,
                    worldbook_id,
                    branch_id,
                    from_id,
                    to_id,
                    &relation_type,
                    &status,
                    payload,
                    Some(node_id),
                )?;
                result.relations_created += 1;
            }
        }
    }

    Ok(result)
}

#[derive(Debug, Clone)]
pub(crate) struct ApplyProposalResult {
    pub entities_created: i64,
    pub entities_updated: i64,
    pub relations_created: i64,
    pub relations_removed: i64,
    pub rejected: Vec<String>,
}

pub(crate) fn load_entities(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Vec<InteractiveEntitySummaryDto>, String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT
              se.id,
              se.worldbookId,
              se.branchId,
              se.entityType,
              se.entityKey,
              se.name,
              se.summary,
              se.status,
              se.payload,
              (
                SELECT ses.stateKind
                FROM SimulationEntityState ses
                WHERE ses.entityId = se.id
                ORDER BY ses.createdAt DESC, ses.id DESC
                LIMIT 1
              ) AS lastStateKind,
              (
                SELECT ses.stateLabel
                FROM SimulationEntityState ses
                WHERE ses.entityId = se.id
                ORDER BY ses.createdAt DESC, ses.id DESC
                LIMIT 1
              ) AS lastStateLabel,
              se.updatedAt
            FROM SimulationEntity se
            WHERE se.worldbookId = ?1 AND se.branchId = ?2
            ORDER BY se.updatedAt DESC, se.id DESC
            "#,
        )
        .map_err(|error| format!("准备交互实体查询失败：{error}"))?;

    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            let payload_text: String = row.get(8)?;
            Ok(InteractiveEntitySummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                branch_id: row.get(2)?,
                entity_type: row.get(3)?,
                entity_key: row.get(4)?,
                name: row.get(5)?,
                summary: row.get(6)?,
                status: row.get(7)?,
                payload: serde_json::from_str::<Value>(&payload_text)
                    .unwrap_or_else(|_| Value::String(payload_text)),
                last_state_kind: row.get(9)?,
                last_state_label: row.get(10)?,
                updated_at: row.get(11)?,
            })
        })
        .map_err(|error| format!("执行交互实体查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取交互实体失败：{error}"))
}

pub(crate) fn load_relations(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Vec<InteractiveRelationDto>, String> {
    let mut statement = connection
        .prepare(
            r#"
            SELECT id, fromEntityId, toEntityId, relationType, status, payload, updatedAt
            FROM SimulationRelation
            WHERE worldbookId = ?1 AND branchId = ?2
            ORDER BY updatedAt DESC, id DESC
            "#,
        )
        .map_err(|error| format!("准备交互关系查询失败：{error}"))?;

    let rows = statement
        .query_map(params![worldbook_id, branch_id], |row| {
            let payload_text: String = row.get(5)?;
            Ok(InteractiveRelationDto {
                id: row.get(0)?,
                from_entity_id: row.get(1)?,
                to_entity_id: row.get(2)?,
                relation_type: row.get(3)?,
                status: row.get(4)?,
                payload: serde_json::from_str::<Value>(&payload_text)
                    .unwrap_or_else(|_| Value::String(payload_text)),
                updated_at: row.get(6)?,
            })
        })
        .map_err(|error| format!("执行交互关系查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取交互关系失败：{error}"))
}

fn upsert_location_entity(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    scene_name: &str,
    summary: Option<String>,
    source_node_id: Option<i64>,
) -> Result<i64, String> {
    upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "LOCATION",
        stable_text_key("location", scene_name),
        scene_name.to_string(),
        summary.clone(),
        "ACTIVE",
        json!({
          "scene": scene_name,
          "summary": summary,
        }),
        source_node_id,
    )
}

fn upsert_task_entity(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    task_name: &str,
    summary: Option<String>,
    source_node_id: Option<i64>,
) -> Result<i64, String> {
    upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "TASK",
        stable_text_key("task", task_name),
        task_name.to_string(),
        summary.clone(),
        "ACTIVE",
        json!({
          "task": task_name,
          "summary": summary,
        }),
        source_node_id,
    )
}

fn upsert_entity(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    entity_type: &str,
    entity_key: String,
    name: String,
    summary: Option<String>,
    status: &str,
    payload: Value,
    source_node_id: Option<i64>,
) -> Result<i64, String> {
    connection
        .execute(
            r#"
            INSERT INTO SimulationEntity (
              worldbookId, branchId, entityType, entityKey, name, summary, status, payload, sourceNodeId, createdAt, updatedAt
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(worldbookId, branchId, entityType, entityKey) DO UPDATE SET
              name = excluded.name,
              summary = excluded.summary,
              status = excluded.status,
              payload = excluded.payload,
              sourceNodeId = COALESCE(excluded.sourceNodeId, SimulationEntity.sourceNodeId),
              updatedAt = CURRENT_TIMESTAMP
            "#,
            params![
                worldbook_id,
                branch_id,
                entity_type,
                entity_key.as_str(),
                name.as_str(),
                summary.as_deref(),
                status,
                serde_json::to_string_pretty(&payload)
                    .map_err(|error| format!("序列化交互实体载荷失败：{error}"))?,
                source_node_id,
            ],
        )
        .map_err(|error| format!("写入交互实体失败：{error}"))?;

    find_entity_id(
        connection,
        worldbook_id,
        branch_id,
        entity_type,
        entity_key.as_str(),
    )?
    .ok_or_else(|| "交互实体写入后读取失败".to_string())
}

fn append_state_snapshot(
    connection: &Connection,
    entity_id: i64,
    worldbook_id: i64,
    branch_id: i64,
    node_id: Option<i64>,
    state_kind: &str,
    state_label: Option<String>,
    payload: Value,
    caused_by: Option<String>,
) -> Result<(), String> {
    connection
        .execute(
            r#"
            INSERT INTO SimulationEntityState (
              entityId, worldbookId, branchId, nodeId, stateKind, stateLabel, payload, causedBy, createdAt
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP)
            "#,
            params![
                entity_id,
                worldbook_id,
                branch_id,
                node_id,
                state_kind,
                state_label.as_deref(),
                serde_json::to_string_pretty(&payload)
                    .map_err(|error| format!("序列化状态快照失败：{error}"))?,
                caused_by.as_deref(),
            ],
        )
        .map_err(|error| format!("写入状态快照失败：{error}"))?;
    Ok(())
}

fn upsert_relation(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    from_entity_id: i64,
    to_entity_id: i64,
    relation_type: &str,
    status: &str,
    payload: Value,
    source_node_id: Option<i64>,
) -> Result<(), String> {
    connection
        .execute(
            r#"
            INSERT INTO SimulationRelation (
              worldbookId, branchId, fromEntityId, toEntityId, relationType, status, payload, sourceNodeId, createdAt, updatedAt
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(worldbookId, branchId, fromEntityId, toEntityId, relationType) DO UPDATE SET
              status = excluded.status,
              payload = excluded.payload,
              sourceNodeId = COALESCE(excluded.sourceNodeId, SimulationRelation.sourceNodeId),
              updatedAt = CURRENT_TIMESTAMP
            "#,
            params![
                worldbook_id,
                branch_id,
                from_entity_id,
                to_entity_id,
                relation_type,
                status,
                serde_json::to_string_pretty(&payload)
                    .map_err(|error| format!("序列化交互关系载荷失败：{error}"))?,
                source_node_id,
            ],
        )
        .map_err(|error| format!("写入交互关系失败：{error}"))?;
    Ok(())
}

fn reset_relation_family(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    from_entity_id: i64,
    relation_type: &str,
    source_node_id: Option<i64>,
) -> Result<(), String> {
    connection
        .execute(
            r#"
            UPDATE SimulationRelation
            SET status = 'INACTIVE',
                sourceNodeId = COALESCE(?5, sourceNodeId),
                updatedAt = CURRENT_TIMESTAMP
            WHERE worldbookId = ?1
              AND branchId = ?2
              AND fromEntityId = ?3
              AND relationType = ?4
            "#,
            params![
                worldbook_id,
                branch_id,
                from_entity_id,
                relation_type,
                source_node_id,
            ],
        )
        .map_err(|error| format!("重置关系族失败：{error}"))?;
    Ok(())
}

fn find_entity_id(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    entity_type: &str,
    entity_key: &str,
) -> Result<Option<i64>, String> {
    connection
        .query_row(
            r#"
            SELECT id
            FROM SimulationEntity
            WHERE worldbookId = ?1 AND branchId = ?2 AND entityType = ?3 AND entityKey = ?4
            LIMIT 1
            "#,
            params![worldbook_id, branch_id, entity_type, entity_key],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取交互实体 ID 失败：{error}"))
}

pub(crate) fn resolve_branch_id(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<i64, String> {
    if let Some(id) = branch_id {
        return Ok(id);
    }

    connection
        .query_row(
            r#"SELECT activeBranchId FROM Worldbook WHERE id = ?1 LIMIT 1"#,
            [worldbook_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界活动分支失败：{error}"))?
        .flatten()
        .ok_or_else(|| "世界活动分支不存在".to_string())
}

fn stable_text_key(prefix: &str, value: &str) -> String {
    let normalized = value.trim().to_lowercase();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    normalized.hash(&mut hasher);
    format!("{prefix}-{:x}", hasher.finish())
}
