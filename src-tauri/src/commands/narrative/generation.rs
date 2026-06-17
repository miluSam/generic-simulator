use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::{AppPaths, AppState},
    commands::state_machine::graph::{
        apply_state_change_proposal, load_entities, load_relations, sync_narrative_state_entities,
    },
    commands::state_machine::memory::{
        auto_promote_important_memories, branch_memory_prefix,
        enqueue_memory_compression_task_internal, process_pending_async_tasks_internal,
    },
    models::{
        GenerateNarrativeTurnInput, NarrativeChoiceDto, NarrativeNodeSummaryDto,
        NarrativeTurnResultDto,
    },
    services::{
        desktop_logging::record_command_error,
        state_machine::{
            build_choice_set_from_actions, derive_event_lifecycle, ensure_selected_action_allowed,
            resolve_available_actions, validate_narrative_state_patch,
            NarrativePatchValidationContext, RuntimeActionKind, RuntimeActionResolverContext,
            RuntimeResolvedAction,
        },
        world_runtime::{
            execute_prepared_world_runtime_skill, load_default_chat_model,
            prepare_world_runtime_skill, PreparedWorldRuntimeSkill,
        },
    },
};

const BLOCKER_SUFFIX: &str = "并确认下一步真正的阻力来自谁";

#[tauri::command]
pub fn list_narrative_nodes(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<NarrativeNodeSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let branch_id = resolve_branch_id(&connection, worldbook_id, branch_id)?;
    let limit = limit.unwrap_or(12).clamp(1, 100);

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        nn.id,
        nn.worldbookId,
        nn.branchId,
        nn.nodeType,
        nn.mode,
        json_extract(ns.structured, '$.currentScene') AS currentScene,
        json_extract(ns.structured, '$.currentTask') AS currentTask,
        COALESCE(substr(ns.prose, 1, 240), nn.inputText, '') AS prosePreview,
        nn.selectedChoice,
        nn.inputText,
        nn.choiceSet,
        nn.createdAt
      FROM NarrativeNode nn
      LEFT JOIN NarrativeSegment ns ON ns.nodeId = nn.id
      WHERE nn.worldbookId = ?1 AND nn.branchId = ?2
      ORDER BY nn.createdAt DESC, nn.id DESC
      LIMIT ?3
      "#,
        )
        .map_err(|error| format!("准备叙事节点查询失败：{error}"))?;

    let rows = statement
        .query_map(params![worldbook_id, branch_id, limit], |row| {
            Ok(NarrativeNodeSummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                branch_id: row.get(2)?,
                node_type: row.get(3)?,
                mode: row.get(4)?,
                current_scene: row.get(5)?,
                current_task: row.get(6)?,
                prose_preview: row.get(7)?,
                selected_choice: row.get(8)?,
                input_text: row.get(9)?,
                choice_set: row
                    .get::<_, Option<String>>(10)?
                    .and_then(|raw| serde_json::from_str::<Vec<NarrativeChoiceDto>>(&raw).ok())
                    .unwrap_or_default(),
                created_at: row.get(11)?,
            })
        })
        .map_err(|error| format!("执行叙事节点查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取叙事节点列表失败：{error}"))
}

#[tauri::command]
pub fn generate_narrative_turn(
    state: State<'_, AppState>,
    input: GenerateNarrativeTurnInput,
) -> Result<NarrativeTurnResultDto, String> {
    let worldbook_id = input.worldbook_id;
    let branch_id = input.branch_id;
    let result = generate_narrative_turn_inner(&state, input);
    if let Err(error) = &result {
        if let Ok(paths) = state.current_paths() {
            record_command_error(
                &paths,
                "generate_narrative_turn",
                Some(worldbook_id),
                branch_id,
                error,
            );
        } else {
            log::error!(
                target: "generic_simulator::desktop_command",
                "generate_narrative_turn 失败，且无法读取日志路径：{}",
                error
            );
        }
    }
    result
}

fn generate_narrative_turn_inner(
    state: &State<'_, AppState>,
    input: GenerateNarrativeTurnInput,
) -> Result<NarrativeTurnResultDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let wb_ctx = load_worldbook_context(&connection, input.worldbook_id)?;
    let branch = load_branch_context(&connection, input.worldbook_id, input.branch_id)?;
    let actor = load_playable_actor(&connection, input.worldbook_id)?;
    let world = load_world_context(&connection, input.worldbook_id)?;
    let latest_state = load_latest_state(
        &connection,
        input.worldbook_id,
        branch.id,
        branch.include_legacy,
    )?
    .ok_or_else(|| "缺少初始状态，无法推进剧情".to_string())?;
    let latest_node = load_latest_node(&connection, input.worldbook_id, branch.id)?;

    let has_action = trim_optional_string(input.selected_choice.clone()).is_some()
        || trim_optional_string(input.custom_input.clone()).is_some();
    if latest_node.is_some() && !has_action {
        return Err("继续推进时至少需要一个选项或一段输入".to_string());
    }

    let context = build_narrative_context(&wb_ctx, &world, &actor, &latest_state);
    let current_mode = if latest_node.is_none() {
        normalize_mode(wb_ctx.default_mode.as_str())
    } else {
        normalize_mode(input.mode.as_str())
    };
    let state_entities = load_entities(&connection, input.worldbook_id, branch.id)?;
    let state_relations = load_relations(&connection, input.worldbook_id, branch.id)?;
    let available_actions = resolve_available_actions(&RuntimeActionResolverContext {
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: context.current_scene.clone(),
        current_task: context.current_task.clone(),
        known_regions: context.regions.clone(),
    });
    let selected_action = if latest_node.is_none() {
        None
    } else {
        ensure_selected_action_allowed(
            current_mode,
            input.selected_choice.as_deref(),
            input.custom_input.as_deref(),
            &available_actions,
        )?
    };
    let action_text = selected_action
        .as_ref()
        .map(|action| action.label.clone())
        .or_else(|| trim_optional_string(input.selected_choice.clone()))
        .or_else(|| trim_optional_string(input.custom_input.clone()))
        .unwrap_or_else(|| "开场生成".to_string());
    let fallback_draft = if latest_node.is_none() {
        build_opening_narrative(&context, &available_actions)
    } else {
        build_advanced_narrative(&context, current_mode, action_text.as_str(), selected_action.as_ref())
    };

    let memory_context = load_narrative_memory_context(
        &connection,
        input.worldbook_id,
        branch.id,
        actor.id,
        branch.include_legacy,
    )?;
    let style_guide = resolve_style_guide(
        &paths,
        &connection,
        latest_state.worldbook_version_id,
        &world,
        &context,
    )?;
    let loop_guard = resolve_loop_guard(
        &paths,
        &connection,
        input.worldbook_id,
        branch.id,
        branch.include_legacy,
        latest_state.worldbook_version_id,
        &context,
        latest_state.current_scene.as_deref(),
        latest_state.current_task.as_deref(),
    )?;
    let event_lifecycle = state_entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.name == context.current_task)
        .map(|entity| derive_event_lifecycle(Some(&entity.payload)))
        .unwrap_or_else(|| derive_event_lifecycle(None));

    let narrative_variables = build_narrative_variables(
        &context,
        latest_node.as_ref().and_then(|node| node.prose.clone()),
        current_mode,
        action_text.as_str(),
        &available_actions,
        selected_action.as_ref(),
        &event_lifecycle,
        &memory_context,
        loop_guard.as_str(),
        style_guide.as_str(),
    );
    let prepared = latest_state
        .worldbook_version_id
        .map(|worldbook_version_id| {
            prepare_world_runtime_skill(
                &connection,
                worldbook_version_id,
                "NARRATIVE_WRITER",
                &narrative_variables,
            )
        })
        .transpose()?
        .flatten()
        .or_else(|| {
            build_default_narrative_skill(&connection, &context, &narrative_variables)
                .ok()
                .flatten()
        });
    let runtime_result = tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(
        &paths,
        prepared,
        narrative_draft_to_value(&fallback_draft),
        "narrative.desktop_fallback",
    ))?;
    let parsed_draft = parse_narrative_draft(runtime_result.data.clone(), &context, &fallback_draft);
    let guarded_draft =
        enforce_draft_action_guardrails(parsed_draft, &context, selected_action.as_ref());
    let next_actions = resolve_available_actions(&RuntimeActionResolverContext {
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: guarded_draft.current_scene.clone(),
        current_task: guarded_draft.current_task.clone(),
        known_regions: context.regions.clone(),
    });
    let final_choice_set = if guarded_draft.choice_set.is_empty() {
        let mut actions = build_choice_set_from_actions(&next_actions);
        actions.truncate(3);
        actions
    } else {
        let mut choices = guarded_draft.choice_set.clone();
        choices.truncate(3);
        choices
    };
    let draft = NarrativeDraft {
        choice_set: final_choice_set,
        ..guarded_draft
    };
    let patch_validation_errors = runtime_result
        .data
        .get("stateProposal")
        .map(|proposal| {
            validate_narrative_state_patch(
                &NarrativePatchValidationContext {
                    entities: state_entities.clone(),
                    player_entity_key: format!("actor-{}", actor.id),
                    allowed_actions: available_actions.clone(),
                    selected_action: selected_action.clone(),
                },
                proposal,
            )
        })
        .unwrap_or_default();

    let node_mode = current_mode.to_string();
    let node_type = if latest_node.is_none() {
        "START".to_string()
    } else if current_mode == "CHOICE" {
        "CHOICE".to_string()
    } else {
        "DIALOGUE".to_string()
    };
    let idempotency_key = format!(
        "desktop:{}:{}:{}:{}",
        input.worldbook_id,
        branch.id,
        node_mode,
        current_millis()
    );
    let canonical_selected_choice = if current_mode == "CHOICE" {
        selected_action
            .as_ref()
            .map(|action| action.label.clone())
            .or_else(|| trim_optional_string(input.selected_choice.clone()))
    } else {
        None
    };

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启剧情推进事务失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO NarrativeNode (
        worldbookId, worldbookVersionId, parentId, actorId, branchId, nodeType, mode, status,
        inputText, selectedChoice, choiceSet, planningData, stateDelta, idempotencyKey, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'COMPLETED', ?8, ?9, ?10, ?11, ?12, ?13, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
        latest_state.worldbook_version_id,
        latest_node.as_ref().map(|node| node.id),
        actor.id,
        branch.id,
        node_type,
        node_mode,
        trim_optional_string(input.custom_input.clone()),
        canonical_selected_choice,
        serde_json::to_string_pretty(&draft.choice_set).map_err(|error| format!("序列化选项集合失败：{error}"))?,
        serde_json::to_string_pretty(&json!({
          "summary": draft.summary,
          "actionText": action_text,
          "selectedActionId": selected_action.as_ref().map(|action| action.id.clone()),
          "allowedActionIds": available_actions.iter().map(|action| action.id.clone()).collect::<Vec<_>>(),
          "patchValidationErrors": patch_validation_errors.clone(),
          "usedFallback": runtime_result.used_fallback,
        }))
        .map_err(|error| format!("序列化规划数据失败：{error}"))?,
        serde_json::to_string_pretty(&json!({
          "sceneChanged": draft.state_delta.scene_changed,
          "taskChanged": draft.state_delta.task_changed,
          "roundAdvanced": draft.state_delta.round_advanced,
        }))
        .map_err(|error| format!("序列化状态变化失败：{error}"))?,
        idempotency_key,
      ],
    )
    .map_err(|error| format!("写入叙事节点失败：{error}"))?;
    let node_id = transaction.last_insert_rowid();

    transaction
        .execute(
            r#"
      INSERT INTO NarrativeSegment (nodeId, prose, structured, createdAt, updatedAt)
      VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            params![
                node_id,
                draft.prose.as_str(),
                serde_json::to_string_pretty(&json!({
                  "summary": draft.summary,
                  "currentScene": draft.current_scene,
                  "currentTask": draft.current_task,
                }))
                .map_err(|error| format!("序列化叙事结构失败：{error}"))?,
            ],
        )
        .map_err(|error| format!("写入叙事正文失败：{error}"))?;

    let mut next_global_state = latest_state.global_state.clone();
    if let Value::Object(ref mut global_state) = next_global_state {
        global_state.insert("lastAction".to_string(), Value::String(action_text.clone()));
    }

    transaction
    .execute(
      r#"
      INSERT INTO SimulationState (
        worldbookId, worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
        world.worldbook_id,
        latest_state.worldbook_version_id,
        branch.id,
        draft.current_scene.as_str(),
        draft.current_task.as_str(),
        draft.current_time.as_str(),
        serde_json::to_string_pretty(&next_global_state).map_err(|error| format!("序列化全局状态失败：{error}"))?,
        serde_json::to_string_pretty(&latest_state.resource_state).map_err(|error| format!("序列化资源状态失败：{error}"))?,
      ],
    )
    .map_err(|error| format!("写入模拟状态失败：{error}"))?;

    let memory_prefix = branch_memory_prefix(branch.id);
    upsert_branch_memory(
        &transaction,
        input.worldbook_id,
        branch.id,
        actor.id,
        node_id,
        "STORY_STATE",
        format!("{memory_prefix}active-story-state"),
        json!({
          "latestChoice": trim_optional_string(input.selected_choice.clone()),
          "latestInput": trim_optional_string(input.custom_input.clone()),
          "currentScene": draft.current_scene,
          "currentTask": draft.current_task,
          "sourceNodeId": node_id,
        }),
        95,
    )?;
    upsert_branch_memory(
        &transaction,
        input.worldbook_id,
        branch.id,
        actor.id,
        node_id,
        "TASK",
        format!("{memory_prefix}active-task"),
        json!({
          "currentTask": draft.current_task,
          "sourceNodeId": node_id,
          "latestChoice": trim_optional_string(input.selected_choice.clone()),
        }),
        90,
    )?;
    upsert_branch_memory(
        &transaction,
        input.worldbook_id,
        branch.id,
        actor.id,
        node_id,
        "LOCATION",
        format!("{memory_prefix}active-location"),
        json!({
          "currentScene": draft.current_scene,
          "sourceNodeId": node_id,
        }),
        88,
    )?;
    upsert_branch_memory(
        &transaction,
        input.worldbook_id,
        branch.id,
        actor.id,
        node_id,
        "RECENT_CONTEXT",
        format!("{memory_prefix}node-{node_id}"),
        json!({
          "summary": draft.summary,
          "currentScene": draft.current_scene,
          "currentTask": draft.current_task,
        }),
        72,
    )?;

    sync_narrative_state_entities(
        &transaction,
        input.worldbook_id,
        branch.id,
        node_id,
        actor.id,
        actor.name.as_str(),
        draft.current_scene.as_str(),
        draft.current_task.as_str(),
        action_text.as_str(),
        draft.summary.as_str(),
    )?;

    // 如果 LLM 产出了结构化状态变更提案，经 schema 校验后落库
    if patch_validation_errors.is_empty() {
        if let Some(state_proposal) = runtime_result.data.get("stateProposal") {
            let _ = apply_state_change_proposal(
                &transaction,
                input.worldbook_id,
                branch.id,
                node_id,
                latest_state.worldbook_version_id,
                state_proposal,
            );
        }
    }

    transaction
        .execute(
            r#"
      UPDATE NarrativeBranch
      SET headNodeId = ?2, updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![branch.id, node_id],
        )
        .map_err(|error| format!("更新分支头节点失败：{error}"))?;

    transaction
        .execute(
            r#"
      UPDATE Worldbook
      SET status = 'ACTIVE', activeBranchId = ?2, updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![input.worldbook_id, branch.id],
        )
        .map_err(|error| format!("更新世界活动分支失败：{error}"))?;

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
        input.worldbook_id,
        latest_state.worldbook_version_id,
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
        branch.id,
      ],
    )
    .map_err(|error| format!("写入叙事运行日志失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交剧情推进事务失败：{error}"))?;

    let mut task_ids = Vec::new();
    if let Some(task_id) =
        enqueue_memory_compression_task_internal(&connection, input.worldbook_id, Some(branch.id))?
    {
        task_ids.push(task_id);
    }
    let _ = tauri::async_runtime::block_on(process_pending_async_tasks_internal(&paths, 5))?;

    let _ = auto_promote_important_memories(&connection, input.worldbook_id, branch.id);

    Ok(NarrativeTurnResultDto {
        node_id,
        branch_id: branch.id,
        prose: draft.prose,
        summary: draft.summary,
        current_scene: draft.current_scene,
        current_task: draft.current_task,
        current_time: draft.current_time,
        choice_set: draft.choice_set,
        task_ids,
        used_fallback: runtime_result.used_fallback,
        model_name: runtime_result.model_name,
        provider_name: runtime_result.provider_name,
        error_type: runtime_result.error_type,
        error_message: runtime_result.error_message,
    })
}

#[derive(Clone)]
struct WorldbookContext {
    name: String,
    genre: String,
    default_mode: String,
}

#[derive(Clone)]
struct BranchContext {
    id: i64,
    include_legacy: bool,
}

#[derive(Clone)]
struct ActorContext {
    id: i64,
    name: String,
    role: Option<String>,
    biography: Option<String>,
    profile: Value,
}

#[derive(Clone)]
struct WorldContext {
    worldbook_id: i64,
    name: String,
    summary: Option<String>,
    regions: Option<Value>,
    factions: Option<Value>,
    raw_definition: Value,
}

#[derive(Clone)]
struct StateContext {
    worldbook_version_id: Option<i64>,
    current_scene: Option<String>,
    current_task: Option<String>,
    current_time: Option<String>,
    global_state: Value,
    resource_state: Value,
}

#[derive(Clone)]
struct LatestNodeContext {
    id: i64,
    prose: Option<String>,
}

#[derive(Clone)]
struct NarrativeMemoryContext {
    permanent_memories: Vec<Value>,
    summary_memories: Vec<Value>,
    active_story_state: Option<Value>,
}

#[derive(Clone)]
struct NarrativeContext {
    worldbook_name: String,
    genre: String,
    world_name: String,
    world_summary: String,
    world_tone: Option<String>,
    world_background: Option<String>,
    current_scene: String,
    current_task: String,
    current_time: String,
    playable_actor_name: String,
    playable_actor_role: Option<String>,
    playable_actor_biography: Option<String>,
    actor_tags: Vec<String>,
    regions: Vec<String>,
    factions: Vec<String>,
}

#[derive(Clone)]
struct NarrativeStateDelta {
    scene_changed: bool,
    task_changed: bool,
    round_advanced: bool,
}

#[derive(Clone)]
struct NarrativeDraft {
    prose: String,
    summary: String,
    current_scene: String,
    current_task: String,
    current_time: String,
    choice_set: Vec<NarrativeChoiceDto>,
    state_delta: NarrativeStateDelta,
}

fn load_worldbook_context(
    connection: &Connection,
    worldbook_id: i64,
) -> Result<WorldbookContext, String> {
    connection
        .query_row(
            r#"SELECT name, COALESCE(genre, ''), COALESCE(status, 'DRAFT') FROM Worldbook WHERE id = ?1 LIMIT 1"#,
            [worldbook_id],
            |row| {
                Ok(WorldbookContext {
                    name: row.get(0)?,
                    genre: row.get(1)?,
                    default_mode: "MIXED".to_string(),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取世界失败：{error}"))?
        .ok_or_else(|| "世界不存在".to_string())
}

fn load_branch_context(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<BranchContext, String> {
    let resolved = match branch_id {
        Some(id) => connection
            .query_row(
                r#"SELECT id, key FROM NarrativeBranch WHERE id = ?1 AND worldbookId = ?2 LIMIT 1"#,
                params![id, worldbook_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|error| format!("读取分支失败：{error}"))?,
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
            .map_err(|error| format!("读取活动分支失败：{error}"))?,
    }
    .ok_or_else(|| "世界分支不存在".to_string())?;

    Ok(BranchContext {
        id: resolved.0,
        include_legacy: resolved.1 == "main",
    })
}

fn load_playable_actor(connection: &Connection, worldbook_id: i64) -> Result<ActorContext, String> {
    connection
        .query_row(
            r#"
      SELECT id, name, role, biography, profile
      FROM Actor
      WHERE worldbookId = ?1 AND isPlayable = 1
      ORDER BY updatedAt DESC, id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| {
                let profile_text: Option<String> = row.get(4)?;
                Ok(ActorContext {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    role: row.get(2)?,
                    biography: row.get(3)?,
                    profile: profile_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!({})),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取主控角色失败：{error}"))?
        .ok_or_else(|| "世界缺少主控角色".to_string())
}

fn load_world_context(connection: &Connection, worldbook_id: i64) -> Result<WorldContext, String> {
    connection
        .query_row(
            r#"
      SELECT id, name, summary, regions, factions, rawDefinition
      FROM Worldbook
      WHERE id = ?1
      ORDER BY updatedAt DESC, id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| {
                let regions_text: Option<String> = row.get(3)?;
                let factions_text: Option<String> = row.get(4)?;
                let raw_definition_text: Option<String> = row.get(5)?;
                Ok(WorldContext {
                    worldbook_id: row.get(0)?,
                    name: row.get(1)?,
                    summary: row.get(2)?,
                    regions: regions_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    factions: factions_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    raw_definition: raw_definition_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!({})),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取世界观失败：{error}"))?
        .ok_or_else(|| "请先创建世界观".to_string())
}

fn load_latest_state(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    include_legacy: bool,
) -> Result<Option<StateContext>, String> {
    let state = connection
        .query_row(
            r#"
      SELECT worldbookVersionId, currentScene, currentTask, currentTime, globalState, resourceState
      FROM SimulationState
      WHERE worldbookId = ?1 AND branchId = ?2
      ORDER BY createdAt DESC, id DESC
      LIMIT 1
      "#,
            params![worldbook_id, branch_id],
            |row| {
                let global_state_text: Option<String> = row.get(4)?;
                let resource_state_text: Option<String> = row.get(5)?;
                Ok(StateContext {
                    worldbook_version_id: row.get(0)?,
                    current_scene: row.get(1)?,
                    current_task: row.get(2)?,
                    current_time: row.get(3)?,
                    global_state: global_state_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!({})),
                    resource_state: resource_state_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!([])),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取分支状态失败：{error}"))?;

    if state.is_some() {
        return Ok(state);
    }

    if !include_legacy {
        return Ok(None);
    }

    connection
        .query_row(
            r#"
      SELECT worldbookVersionId, currentScene, currentTask, currentTime, globalState, resourceState
      FROM SimulationState
      WHERE worldbookId = ?1 AND branchId IS NULL
      ORDER BY createdAt DESC, id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| {
                let global_state_text: Option<String> = row.get(4)?;
                let resource_state_text: Option<String> = row.get(5)?;
                Ok(StateContext {
                    worldbook_version_id: row.get(0)?,
                    current_scene: row.get(1)?,
                    current_task: row.get(2)?,
                    current_time: row.get(3)?,
                    global_state: global_state_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!({})),
                    resource_state: resource_state_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .unwrap_or_else(|| json!([])),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取主线遗留状态失败：{error}"))
}

fn load_latest_node(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<Option<LatestNodeContext>, String> {
    connection
        .query_row(
            r#"
      SELECT nn.id, ns.prose
      FROM NarrativeNode nn
      LEFT JOIN NarrativeSegment ns ON ns.nodeId = nn.id
      WHERE nn.worldbookId = ?1 AND nn.branchId = ?2
      ORDER BY nn.createdAt DESC, nn.id DESC
      LIMIT 1
      "#,
            params![worldbook_id, branch_id],
            |row| {
                Ok(LatestNodeContext {
                    id: row.get(0)?,
                    prose: row.get(1)?,
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取最新叙事节点失败：{error}"))
}

fn resolve_branch_id(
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

fn build_narrative_context(
    wb_ctx: &WorldbookContext,
    world: &WorldContext,
    actor: &ActorContext,
    state: &StateContext,
) -> NarrativeContext {
    let world_background_from_global = state
        .global_state
        .get("worldBackground")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let world_background_from_raw = world
        .raw_definition
        .get("worldBackground")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .or_else(|| {
            world
                .raw_definition
                .get("sourceBrief")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        });
    let actor_tags = actor
        .profile
        .get("tags")
        .map(value_to_string_array)
        .unwrap_or_default();

    NarrativeContext {
        worldbook_name: wb_ctx.name.clone(),
        genre: wb_ctx.genre.clone(),
        world_name: world.name.clone(),
        world_summary: world
            .summary
            .clone()
            .unwrap_or_else(|| "一个尚待展开的世界".to_string()),
        world_tone: state
            .global_state
            .get("worldTone")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        world_background: world_background_from_global.or(world_background_from_raw),
        current_scene: state
            .current_scene
            .clone()
            .unwrap_or_else(|| "未知场景".to_string()),
        current_task: state
            .current_task
            .clone()
            .unwrap_or_else(|| "等待新的任务".to_string()),
        current_time: state
            .current_time
            .clone()
            .unwrap_or_else(|| "第一幕".to_string()),
        playable_actor_name: actor.name.clone(),
        playable_actor_role: actor.role.clone(),
        playable_actor_biography: actor.biography.clone(),
        actor_tags,
        regions: world
            .regions
            .as_ref()
            .map(value_to_string_array)
            .unwrap_or_default(),
        factions: world
            .factions
            .as_ref()
            .map(value_to_string_array)
            .unwrap_or_default(),
    }
}

fn load_narrative_memory_context(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: i64,
    include_legacy: bool,
) -> Result<NarrativeMemoryContext, String> {
    let memory_prefix = branch_memory_prefix(branch_id);
    let active_story_key = format!("{memory_prefix}active-story-state");
    let recent_prefix = format!("{memory_prefix}node-");

    // 优先加载永久记忆（无上限，全部载入）
    let mut permanent_statement = connection
        .prepare(
            r#"
      SELECT type, memoryKey, content, isCompressed, isPermanent, branchId
      FROM MemoryEntry
      WHERE worldbookId = ?1
        AND (actorId = ?2 OR actorId IS NULL)
        AND isPermanent = 1
        AND (
          branchId = ?3
          OR (?4 = 1 AND branchId IS NULL)
        )
      ORDER BY importance DESC, createdAt DESC, id DESC
      "#,
        )
        .map_err(|error| format!("准备永久记忆查询失败：{error}"))?;

    let permanent_entries = permanent_statement
        .query_map(
            params![
                worldbook_id,
                actor_id,
                branch_id,
                if include_legacy { 1 } else { 0 }
            ],
            |row| {
                let content_text: String = row.get(2)?;
                Ok(serde_json::from_str::<Value>(&content_text)
                    .unwrap_or_else(|_| Value::String(content_text)))
            },
        )
        .map_err(|error| format!("执行永久记忆查询失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取永久记忆失败：{error}"))?;

    // 加载普通记忆（按重要性排序，动态容量：总上限 200 条减去永久记忆占用）
    let remaining_capacity = 200_i64.saturating_sub(permanent_entries.len() as i64).max(20);

    let mut statement = connection
        .prepare(
            r#"
      SELECT type, memoryKey, content, isCompressed, isPermanent, branchId
      FROM MemoryEntry
      WHERE worldbookId = ?1
        AND (actorId = ?2 OR actorId IS NULL)
        AND isPermanent = 0
        AND (
          branchId = ?3
          OR (?4 = 1 AND branchId IS NULL)
        )
      ORDER BY importance DESC, updatedAt DESC, id DESC
      LIMIT ?5
      "#,
        )
        .map_err(|error| format!("准备叙事记忆查询失败：{error}"))?;

    let entries = statement
        .query_map(
            params![
                worldbook_id,
                actor_id,
                branch_id,
                if include_legacy { 1 } else { 0 },
                remaining_capacity,
            ],
            |row| {
                let content_text: String = row.get(2)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    serde_json::from_str::<Value>(&content_text)
                        .unwrap_or_else(|_| Value::String(content_text)),
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, i64>(4)? != 0,
                    row.get::<_, Option<i64>>(5)?,
                ))
            },
        )
        .map_err(|error| format!("执行叙事记忆查询失败：{error}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取叙事记忆失败：{error}"))?;

    let summary_memories = entries
        .iter()
        .filter(|(memory_type, _, _, _, _, _)| memory_type.as_str() == "SUMMARY_MEMORY")
        .map(|(_, _, content, _, _, _)| content.clone())
        .collect::<Vec<_>>();
    let active_story_state = entries
        .iter()
        .find(|(memory_type, memory_key, _, _, _, branch)| {
            memory_type == "STORY_STATE"
                && (memory_key == &active_story_key
                    || (include_legacy && branch.is_none() && memory_key == "active-story-state"))
        })
        .map(|(_, _, content, _, _, _)| content.clone());
    let _recent_context = entries
        .iter()
        .filter(|(memory_type, memory_key, _, is_compressed, _, branch)| {
            memory_type == "RECENT_CONTEXT"
                && !*is_compressed
                && (memory_key.starts_with(recent_prefix.as_str())
                    || (include_legacy && branch.is_none() && memory_key.starts_with("node-")))
        })
        .map(|(_, _, content, _, _, _)| content.clone())
        .collect::<Vec<_>>();

    Ok(NarrativeMemoryContext {
        permanent_memories: permanent_entries,
        summary_memories,
        active_story_state,
    })
}

fn resolve_style_guide(
    paths: &AppPaths,
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    world: &WorldContext,
    context: &NarrativeContext,
) -> Result<String, String> {
    let fallback_text = "保持连续小说 prose，避免标题、列表和结构化字段。".to_string();
    let Some(worldbook_version_id) = worldbook_version_id else {
        return Ok(fallback_text);
    };

    let mut variables = HashMap::new();
    variables.insert("candidateOutput".to_string(), Value::Null);
    variables.insert(
        "worldSummary".to_string(),
        Value::String(context.world_summary.clone()),
    );
    variables.insert(
        "worldRules".to_string(),
        world
            .regions
            .clone()
            .unwrap_or_else(|| Value::Array(Vec::new())),
    );
    let prepared =
        prepare_world_runtime_skill(connection, worldbook_version_id, "STYLE_GUARD", &variables)?;
    let result = tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(
        paths,
        prepared,
        json!({
          "styleGuide": fallback_text,
          "forbiddenPatterns": [],
          "languageNotes": [],
        }),
        "world.module.style_guard",
    ))?;

    Ok(result
        .data
        .get("styleGuide")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_text))
}

fn resolve_loop_guard(
    paths: &AppPaths,
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    include_legacy: bool,
    worldbook_version_id: Option<i64>,
    _context: &NarrativeContext,
    current_scene: Option<&str>,
    current_task: Option<&str>,
) -> Result<String, String> {
    let fallback_text = "避免重复最近两轮已经尝试过的动作、场景和任务结论。".to_string();
    let Some(worldbook_version_id) = worldbook_version_id else {
        return Ok(fallback_text);
    };

    let recent_nodes = load_recent_node_actions(connection, worldbook_id, branch_id, include_legacy)?;
    let mut variables = HashMap::new();
    variables.insert(
        "recentActions".to_string(),
        Value::Array(
            recent_nodes
                .iter()
                .map(|value| Value::String(value.clone()))
                .collect(),
        ),
    );
    variables.insert(
        "recentScenes".to_string(),
        Value::Array(
            current_scene
                .map(|scene| vec![Value::String(scene.to_string())])
                .unwrap_or_default(),
        ),
    );
    variables.insert(
        "recentTasks".to_string(),
        Value::Array(
            current_task
                .map(|task| vec![Value::String(task.to_string())])
                .unwrap_or_default(),
        ),
    );
    variables.insert("failedAttempts".to_string(), Value::Array(Vec::new()));

    let prepared =
        prepare_world_runtime_skill(connection, worldbook_version_id, "LOOP_GUARD", &variables)?;
    let result = tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(
        paths,
        prepared,
        json!({
          "loopGuard": fallback_text,
          "blockedPatterns": [],
          "mustAvoid": [],
        }),
        "world.module.loop_guard",
    ))?;

    Ok(result
        .data
        .get("loopGuard")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_text))
}

fn load_recent_node_actions(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    include_legacy: bool,
) -> Result<Vec<String>, String> {
    let mut statement = connection
        .prepare(
            r#"
      SELECT COALESCE(selectedChoice, inputText, '开场生成')
      FROM NarrativeNode
      WHERE worldbookId = ?1
        AND (
          branchId = ?2
          OR (?3 = 1 AND branchId IS NULL)
        )
      ORDER BY createdAt DESC, id DESC
      LIMIT 5
      "#,
        )
        .map_err(|error| format!("准备近期叙事节点查询失败：{error}"))?;

    let rows = statement
        .query_map(
            params![worldbook_id, branch_id, if include_legacy { 1 } else { 0 }],
            |row| row.get::<_, String>(0),
        )
        .map_err(|error| format!("执行近期叙事节点查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取近期叙事节点失败：{error}"))
}

fn build_narrative_variables(
    context: &NarrativeContext,
    previous_prose: Option<String>,
    mode: &str,
    action_text: &str,
    available_actions: &[RuntimeResolvedAction],
    selected_action: Option<&RuntimeResolvedAction>,
    event_lifecycle: &crate::services::state_machine::EventLifecycleState,
    memory_context: &NarrativeMemoryContext,
    loop_guard: &str,
    style_guide: &str,
) -> HashMap<String, Value> {
    let mut variables = HashMap::new();
    variables.insert(
        "worldbookName".to_string(),
        Value::String(context.worldbook_name.clone()),
    );
    variables.insert("genre".to_string(), Value::String(context.genre.clone()));
    variables.insert(
        "worldName".to_string(),
        Value::String(context.world_name.clone()),
    );
    variables.insert(
        "worldSummary".to_string(),
        Value::String(context.world_summary.clone()),
    );
    variables.insert(
        "worldTone".to_string(),
        context
            .world_tone
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "worldBackground".to_string(),
        context
            .world_background
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "currentScene".to_string(),
        Value::String(context.current_scene.clone()),
    );
    variables.insert(
        "currentTask".to_string(),
        Value::String(context.current_task.clone()),
    );
    variables.insert(
        "currentTime".to_string(),
        Value::String(context.current_time.clone()),
    );
    variables.insert(
        "playableActorName".to_string(),
        Value::String(context.playable_actor_name.clone()),
    );
    variables.insert(
        "playableActorRole".to_string(),
        context
            .playable_actor_role
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "playableActorBiography".to_string(),
        context
            .playable_actor_biography
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "actorTags".to_string(),
        Value::Array(
            context
                .actor_tags
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    variables.insert(
        "regions".to_string(),
        Value::Array(context.regions.iter().cloned().map(Value::String).collect()),
    );
    variables.insert(
        "factions".to_string(),
        Value::Array(
            context
                .factions
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    variables.insert(
        "previousProse".to_string(),
        previous_prose
            .map(Value::String)
            .unwrap_or(Value::String(String::new())),
    );
    variables.insert("mode".to_string(), Value::String(mode.to_string()));
    variables.insert(
        "actionText".to_string(),
        Value::String(action_text.to_string()),
    );
    variables.insert(
        "allowedActions".to_string(),
        Value::Array(
            available_actions
                .iter()
                .map(RuntimeResolvedAction::to_prompt_value)
                .collect(),
        ),
    );
    variables.insert(
        "selectedAction".to_string(),
        selected_action
            .map(RuntimeResolvedAction::to_prompt_value)
            .unwrap_or(Value::Null),
    );
    variables.insert("eventLifecycle".to_string(), event_lifecycle.to_prompt_value());
    variables.insert(
        "permanentMemories".to_string(),
        Value::Array(memory_context.permanent_memories.clone()),
    );
    variables.insert(
        "summaryMemories".to_string(),
        Value::Array(memory_context.summary_memories.clone()),
    );
    variables.insert(
        "activeStoryState".to_string(),
        memory_context
            .active_story_state
            .clone()
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "loopGuard".to_string(),
        Value::String(loop_guard.to_string()),
    );
    variables.insert(
        "styleGuide".to_string(),
        Value::String(style_guide.to_string()),
    );
    variables
}

fn parse_narrative_draft(
    value: Value,
    context: &NarrativeContext,
    fallback: &NarrativeDraft,
) -> NarrativeDraft {
    let prose = value
        .get("prose")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.prose.clone());
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.summary.clone());
    let current_scene = value
        .get("currentScene")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.current_scene.clone());
    let current_task = value
        .get("currentTask")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.current_task.clone());
    let current_time = value
        .get("currentTime")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback.current_time.clone());
    let choice_set = parse_choice_set(value.get("choiceSet"), fallback.choice_set.clone());
    let state_delta_value = value.get("stateDelta");

    NarrativeDraft {
        prose,
        summary,
        current_scene: current_scene.clone(),
        current_task: current_task.clone(),
        current_time,
        choice_set,
        state_delta: NarrativeStateDelta {
            scene_changed: state_delta_value
                .and_then(|delta| delta.get("sceneChanged"))
                .and_then(Value::as_bool)
                .unwrap_or(current_scene != context.current_scene),
            task_changed: state_delta_value
                .and_then(|delta| delta.get("taskChanged"))
                .and_then(Value::as_bool)
                .unwrap_or(current_task != context.current_task),
            round_advanced: state_delta_value
                .and_then(|delta| delta.get("roundAdvanced"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
        },
    }
}

fn parse_choice_set(
    value: Option<&Value>,
    fallback: Vec<NarrativeChoiceDto>,
) -> Vec<NarrativeChoiceDto> {
    let Some(Value::Array(items)) = value else {
        return fallback;
    };

    let parsed = items
        .iter()
        .filter_map(|item| {
            Some(NarrativeChoiceDto {
                id: item.get("id")?.as_str()?.trim().to_string(),
                label: item.get("label")?.as_str()?.trim().to_string(),
                intent: item
                    .get("intent")
                    .and_then(Value::as_str)
                    .unwrap_or("observe")
                    .trim()
                    .to_string(),
                difficulty: item
                    .get("difficulty")
                    .and_then(Value::as_str)
                    .unwrap_or("中")
                    .trim()
                    .to_string(),
            })
        })
        .filter(|choice| !choice.id.is_empty() && !choice.label.is_empty())
        .collect::<Vec<_>>();

    if parsed.is_empty() {
        fallback
    } else {
        parsed
    }
}

fn narrative_draft_to_value(draft: &NarrativeDraft) -> Value {
    json!({
      "prose": draft.prose,
      "summary": draft.summary,
      "currentScene": draft.current_scene,
      "currentTask": draft.current_task,
      "currentTime": draft.current_time,
      "choiceSet": draft.choice_set,
      "stateDelta": {
        "sceneChanged": draft.state_delta.scene_changed,
        "taskChanged": draft.state_delta.task_changed,
        "roundAdvanced": draft.state_delta.round_advanced,
      }
    })
}

fn upsert_branch_memory(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: i64,
    node_id: i64,
    memory_type: &str,
    memory_key: String,
    content: Value,
    importance: i64,
) -> Result<(), String> {
    connection
    .execute(
      r#"
      INSERT INTO MemoryEntry (
        worldbookId, branchId, actorId, nodeId, type, memoryKey, content, importance, isCompressed, isPermanent, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      ON CONFLICT(worldbookId, type, memoryKey) DO UPDATE SET
        branchId = excluded.branchId,
        actorId = excluded.actorId,
        nodeId = excluded.nodeId,
        content = excluded.content,
        importance = excluded.importance,
        isCompressed = 0,
        isPermanent = 0,
        updatedAt = CURRENT_TIMESTAMP
      "#,
      params![
        worldbook_id,
        branch_id,
        actor_id,
        node_id,
        memory_type,
        memory_key,
        serde_json::to_string_pretty(&content).map_err(|error| format!("序列化记忆内容失败：{error}"))?,
        importance,
      ],
    )
    .map_err(|error| format!("写入分支记忆失败：{error}"))?;
    Ok(())
}

fn normalize_mode(mode: &str) -> &str {
    match mode.trim().to_uppercase().as_str() {
        "DIALOGUE" => "DIALOGUE",
        _ => "CHOICE",
    }
}

fn build_opening_narrative(
    context: &NarrativeContext,
    available_actions: &[RuntimeResolvedAction],
) -> NarrativeDraft {
    let normalized_task = normalize_task_text(context.current_task.as_str());
    let prose = [
        format!(
            "{}{}站在{}，",
            context.playable_actor_name,
            context
                .playable_actor_role
                .as_deref()
                .map(|role| format!("以{role}的身份"))
                .unwrap_or_default(),
            context.current_scene
        ),
        format!("眼前展开的是{}最真实的一角。", context.world_name),
        context.world_summary.clone(),
        context
            .playable_actor_biography
            .as_deref()
            .map(|biography| {
                format!(
                    "对{}来说，这一切并不抽象，{biography}",
                    context.playable_actor_name
                )
            })
            .unwrap_or_default(),
        context
            .world_background
            .as_deref()
            .map(|background| format!("此刻的时代背景是{background}。"))
            .unwrap_or_default(),
        format!("当前最紧迫的事情，是{normalized_task}。"),
        context
            .world_tone
            .as_deref()
            .map(|tone| format!("整个局面带着明显的{tone}气息，任何迟疑都可能让线索从指缝间滑走。"))
            .unwrap_or_default(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<String>();

    NarrativeDraft {
        prose,
        summary: format!(
            "{}在{}面对开场任务：{normalized_task}",
            context.playable_actor_name, context.current_scene
        ),
        current_scene: context.current_scene.clone(),
        current_task: normalized_task.clone(),
        current_time: context.current_time.clone(),
        choice_set: build_choice_set_from_actions(available_actions),
        state_delta: NarrativeStateDelta {
            scene_changed: false,
            task_changed: false,
            round_advanced: true,
        },
    }
}

fn build_advanced_narrative(
    context: &NarrativeContext,
    mode: &str,
    action_text: &str,
    selected_action: Option<&RuntimeResolvedAction>,
) -> NarrativeDraft {
    let normalized = action_text.to_lowercase();
    let stable_current_task = normalize_task_text(context.current_task.as_str());
    let scene_changed = matches!(
        selected_action.map(|action| &action.kind),
        Some(RuntimeActionKind::Travel) | Some(RuntimeActionKind::Risk)
    ) || normalized.contains("前往")
        || normalized.contains("去")
        || normalized.contains("转移");
    let next_scene = selected_action
        .and_then(|action| action.target_location_name.clone())
        .unwrap_or_else(|| pick_next_scene(context, action_text, scene_changed));
    let task_changed = matches!(
        selected_action.map(|action| &action.kind),
        Some(RuntimeActionKind::Engage) | Some(RuntimeActionKind::Travel) | Some(RuntimeActionKind::Risk)
    ) || normalized.contains("调查")
        || normalized.contains("追查")
        || normalized.contains("谈判")
        || normalized.contains("说服")
        || normalized.contains("潜入");
    let next_task = pick_next_task(
        stable_current_task.as_str(),
        action_text,
        task_changed,
        selected_action,
    );
    let current_time = advance_time_label(context.current_time.as_str());
    let consequence = describe_consequence(
        context,
        mode,
        action_text,
        next_scene.as_str(),
        next_task.as_str(),
        scene_changed,
    );
    let mode_text = if mode == "CHOICE" {
        "做出了决定"
    } else {
        "主动开口试探局势"
    };
    let prose = format!(
    "{}{}：{}。{}新的落点回到{}，而眼下最明确的目标已经收束为{}。局势没有真正变轻，只是从模糊的不安，变成了更具体的压力。",
    context.playable_actor_name, mode_text, action_text, consequence, next_scene, next_task
  );

    NarrativeDraft {
        prose,
        summary: format!(
            "{}执行“{}”后，当前任务变为：{}",
            context.playable_actor_name, action_text, next_task
        ),
        current_scene: next_scene.clone(),
        current_task: next_task.clone(),
        current_time: current_time.clone(),
        choice_set: Vec::new(),
        state_delta: NarrativeStateDelta {
            scene_changed,
            task_changed,
            round_advanced: true,
        },
    }
}

fn enforce_draft_action_guardrails(
    mut draft: NarrativeDraft,
    context: &NarrativeContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> NarrativeDraft {
    let Some(action) = selected_action else {
        return draft;
    };

    match action.kind {
        RuntimeActionKind::Observe
        | RuntimeActionKind::Engage
        | RuntimeActionKind::Dialogue => {
            draft.current_scene = context.current_scene.clone();
            draft.state_delta.scene_changed = false;
        }
        RuntimeActionKind::Travel | RuntimeActionKind::Risk => {
            if let Some(target_location_name) = action.target_location_name.clone() {
                draft.current_scene = target_location_name.clone();
                draft.state_delta.scene_changed = target_location_name != context.current_scene;
            }
        }
    }

    draft
}

fn pick_next_scene(context: &NarrativeContext, action_text: &str, scene_changed: bool) -> String {
    if !scene_changed {
        return context.current_scene.clone();
    }

    if let Some(matched) = context
        .regions
        .iter()
        .find(|region| action_text.contains(region.as_str()))
    {
        return matched.clone();
    }

    context
        .regions
        .iter()
        .find(|region| region.as_str() != context.current_scene.as_str())
        .cloned()
        .unwrap_or_else(|| context.current_scene.clone())
}

fn pick_next_task(
    current_task: &str,
    action_text: &str,
    task_changed: bool,
    selected_action: Option<&RuntimeResolvedAction>,
) -> String {
    if !task_changed {
        if current_task.contains(BLOCKER_SUFFIX) {
            return current_task.to_string();
        }
        return format!("{}，{}", trim_task_ending(current_task), BLOCKER_SUFFIX);
    }

    match selected_action.map(|action| &action.kind) {
        Some(RuntimeActionKind::Observe) => {
            return format!("{}，{}", trim_task_ending(current_task), BLOCKER_SUFFIX)
        }
        Some(RuntimeActionKind::Engage) => {
            let actor_name = selected_action
                .and_then(|action| action.target_actor_name.clone())
                .unwrap_or_else(|| "关键人物".to_string());
            return format!("说服{actor_name}配合，并为“{current_task}”换取时间");
        }
        Some(RuntimeActionKind::Travel) => {
            let location_name = selected_action
                .and_then(|action| action.target_location_name.clone())
                .unwrap_or_else(|| "新地点".to_string());
            return format!("在{location_name}确认能够真正推进“{current_task}”的线索");
        }
        Some(RuntimeActionKind::Risk) => {
            let location_name = selected_action
                .and_then(|action| action.target_location_name.clone())
                .unwrap_or_else(|| "高压区域".to_string());
            return format!("压着风险深入{location_name}，争取直接撬开“{current_task}”的核心真相");
        }
        Some(RuntimeActionKind::Dialogue) | None => {}
    }

    if action_text.contains("谈判") || action_text.contains("说服") {
        return format!("说服关键人物配合，并为“{current_task}”换取时间");
    }
    if action_text.contains("调查") || action_text.contains("追查") {
        return format!("追查新暴露的线索，并验证它是否会改写“{current_task}”");
    }
    if action_text.contains("潜入") || action_text.contains("冒险") {
        return format!("压着风险继续深入，争取直接撬开“{current_task}”的核心真相");
    }

    format!("{current_task}，但现在需要先处理“{action_text}”带来的连锁反应")
}

fn describe_consequence(
    context: &NarrativeContext,
    mode: &str,
    action_text: &str,
    next_scene: &str,
    next_task: &str,
    scene_changed: bool,
) -> String {
    let mode_text = if mode == "CHOICE" {
        "这个决定让原本悬而未决的局势终于开始收束"
    } else {
        "这段对话没有白费，局面在试探与回应之间悄悄偏转"
    };
    let move_text = if scene_changed {
        format!("行动很快把你从{}推向{next_scene}。", context.current_scene)
    } else {
        format!(
            "你仍然停留在{}，但局势已经不再和刚才一样。",
            context.current_scene
        )
    };

    format!(
    "{mode_text}。围绕“{action_text}”展开的反馈逐渐显形，{move_text}你意识到，真正需要处理的重心已经变成“{next_task}”。"
  )
}

fn advance_time_label(current_time: &str) -> String {
    if current_time.starts_with('第') && current_time.ends_with('幕') {
        let middle = current_time.trim_start_matches('第').trim_end_matches('幕');
        if let Ok(number) = middle.parse::<i64>() {
            return format!("第{}幕", number + 1);
        }
    }
    if current_time.trim().is_empty() {
        "第二幕".to_string()
    } else {
        format!("{current_time}之后")
    }
}

fn normalize_task_text(task: &str) -> String {
    let normalized = trim_task_ending(task);
    let duplicated_suffix = format!("，{BLOCKER_SUFFIX}");
    if normalized.ends_with(duplicated_suffix.as_str()) || normalized.ends_with(BLOCKER_SUFFIX) {
        return normalized;
    }
    normalized
}

fn trim_task_ending(task: &str) -> String {
    task.trim()
        .trim_end_matches(['，', '。', '；', '、', ' '])
        .to_string()
}

fn value_to_string_array(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
                Value::Object(map) => map
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|text| text.trim().to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn trim_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn current_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// 当没有已发布的 NARRATIVE_WRITER 世界技能模块时，
/// 使用默认对话模型 + 内置 prompt 模板构建一个临时 PreparedWorldRuntimeSkill，
/// 保证剧情推进始终走 LLM 调用而非本地确定性 fallback。
fn build_default_narrative_skill(
    connection: &Connection,
    context: &NarrativeContext,
    variables: &HashMap<String, Value>,
) -> Result<Option<PreparedWorldRuntimeSkill>, String> {
    let model = load_default_chat_model(connection)?;
    let Some(model) = model else {
        return Ok(None);
    };

    let system_prompt = format!(
        "你是「{}」世界中的叙事引擎。题材：{}。\n\
         世界观：{}\n\
         主控角色：{}（{}）\n\n\
         你的任务是根据玩家的选择推进剧情，生成沉浸式第三人称小说文本。\n\
         严格只输出 JSON，格式如下：\n\
         {{\n\
           \"prose\": \"至少 200 字的连续叙事\",\n\
           \"summary\": \"一句话剧情摘要\",\n\
           \"currentScene\": \"当前场景名\",\n\
           \"currentTask\": \"当前任务名\",\n\
           \"currentTime\": \"时间标签\"\n\
         }}",
        context.world_name,
        context.genre,
        context.world_summary,
        context.playable_actor_name,
        context.playable_actor_role.as_deref().unwrap_or("冒险者"),
    );

    let mut user_parts: Vec<String> = Vec::new();
    if let Some(Value::String(scene)) = variables.get("currentScene") {
        user_parts.push(format!("当前场景：{scene}"));
    }
    if let Some(Value::String(task)) = variables.get("currentTask") {
        user_parts.push(format!("当前任务：{task}"));
    }
    if let Some(Value::String(time)) = variables.get("currentTime") {
        user_parts.push(format!("当前时间：{time}"));
    }
    if let Some(Value::String(action)) = variables.get("actionText") {
        user_parts.push(format!("玩家动作：{action}"));
    }
    if let Some(Value::String(prev)) = variables.get("previousProse") {
        if !prev.is_empty() {
            let truncated = if prev.len() > 600 { &prev[..600] } else { prev.as_str() };
            user_parts.push(format!("上轮叙事：{truncated}"));
        }
    }
    if let Some(Value::String(mode)) = variables.get("mode") {
        user_parts.push(format!("推进模式：{mode}"));
    }
    if let Some(memories) = variables.get("permanentMemories") {
        if let Some(arr) = memories.as_array() {
            if !arr.is_empty() {
                let text = arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("；");
                if !text.is_empty() {
                    user_parts.push(format!("永久记忆：{text}"));
                }
            }
        }
    }
    if let Some(memories) = variables.get("summaryMemories") {
        if let Some(arr) = memories.as_array() {
            if !arr.is_empty() {
                let text = arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("；");
                if !text.is_empty() {
                    user_parts.push(format!("历史记忆摘要：{text}"));
                }
            }
        }
    }
    user_parts.push("请根据以上信息推进剧情，只输出 JSON。".to_string());
    let user_prompt = user_parts.join("\n");

    Ok(Some(PreparedWorldRuntimeSkill {
        world_skill_pack_id: 0,
        world_skill_module_key: "NARRATIVE_WRITER".to_string(),
        world_skill_module_version_id: 0,
        skill_key: "narrative.builtin_default".to_string(),
        skill_version: 1,
        rendered_system_prompt: system_prompt,
        rendered_user_prompt: user_prompt,
        params: None,
        selected_model: Some(model),
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    }))
}

#[tauri::command]
pub fn get_playable_actor_status(
    state: State<'_, AppState>,
    worldbook_id: i64,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let actor = connection
        .query_row(
            r#"
      SELECT a.name, a.role, a.biography, a.resources, a.profile,
             wb.rawDefinition
      FROM Actor a
      JOIN Worldbook wb ON wb.id = a.worldbookId
      WHERE a.worldbookId = ?1 AND a.isPlayable = 1
      ORDER BY a.updatedAt DESC, a.id DESC
      LIMIT 1
      "#,
            [worldbook_id],
            |row| {
                let resources_text: Option<String> = row.get(3)?;
                let profile_text: Option<String> = row.get(4)?;
                let raw_def_text: Option<String> = row.get(5)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    resources_text,
                    profile_text,
                    raw_def_text,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取主控角色失败：{error}"))?
        .ok_or_else(|| "世界缺少主控角色".to_string())?;

    let (name, role, biography, resources_text, profile_text, raw_def_text) = actor;
    let resources: Value = resources_text
        .as_deref()
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_else(|| json!([]));
    let profile: Value = profile_text
        .as_deref()
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_else(|| json!({}));
    let raw_def: Value = raw_def_text
        .as_deref()
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_else(|| json!({}));

    // 从 SimulationState 获取最新资源状态
    let latest_resource_state: Value = connection
        .query_row(
            r#"SELECT resourceState FROM SimulationState
      WHERE worldbookId = ?1 ORDER BY createdAt DESC, id DESC LIMIT 1"#,
            [worldbook_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|error| format!("读取状态失败：{error}"))?
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}));

    // 从 worldDraft 提取角色属性
    let actor_stats = profile.get("stats").cloned()
        .or_else(|| profile.get("attributes").cloned())
        .or_else(|| raw_def.get("playableActor").and_then(|a| a.get("stats").or(a.get("attributes"))).cloned())
        .unwrap_or_else(|| json!(null));
    let initial_resources = raw_def.get("initialState")
        .and_then(|s| s.get("resources").or(s.get("initialItems")))
        .cloned()
        .unwrap_or_else(|| json!([]));

    Ok(json!({
        "name": name,
        "role": role.unwrap_or_default(),
        "biography": biography.unwrap_or_default(),
        "resources": if resources != json!([]) { resources } else { initial_resources },
        "stats": actor_stats,
        "resourceState": latest_resource_state,
    }))
}
