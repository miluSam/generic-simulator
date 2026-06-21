use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use tauri::{AppHandle, Emitter};

use crate::{
    app_state::{AppPaths, AppState},
    commands::state_machine::graph::{
        apply_state_change_proposal, load_entities, load_relations, sync_narrative_state_entities,
    },
    commands::state_machine::memory::{
        auto_promote_important_memories, branch_memory_prefix,
        enqueue_memory_compression_task_internal, process_pending_async_tasks_internal,
    },
    commands::state_machine::schema::get_world_state_schema,
    models::{
        GenerateNarrativeTurnInput, NarrativeChoiceDto, NarrativeNodeSummaryDto,
        NarrativeTurnResultDto, StreamNarrativeTurnInput, StreamProgressDto,
    },
    services::{
        desktop_logging::record_command_error,
        state_machine::{
            build_choice_set_from_actions, derive_event_lifecycle, ensure_selected_action_allowed,
            resolve_available_actions, resolve_dynamic_actions, validate_narrative_state_patch,
            NarrativePatchValidationContext, RuntimeActionAvailability,
            RuntimeActionResolverContext, RuntimeResolvedAction,
        },
        world_runtime::{
            execute_prepared_world_runtime_skill, execute_prepared_world_runtime_skill_streaming,
            load_default_chat_model, prepare_world_runtime_skill, PreparedWorldRuntimeSkill,
        },
    },
};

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
        COALESCE(ns.prose, nn.inputText, '') AS prosePreview,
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

#[tauri::command]
pub async fn stream_narrative_turn(
    app: AppHandle,
    state: State<'_, AppState>,
    input: StreamNarrativeTurnInput,
) -> Result<String, String> {
    let request_id = input.request_id.clone();
    let event_name = input.progress_event_name.clone();
    let app_handle = app.clone();
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn(async move {
        let emit = |payload: StreamProgressDto| {
            let _ = app_handle.emit(event_name.as_str(), payload);
        };

        emit(StreamProgressDto {
            request_id: request_id.clone(),
            stage: "started".to_string(),
            chunk: None,
            content: None,
            error: None,
        });

        let gen_input = GenerateNarrativeTurnInput {
            worldbook_id: input.worldbook_id,
            branch_id: input.branch_id,
            mode: input.mode,
            selected_choice: input.selected_choice,
            custom_input: input.custom_input,
            target_entity_type: input.target_entity_type,
            target_entity_key: input.target_entity_key,
            action_id: input.action_id,
            interaction_mode: input.interaction_mode,
        };

        let result = stream_narrative_turn_inner(&app_state, gen_input, |chunk| {
            emit(StreamProgressDto {
                request_id: request_id.clone(),
                stage: "chunk".to_string(),
                chunk: Some(chunk),
                content: None,
                error: None,
            });
        })
        .await;

        match result {
            Ok(dto) => {
                let content = serde_json::to_string(&dto).unwrap_or_default();
                emit(StreamProgressDto {
                    request_id: request_id.clone(),
                    stage: "done".to_string(),
                    chunk: None,
                    content: Some(content),
                    error: None,
                });
            }
            Err(error) => {
                emit(StreamProgressDto {
                    request_id: request_id.clone(),
                    stage: "error".to_string(),
                    chunk: None,
                    content: None,
                    error: Some(error),
                });
            }
        }
    });

    Ok(input.request_id)
}

async fn stream_narrative_turn_inner<F>(
    state: &AppState,
    input: GenerateNarrativeTurnInput,
    on_chunk: F,
) -> Result<NarrativeTurnResultDto, String>
where
    F: FnMut(String) + Send,
{
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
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
    let base_mode = if latest_node.is_none() {
        normalize_mode(wb_ctx.default_mode.as_str())
    } else {
        normalize_mode(input.mode.as_str())
    };
    let custom_action_text = trim_optional_string(input.custom_input.clone());
    let current_mode = if latest_node.is_some() && custom_action_text.is_some() {
        "DIALOGUE"
    } else {
        base_mode
    };
    let state_entities = load_entities(&connection, input.worldbook_id, branch.id)?;
    let state_relations = load_relations(&connection, input.worldbook_id, branch.id)?;
    let world_schema = latest_state
        .worldbook_version_id
        .and_then(|vid| get_world_state_schema(&connection, vid).ok());
    let transition_rules = world_schema
        .as_ref()
        .map(|schema| schema.transition_rules.clone())
        .unwrap_or_default();
    let mut available_actions = resolve_available_actions(&RuntimeActionResolverContext {
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: context.current_scene.clone(),
        current_task: context.current_task.clone(),
        known_regions: context.regions.clone(),
        transition_rules: transition_rules.clone(),
    });
    merge_latest_choice_actions(&mut available_actions, latest_node.as_ref());
    let selected_action = if latest_node.is_none() {
        None
    } else {
        ensure_selected_action_allowed(
            current_mode,
            input.selected_choice.as_deref(),
            input.custom_input.as_deref(),
            input.action_id.as_deref(),
            input.target_entity_type.as_deref(),
            input.target_entity_key.as_deref(),
            &available_actions,
        )?
    };
    let action_text = selected_action
        .as_ref()
        .and_then(|action| {
            if action.is_dialogue_action {
                custom_action_text.clone()
            } else {
                Some(action.label.clone())
            }
        })
        .or_else(|| custom_action_text.clone())
        .or_else(|| trim_optional_string(input.selected_choice.clone()))
        .unwrap_or_else(|| "开场生成".to_string());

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
    let current_task_entity = state_entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.name == context.current_task);
    let event_lifecycle = current_task_entity
        .map(|entity| derive_event_lifecycle(Some(&entity.payload)))
        .unwrap_or_else(|| derive_event_lifecycle(None));
    let current_task_state = current_task_entity
        .map(task_entity_to_prompt_value)
        .unwrap_or_else(|| json!({"status": "OPEN", "name": context.current_task}));

    let narrative_variables = build_narrative_variables(
        &context,
        latest_node.as_ref().and_then(|node| node.prose.clone()),
        current_mode,
        action_text.as_str(),
        &available_actions,
        selected_action.as_ref(),
        input.interaction_mode.as_deref(),
        &event_lifecycle,
        &memory_context,
        loop_guard.as_str(),
        style_guide.as_str(),
        current_task_state,
        world_schema.as_ref(),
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
    let prepared = prepared
        .map(|prepared| append_identity_guard(prepared, &context))
        .ok_or_else(|| "无可用叙事技能：未发布世界技能且无可用对话模型".to_string())?;

    // 释放数据库连接，以便跨 await 点
    drop(connection);

    let runtime_result =
        execute_prepared_world_runtime_skill_streaming(&paths, prepared, on_chunk).await?;

    // 在作用域块内完成所有 DB 写入，确保连接在 await 前释放
    let (draft, node_id, task_ids) = {
        let mut connection = Connection::open(&paths.database_path)
            .map_err(|error| format!("打开数据库失败：{error}"))?;

        let parsed_draft = parse_narrative_draft(runtime_result.data.clone(), &context);
        let guarded_draft =
            enforce_draft_action_guardrails(parsed_draft, &context, selected_action.as_ref());
        let next_actions = resolve_dynamic_actions(&RuntimeActionResolverContext {
            entities: state_entities.clone(),
            relations: state_relations.clone(),
            player_entity_key: format!("actor-{}", actor.id),
            current_scene: guarded_draft.current_scene.clone(),
            current_task: guarded_draft.current_task.clone(),
            known_regions: context.regions.clone(),
            transition_rules: transition_rules.clone(),
        });
        let final_choice_set = if guarded_draft.choice_set.is_empty() {
            let mut actions = build_choice_set_from_actions(&next_actions);
            actions.truncate(5);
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
                        relations: state_relations.clone(),
                        player_entity_key: format!("actor-{}", actor.id),
                        playable_actor_identity: context.playable_actor_identity.clone(),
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
        serde_json::to_string_pretty(&build_planning_data(
          draft.summary.as_str(),
          action_text.as_str(),
          selected_action.as_ref(),
          &available_actions,
          &patch_validation_errors,
          &[],
        ))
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
        worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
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

        let mut patch_apply_errors = Vec::new();
        if patch_validation_errors.is_empty() {
            if let Some(state_proposal) = runtime_result.data.get("stateProposal") {
                if let Err(error) = apply_state_change_proposal(
                    &transaction,
                    input.worldbook_id,
                    branch.id,
                    node_id,
                    latest_state.worldbook_version_id,
                    state_proposal,
                ) {
                    patch_apply_errors.push(error);
                }
            }
        }
        if !patch_apply_errors.is_empty() {
            update_node_patch_apply_errors(
                &transaction,
                node_id,
                draft.summary.as_str(),
                action_text.as_str(),
                selected_action.as_ref(),
                &available_actions,
                &patch_validation_errors,
                &patch_apply_errors,
            )?;
            insert_patch_apply_error_log(
                &transaction,
                input.worldbook_id,
                latest_state.worldbook_version_id,
                branch.id,
                &patch_apply_errors,
            )?;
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
        if let Some(task_id) = enqueue_memory_compression_task_internal(
            &connection,
            input.worldbook_id,
            Some(branch.id),
        )? {
            task_ids.push(task_id);
        }

        let _ = auto_promote_important_memories(&connection, input.worldbook_id, branch.id);

        (draft, node_id, task_ids)
    }; // connection 和 transaction 在此作用域结束时释放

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
        model_name: runtime_result.model_name,
        provider_name: runtime_result.provider_name,
        error_type: runtime_result.error_type,
        error_message: runtime_result.error_message,
    })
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
    let base_mode = if latest_node.is_none() {
        normalize_mode(wb_ctx.default_mode.as_str())
    } else {
        normalize_mode(input.mode.as_str())
    };
    let custom_action_text = trim_optional_string(input.custom_input.clone());
    let current_mode = if latest_node.is_some() && custom_action_text.is_some() {
        "DIALOGUE"
    } else {
        base_mode
    };
    let state_entities = load_entities(&connection, input.worldbook_id, branch.id)?;
    let state_relations = load_relations(&connection, input.worldbook_id, branch.id)?;
    let world_schema = latest_state
        .worldbook_version_id
        .and_then(|vid| get_world_state_schema(&connection, vid).ok());
    let transition_rules = world_schema
        .as_ref()
        .map(|schema| schema.transition_rules.clone())
        .unwrap_or_default();
    let mut available_actions = resolve_available_actions(&RuntimeActionResolverContext {
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: context.current_scene.clone(),
        current_task: context.current_task.clone(),
        known_regions: context.regions.clone(),
        transition_rules: transition_rules.clone(),
    });
    merge_latest_choice_actions(&mut available_actions, latest_node.as_ref());
    let selected_action = if latest_node.is_none() {
        None
    } else {
        ensure_selected_action_allowed(
            current_mode,
            input.selected_choice.as_deref(),
            input.custom_input.as_deref(),
            input.action_id.as_deref(),
            input.target_entity_type.as_deref(),
            input.target_entity_key.as_deref(),
            &available_actions,
        )?
    };
    let action_text = selected_action
        .as_ref()
        .and_then(|action| {
            if action.is_dialogue_action {
                custom_action_text.clone()
            } else {
                Some(action.label.clone())
            }
        })
        .or_else(|| custom_action_text.clone())
        .or_else(|| trim_optional_string(input.selected_choice.clone()))
        .unwrap_or_else(|| "开场生成".to_string());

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
    let current_task_entity = state_entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.name == context.current_task);
    let event_lifecycle = current_task_entity
        .map(|entity| derive_event_lifecycle(Some(&entity.payload)))
        .unwrap_or_else(|| derive_event_lifecycle(None));
    let current_task_state = current_task_entity
        .map(task_entity_to_prompt_value)
        .unwrap_or_else(|| json!({"status": "OPEN", "name": context.current_task}));

    let narrative_variables = build_narrative_variables(
        &context,
        latest_node.as_ref().and_then(|node| node.prose.clone()),
        current_mode,
        action_text.as_str(),
        &available_actions,
        selected_action.as_ref(),
        input.interaction_mode.as_deref(),
        &event_lifecycle,
        &memory_context,
        loop_guard.as_str(),
        style_guide.as_str(),
        current_task_state,
        world_schema.as_ref(),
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
    let prepared = prepared
        .map(|prepared| append_identity_guard(prepared, &context))
        .ok_or_else(|| "无可用叙事技能：未发布世界技能且无可用对话模型".to_string())?;
    let runtime_result =
        tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(&paths, prepared))?;
    let parsed_draft = parse_narrative_draft(runtime_result.data.clone(), &context);
    let guarded_draft =
        enforce_draft_action_guardrails(parsed_draft, &context, selected_action.as_ref());
    let next_actions = resolve_dynamic_actions(&RuntimeActionResolverContext {
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: guarded_draft.current_scene.clone(),
        current_task: guarded_draft.current_task.clone(),
        known_regions: context.regions.clone(),
        transition_rules: transition_rules.clone(),
    });
    let final_choice_set = if guarded_draft.choice_set.is_empty() {
        let mut actions = build_choice_set_from_actions(&next_actions);
        actions.truncate(5);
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
                    relations: state_relations.clone(),
                    player_entity_key: format!("actor-{}", actor.id),
                    playable_actor_identity: context.playable_actor_identity.clone(),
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
        serde_json::to_string_pretty(&build_planning_data(
          draft.summary.as_str(),
          action_text.as_str(),
          selected_action.as_ref(),
          &available_actions,
          &patch_validation_errors,
          &[],
        ))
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
        worldbookId, worldbookVersionId, branchId, currentScene, currentTask, currentTime, globalState, resourceState, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        input.worldbook_id,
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

    // 如果 LLM 产出了结构化状态变更提案，经 schema 校验后落库。
    let mut patch_apply_errors = Vec::new();
    if patch_validation_errors.is_empty() {
        if let Some(state_proposal) = runtime_result.data.get("stateProposal") {
            if let Err(error) = apply_state_change_proposal(
                &transaction,
                input.worldbook_id,
                branch.id,
                node_id,
                latest_state.worldbook_version_id,
                state_proposal,
            ) {
                patch_apply_errors.push(error);
            }
        }
    }
    if !patch_apply_errors.is_empty() {
        update_node_patch_apply_errors(
            &transaction,
            node_id,
            draft.summary.as_str(),
            action_text.as_str(),
            selected_action.as_ref(),
            &available_actions,
            &patch_validation_errors,
            &patch_apply_errors,
        )?;
        insert_patch_apply_error_log(
            &transaction,
            input.worldbook_id,
            latest_state.worldbook_version_id,
            branch.id,
            &patch_apply_errors,
        )?;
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
    choice_set: Vec<NarrativeChoiceDto>,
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
    playable_actor_identity: Value,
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
      SELECT nn.id, ns.prose, nn.choiceSet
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
                    choice_set: row
                        .get::<_, Option<String>>(2)?
                        .and_then(|raw| serde_json::from_str::<Vec<NarrativeChoiceDto>>(&raw).ok())
                        .unwrap_or_default(),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取最新叙事节点失败：{error}"))
}

fn merge_latest_choice_actions(
    actions: &mut Vec<RuntimeResolvedAction>,
    latest_node: Option<&LatestNodeContext>,
) {
    let Some(latest_node) = latest_node else {
        return;
    };
    for choice in &latest_node.choice_set {
        if choice.available == false {
            continue;
        }
        let id = choice.id.trim();
        let label = choice.label.trim();
        if id.is_empty() || label.is_empty() {
            continue;
        }
        let already_exists = actions
            .iter()
            .any(|action| action.id == id || action.label == label);
        if already_exists {
            continue;
        }
        actions.push(RuntimeResolvedAction {
            id: id.to_string(),
            label: label.to_string(),
            intent: choice.intent.trim().to_string(),
            difficulty: choice.difficulty.trim().to_string(),
            kind: "NARRATIVE_CHOICE".to_string(),
            target_location_key: None,
            target_location_name: None,
            target_actor_key: None,
            target_actor_name: None,
            target_item_key: None,
            target_item_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: false,
            availability: RuntimeActionAvailability {
                available: true,
                reasons: Vec::new(),
            },
        });
    }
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
    let playable_actor_identity = build_playable_actor_identity(actor);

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
        playable_actor_identity,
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

fn build_playable_actor_identity(actor: &ActorContext) -> Value {
    let mut identity = serde_json::Map::new();
    identity.insert("name".to_string(), Value::String(actor.name.clone()));
    identity.insert(
        "role".to_string(),
        actor
            .role
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    identity.insert(
        "biography".to_string(),
        actor
            .biography
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );

    const IDENTITY_KEYS: &[&str] = &[
        "species",
        "race",
        "bodyForm",
        "currentForm",
        "desiredForm",
        "selfConcept",
        "identity",
        "motivation",
        "stats",
        "initialStatus",
        "tags",
        "relationshipHints",
        "secrets",
    ];

    for key in IDENTITY_KEYS {
        if let Some(value) = actor.profile.get(*key) {
            identity.insert((*key).to_string(), value.clone());
        }
    }

    let combined_text = [
        actor.role.as_deref().unwrap_or_default(),
        actor.biography.as_deref().unwrap_or_default(),
        actor.profile.to_string().as_str(),
    ]
    .join("\n");
    if !identity.contains_key("desiredForm") {
        if let Some(form) = infer_desired_form(combined_text.as_str()) {
            identity.insert("desiredForm".to_string(), Value::String(form));
        }
    }
    if !identity.contains_key("selfConcept") && combined_text.contains("成为") {
        identity.insert("selfConcept".to_string(), Value::String(combined_text));
    }

    identity.insert("rawProfile".to_string(), actor.profile.clone());
    Value::Object(identity)
}

fn build_planning_data(
    summary: &str,
    action_text: &str,
    selected_action: Option<&RuntimeResolvedAction>,
    available_actions: &[RuntimeResolvedAction],
    patch_validation_errors: &[String],
    patch_apply_errors: &[String],
) -> Value {
    json!({
      "summary": summary,
      "actionText": action_text,
      "selectedActionId": selected_action.map(|action| action.id.clone()),
      "allowedActionIds": available_actions.iter().map(|action| action.id.clone()).collect::<Vec<_>>(),
      "patchValidationErrors": patch_validation_errors,
      "patchApplyErrors": patch_apply_errors,
    })
}

fn update_node_patch_apply_errors(
    connection: &Connection,
    node_id: i64,
    summary: &str,
    action_text: &str,
    selected_action: Option<&RuntimeResolvedAction>,
    available_actions: &[RuntimeResolvedAction],
    patch_validation_errors: &[String],
    patch_apply_errors: &[String],
) -> Result<(), String> {
    let planning_data = build_planning_data(
        summary,
        action_text,
        selected_action,
        available_actions,
        patch_validation_errors,
        patch_apply_errors,
    );
    connection
        .execute(
            r#"UPDATE NarrativeNode SET planningData = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
            params![
                node_id,
                serde_json::to_string_pretty(&planning_data)
                    .map_err(|error| format!("序列化 patch 应用错误失败：{error}"))?,
            ],
        )
        .map_err(|error| format!("回写 patch 应用错误失败：{error}"))?;
    Ok(())
}

fn insert_patch_apply_error_log(
    connection: &Connection,
    worldbook_id: i64,
    worldbook_version_id: Option<i64>,
    branch_id: i64,
    patch_apply_errors: &[String],
) -> Result<(), String> {
    connection
        .execute(
            r#"
            INSERT INTO LlmCallLog (
              worldbookId, worldbookVersionId, modelName, providerName, skillKey, skillVersion,
              skill, response, errorType, errorMessage, branchId, createdAt
            )
            VALUES (?1, ?2, 'desktop-command', 'local', 'state_proposal_apply', 1,
                    'state_proposal_apply', NULL, 'STATE_PATCH_APPLY_ERROR', ?3, ?4, CURRENT_TIMESTAMP)
            "#,
            params![
                worldbook_id,
                worldbook_version_id,
                patch_apply_errors.join("；"),
                branch_id,
            ],
        )
        .map_err(|error| format!("写入 patch 应用错误日志失败：{error}"))?;
    Ok(())
}

fn append_identity_guard(
    mut prepared: PreparedWorldRuntimeSkill,
    context: &NarrativeContext,
) -> PreparedWorldRuntimeSkill {
    let identity_text = serde_json::to_string_pretty(&context.playable_actor_identity)
        .unwrap_or_else(|_| "{}".to_string());
    let guard = format!(
        "\n\n## 主控角色身份硬约束\n\
        playableActorIdentity = {identity_text}\n\
        必须严格遵守该身份，不得把非人类、变身态、拟态、宠物态、妖物、AI、幽灵等主控角色默认写成人类。\
        如果 desiredForm 或 selfConcept 表示“想成为某种存在”，本轮叙事必须围绕这个身份冲突推进，而不是把它降级成普通人类怪癖。"
    );

    if !prepared.rendered_system_prompt.contains("playableActorIdentity") {
        prepared.rendered_system_prompt.push_str(guard.as_str());
    }
    if !prepared.rendered_user_prompt.contains("playableActorIdentity") {
        prepared.rendered_user_prompt.push_str(guard.as_str());
    }

    prepared
}

fn infer_desired_form(text: &str) -> Option<String> {
    const FORM_HINTS: &[(&str, &str)] = &[
        ("成为一只狗", "狗"),
        ("成为狗", "狗"),
        ("当狗", "狗"),
        ("做狗", "狗"),
        ("变成狗", "狗"),
        ("变狗", "狗"),
        ("成为一只猫", "猫"),
        ("成为猫", "猫"),
        ("变成猫", "猫"),
        ("成为龙", "龙"),
        ("变成龙", "龙"),
        ("成为ai", "AI"),
        ("成为 AI", "AI"),
        ("成为幽灵", "幽灵"),
    ];
    let lowered = text.to_lowercase();
    FORM_HINTS
        .iter()
        .find(|(hint, _)| lowered.contains(&hint.to_lowercase()))
        .map(|(_, form)| (*form).to_string())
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
    let remaining_capacity = 200_i64
        .saturating_sub(permanent_entries.len() as i64)
        .max(20);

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
    let default_text = "保持连续小说 prose，避免标题、列表和结构化字段。".to_string();
    let Some(worldbook_version_id) = worldbook_version_id else {
        return Ok(default_text);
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
    let Some(prepared) = prepared else {
        return Ok(default_text);
    };
    let result =
        tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(paths, prepared))?;

    Ok(result
        .data
        .get("styleGuide")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or(default_text))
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
    let default_text = "避免重复最近两轮已经尝试过的动作、场景和任务结论。".to_string();
    let Some(worldbook_version_id) = worldbook_version_id else {
        return Ok(default_text);
    };

    let recent_nodes =
        load_recent_node_actions(connection, worldbook_id, branch_id, include_legacy)?;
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
    let Some(prepared) = prepared else {
        return Ok(default_text);
    };
    let result =
        tauri::async_runtime::block_on(execute_prepared_world_runtime_skill(paths, prepared))?;

    Ok(result
        .data
        .get("loopGuard")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or(default_text))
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
    interaction_mode: Option<&str>,
    event_lifecycle: &crate::services::state_machine::EventLifecycleState,
    memory_context: &NarrativeMemoryContext,
    loop_guard: &str,
    style_guide: &str,
    current_task_state: Value,
    world_schema: Option<&crate::models::WorldStateSchemaDto>,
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
    variables.insert("currentTaskState".to_string(), current_task_state);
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
        "playableActorIdentity".to_string(),
        context.playable_actor_identity.clone(),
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
    variables.insert(
        "interactionMode".to_string(),
        interaction_mode
            .map(|value| Value::String(value.to_string()))
            .unwrap_or(Value::Null),
    );
    variables.insert(
        "eventLifecycle".to_string(),
        event_lifecycle.to_prompt_value(),
    );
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

    // ── Phase 5: 注入动态状态机上下文 ──
    if let Some(schema) = world_schema {
        // actionTemplates: 让叙事 LLM 知道此世界存在哪些动作类型
        let action_templates_value =
            serde_json::to_value(&schema.transition_rules.action_templates)
                .unwrap_or(Value::Array(Vec::new()));
        variables.insert("actionTemplates".to_string(), action_templates_value);

        // payloadSchema: 让叙事 LLM 知道可以变更哪些动态属性
        let payload_schemas: HashMap<String, Value> = schema
            .entity_types
            .iter()
            .filter_map(|et| {
                et.payload_schema
                    .as_ref()
                    .map(|ps| (et.key.clone(), ps.clone()))
            })
            .collect();
        variables.insert(
            "payloadSchema".to_string(),
            serde_json::to_value(&payload_schemas).unwrap_or(Value::Null),
        );
    } else {
        variables.insert("actionTemplates".to_string(), Value::Array(Vec::new()));
        variables.insert("payloadSchema".to_string(), Value::Null);
    }

    variables
}

fn task_entity_to_prompt_value(entity: &crate::models::InteractiveEntitySummaryDto) -> Value {
    json!({
      "entityKey": entity.entity_key,
      "name": entity.name,
      "status": entity.status,
      "summary": entity.summary,
      "payload": entity.payload,
      "allowedStatuses": [
        "OPEN",
        "ACTIVE",
        "FOCUSED",
        "BLOCKED",
        "IN_PROGRESS",
        "SUSPENDED",
        "RESOLVED",
        "FAILED",
        "COMPLETED"
      ],
    })
}

fn parse_narrative_draft(value: Value, context: &NarrativeContext) -> NarrativeDraft {
    let prose = value
        .get("prose")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "（叙事生成内容为空）".to_string());
    let summary = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "剧情推进中".to_string());
    let current_scene = value
        .get("currentScene")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| context.current_scene.clone());
    let current_task = value
        .get("currentTask")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| context.current_task.clone());
    let current_time = value
        .get("currentTime")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| context.current_time.clone());
    let choice_set = parse_choice_set(value.get("choiceSet"));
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

fn parse_choice_set(value: Option<&Value>) -> Vec<NarrativeChoiceDto> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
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
                available: true,
                reasons: vec![],
            })
        })
        .filter(|choice| !choice.id.is_empty() && !choice.label.is_empty())
        .collect::<Vec<_>>();

    parsed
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

fn enforce_draft_action_guardrails(
    mut draft: NarrativeDraft,
    context: &NarrativeContext,
    selected_action: Option<&RuntimeResolvedAction>,
) -> NarrativeDraft {
    let Some(action) = selected_action else {
        return draft;
    };

    if action.allows_location_change() {
        if let Some(target_location_name) = action.target_location_name.clone() {
            draft.current_scene = target_location_name.clone();
            draft.state_delta.scene_changed = target_location_name != context.current_scene;
        }
    } else {
        draft.current_scene = context.current_scene.clone();
        draft.state_delta.scene_changed = false;
    }

    draft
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
/// 使用默认对话模型 + 内置 prompt 模板构建一个临时 PreparedWorldRuntimeSkill。
/// 当世界未发布 NARRATIVE_WRITER 模块时，用默认对话模型 + 内置格式完成叙事生成。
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
         主控角色身份约束：{}\n\
         你必须严格遵守该身份约束，不能把非人类、变身态、拟态、宠物态或目标形态擅自改写成人类。\n\n\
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
        serde_json::to_string_pretty(&context.playable_actor_identity)
            .unwrap_or_else(|_| "{}".to_string()),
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
    if let Some(identity) = variables.get("playableActorIdentity") {
        user_parts.push(format!(
            "主控角色身份约束：{}",
            serde_json::to_string_pretty(identity).unwrap_or_else(|_| "{}".to_string())
        ));
    }
    if let Some(Value::String(prev)) = variables.get("previousProse") {
        if !prev.is_empty() {
            let truncated = if prev.len() > 600 {
                &prev[..600]
            } else {
                prev.as_str()
            };
            user_parts.push(format!("上轮叙事：{truncated}"));
        }
    }
    if let Some(Value::String(mode)) = variables.get("mode") {
        user_parts.push(format!("推进模式：{mode}"));
    }
    if let Some(memories) = variables.get("permanentMemories") {
        if let Some(arr) = memories.as_array() {
            if !arr.is_empty() {
                let text = arr
                    .iter()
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
                let text = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("；");
                if !text.is_empty() {
                    user_parts.push(format!("历史记忆摘要：{text}"));
                }
            }
        }
    }
    // 注入动态状态机上下文
    if let Some(templates) = variables.get("actionTemplates") {
        if let Some(arr) = templates.as_array() {
            if !arr.is_empty() {
                let names: Vec<&str> = arr
                    .iter()
                    .filter_map(|t| t.get("name").and_then(Value::as_str))
                    .collect();
                user_parts.push(format!("世界可用动作类型：{}", names.join("、")));
            }
        }
    }
    if let Some(schema) = variables.get("payloadSchema") {
        if schema.is_object() && !schema.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            user_parts.push(format!("动态属性体系：{}", schema));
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
    let actor_stats = profile
        .get("stats")
        .cloned()
        .or_else(|| profile.get("attributes").cloned())
        .or_else(|| {
            raw_def
                .get("playableActor")
                .and_then(|a| a.get("stats").or(a.get("attributes")))
                .cloned()
        })
        .unwrap_or_else(|| json!(null));
    let initial_resources = raw_def
        .get("initialState")
        .and_then(|s| s.get("resources").or(s.get("initialItems")))
        .cloned()
        .unwrap_or_else(|| json!([]));

    // 获取当前活动分支，避免剧情推进后仍读取创建时的旧分支。
    let branch_id: Option<i64> = connection
        .query_row(
            r#"
            SELECT COALESCE(
              activeBranchId,
              (SELECT id FROM NarrativeBranch WHERE worldbookId = ?1 AND key = 'main' LIMIT 1),
              (SELECT id FROM NarrativeBranch WHERE worldbookId = ?1 ORDER BY createdAt DESC, id DESC LIMIT 1)
            )
            FROM Worldbook
            WHERE id = ?1
            LIMIT 1
            "#,
            [worldbook_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| format!("读取分支失败：{error}"))?;

    // 从 SimulationEntity 读取玩家实体 payload（动态属性）
    let entity_payload: Value = if let Some(bid) = branch_id {
        connection
            .query_row(
                r#"SELECT payload FROM SimulationEntity
                  WHERE worldbookId = ?1 AND branchId = ?2 AND entityType = 'ACTOR' AND entityKey LIKE 'actor-%'
                  AND entityKey = (SELECT 'actor-' || id FROM Actor WHERE worldbookId = ?1 AND isPlayable = 1 LIMIT 1)
                  LIMIT 1"#,
                params![worldbook_id, bid],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|error| format!("读取玩家实体 payload 失败：{error}"))?
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}))
    } else {
        json!({})
    };
    let display_entity_payload = if entity_payload
        .as_object()
        .is_some_and(|object| object.is_empty())
    {
        profile.clone()
    } else {
        entity_payload
    };

    // 从 ACTOR_OWNS_ITEM 关系读取玩家物品
    let owned_items: Vec<Value> = if let Some(bid) = branch_id {
        let mut stmt = connection
            .prepare(
                r#"SELECT e.entityKey, e.name, e.status, e.payload
                  FROM SimulationRelation r
                  JOIN SimulationEntity e ON e.id = r.toEntityId
                  WHERE r.worldbookId = ?1 AND r.branchId = ?2
                    AND r.relationType = 'ACTOR_OWNS_ITEM'
                    AND r.status = 'ACTIVE'
                    AND r.fromEntityId = (
                      SELECT se.id
                      FROM SimulationEntity se
                      WHERE se.worldbookId = ?1
                        AND se.branchId = ?2
                        AND se.entityType = 'ACTOR'
                        AND se.entityKey = (SELECT 'actor-' || id FROM Actor WHERE worldbookId = ?1 AND isPlayable = 1 LIMIT 1)
                      LIMIT 1
                    )
                    AND e.status != 'CONSUMED'"#,
            )
            .map_err(|error| format!("准备物品查询失败：{error}"))?;
        let rows = stmt
            .query_map(params![worldbook_id, bid], |row| {
                let key: String = row.get(0)?;
                let item_name: Option<String> = row.get(1)?;
                let status: Option<String> = row.get(2)?;
                let payload_str: Option<String> = row.get(3)?;
                let payload: Value = payload_str
                    .as_deref()
                    .and_then(|t| serde_json::from_str(t).ok())
                    .unwrap_or_else(|| json!({}));
                Ok(json!({
                    "key": key,
                    "name": item_name.unwrap_or_else(|| key.clone()),
                    "status": status.unwrap_or_else(|| "AVAILABLE".to_string()),
                    "payload": payload,
                }))
            })
            .map_err(|error| format!("查询物品失败：{error}"))?;
        rows.filter_map(|r| r.ok()).collect()
    } else {
        vec![]
    };

    Ok(json!({
        "name": name,
        "role": role.unwrap_or_default(),
        "biography": biography.unwrap_or_default(),
        "profile": profile,
        "resources": if resources != json!([]) { resources } else { initial_resources },
        "stats": actor_stats,
        "resourceState": latest_resource_state,
        "entityPayload": display_entity_payload,
        "ownedItems": owned_items,
    }))
}
