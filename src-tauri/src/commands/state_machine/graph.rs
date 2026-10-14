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
    include_authoring_details: Option<bool>,
) -> Result<SimulationStateGraphDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let resolved_branch_id = resolve_branch_id(&connection, worldbook_id, branch_id)?;

    Ok(SimulationStateGraphDto {
        worldbook_id,
        branch_id: resolved_branch_id,
        entities: load_entities(&connection, worldbook_id, resolved_branch_id)?
            .into_iter()
            .map(|mut entity| {
                if include_authoring_details != Some(true) {
                    entity.payload = player_answer_projection(&entity.payload);
                }
                entity
            })
            .collect(),
        relations: load_relations(&connection, worldbook_id, resolved_branch_id)?,
    })
}

/// Preserve legacy graph fields used by the journal, while keeping new future
/// answers and frozen author proofs out of the ordinary player response. The
/// explicit advanced graph inspector may request the stored authoring detail.
fn player_answer_projection(payload: &Value) -> Value {
    let mut safe = payload.clone();
    let earned = crate::services::story_progression::completed_story_resolution(payload)
        .and_then(|resolution| resolution.get("answer").cloned());
    if let Some(progression) = safe.get_mut("progression").and_then(Value::as_object_mut) {
        progression.remove("answerPriorEvidence");
        if let Some(chapter) = progression
            .get_mut("chapter")
            .and_then(Value::as_object_mut)
        {
            chapter.remove("answer");
        }
        if let Some(resolution) = progression
            .get_mut("chapterResolution")
            .and_then(Value::as_object_mut)
        {
            resolution.remove("answer");
            if let Some(answer) = earned {
                resolution.insert("answer".into(), answer);
            }
        }
    }
    safe
}

#[cfg(test)]
#[test]
fn player_graph_hides_future_answers_and_unverified_frozen_proofs() {
    let original = json!({"description":"公开任务", "progression":{
        "chapter":{"question":"编号是什么？","resolution":"旧归纳字段","nextHook":"旧线索",
            "answer":{"version":1,"status":"ANSWERED","values":[{"value":"PRIVATE-NUMBER"}]}},
        "answerPriorEvidence":[{"payload":"PRIVATE-PROOF"}],
        "chapterResolution":{"summary":"保留旧摘要","answer":{"value":"UNVERIFIED-ANSWER"}}
    }});
    let safe = player_answer_projection(&original);
    assert!(safe["progression"]["chapter"].get("answer").is_none());
    assert!(safe["progression"].get("answerPriorEvidence").is_none());
    assert!(safe["progression"]["chapterResolution"]
        .get("answer")
        .is_none());
    assert_eq!(safe["progression"]["chapter"]["resolution"], "旧归纳字段");
    assert_eq!(
        safe["progression"]["chapterResolution"]["summary"],
        "保留旧摘要"
    );
    assert!(original.to_string().contains("PRIVATE-PROOF"));
}

pub(crate) fn sync_world_state_entities(
    connection: &Connection,
    worldbook_id: i64,
    worldbook_version_id: i64,
    branch_id: i64,
    playable_actor_id: i64,
    world_name: &str,
    world_summary: &str,
    playable_actor_name: &str,
    playable_actor_role: &str,
    playable_actor_biography: &str,
    current_scene: &str,
    current_task: &str,
    seed: &crate::services::world_seed::WorldSeed,
) -> Result<(), String> {
    if worldbook_version_id <= 0 {
        return Err("初始世界状态缺少有效的世界模板版本来源".into());
    }
    // Initial authored data is never replayed over a running/restored branch.
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM SimulationEntity WHERE worldbookId = ?1 AND branchId = ?2)",
        params![worldbook_id, branch_id], |row| row.get(0),
    ).map_err(|error| format!("检查初始图谱失败：{error}"))?;
    if exists {
        return Err("分支已有状态，不能用世界模板重新初始化；请新建世界或从存档恢复".into());
    }
    let world_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "WORLD",
        format!("world-{worldbook_id}"),
        world_name.into(),
        Some(world_summary.into()),
        "ACTIVE",
        json!({"worldbookId":worldbook_id,"summary":world_summary,
            "initialGraphVersion":if seed.structured { 1 } else { 0 }}),
        None,
    )?;
    append_initial_snapshot(
        connection,
        world_entity_id,
        worldbook_id,
        branch_id,
        "WORLD_BASELINE",
    )?;
    let playable_profile = connection
        .query_row(
            "SELECT profile FROM Actor WHERE id = ?1 AND worldbookId = ?2",
            params![playable_actor_id, worldbook_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取主角初始化资料失败：{error}"))?
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let actor_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "ACTOR",
        format!("actor-{playable_actor_id}"),
        playable_actor_name.into(),
        Some(format!("{playable_actor_role}：{playable_actor_biography}")),
        "ACTIVE",
        json!({"actorId":playable_actor_id,"role":playable_actor_role,"biography":playable_actor_biography,
            "profile":playable_profile,"isPlayable":true,"inventoryInitialized":true,
            "attributes":seed.actor_attributes.get(playable_actor_name).cloned().unwrap_or_else(||json!({}))}),
        None,
    )?;
    append_initial_snapshot(
        connection,
        actor_entity_id,
        worldbook_id,
        branch_id,
        "ACTOR_BASELINE",
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        world_entity_id,
        actor_entity_id,
        "WORLD_CONTAINS",
        "ACTIVE",
        json!({"reason":"playable_actor"}),
        None,
    )?;
    let mut location_ids = std::collections::HashMap::new();
    for location in &seed.locations {
        let mut payload = location.payload.clone();
        payload["scene"] = json!(location.name);
        payload["unlocked"] = json!(location.unlocked);
        // Edges are canonical. Do not leave unchecked display-name fallbacks in payload.
        if let Some(object) = payload.as_object_mut() {
            object.remove("connections");
            object.remove("connectedLocationKeys");
            object.remove("connectedLocationNames");
        }
        let id = upsert_entity(
            connection,
            worldbook_id,
            branch_id,
            "LOCATION",
            stable_text_key("location", &location.name),
            location.name.clone(),
            location.description.clone(),
            if location.unlocked {
                "ACTIVE"
            } else {
                "LOCKED"
            },
            payload,
            None,
        )?;
        location_ids.insert(location.name.clone(), id);
        append_initial_snapshot(connection, id, worldbook_id, branch_id, "LOCATION_BASELINE")?;
        upsert_relation(
            connection,
            worldbook_id,
            branch_id,
            world_entity_id,
            id,
            "WORLD_CONTAINS",
            "ACTIVE",
            json!({"reason":"authored_location"}),
            None,
        )?;
    }
    for location in &seed.locations {
        for target in &location.connections {
            let from = *location_ids
                .get(&location.name)
                .ok_or_else(|| "初始路线缺少起点".to_string())?;
            let to = *location_ids
                .get(target)
                .ok_or_else(|| "初始路线缺少终点".to_string())?;
            for (from, to) in [(from, to), (to, from)] {
                upsert_relation(
                    connection,
                    worldbook_id,
                    branch_id,
                    from,
                    to,
                    "LOCATION_CONNECTS",
                    "ACTIVE",
                    json!({"kind":"authored_route"}),
                    None,
                )?;
            }
        }
    }
    let current_location = *location_ids
        .get(current_scene)
        .ok_or_else(|| "初始图谱缺少开场地点".to_string())?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        current_location,
        "ACTOR_AT",
        "ACTIVE",
        json!({"scene":current_scene}),
        None,
    )?;
    let mut actor_ids = std::collections::HashMap::new();
    actor_ids.insert(playable_actor_name.to_string(), actor_entity_id);
    for actor in load_supporting_actors(connection, worldbook_id)? {
        let location = seed.actor_locations.get(&actor.name);
        let payload = json!({"actorId":actor.id,"role":actor.role,"biography":actor.biography,"profile":actor.profile,
            "isPlayable":false,"inventoryInitialized":true,"visibility":"VISIBLE","interactionTags":["可交谈"],
            "attributes":seed.actor_attributes.get(&actor.name).cloned().unwrap_or_else(||json!({})),
            "initialPlacement":if location.is_some() {"AUTHORED"} else {"UNSPECIFIED"}});
        let id = upsert_entity(
            connection,
            worldbook_id,
            branch_id,
            "ACTOR",
            format!("actor-{}", actor.id),
            actor.name.clone(),
            Some(format!("{}：{}", actor.role, actor.biography)),
            "ACTIVE",
            payload,
            None,
        )?;
        actor_ids.insert(actor.name.clone(), id);
        append_initial_snapshot(connection, id, worldbook_id, branch_id, "ACTOR_BASELINE")?;
        upsert_relation(
            connection,
            worldbook_id,
            branch_id,
            world_entity_id,
            id,
            "WORLD_CONTAINS",
            "ACTIVE",
            json!({"reason":"authored_actor"}),
            None,
        )?;
        if let Some(location_name) = location {
            let location_id = *location_ids
                .get(location_name)
                .ok_or_else(|| "配角初始位置不存在".to_string())?;
            upsert_relation(
                connection,
                worldbook_id,
                branch_id,
                id,
                location_id,
                "ACTOR_AT",
                "ACTIVE",
                json!({"reason":"authored_initial_location","scene":location_name}),
                None,
            )?;
            if location_id == current_location {
                upsert_relation(
                    connection,
                    worldbook_id,
                    branch_id,
                    actor_entity_id,
                    id,
                    "ACTOR_RELATION",
                    "ACTIVE",
                    json!({"kind":"initial_contact","label":"同场"}),
                    None,
                )?;
            }
        }
    }
    for item in &seed.items {
        let owner_id = *actor_ids
            .get(&item.owner_name)
            .ok_or_else(|| format!("初始物品 {} 的拥有者不存在：{}", item.name, item.owner_name))?;
        let id = upsert_entity(
            connection,
            worldbook_id,
            branch_id,
            "ITEM",
            item.key.clone(),
            item.name.clone(),
            item.description.clone(),
            if item.quantity == 0 {
                "CONSUMED"
            } else {
                "AVAILABLE"
            },
            json!({"description":item.description,"quantity":item.quantity,"tags":item.tags,
                "attributes":item.attributes,"initialPlacement":"AUTHORED_INVENTORY"}),
            None,
        )?;
        append_initial_snapshot(connection, id, worldbook_id, branch_id, "ITEM_BASELINE")?;
        upsert_relation(
            connection,
            worldbook_id,
            branch_id,
            owner_id,
            id,
            "ACTOR_OWNS_ITEM",
            if item.quantity == 0 {
                "INACTIVE"
            } else {
                "ACTIVE"
            },
            json!({"reason":"authored_initial_inventory"}),
            None,
        )?;
        upsert_relation(
            connection,
            worldbook_id,
            branch_id,
            world_entity_id,
            id,
            "WORLD_CONTAINS",
            "ACTIVE",
            json!({"reason":"authored_item"}),
            None,
        )?;
    }
    let mut task_ids = std::collections::HashMap::new();
    for (index, quest) in seed.quests.iter().enumerate() {
        let mut objectives = Vec::new();
        for objective in &quest.objectives {
            let target_key = match objective.kind.as_str() {
                "TALK" => {
                    let id = actor_ids
                        .get(&objective.target_name)
                        .ok_or_else(|| "任务交谈目标未初始化".to_string())?;
                    connection
                        .query_row(
                            "SELECT entityKey FROM SimulationEntity WHERE id = ?1",
                            [id],
                            |row| row.get::<_, String>(0),
                        )
                        .map_err(|error| format!("读取任务目标标识失败：{error}"))?
                }
                "TRAVEL" => stable_text_key("location", &objective.target_name),
                "INSPECT" if objective.target_name == quest.name => {
                    stable_text_key("task", &objective.target_name)
                }
                "INSPECT" => stable_text_key("location", &objective.target_name),
                _ => return Err("初始任务目标类型无效".into()),
            };
            let mut value = json!({"id":objective.id,"kind":objective.kind,"targetKey":target_key,"description":objective.description});
            if let Some(anchor) = &objective.required_reply_text {
                value["requiredReplyText"] = json!(anchor);
            }
            if let Some(finding) = &objective.authored_finding {
                value["authoredFinding"] = finding.clone();
            }
            if let Some(tool) = &objective.tool_action {
                value["toolAction"] = tool.clone();
            }
            objectives.push(value);
        }
        let next_task_key = seed
            .quests
            .get(index + 1)
            .map(|next| stable_text_key("task", &next.name));
        let mut payload = json!({"task":quest.name,"summary":quest.description,
            "source":"WORLD_TEMPLATE","worldbookVersionId":worldbook_version_id,"progression":{
            "version":1,"objectives":objectives,"completedObjectiveIds":[],"objectiveEvidence":{},
            "unlockLocationKeys":quest.unlock_locations.iter().map(|name|stable_text_key("location",name)).collect::<Vec<_>>(),
            "nextTaskKey":next_task_key}});
        if let Some(chapter) = &quest.chapter {
            payload["progression"]["chapter"] = chapter.clone();
            payload["progression"]["confirmedFindings"] = json!([]);
        }
        let id = upsert_entity(
            connection,
            worldbook_id,
            branch_id,
            "TASK",
            stable_text_key("task", &quest.name),
            quest.name.clone(),
            Some(quest.description.clone()),
            if index == 0 { "ACTIVE" } else { "OPEN" },
            payload,
            None,
        )?;
        task_ids.insert(quest.name.clone(), id);
        append_initial_snapshot(connection, id, worldbook_id, branch_id, "TASK_BASELINE")?;
        upsert_relation(
            connection,
            worldbook_id,
            branch_id,
            world_entity_id,
            id,
            "WORLD_CONTAINS",
            "ACTIVE",
            json!({"reason":"authored_quest"}),
            None,
        )?;
    }
    let task_id = match task_ids.get(current_task) {
        Some(id) => *id,
        None => {
            let id = upsert_task_entity(
                connection,
                worldbook_id,
                branch_id,
                current_task,
                Some("开场任务".into()),
                None,
            )?;
            append_initial_snapshot(connection, id, worldbook_id, branch_id, "TASK_BASELINE")?;
            id
        }
    };
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        current_location,
        task_id,
        "LOCATION_HOSTS_TASK",
        "ACTIVE",
        json!({"kind":"opening"}),
        None,
    )?;
    upsert_relation(
        connection,
        worldbook_id,
        branch_id,
        actor_entity_id,
        task_id,
        "ACTOR_FOCUS_ON",
        "ACTIVE",
        json!({"task":current_task}),
        None,
    )?;
    Ok(())
}

fn append_initial_snapshot(
    connection: &Connection,
    entity_id: i64,
    worldbook_id: i64,
    branch_id: i64,
    kind: &str,
) -> Result<(), String> {
    append_state_snapshot(
        connection,
        entity_id,
        worldbook_id,
        branch_id,
        None,
        kind,
        Some("世界创建时的作者设定".into()),
        load_entity_payload(connection, entity_id)?,
        Some("worldbook_created".into()),
    )
}

struct SupportingActorSeed {
    id: i64,
    name: String,
    role: String,
    biography: String,
    profile: Value,
}
fn load_supporting_actors(
    connection: &Connection,
    worldbook_id: i64,
) -> Result<Vec<SupportingActorSeed>, String> {
    let mut statement = connection.prepare("SELECT id,name,COALESCE(role,''),COALESCE(biography,''),profile FROM Actor WHERE worldbookId = ?1 AND isPlayable = 0 ORDER BY id")
        .map_err(|error|format!("准备配角初始化查询失败：{error}"))?;
    let rows = statement
        .query_map([worldbook_id], |row| {
            Ok(SupportingActorSeed {
                id: row.get(0)?,
                name: row.get(1)?,
                role: row.get(2)?,
                biography: row.get(3)?,
                profile: serde_json::from_str::<Value>(&row.get::<_, String>(4)?)
                    .ok()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({})),
            })
        })
        .map_err(|error| format!("读取配角初始化信息失败：{error}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取配角初始化信息失败：{error}"))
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
    let actor_entity_key = format!("actor-{actor_id}");
    // Recording a turn is not a healing/revival effect. Read only this branch's
    // existing actor; a new graph still starts with the original ACTIVE default.
    let actor_status = connection
        .query_row(
            "SELECT status FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='ACTOR' AND entityKey=?3",
            params![worldbook_id, branch_id, actor_entity_key],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| format!("读取本时间线角色状态失败：{error}"))?
        .unwrap_or_else(|| "ACTIVE".to_string());
    let actor_entity_id = upsert_entity(
        connection,
        worldbook_id,
        branch_id,
        "ACTOR",
        actor_entity_key,
        actor_name.to_string(),
        Some(summary.to_string()),
        &actor_status,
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
        load_entity_payload(connection, location_entity_id)?,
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
        load_entity_payload(connection, task_entity_id)?,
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
            let mut payload = entity_proposal
                .get("payload")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if payload.get("authoredKnowledge").is_some() {
                result
                    .rejected
                    .push("世界知识只能通过创作入口编辑，不能由叙事提案写入或删除".into());
                continue;
            }
            if matches!(entity_type.as_str(), "ACTOR" | "ITEM" | "WORLD") && !payload.is_object() {
                result
                    .rejected
                    .push("角色、物品或世界提案 payload 必须为对象".to_string());
                continue;
            }
            if let Err(error) = validate_entity_property_payload(
                connection,
                worldbook_version_id,
                &entity_type,
                &status,
                &payload,
            ) {
                result.rejected.push(error);
                continue;
            }

            let existing = find_entity_id(
                connection,
                worldbook_id,
                branch_id,
                &entity_type,
                &entity_key,
            )?;
            if entity_type == "WORLD" {
                let Some(existing_id) = existing else {
                    result.rejected.push("叙事提案不能新建世界状态节点".into());
                    continue;
                };
                // WORLD updates historically replace their payload. Preserve the
                // separately authored document even when a model changes other fields.
                let current = load_entity_payload(connection, existing_id)?;
                if let Some(knowledge) = current.get("authoredKnowledge") {
                    payload["authoredKnowledge"] = knowledge.clone();
                }
            }
            if entity_type == "ACTOR" {
                if let Some(existing_id) = existing {
                    let current = load_entity_payload(connection, existing_id)?;
                    if current.get("isPlayable").and_then(Value::as_bool) != Some(true) {
                        let fields =
                            crate::services::npc_state::protected_npc_fields(&payload, false);
                        if !fields.is_empty() {
                            result.rejected.push(format!(
                                "NPC 人格、知识与心理状态由本地规则管理，不能由叙事提案修改：{}",
                                fields.join("、")
                            ));
                            continue;
                        }
                    }
                }
            }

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
            // NPC 提案是局部更新；快照必须保存合并后的完整状态。
            let payload = load_entity_payload(connection, entity_id)?;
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
            if relation_type == "ACTOR_RELATION" && !payload.is_object() {
                result
                    .rejected
                    .push("人物关系提案 payload 必须为对象".to_string());
                continue;
            }
            if relation_type == "ACTOR_RELATION" {
                let fields = crate::services::npc_state::protected_npc_fields(&payload, true);
                if !fields.is_empty() {
                    result.rejected.push(format!(
                        "NPC 关系数值由本地规则管理，不能由叙事提案修改：{}",
                        fields.join("、")
                    ));
                    continue;
                }
            }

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
    // Runtime synchronization selects an existing place; only an explicit
    // validated proposal may change its authored description or lock state.
    if let Some(id) = find_entity_id(
        connection,
        worldbook_id,
        branch_id,
        "LOCATION",
        &stable_text_key("location", scene_name),
    )? {
        return Ok(id);
    }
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
    // A completed task must never be resurrected just because it still appears
    // in the previous turn's currentTask string.
    if let Some(id) = find_entity_id(
        connection,
        worldbook_id,
        branch_id,
        "TASK",
        &stable_text_key("task", task_name),
    )? {
        return Ok(id);
    }
    // Continuations use node-derived keys. Reuse their branch-local identity
    // instead of inventing a second, unmanaged task from the display name.
    let mut statement = connection
        .prepare("SELECT id FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='TASK' AND name=?3 ORDER BY id LIMIT 2")
        .map_err(|error| format!("准备既有任务身份查询失败：{error}"))?;
    let matches = statement
        .query_map(params![worldbook_id, branch_id, task_name], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|error| format!("查询既有任务身份失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取既有任务身份失败：{error}"))?;
    match matches.as_slice() {
        [id] => return Ok(*id),
        [] => {}
        _ => return Err("当前分支有多个同名任务，无法确定剧情焦点".into()),
    }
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
    // NPC 更新只覆盖提交的字段；嵌套对象递归合并，显式 null 删除字段。
    // 角色和物品承载持久属性，局部变化不得抹掉其余字段；事件等仍沿用整体替换语义。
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
              payload = CASE WHEN excluded.entityType IN ('ACTOR', 'ITEM')
                THEN json_patch(SimulationEntity.payload, excluded.payload)
                ELSE excluded.payload END,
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

fn validate_entity_property_payload(
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    entity_type: &str,
    status: &str,
    payload: &Value,
) -> Result<(), String> {
    if entity_type == "ITEM" {
        if let Some(quantity) = payload.get("quantity") {
            let quantity = quantity
                .as_i64()
                .filter(|value| *value >= 0)
                .ok_or("物品 quantity 必须是非负整数")?;
            if quantity == 0 && status != "CONSUMED" {
                return Err("库存为 0 的物品必须标记为 CONSUMED".into());
            }
        }
    }
    let Some(attributes) = payload.get("attributes") else {
        return Ok(());
    };
    let raw_types: Option<String> = match worldbook_version_id {
        Some(version_id) => connection
            .query_row(
                "SELECT entityTypes FROM WorldStateSchema WHERE worldbookVersionId=?1",
                [version_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| format!("读取属性定义失败：{error}"))?,
        None => None,
    };
    let types: Vec<crate::models::EntityTypeDefinition> = raw_types
        .map(|text| {
            serde_json::from_str(&text).map_err(|error| format!("解析属性定义失败：{error}"))
        })
        .transpose()?
        .unwrap_or_default();
    let raw_schema = types
        .iter()
        .find(|definition| definition.key == entity_type)
        .and_then(|definition| definition.payload_schema.as_ref())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut schema = crate::services::world_properties::parse_property_schema(&raw_schema)?;
    if entity_type == "ITEM" {
        schema
            .attributes
            .retain(|attribute| attribute.key != "quantity");
    }
    crate::services::world_properties::validate_attributes_patch(&schema, attributes)
        .map_err(|error| format!("{entity_type} 当前属性无效：{error}"))
}

fn load_entity_payload(connection: &Connection, entity_id: i64) -> Result<Value, String> {
    let payload: String = connection
        .query_row(
            "SELECT payload FROM SimulationEntity WHERE id = ?1",
            [entity_id],
            |row| row.get(0),
        )
        .map_err(|error| format!("读取实体载荷失败：{error}"))?;
    serde_json::from_str(&payload).map_err(|error| format!("解析实体载荷失败：{error}"))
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
    // 人物关系的局部变更应保留未提及的信任、好感等其他维度。
    connection
        .execute(
            r#"
            INSERT INTO SimulationRelation (
              worldbookId, branchId, fromEntityId, toEntityId, relationType, status, payload, sourceNodeId, createdAt, updatedAt
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(worldbookId, branchId, fromEntityId, toEntityId, relationType) DO UPDATE SET
              status = excluded.status,
              payload = CASE WHEN excluded.relationType = 'ACTOR_RELATION'
                THEN json_patch(SimulationRelation.payload, excluded.payload)
                ELSE excluded.payload END,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrative_sync_preserves_actor_status_after_observation_or_unexecuted_turn() {
        use crate::commands::state_machine::schema::default_transition_rules;
        use crate::services::state_machine::{
            resolve_dynamic_actions, RuntimeActionResolverContext,
        };

        let connection = crate::db::open_ephemeral_database().unwrap();
        sync_narrative_state_entities(
            &connection,
            1,
            1,
            1,
            7,
            "学徒",
            "值班台",
            "核对记录",
            "开场",
            "值班中",
        )
        .unwrap();
        connection.execute("UPDATE SimulationEntity SET status='INJURED',payload=json_patch(payload,'{\"attributes\":{\"oxygen\":70}}') WHERE worldbookId=1 AND branchId=1 AND entityType='ACTOR' AND entityKey='actor-7'", []).unwrap();
        let context = RuntimeActionResolverContext {
            property_schemas: Default::default(),
            entities: load_entities(&connection, 1, 1).unwrap(),
            relations: load_relations(&connection, 1, 1).unwrap(),
            player_entity_key: "actor-7".into(),
            current_scene: "值班台".into(),
            current_task: "核对记录".into(),
            known_regions: vec![],
            transition_rules: default_transition_rules(),
        };
        assert!(resolve_dynamic_actions(&context)
            .iter()
            .any(|action| action.id == "observe_current_scene" && action.availability.available));
        // Both outcomes share this synchronization function; neither authorizes
        // changing a health/status field merely by saving a narrative node.
        for (node_id, input, summary) in [
            (2, "观察当前地点", "查看眼前记录"),
            (3, "核对工具", "本轮行动未执行，仍留在原地"),
        ] {
            sync_narrative_state_entities(
                &connection,
                1,
                1,
                node_id,
                7,
                "学徒",
                "值班台",
                "核对记录",
                input,
                summary,
            )
            .unwrap();
            let actor = load_entities(&connection, 1, 1)
                .unwrap()
                .into_iter()
                .find(|entity| entity.entity_type == "ACTOR" && entity.entity_key == "actor-7")
                .unwrap();
            assert_eq!(actor.status, "INJURED");
            assert_eq!(actor.payload["attributes"]["oxygen"], 70);
            assert_eq!(actor.payload["lastSummary"], summary);
            assert_eq!(connection.query_row("SELECT COUNT(*) FROM SimulationEntityState WHERE entityId=?1 AND nodeId=?2 AND stateKind='ACTOR_RUNTIME'", params![actor.id,node_id], |row| row.get::<_,i64>(0)).unwrap(), 1);
        }
    }

    #[test]
    fn narrative_sync_uses_only_own_branch_status_and_new_graphs_default_active() {
        let connection = crate::db::open_ephemeral_database().unwrap();
        sync_narrative_state_entities(
            &connection,
            1,
            1,
            1,
            7,
            "学徒",
            "值班台",
            "核对记录",
            "开场",
            "值班中",
        )
        .unwrap();
        connection.execute("UPDATE SimulationEntity SET status='INJURED' WHERE worldbookId=1 AND branchId=1 AND entityType='ACTOR' AND entityKey='actor-7'", []).unwrap();
        clone_state_graph_to_branch(&connection, 1, 1, 2).unwrap();
        connection.execute("UPDATE SimulationEntity SET status='CAPTURED' WHERE worldbookId=1 AND branchId=1 AND entityType='ACTOR' AND entityKey='actor-7'", []).unwrap();
        for (world, branch, expected) in [(1, 2, "INJURED"), (1, 3, "ACTIVE"), (2, 2, "ACTIVE")] {
            sync_narrative_state_entities(
                &connection,
                world,
                branch,
                2,
                7,
                "学徒",
                "值班台",
                "核对记录",
                "观察",
                "保留状态",
            )
            .unwrap();
            let actor = load_entities(&connection, world, branch)
                .unwrap()
                .into_iter()
                .find(|entity| entity.entity_type == "ACTOR" && entity.entity_key == "actor-7")
                .unwrap();
            assert_eq!(actor.status, expected, "world={world}, branch={branch}");
        }
        let source_status: String = connection.query_row("SELECT status FROM SimulationEntity WHERE worldbookId=1 AND branchId=1 AND entityType='ACTOR' AND entityKey='actor-7'", [], |row| row.get(0)).unwrap();
        assert_eq!(source_status, "CAPTURED");
    }

    fn test_database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(r#"
            CREATE TABLE Actor (
                id INTEGER PRIMARY KEY, worldbookId INTEGER, isPlayable INTEGER,
                name TEXT, role TEXT, biography TEXT, profile TEXT NOT NULL DEFAULT '{}'
            );
            CREATE TABLE SimulationEntity (
                id INTEGER PRIMARY KEY, worldbookId INTEGER, branchId INTEGER,
                entityType TEXT, entityKey TEXT, name TEXT, summary TEXT, status TEXT,
                payload TEXT, sourceNodeId INTEGER, createdAt TEXT, updatedAt TEXT,
                UNIQUE(worldbookId, branchId, entityType, entityKey)
            );
            CREATE TABLE SimulationRelation (
                id INTEGER PRIMARY KEY, worldbookId INTEGER, branchId INTEGER,
                fromEntityId INTEGER, toEntityId INTEGER, relationType TEXT, status TEXT,
                payload TEXT, sourceNodeId INTEGER, createdAt TEXT, updatedAt TEXT,
                UNIQUE(worldbookId, branchId, fromEntityId, toEntityId, relationType)
            );
            CREATE TABLE SimulationEntityState (
                id INTEGER PRIMARY KEY, entityId INTEGER, worldbookId INTEGER, branchId INTEGER,
                nodeId INTEGER, stateKind TEXT, stateLabel TEXT, payload TEXT, causedBy TEXT, createdAt TEXT
            );
        "#).unwrap();
        connection
    }

    #[test]
    fn new_inventory_and_canonical_attributes_have_owned_branch_snapshots_and_cannot_reseed() {
        let connection = test_database();
        connection.execute_batch("INSERT INTO Actor (id,worldbookId,isPlayable,name,profile) VALUES (1,1,1,'旅人','{}'),(2,1,0,'老板','{}');").unwrap();
        let draft = json!({"playableActor":{"name":"旅人","stats":{"体力":80},"initialResources":[{"key":"tea","name":"茶叶","quantity":2,"tags":["饮品"],"attributes":{"quality":"稀有"}}]},
            "supportingActors":[{"name":"老板","initialResources":[{"key":"key","name":"钥匙"}]}],
            "payloadSchema":{"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","default":40}]},
                "ITEM":{"attributes":[{"key":"quality","name":"品质","type":"enum","values":["普通","稀有"],"default":"普通"}]}}});
        let seed = crate::services::world_seed::prepare_world_seed(&draft, "茶馆", false).unwrap();
        sync_world_state_entities(
            &connection,
            1,
            1,
            1,
            1,
            "小镇",
            "",
            "旅人",
            "过客",
            "",
            "茶馆",
            "散步",
            &seed,
        )
        .unwrap();
        let entities = load_entities(&connection, 1, 1).unwrap();
        let actor = entities
            .iter()
            .find(|item| item.entity_key == "actor-1")
            .unwrap();
        let npc = entities
            .iter()
            .find(|item| item.entity_key == "actor-2")
            .unwrap();
        let tea = entities
            .iter()
            .find(|item| item.entity_key == "tea")
            .unwrap();
        let key = entities
            .iter()
            .find(|item| item.entity_key == "key")
            .unwrap();
        assert_eq!(actor.payload["attributes"], json!({"stamina":80}));
        assert_eq!(npc.payload["attributes"], json!({"stamina":40}));
        assert_eq!(npc.payload["inventoryInitialized"], true);
        assert_eq!(tea.payload["quantity"], 2);
        assert_eq!(tea.payload["attributes"], json!({"quality":"稀有"}));
        let relations = load_relations(&connection, 1, 1).unwrap();
        for (owner, item) in [(actor, tea), (npc, key)] {
            assert!(relations
                .iter()
                .any(|relation| relation.relation_type == "ACTOR_OWNS_ITEM"
                    && relation.from_entity_id == owner.id
                    && relation.to_entity_id == item.id
                    && relation.status == "ACTIVE"));
            let snapshot: String = connection
                .query_row(
                    "SELECT payload FROM SimulationEntityState WHERE entityId=?1",
                    [item.id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&snapshot).unwrap(),
                item.payload
            );
        }
        connection.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.quantity',0),status='CONSUMED' WHERE id=?1",[tea.id]).unwrap();
        assert!(sync_world_state_entities(
            &connection,
            1,
            1,
            1,
            1,
            "小镇",
            "",
            "旅人",
            "过客",
            "",
            "茶馆",
            "散步",
            &seed
        )
        .is_err());
        assert_eq!(
            load_entity_payload(&connection, tea.id).unwrap()["quantity"],
            0
        );
        assert!(load_entities(&connection, 1, 2).unwrap().is_empty());
    }

    #[test]
    fn runtime_property_and_quantity_patches_reject_bad_types_and_keep_existing_values() {
        let mut connection = crate::db::model_test_database();
        let types = crate::commands::state_machine::schema::default_entity_types_with_payload(&json!({"payloadSchema":{"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100}]}}})).unwrap();
        connection.execute("INSERT INTO WorldStateSchema (worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES (1,?1,'[]','{}')",[serde_json::to_string(&types).unwrap()]).unwrap();
        let actor = upsert_entity(
            &connection,
            1,
            1,
            "ACTOR",
            "player".into(),
            "玩家".into(),
            None,
            "ACTIVE",
            json!({"isPlayable":true,"attributes":{"stamina":50}}),
            None,
        )
        .unwrap();
        for values in [
            json!(null),
            json!([]),
            json!({"stamina":"80"}),
            json!({"stamina":101}),
            json!({"体力":80}),
            json!({"missing":1}),
        ] {
            let result = apply_state_change_proposal(&connection,1,1,10,Some(1),&json!({"entities":[{"entityType":"ACTOR","entityKey":"player","name":"玩家","payload":{"attributes":values}}]})).unwrap();
            assert_eq!(result.rejected.len(), 1);
            assert_eq!(
                load_entity_payload(&connection, actor).unwrap()["attributes"],
                json!({"stamina":50})
            );
        }
        for (quantity, status, valid) in [
            (json!(-1), "AVAILABLE", false),
            (json!(1.5), "AVAILABLE", false),
            (json!(0), "AVAILABLE", false),
            (json!(0), "CONSUMED", true),
        ] {
            let result = apply_state_change_proposal(&connection,1,1,10,Some(1),&json!({"entities":[{"entityType":"ITEM","entityKey":"tea","name":"茶叶","status":status,"payload":{"quantity":quantity}}]})).unwrap();
            assert_eq!(result.rejected.is_empty(), valid);
        }
        // A caller's transaction makes a mixed valid/invalid proposal atomic.
        {
            let transaction = connection.transaction().unwrap();
            let result = apply_state_change_proposal(&transaction,1,1,11,Some(1),&json!({"entities":[
                {"entityType":"ACTOR","entityKey":"player","name":"玩家","payload":{"attributes":{"stamina":30}}},
                {"entityType":"ITEM","entityKey":"bad","name":"错误物品","payload":{"quantity":-1}}
            ]})).unwrap();
            assert_eq!(result.entities_updated, 1);
            assert_eq!(result.rejected.len(), 1);
        }
        assert_eq!(
            load_entity_payload(&connection, actor).unwrap()["attributes"]["stamina"],
            50
        );
        let snapshots: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM SimulationEntityState WHERE nodeId=11",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(snapshots, 0);
    }

    #[test]
    fn quantity_only_item_updates_preserve_features_and_snapshot_full_result() {
        let connection = test_database();
        let original = json!({"quantity":2,"description":"耐水纸袋","tags":["饮品"],"attributes":{"quality":"稀有","weight":2}});
        let id = upsert_entity(
            &connection,
            1,
            1,
            "ITEM",
            "tea".into(),
            "茶叶".into(),
            None,
            "AVAILABLE",
            original.clone(),
            None,
        )
        .unwrap();
        for (node, quantity, status) in [(10, 1, "AVAILABLE"), (11, 0, "CONSUMED")] {
            let result = apply_state_change_proposal(&connection,1,1,node,None,&json!({"entities":[{"entityType":"ITEM","entityKey":"tea","name":"茶叶","status":status,"payload":{"quantity":quantity}}]})).unwrap();
            assert!(result.rejected.is_empty());
            let payload = load_entity_payload(&connection, id).unwrap();
            assert_eq!(payload["quantity"], quantity);
            assert_eq!(payload["description"], original["description"]);
            assert_eq!(payload["tags"], original["tags"]);
            assert_eq!(payload["attributes"], original["attributes"]);
            let snapshot: String = connection
                .query_row(
                    "SELECT payload FROM SimulationEntityState WHERE entityId=?1 AND nodeId=?2",
                    params![id, node],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(serde_json::from_str::<Value>(&snapshot).unwrap(), payload);
        }
    }

    #[test]
    fn npc_profile_survives_partial_turn_updates_and_snapshots_are_complete() {
        let connection = test_database();
        connection.execute(
            "INSERT INTO Actor (id, worldbookId, isPlayable, name, profile) VALUES (2, 1, 0, '老陈', ?1)",
            [json!({"personality": "谨慎", "secrets": ["旧案"]}).to_string()],
        ).unwrap();
        let seed =
            crate::services::world_seed::prepare_world_seed(&json!({}), "堂屋", false).unwrap();
        sync_world_state_entities(
            &connection,
            1,
            1,
            1,
            1,
            "测试世界",
            "",
            "玩家",
            "旅人",
            "",
            "堂屋",
            "开场",
            &seed,
        )
        .unwrap();
        let npc_id = find_entity_id(&connection, 1, 1, "ACTOR", "actor-2")
            .unwrap()
            .unwrap();
        assert_eq!(
            load_entity_payload(&connection, npc_id).unwrap()["profile"]["personality"],
            "谨慎"
        );
        let other_branch_id = upsert_entity(
            &connection,
            1,
            2,
            "ACTOR",
            "actor-2".into(),
            "老陈".into(),
            None,
            "ACTIVE",
            json!({"emotion": {"anger": 80}, "profile": {"personality": "谨慎"}}),
            None,
        )
        .unwrap();

        let result = apply_state_change_proposal(
            &connection,
            1,
            1,
            10,
            None,
            &json!({
                "entities": [{"entityType": "ACTOR", "entityKey": "actor-2", "name": "老陈",
                    "payload": {"visibility": "HIDDEN", "sceneStatus": {"sitting": true}}}]
            }),
        )
        .unwrap();
        assert!(result.rejected.is_empty());
        assert_eq!(result.entities_updated, 1);
        let payload = load_entity_payload(&connection, npc_id).unwrap();
        assert_eq!(payload["profile"]["personality"], "谨慎");
        assert_eq!(payload["profile"]["secrets"], json!(["旧案"]));
        assert_eq!(payload["visibility"], "HIDDEN");
        assert_eq!(payload["sceneStatus"]["sitting"], true);
        assert_eq!(
            load_entity_payload(&connection, other_branch_id).unwrap()["emotion"]["anger"],
            80
        );
        let snapshot: String = connection
            .query_row(
                "SELECT payload FROM SimulationEntityState WHERE entityId = ?1 AND nodeId = 10",
                [npc_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&snapshot).unwrap(), payload);

        let rejected = apply_state_change_proposal(&connection, 1, 1, 11, None, &json!({
            "entities": [{"entityType": "ACTOR", "entityKey": "actor-2", "name": "老陈", "payload": []}]
        })).unwrap();
        assert_eq!(rejected.rejected.len(), 1);
        assert_eq!(load_entity_payload(&connection, npc_id).unwrap(), payload);

        let protected = apply_state_change_proposal(
            &connection,
            1,
            1,
            12,
            None,
            &json!({
                "entities": [{"entityType": "ACTOR", "entityKey": "actor-2", "name": "老陈",
                    "payload": {"profile": null, "npcState": {"anger": 0}}}]
            }),
        )
        .unwrap();
        assert_eq!(protected.rejected.len(), 1);
        assert_eq!(load_entity_payload(&connection, npc_id).unwrap(), payload);
    }

    #[test]
    fn relationship_partial_updates_keep_other_dimensions_and_direction() {
        let connection = test_database();
        upsert_relation(
            &connection,
            1,
            1,
            1,
            2,
            "ACTOR_RELATION",
            "ACTIVE",
            json!({"trust": 30, "affinity": 10, "details": {"promise": "守密", "obsolete": true}}),
            None,
        )
        .unwrap();
        upsert_relation(
            &connection,
            1,
            1,
            2,
            1,
            "ACTOR_RELATION",
            "ACTIVE",
            json!({"trust": 5}),
            None,
        )
        .unwrap();
        upsert_relation(
            &connection,
            1,
            1,
            1,
            2,
            "ACTOR_RELATION",
            "ACTIVE",
            json!({"affinity": 15, "details": {"obsolete": null}}),
            Some(10),
        )
        .unwrap();
        let payload: String = connection
            .query_row(
                "SELECT payload FROM SimulationRelation WHERE fromEntityId = 1 AND toEntityId = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&payload).unwrap(),
            json!({"trust": 30, "affinity": 15, "details": {"promise": "守密"}})
        );
        let reverse: String = connection
            .query_row(
                "SELECT payload FROM SimulationRelation WHERE fromEntityId = 2 AND toEntityId = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&reverse).unwrap(),
            json!({"trust": 5})
        );
    }

    fn initialized_world() -> (Connection, crate::services::world_seed::WorldSeed) {
        let connection = test_database();
        connection.execute_batch("INSERT INTO Actor (id,worldbookId,isPlayable,name,profile) VALUES
            (1,1,1,'旅人','{}'),(2,1,0,'老板','{\"knownFacts\":[\"药铺留下包裹\"],\"personality\":\"谨慎\"}'),
            (3,1,0,'学徒','{\"personality\":\"开朗\"}');").unwrap();
        let draft = json!({
            "locations":[{"name":"茶馆","description":"旧木桌与雨窗","connections":["药铺"]},
                {"name":"药铺","description":"药柜林立","connections":["后院"]},{"name":"后院","unlocked":false}],
            "supportingActors":[{"name":"老板","initialLocation":"茶馆","knownFacts":["药铺留下包裹"]},
                {"name":"学徒","initialLocation":"药铺"}],
            "initialState":{"location":"茶馆","task":"询问去向"},
            "initialQuest":{"name":"询问去向","description":"向老板打听故友",
                "objectives":[{"id":"clue","kind":"TALK","targetName":"老板","description":"得知药铺线索","requiredReplyText":"药铺"}],
                "nextQuest":{"name":"前往药铺","description":"按线索找去药铺",
                    "objectives":[{"id":"travel","kind":"TRAVEL","targetName":"药铺","description":"到达药铺"}],
                    "nextQuest":{"name":"检查药铺","description":"查看药铺的包裹","unlockLocations":["后院"],
                        "objectives":[{"id":"inspect","kind":"INSPECT","targetName":"药铺","description":"观察药铺"}]}}}
        });
        let seed = crate::services::world_seed::prepare_world_seed(&draft, "茶馆", true).unwrap();
        sync_world_state_entities(
            &connection,
            1,
            1,
            1,
            1,
            "山间小镇",
            "雨夜",
            "旅人",
            "过客",
            "",
            "茶馆",
            "询问去向",
            &seed,
        )
        .unwrap();
        (connection, seed)
    }

    #[test]
    fn initialization_tracks_all_npcs_and_only_authored_locations_and_routes() {
        let (connection, _) = initialized_world();
        let entities = load_entities(&connection, 1, 1).unwrap();
        assert_eq!(
            entities
                .iter()
                .filter(|entity| entity.entity_type == "ACTOR")
                .count(),
            3
        );
        assert_eq!(
            entities
                .iter()
                .filter(|entity| entity.entity_type == "LOCATION")
                .count(),
            3
        );
        assert!(!entities.iter().any(|entity| entity.name.contains("附近")));
        let actor_location = |name: &str| {
            connection.query_row(
            "SELECT target.name FROM SimulationRelation r JOIN SimulationEntity actor ON actor.id=r.fromEntityId
             JOIN SimulationEntity target ON target.id=r.toEntityId WHERE actor.name=?1 AND r.relationType='ACTOR_AT' AND r.status='ACTIVE'",
            [name],|row|row.get::<_,String>(0)).unwrap()
        };
        assert_eq!(actor_location("旅人"), "茶馆");
        assert_eq!(actor_location("老板"), "茶馆");
        assert_eq!(actor_location("学徒"), "药铺");
        let routes: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM SimulationRelation WHERE relationType='LOCATION_CONNECTS'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(routes, 4);
        let yard = entities
            .iter()
            .find(|entity| entity.name == "后院")
            .unwrap();
        assert_eq!(yard.status, "LOCKED");
        assert_eq!(yard.payload["unlocked"], false);
        let owner = entities
            .iter()
            .find(|entity| entity.name == "老板")
            .unwrap();
        assert_eq!(
            owner.payload["profile"]["knownFacts"],
            json!(["药铺留下包裹"])
        );
    }

    #[test]
    fn initial_quest_references_are_resolved_to_branch_entity_keys() {
        let (connection, _) = initialized_world();
        let entities = load_entities(&connection, 1, 1).unwrap();
        let opening = entities
            .iter()
            .find(|entity| entity.name == "询问去向")
            .unwrap();
        assert_eq!(opening.status, "ACTIVE");
        assert_eq!(
            opening.payload["progression"]["objectives"][0]["targetKey"],
            "actor-2"
        );
        assert_eq!(
            opening.payload["progression"]["nextTaskKey"],
            stable_text_key("task", "前往药铺")
        );
        let travel = entities
            .iter()
            .find(|entity| entity.name == "前往药铺")
            .unwrap();
        assert_eq!(travel.status, "OPEN");
        assert_eq!(
            travel.payload["progression"]["objectives"][0]["targetKey"],
            stable_text_key("location", "药铺")
        );
        let inspect = entities
            .iter()
            .find(|entity| entity.name == "检查药铺")
            .unwrap();
        assert_eq!(
            inspect.payload["progression"]["unlockLocationKeys"],
            json!([stable_text_key("location", "后院")])
        );
        assert!(inspect.payload["progression"]["nextTaskKey"].is_null());
    }

    #[test]
    fn initial_authored_results_roundtrip_reveal_only_after_action_and_preserve_branch_source() {
        use crate::services::{
            state_machine::{resolve_dynamic_actions, RuntimeActionResolverContext},
            story_progression::{
                completed_story_resolution, confirmed_story_findings,
                finalize_story_progression_source, pending_story_finding,
                prepare_story_progression, sanitize_story_payload, StoryTurnEvidence,
            },
        };

        let connection = crate::db::open_ephemeral_database().unwrap();
        let draft = json!({
            "locations":[{"name":"茶馆","description":"木窗和桌案","connections":["药铺"]},
                {"name":"药铺","description":"街角药铺","unlocked":false}],
            "playableActor":{"name":"旅人"},
            "supportingActors":[{"name":"老板","initialLocation":"茶馆","knownFacts":["药铺留有故友的包裹"]}],
            "initialState":{"location":"茶馆","task":"核对纸页"},
            "initialQuest":{"name":"核对纸页","description":"调查纸页并询问去向","unlockLocations":["药铺"],
                "chapter":{"question":"纸页提供了什么线索？","resolution":"纸页提供了数量记录，记录人的身份仍未确认。","nextHook":"到药铺比对记录。"},
                "objectives":[
                    {"id":"look","kind":"INSPECT","targetName":"茶馆","description":"查看窗边纸页",
                        "authoredFinding":{"id":"page-one","title":"残缺登记页","content":"纸页第七行写着：包裹三件，签收栏空白。"}},
                    {"id":"ask","kind":"TALK","targetName":"老板","description":"询问故友去向","requiredReplyText":"药铺"}],
                "nextQuest":{"name":"前往药铺","description":"沿街前往药铺",
                    "objectives":[{"id":"go","kind":"TRAVEL","targetName":"药铺","description":"到达药铺"}]}}
        });
        let seed = crate::services::world_seed::prepare_world_seed(&draft, "茶馆", true).unwrap();
        connection
            .execute_batch(
                "INSERT INTO Actor(id,worldbookId,isPlayable,name,profile) VALUES
            (1,1,1,'旅人','{}'),(2,1,0,'老板','{\"knownFacts\":[\"药铺留有故友的包裹\"]}');",
            )
            .unwrap();
        sync_world_state_entities(
            &connection,
            1,
            7,
            1,
            1,
            "小镇",
            "雨夜",
            "旅人",
            "过客",
            "",
            "茶馆",
            "核对纸页",
            &seed,
        )
        .unwrap();
        let mut context = RuntimeActionResolverContext {
            entities: load_entities(&connection, 1, 1).unwrap(),
            relations: load_relations(&connection, 1, 1).unwrap(),
            player_entity_key: "actor-1".into(),
            current_scene: "茶馆".into(),
            current_task: "核对纸页".into(),
            known_regions: vec!["茶馆".into(), "药铺".into()],
            transition_rules: crate::commands::state_machine::schema::default_transition_rules(),
            property_schemas: std::collections::HashMap::new(),
        };
        crate::services::world_seed::validate_seed_runtime_actions(&seed, &context).unwrap();
        let task_key = stable_text_key("task", "核对纸页");
        let initial_task = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == task_key)
            .unwrap()
            .clone();
        let initial_payload = initial_task.payload.clone();
        assert_eq!(initial_payload["source"], "WORLD_TEMPLATE");
        assert_eq!(initial_payload["worldbookVersionId"], 7);
        assert!(initial_payload.get("sourceNodeId").is_none());
        assert_eq!(
            initial_payload["progression"]["chapter"],
            draft["initialQuest"]["chapter"]
        );
        assert_eq!(
            initial_payload["progression"]["objectives"][0]["authoredFinding"],
            draft["initialQuest"]["objectives"][0]["authoredFinding"]
        );
        assert!(confirmed_story_findings(&initial_payload).is_empty());
        assert!(completed_story_resolution(&initial_payload).is_none());
        let safe = sanitize_story_payload(&initial_payload).to_string();
        assert!(!safe.contains("包裹三件") && !safe.contains("记录人的身份仍未确认"));
        let snapshot: String = connection.query_row("SELECT payload FROM SimulationEntityState WHERE entityId=?1 AND stateKind='TASK_BASELINE'", [initial_task.id], |row| row.get(0)).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot).unwrap(),
            initial_payload
        );
        clone_state_graph_to_branch(&connection, 1, 1, 2).unwrap();

        let no_action = StoryTurnEvidence {
            selected_action: None,
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: "我想检查纸页。",
            destination_location_key: None,
        };
        assert!(pending_story_finding(&context, None).is_none());
        assert!(prepare_story_progression(&context, &no_action)
            .unwrap()
            .changes
            .is_empty());
        let actions = resolve_dynamic_actions(&context);
        let inspect = actions
            .iter()
            .find(|action| {
                action.availability.available
                    && action.intent == "inspect_location"
                    && action.target_location_key.as_deref()
                        == Some(stable_text_key("location", "茶馆").as_str())
            })
            .unwrap();
        let finding = pending_story_finding(&context, Some(inspect)).unwrap();
        assert_eq!(finding.content, "纸页第七行写着：包裹三件，签收栏空白。");
        let npc_payload = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == "actor-2")
            .unwrap()
            .payload
            .clone();
        let mut inspected = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(inspect),
                npc_reply: None,
                npc_clue_decision: None,
                narrative_prose: "你在茶馆查看了窗边纸页。",
                destination_location_key: None,
            },
        )
        .unwrap();
        connection.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode,status) VALUES(1,1,'TURN','CHOICE','COMPLETED')", []).unwrap();
        let inspection_node = connection.last_insert_rowid();
        finalize_story_progression_source(&mut inspected, inspection_node).unwrap();
        let applied = apply_state_change_proposal(
            &connection,
            1,
            1,
            inspection_node,
            None,
            &inspected.state_proposal,
        )
        .unwrap();
        assert!(applied.rejected.is_empty(), "{:?}", applied.rejected);
        context.entities = load_entities(&connection, 1, 1).unwrap();
        context.relations = load_relations(&connection, 1, 1).unwrap();
        let inspected_task = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == task_key)
            .unwrap();
        assert_eq!(inspected_task.status, "IN_PROGRESS");
        assert_eq!(
            confirmed_story_findings(&inspected_task.payload)[0]["sourceNodeId"],
            inspection_node
        );
        assert!(completed_story_resolution(&inspected_task.payload).is_none());
        assert!(pending_story_finding(&context, Some(inspect)).is_none());
        let talk = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| {
                action.availability.available
                    && action.intent == "talk"
                    && action.target_actor_key.as_deref() == Some("actor-2")
            })
            .unwrap();
        let mut finished = prepare_story_progression(
            &context,
            &StoryTurnEvidence {
                selected_action: Some(&talk),
                npc_reply: Some("药铺留有故友的包裹。"),
                npc_clue_decision: None,
                narrative_prose: "老板说：药铺留有故友的包裹。",
                destination_location_key: None,
            },
        )
        .unwrap();
        connection.execute("INSERT INTO NarrativeNode(worldbookId,branchId,nodeType,mode,status) VALUES(1,1,'TURN','CHOICE','COMPLETED')", []).unwrap();
        let completion_node = connection.last_insert_rowid();
        finalize_story_progression_source(&mut finished, completion_node).unwrap();
        assert!(finished
            .narrative_addendum
            .as_deref()
            .unwrap()
            .contains("阶段结局"));
        assert_eq!(finished.next_task_name.as_deref(), Some("前往药铺"));
        let applied = apply_state_change_proposal(
            &connection,
            1,
            1,
            completion_node,
            None,
            &finished.state_proposal,
        )
        .unwrap();
        assert!(applied.rejected.is_empty(), "{:?}", applied.rejected);
        let entities = load_entities(&connection, 1, 1).unwrap();
        let completed = entities
            .iter()
            .find(|entity| entity.entity_key == task_key)
            .unwrap();
        assert_eq!(completed.status, "COMPLETED");
        let resolution = completed_story_resolution(&completed.payload).unwrap();
        assert_eq!(resolution["sourceNodeId"], completion_node);
        assert_eq!(resolution["nextHook"]["status"], "UNVERIFIED_LEAD");
        assert_eq!(completed.payload["source"], "WORLD_TEMPLATE");
        assert_eq!(completed.payload["worldbookVersionId"], 7);
        assert!(completed.payload.get("sourceNodeId").is_none());
        assert_eq!(
            entities
                .iter()
                .find(|entity| entity.name == "药铺")
                .unwrap()
                .status,
            "ACTIVE"
        );
        assert_eq!(
            entities
                .iter()
                .find(|entity| entity.entity_key == "actor-2")
                .unwrap()
                .payload,
            npc_payload
        );
        let cloned = load_entities(&connection, 1, 2).unwrap();
        assert_eq!(
            cloned
                .iter()
                .find(|entity| entity.entity_key == task_key)
                .unwrap()
                .payload,
            initial_payload
        );
    }

    #[test]
    fn narrative_sync_preserves_terminal_task_progress_and_authored_scene_summary() {
        let (connection, _) = initialized_world();
        let task_id = find_entity_id(
            &connection,
            1,
            1,
            "TASK",
            &stable_text_key("task", "询问去向"),
        )
        .unwrap()
        .unwrap();
        connection.execute("UPDATE SimulationEntity SET status='COMPLETED',payload=json_set(payload,'$.progression.completedObjectiveIds',json('[\"clue\"]')) WHERE id=?1",[task_id]).unwrap();
        let before = load_entity_payload(&connection, task_id).unwrap();
        sync_narrative_state_entities(
            &connection,
            1,
            1,
            10,
            1,
            "旅人",
            "茶馆",
            "询问去向",
            "道谢",
            "一段新叙事摘要",
        )
        .unwrap();
        let entities = load_entities(&connection, 1, 1).unwrap();
        let task = entities.iter().find(|entity| entity.id == task_id).unwrap();
        assert_eq!(task.status, "COMPLETED");
        assert_eq!(task.payload, before);
        assert_eq!(task.summary.as_deref(), Some("向老板打听故友"));
        let scene = entities
            .iter()
            .find(|entity| entity.name == "茶馆")
            .unwrap();
        assert_eq!(scene.summary.as_deref(), Some("旧木桌与雨窗"));
        let snapshot: String = connection
            .query_row(
                "SELECT payload FROM SimulationEntityState WHERE entityId=?1 AND nodeId=10",
                [task_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(&snapshot).unwrap(), before);
    }

    #[test]
    fn narrative_sync_reuses_node_keyed_tasks_without_reviving_or_duplicating_them() {
        let (connection, _) = initialized_world();
        let task_id = find_entity_id(
            &connection,
            1,
            1,
            "TASK",
            &stable_text_key("task", "询问去向"),
        )
        .unwrap()
        .unwrap();
        connection.execute("UPDATE SimulationEntity SET entityKey='chapter-node-20',status='COMPLETED' WHERE id=?1", [task_id]).unwrap();
        let before = load_entity_payload(&connection, task_id).unwrap();
        clone_state_graph_to_branch(&connection, 1, 1, 2).unwrap();
        sync_narrative_state_entities(
            &connection,
            1,
            1,
            21,
            1,
            "旅人",
            "茶馆",
            "询问去向",
            "回顾线索",
            "新的摘要",
        )
        .unwrap();
        let entities = load_entities(&connection, 1, 1).unwrap();
        let matches = entities
            .iter()
            .filter(|entity| entity.entity_type == "TASK" && entity.name == "询问去向")
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, task_id);
        assert_eq!(matches[0].entity_key, "chapter-node-20");
        assert_eq!(matches[0].status, "COMPLETED");
        assert_eq!(matches[0].payload, before);
        let focused: i64 = connection.query_row("SELECT toEntityId FROM SimulationRelation WHERE worldbookId=1 AND branchId=1 AND relationType='ACTOR_FOCUS_ON' AND status='ACTIVE'", [], |row| row.get(0)).unwrap();
        assert_eq!(focused, task_id);
    }

    #[test]
    fn name_fallback_rejects_ambiguous_task_identity() {
        let (connection, _) = initialized_world();
        upsert_entity(
            &connection,
            1,
            1,
            "TASK",
            "chapter-node-20".into(),
            "续章".into(),
            None,
            "ACTIVE",
            json!({}),
            None,
        )
        .unwrap();
        upsert_entity(
            &connection,
            1,
            1,
            "TASK",
            "chapter-node-21".into(),
            "续章".into(),
            None,
            "ACTIVE",
            json!({}),
            None,
        )
        .unwrap();
        assert!(upsert_task_entity(&connection, 1, 1, "续章", None, None)
            .unwrap_err()
            .contains("多个同名任务"));
        assert!(
            find_entity_id(&connection, 1, 1, "TASK", &stable_text_key("task", "续章"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn cloned_or_running_branch_cannot_be_reseeded_from_global_actor_templates() {
        let (connection, seed) = initialized_world();
        clone_state_graph_to_branch(&connection, 1, 1, 2).unwrap();
        connection
            .execute(
                "UPDATE Actor SET profile='{\"personality\":\"被全局修改\"}' WHERE id=2",
                [],
            )
            .unwrap();
        let before = load_entities(&connection, 1, 2).unwrap();
        let error = sync_world_state_entities(
            &connection,
            1,
            1,
            2,
            1,
            "覆盖",
            "",
            "旅人",
            "过客",
            "",
            "茶馆",
            "询问去向",
            &seed,
        )
        .unwrap_err();
        assert!(error.contains("分支已有状态"));
        let after = load_entities(&connection, 1, 2).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(
            after
                .iter()
                .find(|entity| entity.name == "老板")
                .unwrap()
                .payload["profile"]["personality"],
            "谨慎"
        );
        assert_eq!(
            load_relations(&connection, 1, 1).unwrap().len(),
            load_relations(&connection, 1, 2).unwrap().len()
        );
    }
}
