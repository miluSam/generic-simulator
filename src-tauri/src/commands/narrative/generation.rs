use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use tauri::State;

use tauri::{AppHandle, Emitter};
use super::chapter_answer_source;

#[path = "generation_context.rs"]
mod generation_context;
#[path = "narrator_context.rs"]
mod narrator_context;
#[path = "mechanical_review.rs"]
mod mechanical_review;
#[path = "narrative_time.rs"]
mod narrative_time;
#[path = "authored_rules.rs"]
mod authored_rules;
#[path = "initial_public_setup.rs"]
mod initial_public_setup;
#[path = "writer_context.rs"]
mod writer_context;
#[path = "narrative_provenance.rs"]
pub(super) mod narrative_provenance;
#[path = "public_observation.rs"]
mod public_observation;
#[path = "turn_facts.rs"]
mod turn_facts;
#[cfg(test)]
#[path = "source_bound.rs"]
mod source_bound;
#[cfg(test)]
#[path = "source_bound_live_tests.rs"]
mod source_bound_live_tests;
#[cfg(test)]
#[path = "source_bound_chat_live_tests.rs"]
mod source_bound_chat_live_tests;

#[path = "history.rs"]
pub mod history;

#[path = "authored_turn.rs"]
mod authored_turn;
#[path = "initial_story_source.rs"]
mod initial_story_source;
#[path = "local_inspection.rs"]
mod local_inspection;
#[path = "local_item_record.rs"]
mod local_item_record;

#[path = "actor_status.rs"]
mod actor_status;

#[path = "npc_clue_decision.rs"]
pub(super) mod npc_clue_decision;
#[path = "npc_decision.rs"]
pub(crate) mod npc_decision;
#[path = "npc_dialogue.rs"]
mod npc_dialogue;
#[path = "npc_self_claim.rs"]
pub(crate) mod npc_self_claim;
#[path = "npc_runtime.rs"]
mod npc_runtime;
#[path = "story_continuation.rs"]
mod story_continuation;
#[path = "continuation_revision.rs"]
pub mod continuation_revision;
#[path = "prepared_continuation.rs"]
mod prepared_continuation;

use npc_dialogue::{
    capture_npc_dialogue_baseline, is_targeted_npc_dialogue, prepare_npc_dialogue,
    prepare_npc_dialogue_plan, validate_baseline, validate_npc_reply, PreparedNpcTurn,
};
use npc_runtime::{commit_npc_turn, NpcTurnCommit};

use generation_context::{
    append_interaction_prompt, build_location_visit_context, build_public_scene_presence,
    build_target_npc_context, build_turn_action_contract, nonempty_original_input,
    resolve_action_text,
};

use crate::{
    app_state::{AppPaths, AppState},
    commands::state_machine::graph::{
        apply_state_change_proposal, load_entities, load_relations, sync_narrative_state_entities,
    },
    commands::state_machine::memory::{
        auto_promote_important_memories, branch_memory_prefix,
        enqueue_memory_compression_task_internal,
    },
    commands::state_machine::schema::{default_transition_rules, get_world_state_schema},
    models::{
        GenerateNarrativeTurnInput, NarrativeChoiceDto, NarrativeGenerationStatusDto,
        NarrativeNodeSummaryDto, NarrativeProgressChangeDto, NarrativeProgressDto,
        NarrativeTurnOutcome, NarrativeTurnResultDto, StreamNarrativeTurnInput, StreamProgressDto, TransitionRules,
    },
    services::{
        desktop_logging::record_command_error,
        narrative_call_audit::{NarrativeCallAudit, TurnAuditStage},
        narrative_generation::{
            acquire_generation, generation_status, resolve_generation_scope,
            NarrativeGenerationLease,
        },
        state_machine::{
            build_choice_set_from_actions, derive_event_lifecycle, ensure_selected_action_allowed,
            merge_narrative_choice_actions, resolve_dynamic_actions,
            validate_narrative_state_patch, NarrativePatchValidationContext,
            RuntimeActionResolverContext, RuntimeResolvedAction,
        },
        story_continuation::{prepare_story_continuation_context, validate_story_continuation},
        story_progression::{
            finalize_story_progression_source, pending_npc_clue_request, pending_npc_disclosure,
            prepare_story_progression, sanitize_story_payload, NpcClueDecision,
            StoryProgressionChange, StoryTurnEvidence,
        },
        world_knowledge::{select_world_knowledge, strip_authored_knowledge},
        world_runtime::{
            execute_prepared_world_runtime_skill_audited,
            execute_prepared_world_runtime_skill_streaming_audited,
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
    Ok(history::load_narrative_node_page(
        &connection,
        worldbook_id,
        branch_id,
        None,
        limit.unwrap_or(12),
    )?.nodes)
}

#[tauri::command]
pub fn get_narrative_generation_status(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<NarrativeGenerationStatusDto, String> {
    let paths = state.current_paths()?;
    let scope = resolve_generation_scope(&paths.database_path, worldbook_id, branch_id)?;
    Ok(generation_status(&scope))
}

fn begin_narrative_generation(
    state: &AppState,
    worldbook_id: i64,
    branch_id: Option<i64>,
    request_id: Option<String>,
) -> Result<(AppState, NarrativeGenerationLease), String> {
    let request_state = state.freeze_paths_for_request()?;
    let paths = request_state.current_paths()?;
    let scope = resolve_generation_scope(&paths.database_path, worldbook_id, branch_id)?;
    let lease = acquire_generation(scope, request_id)?;
    Ok((request_state, lease))
}

#[tauri::command]
pub fn generate_narrative_turn(
    state: State<'_, AppState>,
    mut input: GenerateNarrativeTurnInput,
) -> Result<NarrativeTurnResultDto, String> {
    let worldbook_id = input.worldbook_id;
    let (request_state, lease) =
        begin_narrative_generation(&state, worldbook_id, input.branch_id, None)?;
    // Never re-resolve an omitted branch after accepting the request.
    input.branch_id = Some(lease.branch_id());
    let branch_id = input.branch_id;
    let result = generate_narrative_turn_inner(&request_state, input);
    match &result {
        Ok(dto) => lease.succeed(dto.node_id, dto.outcome),
        Err(error) => lease.fail_with_error(error),
    }
    if let Err(error) = &result {
        if let Ok(paths) = request_state.current_paths() {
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
    let accepted_request_id = request_id.clone();
    let event_name = input.progress_event_name.clone();
    let app_handle = app.clone();
    // Acquire before spawning: a rejected second command must not even start
    // a detached task, emit started, or enter any model/local-effect pipeline.
    let (app_state, lease) = begin_narrative_generation(
        &state,
        input.worldbook_id,
        input.branch_id,
        Some(request_id.clone()),
    )?;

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
            branch_id: Some(lease.branch_id()),
            mode: input.mode,
            selected_choice: input.selected_choice,
            custom_input: input.custom_input,
            target_entity_type: input.target_entity_type,
            target_entity_key: input.target_entity_key,
            action_id: input.action_id,
            interaction_mode: input.interaction_mode,
            intent_match_confirmation: input.intent_match_confirmation,
            continuation_revision_call_id: input.continuation_revision_call_id,
            continuation_worldbook_version_id: input.continuation_worldbook_version_id,
            opening_mode: input.opening_mode,
        };

        let phase_handle = app_handle.clone();
        let phase_event = event_name.clone();
        let phase_request = request_id.clone();
        let reporter: super::turn_phase::PhaseReporter = std::sync::Arc::new(move |phase| {
            let _ = phase_handle.emit(phase_event.as_str(), StreamProgressDto {
                request_id: phase_request.clone(),
                stage: "phase".to_string(),
                chunk: None,
                content: Some(phase.to_string()),
                error: None,
            });
        });
        let result = super::turn_phase::with_reporter(reporter, stream_narrative_turn_inner(&app_state, gen_input, |chunk| {
            lease.mark_streaming();
            emit(StreamProgressDto {
                request_id: request_id.clone(),
                stage: "chunk".to_string(),
                chunk: Some(chunk),
                content: None,
                error: None,
            });
        }))
        .await;

        match result {
            Ok(dto) => {
                lease.succeed(dto.node_id, dto.outcome);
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
                lease.fail_with_error(&error);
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

    Ok(accepted_request_id)
}

async fn stream_narrative_turn_inner<F>(
    state: &AppState,
    input: GenerateNarrativeTurnInput,
    on_chunk: F,
) -> Result<NarrativeTurnResultDto, String>
where
    F: FnMut(String) + Send,
{
    run_narrative_turn(state, input, true, on_chunk).await
}

/// Both transports share action validation, generation, and the same atomic commit.
async fn run_narrative_turn<F>(
    state: &AppState,
    input: GenerateNarrativeTurnInput,
    streaming: bool,
    on_chunk: F,
) -> Result<NarrativeTurnResultDto, String>
where
    F: FnMut(String) + Send,
{
    let paths = state.current_paths()?;
    let worldbook_id = input.worldbook_id;
    let branch_id = input.branch_id.ok_or("剧情生成必须先解析时间线")?;
    let mut audit = NarrativeCallAudit::default();
    let result = run_narrative_turn_audited(&paths, input, streaming, on_chunk, &mut audit, false).await;
    // The inner future has returned: its Connection and any uncommitted
    // Transaction have dropped before this separate audit-only connection opens.
    if let Err(audit_error) = audit.flush(&paths, worldbook_id, branch_id, result.is_ok()) {
        log::error!("剧情调用失败审计未保存：{audit_error}");
        if let Err(error) = result {
            return Err(format!("{error}；{audit_error}"));
        }
        // A committed turn remains successful even if a fallback-call audit
        // cannot be saved. Never invite a second paid/business turn here.
    }
    result
}

#[cfg(test)]
pub(crate) async fn run_narrative_turn_audited_for_test(
    paths: &AppPaths,
    input: GenerateNarrativeTurnInput,
    streaming: bool,
    audit: &mut NarrativeCallAudit,
) -> Result<NarrativeTurnResultDto, String> {
    run_narrative_turn_audited(paths, input, streaming, |_| {}, audit, false).await
}

/// 章节结束后在后台预备下一章：与正常开启下一章走同一流程，在作者核验通过后、提交前停下并保存。
/// 不占用回合租约，玩家期间照常行动；时间线一变，点击时的请求就不再相同，预备结果自然不会被用上。
/// 返回 true 表示已有一份可用的预备章节。不自动重试。
#[tauri::command]
pub async fn prepare_story_continuation(
    state: State<'_, AppState>,
    input: GenerateNarrativeTurnInput,
) -> Result<bool, String> {
    let paths = state.current_paths()?;
    let worldbook_id = input.worldbook_id;
    let branch_id = input.branch_id.ok_or("预备下一章必须先解析时间线")?;
    let mut audit = NarrativeCallAudit::default();
    let result = run_narrative_turn_audited(&paths, input, false, |_| {}, &mut audit, true).await;
    let prepared = matches!(&result, Err(error) if error == prepared_continuation::PREPARED);
    if let Err(audit_error) = audit.flush(&paths, worldbook_id, branch_id, prepared) {
        log::error!("预备下一章的失败调用审计未保存：{audit_error}");
    }
    match result {
        Err(_) if prepared => Ok(true),
        Err(error) => Err(error),
        Ok(_) => Err("预备下一章意外提交了剧情".into()),
    }
}

/// 当前时间线头节点上是否已有预备好的下一章（只用于提示；能否复用由点击时的请求比对决定）。
#[tauri::command]
pub fn prepared_story_continuation_ready(
    state: State<'_, AppState>,
    worldbook_id: i64,
    branch_id: i64,
) -> Result<bool, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path).map_err(|_| "打开数据库失败")?;
    let head: Option<i64> = connection
        .query_row("SELECT headNodeId FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2",
            params![branch_id, worldbook_id], |row| row.get(0))
        .map_err(|_| "读取时间线失败")?;
    prepared_continuation::ready_for_head(&connection, worldbook_id, branch_id, head)
}

async fn run_narrative_turn_audited<F>(
    paths: &crate::app_state::AppPaths,
    input: GenerateNarrativeTurnInput,
    streaming: bool,
    mut on_chunk: F,
    audit: &mut NarrativeCallAudit,
    prepare_only: bool,
) -> Result<NarrativeTurnResultDto, String>
where
    F: FnMut(String) + Send,
{
    // 新模型世界（架构重设计第 3 阶段）的游玩在第 4 阶段接入；在那之前不走旧的结算与续章
    if Connection::open(&paths.database_path).is_ok_and(|db| crate::services::world_model::store::is_model_world(&db, input.worldbook_id)) {
        return Err("这个世界用新模型建立，请在新模型游玩页里行动。".into());
    }
    if prepare_only {
        prepared_continuation::validate_preparation_input(&input)?;
        audit.preparation = true;
    }
    let continuing_story = story_continuation::is_continuation(&input);
    if input.continuation_worldbook_version_id.is_some() && !continuing_story {
        return Err("阶段玩法只能在明确开启下一章时应用".into());
    }
    continuation_revision::validate_input(&input)?;
    if continuing_story {
        story_continuation::validate_input(&input)?;
    }
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let npc_baseline =
        capture_npc_dialogue_baseline(&connection, input.worldbook_id, input.branch_id)?;
    let branch = load_branch_context(
        &connection,
        input.worldbook_id,
        Some(npc_baseline.branch_id),
    )?;
    let actor = load_playable_actor(&connection, input.worldbook_id)?;
    let latest_state = load_latest_state(
        &connection,
        input.worldbook_id,
        branch.id,
        branch.include_legacy,
    )?
    .ok_or_else(|| "缺少初始状态，无法推进剧情".to_string())?;
    // Preparing a stage does not adopt it. All authoring uses the explicitly
    // selected candidate, while the old state remains the branch CAS baseline.
    let runtime_version_id = input.continuation_worldbook_version_id
        .or(latest_state.worldbook_version_id);
    let runtime_activation = input.continuation_worldbook_version_id.map(|target| {
        let source = latest_state.worldbook_version_id
            .ok_or("当前进度没有固定世界版本，不能应用阶段草稿")?;
        crate::services::world_runtime_versions::capture_activation(
            &connection, input.worldbook_id, source, target,
        )
    }).transpose()?;
    let world = load_world_context(
        &connection,
        input.worldbook_id,
        runtime_version_id,
    )?;
    let wb_ctx = WorldbookContext {
        name: world.name.clone(),
        genre: world.genre.clone(),
        default_mode: "MIXED".to_string(),
    };
    audit.worldbook_version_id = runtime_version_id;
    let chapter_answer_source = if continuing_story {
        chapter_answer_source::load(&connection, input.worldbook_id, runtime_version_id)?
            .map(|source| source.without_rejected_questions(&connection, branch.id)).transpose()?
    } else { None };
    let private_answer_plan = chapter_answer_source.as_ref().and_then(|source| source.plan());
    let latest_node = load_latest_node(&connection, input.worldbook_id, branch.id)?;
    crate::services::state_machine::validate_item_record_opening(
        input.action_id.as_deref(),
        latest_node.is_some(),
    )?;

    let has_action = [
        input.selected_choice.as_deref(),
        input.custom_input.as_deref(),
        input.action_id.as_deref(),
        input.target_entity_type.as_deref(),
        input.target_entity_key.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|value| !value.trim().is_empty());
    let ai_opening = initial_public_setup::ai_requested(
        input.opening_mode.as_deref(),
        has_action || input.interaction_mode.as_deref().is_some_and(|value| !value.trim().is_empty())
            || input.intent_match_confirmation.is_some(),
        continuing_story,
    )?;
    let opening_requested = !has_action && !continuing_story;
    if input.opening_mode.as_deref() == Some("AUTHOR") && latest_node.is_some() {
        return Err("作者开场已经显示，不能重复创建开场".into());
    }
    if latest_node.is_some() && opening_requested && !ai_opening {
        return Err("继续推进时至少需要一个选项或一段输入".to_string());
    }

    let context = build_narrative_context(&wb_ctx, &world, &actor, &latest_state);
    let opening_expansion = ai_opening && latest_node.is_some();
    if opening_requested && !opening_expansion {
        initial_public_setup::require_first_opening(&connection,input.worldbook_id,branch.id)?;
    }
    let mut initial_public_setup = if opening_requested {
        if opening_expansion {
            Some(initial_public_setup::load_for_expansion(
                &connection,input.worldbook_id,branch.id,runtime_version_id,
                &context.current_scene,&context.current_task,
            )?.ok_or("只能扩写当前唯一、尚未行动的本地作者开场；读档或已行动后不可再扩写开场")?)
        } else {
            initial_public_setup::load(&connection,input.worldbook_id,branch.id,
                runtime_version_id,&context.current_scene,&context.current_task)?
        }
    } else { None };
    let local_initial_setup_turn = opening_requested && !ai_opening;
    if local_initial_setup_turn && initial_public_setup.is_none() {
        return Err("当前没有可直接展示的作者开场资料；可明确选择 AI 扩写开场，或先补充作者设定。".into());
    }
    let base_mode = if latest_node.is_none() {
        normalize_mode(wb_ctx.default_mode.as_str())
    } else {
        normalize_mode(input.mode.as_str())
    };
    let custom_action_text = trim_optional_string(input.custom_input.clone());
    let current_mode = if continuing_story {
        "CONTINUE_STORY"
    } else if latest_node.is_some() && custom_action_text.is_some() {
        "DIALOGUE"
    } else {
        base_mode
    };
    let state_entities = load_entities(&connection, input.worldbook_id, branch.id)?;
    let state_relations = load_relations(&connection, input.worldbook_id, branch.id)?;
    if let Some(activation) = &runtime_activation {
        crate::services::world_runtime_versions::validate_graph_compatibility(
            &connection, input.worldbook_id, branch.id, activation.target_version_id,
        )?;
    }
    let schema_baseline =
        load_turn_schema_baseline(&connection, runtime_version_id)?;
    let world_schema = runtime_version_id
        .and_then(|vid| get_world_state_schema(&connection, vid).ok());
    if load_turn_schema_baseline(&connection, runtime_version_id)? != schema_baseline
    {
        return Err("读取期间世界属性或行动规则已变化，请重新选择行动".into());
    }
    // A matched intent is a preview of this exact input and world, not new
    // authority. Check it before any model call or deterministic settlement.
    let intent_match_receipt = crate::commands::state_machine::action_match::validate_action_match_confirmation(
        &connection,
        &paths.database_path,
        &input,
    )?;
    let transition_rules = world_schema
        .as_ref()
        .map(|schema| schema.transition_rules.clone())
        .unwrap_or_else(default_transition_rules);
    validate_turn_transition_rules(
        &connection,
        runtime_version_id,
        &transition_rules,
    )?;
    let action_context = RuntimeActionResolverContext {
        property_schemas: world_schema
            .as_ref()
            .and_then(|schema| {
                crate::services::world_properties::schema_map(&schema.entity_types).ok()
            })
            .unwrap_or_default(),
        entities: state_entities.clone(),
        relations: state_relations.clone(),
        player_entity_key: format!("actor-{}", actor.id),
        current_scene: context.current_scene.clone(),
        current_task: context.current_task.clone(),
        known_regions: context.regions.clone(),
        transition_rules: transition_rules.clone(),
    };
    let mut continuation_revision_baseline = None;
    let continuation_context = if continuing_story {
        if latest_node.is_none() {
            return Err("尚未生成开场，不能创建后续章节".into());
        }
        let scene = crate::commands::state_machine::interaction::build_scene_interactions(
            &connection,
            input.worldbook_id,
            Some(branch.id),
        )?;
        if matches!(
            scene.mode.trim().to_ascii_uppercase().as_str(),
            "STORY_LOCKED" | "EVENT_LOCKED"
        ) || !scene.free_input_allowed
        {
            return Err("当前场景仍受剧情锁限制，不能创建后续章节".into());
        }
        let mut public_context = prepare_story_continuation_context(&action_context)?;
        story_continuation::append_location_visit_context(&mut public_context, &action_context)?;
        chapter_answer_source::append_private_plan(&mut public_context, private_answer_plan)?;
        public_context["world"] = json!({
            "name":context.world_name, "genre":context.genre, "tone":context.world_tone,
        });
        public_context["latestNarrativeExcerpt"] = story_continuation::public_narrative_excerpt(
            latest_node.as_ref().and_then(|node| node.prose.as_deref()),
        );
        public_context["worldKnowledge"] = select_world_knowledge(
            input.worldbook_id,
            branch.id,
            &state_entities,
            None,
            &format!(
                "{}\n{}",
                input.custom_input.as_deref().unwrap_or(""),
                context.current_scene
            ),
        )?;
        if let Some(review_call_id) = input.continuation_revision_call_id {
            continuation_revision_baseline = Some(continuation_revision::raw_candidate(
                &connection,
                review_call_id,
                input.worldbook_id,
                branch.id,
            )?);
            let (head, active) = continuation_revision::branch_scope(&connection, input.worldbook_id, branch.id)?;
            let sources = story_continuation::authoring_sources(
                &action_context,
                continuation_revision::origin(input.worldbook_id, runtime_version_id,
                    branch.id, head, None),
                private_answer_plan,
            )?;
            public_context["revision"] = continuation_revision::prepare_revision(
                &connection, review_call_id, input.worldbook_id, branch.id,
                runtime_version_id, &sources,
                active == Some(branch.id),
            )?;
        }
        Some(public_context)
    } else {
        None
    };
    // Keep unavailable dynamic actions until selection is checked, so old choices cannot revive them.
    let mut available_actions = resolve_dynamic_actions(&action_context);
    if let Some(node) = latest_node.as_ref() {
        merge_narrative_choice_actions(&mut available_actions, &node.choice_set, &action_context);
    }
    let selected_action = if continuing_story || opening_requested {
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
    available_actions.retain(|action| action.availability.available);
    let local_item_record_turn = selected_action.as_ref().is_some_and(|action|
        crate::services::state_machine::is_item_record_action_id(&action.id));
    if local_item_record_turn && input.action_id.as_deref()!=selected_action.as_ref().map(|action|action.id.as_str()) {
        return Err("查看物品资料需要明确选择当前资料行动，本轮未执行".into());
    }
    let effect_plan = if local_item_record_turn {
        crate::services::action_effects::ActionEffectPlan::default()
    } else { crate::services::action_effects::prepare_action_effects(
        &action_context,
        selected_action.as_ref(),
    )? };
    let action_text = if opening_requested {
        if ai_opening { "扩写作者开场；不执行玩家行动".to_string() }
        else { "显示作者设定的起始处境".to_string() }
    } else if continuing_story {
        nonempty_original_input(input.custom_input.as_deref())
            .unwrap_or_else(|| "继续剧情".to_string())
    } else {
        resolve_action_text(
            input.custom_input.as_deref(),
            selected_action.as_ref(),
            input.selected_choice.as_deref(),
        )
    };
    let current_task_entity = state_entities
        .iter()
        .find(|entity| entity.entity_type == "TASK" && entity.name == context.current_task);
    // Unknown time remains unknown; avoid the generic opening fallback.
    let brief_effect_time = latest_state.current_time.as_deref().unwrap_or("");
    let item_record_result = if local_item_record_turn {
        let scene = crate::commands::state_machine::interaction::build_scene_interactions(
            &connection,input.worldbook_id,Some(branch.id))?;
        Some(local_item_record::prepare_item_record_turn(&action_context,
            selected_action.as_ref().ok_or("物品资料缺少已选行动")?,brief_effect_time,&scene)?)
    } else { None };
    let action_effect_result = if !effect_plan.changes.is_empty()
        && selected_action
            .as_ref()
            .is_some_and(|action| matches!(action.kind.as_str(), "SELF" | "ITEM"))
    {
        let scene = crate::commands::state_machine::interaction::build_scene_interactions(
            &connection,
            input.worldbook_id,
            Some(branch.id),
        )?;
        authored_turn::prepare_action_effect_turn(
            &action_context,
            selected_action.as_ref(),
            &effect_plan,
            brief_effect_time,
            &scene,
        )?
    } else {
        None
    };
    let initial_story_author = initial_story_source::load_initial_story_author(
        &connection, &action_context, selected_action.as_ref(), runtime_version_id,
    )?;
    let authored_result = if local_item_record_turn { None } else { authored_turn::prepare_authored_turn(
        &action_context,
        selected_action.as_ref(),
        brief_effect_time,
        initial_story_author.as_ref(),
        &effect_plan,
    )? };
    let local_authored_turn = authored_result.is_some();
    let brief_effect_turn = action_effect_result.is_some() && !local_authored_turn;
    let inspection_result = if !continuing_story
        && !local_authored_turn
        && selected_action.as_ref().is_some_and(|action| {
            action.target_location_key.is_some()
                && matches!(
                    action.intent.to_ascii_lowercase().as_str(),
                    "inspect" | "observe" | "investigate" | "inspect_location"
                )
        })
    {
        let scene = crate::commands::state_machine::interaction::build_scene_interactions(
            &connection,
            input.worldbook_id,
            Some(branch.id),
        )?;
        local_inspection::prepare_local_inspection_turn(
            &action_context,
            selected_action.as_ref(),
            &effect_plan,
            brief_effect_time,
            &scene,
        )?
    } else {
        None
    };
    let local_inspection_turn = inspection_result.is_some();
    let travel_result = if !continuing_story
        && !local_authored_turn
        && selected_action
            .as_ref()
            .is_some_and(|action| action.kind == "LOCATION" && action.intent == "travel")
    {
        // Read authoritative scene gates, not the caller's interactionMode.
        let scene = crate::commands::state_machine::interaction::build_scene_interactions(
            &connection,
            input.worldbook_id,
            Some(branch.id),
        )?;
        authored_turn::prepare_travel_turn(
            &action_context,
            selected_action.as_ref(),
            &context.current_time,
            &scene,
        )?
    } else {
        None
    };
    let local_travel_turn = travel_result.is_some();
    let local_result = if local_initial_setup_turn {
        Some(initial_public_setup.as_ref().ok_or("缺少作者开场资料")?.local_result()?)
    } else { item_record_result.or(authored_result)
        .or(inspection_result)
        .or(travel_result)
        .or(action_effect_result) };
    let world_rules = if local_result.is_none() && !continuing_story
        && !is_targeted_npc_dialogue(selected_action.as_ref()) {
        authored_rules::load_world_rules(
            &connection, input.worldbook_id, runtime_version_id,
        )?
    } else { json!([]) };
    let mut writer_context_receipt = None;
    let mut writer_grounding_context = None;
    let mut public_observation_context = Value::Null;
    // The admitted result is already known locally. Do not invoke style/loop
    // guards, a narrator, or an NPC model to invent a second version.
    let mut prepared_turn = if local_result.is_some() {
        None
    } else {
        let (prepared, npc_plan) = if let Some(continuation_context) = &continuation_context {
            (
                story_continuation::prepare_continuation_skill(
                    &connection,
                    input.worldbook_id,
                    runtime_version_id,
                    continuation_context,
                    input.custom_input.as_deref(),
                )?,
                None,
            )
        } else {
            // Select from the branch WORLD before any narrator guard calls. Raw
            // documents (including NPC-only entries) never enter shared variables.
            let world_knowledge = select_world_knowledge(
                input.worldbook_id,
                branch.id,
                &state_entities,
                None,
                &format!("{action_text}\n{}", context.current_scene),
            )?;
            let target_npc_context = build_target_npc_context(
                input.worldbook_id,
                branch.id,
                &format!("actor-{}", actor.id),
                selected_action.as_ref(),
                &state_entities,
                &state_relations,
            );

            let memory_context = load_narrative_memory_context(
                &connection,
                input.worldbook_id,
                branch.id,
                actor.id,
                branch.include_legacy,
            )?;
            let style_guide = if is_targeted_npc_dialogue(selected_action.as_ref()) {
                String::new() // The NPC writer does not use global narrator guards.
            } else {
                resolve_style_guide(
                    &paths,
                    &connection,
                    runtime_version_id,
                    &world_rules,
                    &context,
                    audit,
                )?
            };
            let loop_guard = if is_targeted_npc_dialogue(selected_action.as_ref()) {
                String::new()
            } else {
                resolve_loop_guard(
                    &paths,
                    &connection,
                    input.worldbook_id,
                    branch.id,
                    branch.include_legacy,
                    runtime_version_id,
                    &context,
                    latest_state.current_scene.as_deref(),
                    latest_state.current_task.as_deref(),
                    audit,
                )?
            };
            let event_lifecycle = current_task_entity
                .map(|entity| derive_event_lifecycle(Some(&entity.payload)))
                .unwrap_or_else(|| derive_event_lifecycle(None));
            let current_task_state = current_task_entity
                .map(task_entity_to_prompt_value)
                .unwrap_or_else(|| json!({"status": "OPEN", "name": context.current_task}));
            if !is_targeted_npc_dialogue(selected_action.as_ref()) {
                public_observation_context = public_observation::build_public_observation_context(
                    input.worldbook_id, branch.id, &action_context,
                    selected_action.as_ref(), current_task_entity,
                );
            }

            let narrative_provenance = narrative_provenance::ScopedNarrativeProvenance::load(
                &connection, input.worldbook_id, branch.id,
            )?;
            let mut narrative_variables = build_narrative_variables(
                &context,
                latest_node.as_ref().and_then(|node| {
                    node.prose.as_deref().map(|prose| {
                        narrative_provenance.previous_prose(prose, Some(node.id))
                    })
                }),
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
                target_npc_context,
                world_schema.as_ref(),
            );
            narrative_variables.insert(
                "turnActionContract".into(),
                build_turn_action_contract(&context.current_scene, selected_action.as_ref()),
            );
            narrative_variables.insert("worldKnowledge".into(), world_knowledge);
            narrative_variables.insert("worldRules".into(), world_rules.clone());
            narrative_variables.insert("worldbookId".into(), json!(input.worldbook_id));
            if !is_targeted_npc_dialogue(selected_action.as_ref()) {
                narrative_variables.insert("worldbookVersionId".into(), json!(runtime_version_id));
                if let Some(blueprint) = world.raw_definition.get("worldSkillBlueprint") {
                    narrative_variables.insert("worldSkillBlueprint".into(), blueprint.clone());
                }
            }
            narrative_variables.insert("branchId".into(), json!(branch.id));
            narrative_variables.insert("pendingFinding".into(), Value::Null);
            narrative_variables.insert("briefEffectTurn".into(), json!(brief_effect_turn));
            if brief_effect_turn {
                narrative_variables.insert("currentTime".into(), json!(brief_effect_time));
            }
            narrative_variables.insert(
                "localActionEffects".into(),
                effect_plan.prompt_facts.clone(),
            );
            narrative_variables.insert(
                "currentPlayerAttributes".into(),
                action_context
                    .entities
                    .iter()
                    .find(|entity| {
                        entity.entity_type == "ACTOR"
                            && entity.entity_key == action_context.player_entity_key
                    })
                    .and_then(|entity| {
                        action_context.property_schemas.get("ACTOR").map(|schema| {
                            crate::services::world_properties::project_current_attributes(
                                schema,
                                &entity.payload,
                            )
                        })
                    })
                    .unwrap_or_else(|| json!({})),
            );
            narrative_variables.insert(
                "locationVisitContext".into(),
                build_location_visit_context(
                    input.worldbook_id,
                    branch.id,
                    &action_context.player_entity_key,
                    &state_entities,
                    &state_relations,
                ),
            );
            narrative_variables.insert(
                "publicScenePresence".into(),
                build_public_scene_presence(
                    input.worldbook_id,
                    branch.id,
                    &action_context.player_entity_key,
                    selected_action.as_ref(),
                    &state_entities,
                    &state_relations,
                ),
            );
            narrative_variables.insert(
        "sceneGraph".into(),
        json!({
            "entities": state_entities.iter().filter(|e| e.entity_type != "ACTOR").filter_map(|e| {
                if e.entity_type == "ITEM" {
                    return generation_context::player_owned_item_to_prompt_value(input.worldbook_id,branch.id,
                        &action_context.player_entity_key,e,&state_entities,&state_relations,action_context.property_schemas.get("ITEM"));
                }
                if e.entity_type == "TASK" {
                    return Some(if current_task_entity.is_some_and(|task| task.id == e.id) {
                        narrator_context::task_reference(e)
                    } else { task_entity_to_prompt_value(e) });
                }
                Some(json!({
                "entityKey": e.entity_key, "entityType": e.entity_type, "name": e.name,
                "status": e.status, "summary": e.summary, "payload": strip_authored_knowledge(&sanitize_story_payload(&e.payload)),
            }))}).collect::<Vec<_>>(),
            "currentTask": current_task_entity.map(narrator_context::task_reference),
        }),
    );
            let prepared = runtime_version_id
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
            let mut prepared = prepared
                .ok_or_else(|| "无可用叙事技能：未发布世界技能且无可用对话模型".to_string())?;
            if !is_targeted_npc_dialogue(selected_action.as_ref()) {
                let projection = writer_context::project_writer(&mut prepared, &narrative_variables)?;
                let receipt = projection.receipt;
                writer_grounding_context = projection.grounding_context;
                if receipt["mode"] != "HOST_CONTEXT_V1" {
                    prepared = append_narrative_guards(prepared, &context, &narrative_variables);
                }
                writer_context_receipt = Some(receipt);
            } else {
                prepared = append_narrative_guards(prepared, &context, &narrative_variables);
            }

            let npc_plan = prepare_npc_dialogue_plan(
                &connection,
                runtime_version_id,
                input.worldbook_id,
                branch.id,
                &format!("actor-{}", actor.id),
                selected_action.as_ref(),
                &state_entities,
                &state_relations,
                &context.current_scene,
                &context.playable_actor_identity,
                &action_text,
                &prepared,
                &npc_baseline,
                pending_npc_disclosure(&action_context, selected_action.as_ref()),
            )?;
            (prepared, npc_plan)
        };
        Some((prepared, npc_plan))
    };
    // Ordinary remote prose has one acceptance check before it can be shown or
    // saved. NPC speech, authored chapters and all existing local result routes
    // retain their own contracts and do not incur this additional call.
    let mut narrative_time_policy = None;
    let mechanical_review_plan = if let Some((prepared, npc_plan)) = &mut prepared_turn {
        if !continuing_story && npc_plan.is_none() {
            let scene = crate::commands::state_machine::interaction::build_scene_interactions(
                &connection, input.worldbook_id, Some(branch.id),
            )?;
            let time_policy = if opening_requested {
                narrative_time::NarrativeTimePolicy::opening_presentation(brief_effect_time, &action_text)
            } else { narrative_time::NarrativeTimePolicy::prepare(
                selected_action.as_ref(), &effect_plan,
                generation_context::has_local_turn_event_gate(&scene),
                brief_effect_time, &action_text,
            ) };
            // Opening is the host's actual first turn (normally mode MIXED),
            // never a client mode label or a return to the initial location.
            if !writer_context_receipt.as_ref().is_some_and(|receipt| receipt["mode"] == "HOST_CONTEXT_V1") {
                // Custom prompts retain their previous source contract.
                if !opening_expansion { initial_public_setup = None; }
            }
            let mut public_authored_context = json!({"worldName":context.world_name,"worldSummary":context.world_summary,
                "worldBackground":context.world_background,
                "worldbookVersionId":runtime_version_id,"worldRules":world_rules,
                "playerName":context.playable_actor_name,"playerRole":context.playable_actor_role,
                "playerBiography":context.playable_actor_biography});
            if let Some(setup) = &initial_public_setup {
                public_authored_context["initialPublicSetup"] = setup.projection();
            }
            let mut plan = mechanical_review::prepare_review_plan(
                &connection, input.worldbook_id, branch.id, &action_context,
                selected_action.as_ref(), &effect_plan,
                prepared.selected_model.as_ref().ok_or("正文验收缺少本轮文字模型")?,
                public_authored_context,
                &format!("{action_text}\n{}",context.current_scene), brief_effect_time,
                time_policy.contract(),
                public_observation_context.clone(),
            )?;
            plan.attach_grounding_context(writer_grounding_context.clone());
            plan.bind_writer(prepared)?;
            if let Some(receipt) = &mut writer_context_receipt {
                receipt["factPacket"] = plan.fact_packet_receipt();
            }
            narrative_time_policy = Some(time_policy);
            Some(plan)
        } else { None }
    } else { None };
    // A chapter opening is an unpublished author plan until both the authoring
    // review and the original transaction/CAS succeed.
    // NPC 台词也先经自述核验再显示，避免玩家先看到随后被删去的那一句。
    let npc_turn_planned = prepared_turn.as_ref().is_some_and(|(_, npc_plan)| npc_plan.is_some());
    let deferred_writer_chunks = mechanical_review_plan.is_some() || continuing_story || npc_turn_planned;
    let continuation_review_model = if continuing_story {
        Some(prepared_turn.as_ref().and_then(|(prepared, _)| prepared.selected_model.clone())
            .ok_or("AUTHORING_REVIEW_UNAVAILABLE")?)
    } else { None };
    let mut continuation_head = None;
    let continuation_origin = if continuing_story {
        let head: Option<i64> = connection.query_row(
            "SELECT headNodeId FROM NarrativeBranch WHERE id=?1 AND worldbookId=?2",
            params![branch.id,input.worldbook_id], |row| row.get(0),
        ).map_err(|_| "读取续章作者来源失败")?;
        continuation_head = head;
        continuation_revision::origin(input.worldbook_id, runtime_version_id,
            branch.id, head, input.continuation_revision_call_id)
    } else { Value::Null };
    if continuing_story {
        let sources = story_continuation::authoring_sources(
            &action_context,
            continuation_origin.clone(),
            private_answer_plan,
        )?;
        continuation_revision::bind_writer_basis(
            &mut prepared_turn.as_mut().ok_or("续章缺少作者请求")?.0,
            &sources,
        )?;
    }
    audit.stage(TurnAuditStage::Cas);
    validate_baseline(&connection, input.worldbook_id, &npc_baseline)?;
    if let Some(setup) = &initial_public_setup {
        setup.validate_baseline(&connection)?;
    }
    audit.stage(TurnAuditStage::Output);
    story_continuation::validate_graph_baseline(
        &action_context,
        &load_entities(&connection, input.worldbook_id, branch.id)?,
        &load_relations(&connection, input.worldbook_id, branch.id)?,
    )?;
    // 续章：本次实际要发给写手的完整请求。与后台预备时逐字相同才复用预备结果（跳过写作与核验），
    // 否则照常生成；复用后下面的结构校验、基线核对与提交事务一项不少。
    let writer_request = if continuing_story {
        Some(prepared_continuation::writer_request(
            &prepared_turn.as_ref().ok_or("续章缺少作者请求")?.0, &continuation_origin, &input))
    } else { None };
    let reused = match &writer_request {
        Some(request) if !prepare_only =>
            prepared_continuation::take(&connection, input.worldbook_id, branch.id, request)?,
        _ => None,
    };
    let reused_review_call_id = reused.as_ref().map(|reused| reused.review_call_id);
    let reused_result = reused.map(|reused| reused.result);
    // 释放数据库连接，以便跨 await 点
    drop(connection);

    let (mut runtime_result, npc_turn) = if let Some(result) = local_result {
        // The common transaction below still rechecks action rules and graph
        // CAS. Streaming sends its normal done/error event after that commit,
        // without publishing an uncommitted local reveal as a chunk.
        (result, None)
    } else if let Some(result) = reused_result {
        (result, None)
    } else {
        let (prepared, npc_plan) = prepared_turn.ok_or("本轮缺少叙事执行计划")?;
        if npc_plan.is_some() {
            super::turn_phase::report(super::turn_phase::NPC);
        }
        let (prepared, npc_turn) = prepare_npc_dialogue(&paths, prepared, npc_plan, audit).await?;
        super::turn_phase::report(super::turn_phase::WRITING);
        let result = if streaming && deferred_writer_chunks {
            // The runtime already collects the complete raw response for audit.
            // Do not leak unreviewed prose as transient player-visible chunks.
            execute_prepared_world_runtime_skill_streaming_audited(&paths, prepared, |_| {}, audit).await?
        } else if streaming {
            execute_prepared_world_runtime_skill_streaming_audited(&paths, prepared, &mut on_chunk, audit).await?
        } else {
            execute_prepared_world_runtime_skill_audited(&paths, prepared, audit).await?
        };
        (result, npc_turn)
    };
    // Validate the complete authoring result before any write. The actual source
    // node id is attached by the same pure validator inside the transaction.
    let continuation_plan = if continuing_story {
        let checked = (|| {
            let plan = validate_story_continuation(
                &action_context,
                latest_node.as_ref().ok_or("续章缺少已完成的来源节点")?.id,
                &runtime_result.data,
            )?;
            let progression = &plan.state_proposal["entities"][0]["payload"]["progression"];
            let locations = action_context
                .entities
                .iter()
                .filter(|entity| entity.entity_type == "LOCATION")
                .map(|entity| (entity.entity_key.clone(), entity.name.clone()))
                .collect::<Vec<_>>();
            let prior_findings =
                crate::services::story_answers::plan_answer_prior_findings(&plan.state_proposal)?;
            crate::services::world_answer_plan::validate_plan_chapter_with_prior(
                private_answer_plan,
                &progression["chapter"],
                progression["objectives"].as_array().ok_or("续章缺少目标")?,
                &locations,
                &prior_findings,
            )?;
            story_continuation::check_inspect_goals(
                &action_context,
                &available_actions,
                progression["objectives"].as_array().ok_or("续章缺少目标")?,
            )?;
            Ok::<_, String>(plan)
        })();
        let plan = checked.map_err(|error| {
            log::warn!("续章预案未通过本地玩法检查：{error}");
            audit.reject_continuation_structure(continuation_revision::structure_issue(&error), &error);
            continuation_revision::STRUCTURE_REJECTED.to_string()
        })?;
        audit.stage(TurnAuditStage::Output);
        Some(plan)
    } else {
        None
    };
    let continuation_review_call_id = if let Some(plan) = &continuation_plan {
        if let Some(call_id) = reused_review_call_id {
            // 预备时已对同一请求得到的同一份预案核验通过
            Some(call_id)
        } else {
            super::turn_phase::report(super::turn_phase::REVIEWING);
            let request = story_continuation::prepare_authoring_review(
                &action_context, plan, continuation_origin, private_answer_plan,
            )?;
            Some(story_continuation::review_before_commit(
                &paths, continuation_review_model.as_ref().ok_or("AUTHORING_REVIEW_UNAVAILABLE")?,
                &request, input.worldbook_id, runtime_version_id, branch.id, prepare_only,
            ).await?)
        }
    } else { None };
    if prepare_only {
        let (Some(request), Some(review_call_id)) = (writer_request.as_deref(), continuation_review_call_id) else {
            return Err("预备下一章缺少写作请求或核验结果".into());
        };
        let mut connection = Connection::open(&paths.database_path).map_err(|_| "保存预备章节失败")?;
        prepared_continuation::store(&mut connection, input.worldbook_id, runtime_version_id, branch.id,
            continuation_head, request, &runtime_result, review_call_id)?;
        return Err(prepared_continuation::PREPARED.into());
    }
    let npc_source_receipt = validate_npc_reply(
        &mut runtime_result,
        npc_turn.as_ref(),
        &context.current_scene,
        &context.current_task,
        &context.current_time,
    )?;
    if runtime_result
        .data
        .get("prose")
        .and_then(Value::as_str)
        .is_none_or(|prose| prose.trim().is_empty())
    {
        return Err("叙事正文为空，本轮未保存".into());
    }

    // Model prose is not a graph-write capability. Reject the original proposal
    // before effect-field normalization, semantic review or any business write.
    // NPC output has its own restricted projection; chapters are separately
    // admitted by validate_story_continuation above. Trusted local plans below
    // remain the only paths that can apply the corresponding graph changes.
    if !continuing_story {
        audit.stage(TurnAuditStage::Patch);
        crate::services::model_narrative_authority::validate_model_narrative_proposal(
            runtime_result.data.get("stateProposal"),
        )?;
        audit.stage(TurnAuditStage::Output);
    }

    let mut mechanical_review_audit = None;
    let mut mechanical_notice = None;
    let mut mechanical_issues: Vec<&'static str> = Vec::new();
    let mut mechanical_receipt = None;
    let mut mechanical_fallback = false;
    let mut displayed_initial_setup = false;
    // Keep the original writer response in raw_content for call audit. Only the
    // candidate's redundant time label is normalized before shared review; its
    // prose is still checked for unauthorized elapsed time.
    let time_normalization = narrative_time_policy.as_ref()
        .and_then(|policy| policy.normalize_output(&mut runtime_result.data));
    if let Some(plan) = mechanical_review_plan {
        super::turn_phase::report(super::turn_phase::REVIEWING);
        let reviewed = mechanical_review::verify_prose(&paths, plan, &runtime_result, audit).await?;
        mechanical_review_audit = reviewed.audit;
        mechanical_notice = reviewed.notice;
        mechanical_issues = reviewed.issues;
        mechanical_receipt = Some(reviewed.receipt);
        if let Some(mut fallback) = reviewed.fallback {
            if let Some(setup) = &initial_public_setup {
                setup.present_fallback(&mut fallback)?;
                displayed_initial_setup = true;
            }
            runtime_result = fallback;
            mechanical_fallback = true;
        }
    }

    // A clue decision checks only what this NPC just disclosed. It cannot choose
    // a task, move an actor, or bypass the transaction's action/baseline checks.
    // NPC 自述核验：只删去没有资料依据的自身经历断言（如“我不碰页片”），在线索判定、
    // 记忆与保存之前完成。核验失败时保留原台词并照常审计，不阻止本轮、不自动重试。
    let mut npc_self_claim_notice = None;
    let mut npc_self_claim_audit = None;
    if let Some((model, input)) = npc_turn.as_ref().and_then(|turn| {
        turn.plan.self_claim_review(runtime_result.data["prose"].as_str().unwrap_or_default())
    }) {
        super::turn_phase::report(super::turn_phase::REVIEWING);
        match npc_self_claim::review_npc_self_claims(&paths, &model, input, audit).await {
            Ok((quotes, record)) => {
                npc_self_claim_audit = Some(record);
                let original = runtime_result.data["prose"].as_str().unwrap_or_default().to_string();
                if let Some(cleaned) = (!quotes.is_empty())
                    .then(|| npc_self_claim::remove_unsupported(&original, &quotes))
                    .flatten()
                {
                    runtime_result.data["prose"] = json!(cleaned);
                    npc_self_claim_notice = Some("已删去人物一句没有资料依据的自述".to_string());
                }
            }
            Err(error) => log::warn!("NPC 自述核验未完成，保留原台词：{error}"),
        }
    }

    let mut npc_clue_decision = None;
    let mut npc_clue_audit = None;
    let mut npc_clue_notice = None;
    if let Some(model) = npc_turn
        .as_ref()
        .and_then(|turn| turn.plan.decision_model.as_ref())
    {
        let reply = runtime_result.data["prose"]
            .as_str()
            .unwrap_or_default()
            .trim();
        if let Some(request) =
            pending_npc_clue_request(&action_context, selected_action.as_ref(), reply)
                .map(|request| request.with_player_line(input.custom_input.as_deref()))
        {
            super::turn_phase::report(super::turn_phase::REVIEWING);
            match npc_clue_decision::verify_npc_clue(&paths, model, &request, audit).await {
                Ok((decision, audit)) => {
                    npc_clue_decision = Some(decision);
                    npc_clue_audit = Some(audit);
                }
                Err(error) => {
                    record_command_error(
                        &paths,
                        "npc.clue.jev",
                        Some(input.worldbook_id),
                        Some(branch.id),
                        &error,
                    );
                    // Keep the dialogue, but do not silently accept a lexical clue
                    // after a requested semantic verification failed.
                    npc_clue_decision = Some(NpcClueDecision {
                        request,
                        probability: 0.0,
                        model: model.name.clone(),
                    });
                    npc_clue_notice =
                        Some("本轮线索未能核验，对话已保留，任务进度暂不更新".to_string());
                }
            }
        }
    }

    super::turn_phase::report(super::turn_phase::SAVING);
    // 在作用域块内完成所有 DB 写入，确保连接在 await 前释放
    let (draft, node_id, task_ids, progress) = {
        let mut connection = Connection::open(&paths.database_path)
            .map_err(|error| format!("打开数据库失败：{error}"))?;

        let parsed_draft = parse_narrative_draft(runtime_result.data.clone(), &context);
        let mut guarded_draft = enforce_draft_action_guardrails(
            parsed_draft,
            &context,
            selected_action.as_ref(),
            (brief_effect_turn || local_item_record_turn || local_inspection_turn || local_authored_turn || opening_requested)
                .then_some(brief_effect_time),
        );
        if local_initial_setup_turn {
            // The author's whole public leaf is a source record, not model
            // prose for the generic parser to trim or otherwise normalize.
            guarded_draft.prose = runtime_result.data["prose"].as_str()
                .ok_or("作者开场缺少完整原文")?.to_string();
        }
        writer_context::retain_local_choices(
            writer_context_receipt.as_mut(), &mut guarded_draft.choice_set,
        );
        if let Some(policy) = &narrative_time_policy {
            policy.constrain_draft(&mut guarded_draft);
        }
        if mechanical_fallback || opening_requested {
            guarded_draft.current_scene = context.current_scene.clone();
            guarded_draft.current_task = context.current_task.clone();
            guarded_draft.current_time = brief_effect_time.to_string();
            guarded_draft.state_delta.scene_changed = false;
            guarded_draft.state_delta.task_changed = false;
            guarded_draft.state_delta.round_advanced = false;
        }
        // Chapter results belong to the narrator/player journal. Never append
        // them to an NPC's remembered utterance when the final goal is TALK.
        let original_npc_reply = npc_turn.as_ref().map(|_| guarded_draft.prose.clone());
        if !continuing_story
            && current_task_entity.is_some_and(|task| task.payload.get("progression").is_some())
        {
            // Managed goals advance only from local validated action evidence.
            guarded_draft.current_task = context.current_task.clone();
            guarded_draft.state_delta.task_changed = false;
        }
        let mut story_outcome = if local_item_record_turn || opening_requested { local_item_record::unchanged_story() } else { prepare_story_progression(
            &action_context,
            &StoryTurnEvidence {
                selected_action: if mechanical_fallback { None } else { selected_action.as_ref() },
                npc_reply: original_npc_reply.as_deref(),
                npc_clue_decision: npc_clue_decision.as_ref(),
                narrative_prose: &guarded_draft.prose,
                destination_location_key: selected_action
                    .as_ref()
                    .filter(|action| {
                        !mechanical_fallback && action.allows_location_change()
                            && action.target_location_name.as_deref()
                                == Some(guarded_draft.current_scene.as_str())
                    })
                    .and_then(|action| action.target_location_key.as_deref()),
            },
        )? };
        if local_inspection_turn {
            local_inspection::validate_local_inspection_completion(
                &runtime_result,
                &story_outcome,
            )?;
        }
        if let Some(plan) = &continuation_plan {
            // The author cannot move the player or advance one of the newly authored goals.
            guarded_draft.prose = plan.prose.clone();
            guarded_draft.summary = plan.summary.clone();
            guarded_draft.current_scene = context.current_scene.clone();
            guarded_draft.current_time = context.current_time.clone();
            guarded_draft.choice_set.clear();
            guarded_draft.state_delta.scene_changed = false;
            guarded_draft.state_delta.round_advanced = true;
            story_outcome.next_task_name = Some(plan.task_name.clone());
            story_outcome.current_objective = Some(plan.current_objective.clone());
            story_outcome.changes.push(StoryProgressionChange {
                kind: "CHAPTER_STARTED".into(),
                entity_key: String::new(), // Filled with this turn's real node id below.
                description: format!("开始新章节：{}", plan.task_name),
                evidence: None,
            });
        }
        if npc_clue_decision.is_some()
            && story_outcome.changes.is_empty()
            && npc_clue_notice.is_none()
        {
            npc_clue_notice = Some("这次交谈尚未确认目标线索，可继续追问".to_string());
        }
        if let Some(next_task) = &story_outcome.next_task_name {
            guarded_draft.current_task = next_task.clone();
            guarded_draft.state_delta.task_changed = next_task != &context.current_task;
        }
        if local_authored_turn {
            let (prose, summary) =
                authored_turn::complete_authored_turn(&runtime_result, &story_outcome)?;
            guarded_draft.prose = prose;
            guarded_draft.summary = summary;
        } else if let Some(addendum) = &story_outcome.narrative_addendum {
            guarded_draft.prose.push_str("\n\n");
            guarded_draft.prose.push_str(addendum);
            // The next turn's narrator memory must retain what the local rules
            // actually awarded, even when the model's summary omitted it.
            guarded_draft.summary.push_str("\n");
            guarded_draft.summary.push_str(addendum);
        }
        let mut progress = NarrativeProgressDto {
            summary: guarded_draft.summary.clone(),
            changes: story_outcome
                .changes
                .iter()
                .map(|change| NarrativeProgressChangeDto {
                    kind: change.kind.clone(),
                    label: change.description.clone(),
                })
                .collect(),
            current_objective: story_outcome.current_objective.clone(),
        };
        if guarded_draft.current_scene != context.current_scene {
            progress.changes.insert(
                0,
                NarrativeProgressChangeDto {
                    kind: "LOCATION".into(),
                    label: format!("抵达{}", guarded_draft.current_scene),
                },
            );
        }
        if let Some(notice) = &npc_clue_notice {
            progress.changes.push(NarrativeProgressChangeDto {
                kind: "DECISION".into(),
                label: notice.clone(),
            });
        }
        if let Some(notice) = &npc_self_claim_notice {
            progress.changes.push(NarrativeProgressChangeDto {
                kind: "NPC_SELF_CLAIM".into(),
                label: notice.clone(),
            });
        }
        if let Some(notice) = &mechanical_notice {
            progress.changes.push(NarrativeProgressChangeDto {
                kind: "MECHANICAL_REVIEW".into(), label: notice.clone(),
            });
            for issue in &mechanical_issues {
                progress.changes.push(NarrativeProgressChangeDto {
                    kind: "REVIEW_ISSUE".into(), label: (*issue).into(),
                });
            }
        }
        if displayed_initial_setup {
            progress.changes.push(NarrativeProgressChangeDto {
                kind: "INITIAL_PUBLIC_SETUP".into(),
                label: initial_public_setup::FALLBACK_NOTICE.into(),
            });
        }
        if local_initial_setup_turn {
            progress.changes.push(NarrativeProgressChangeDto {
                kind:"INITIAL_PUBLIC_SETUP_READY".into(),label:initial_public_setup::READY_NOTICE.into(),
            });
        }
        if let Some(turn) = &npc_turn {
            progress.changes.push(NarrativeProgressChangeDto {
                kind: "MEMORY".into(),
                label: format!(
                    "{}记住了这次交谈",
                    selected_action
                        .as_ref()
                        .and_then(|a| a.target_actor_name.as_deref())
                        .unwrap_or("对方")
                ),
            });
            if let Some(notice) = &turn.decision_notice {
                progress.changes.push(NarrativeProgressChangeDto {
                    kind: "DECISION".into(),
                    label: notice.clone(),
                });
            }
        }
        let mut draft = guarded_draft;
        progress
            .changes
            .extend(
                effect_plan
                    .changes
                    .iter()
                    .map(|change| NarrativeProgressChangeDto {
                        kind: change.kind.clone(),
                        label: change.label.clone(),
                    }),
            );
        audit.stage(TurnAuditStage::Patch);
        let protected_proposal = runtime_result
            .data
            .get("stateProposal")
            .map(|proposal| {
                crate::services::action_effect_commit::protect_action_effects(
                    proposal,
                    &effect_plan,
                    &action_context.property_schemas,
                )
            })
            .transpose()?;
        let patch_validation_errors = protected_proposal
            .as_ref()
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
                    &proposal.proposal,
                )
            })
            .unwrap_or_default();
        if !patch_validation_errors.is_empty() {
            return Err(format!(
                "本轮剧情提案未通过状态校验，未保存：{}",
                patch_validation_errors.join("；")
            ));
        }

        let node_mode = current_mode.to_string();
        let node_type = if opening_expansion {
            "OPENING_EXPANSION".to_string()
        } else if continuing_story {
            "CHAPTER".to_string()
        } else if latest_node.is_none() {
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

        audit.stage(TurnAuditStage::Commit);
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| format!("开启剧情推进事务失败：{error}"))?;
        audit.stage(TurnAuditStage::Cas);
        validate_baseline(&transaction, input.worldbook_id, &npc_baseline)?;
        if let Some(activation) = &runtime_activation {
            activation.validate_baseline(&transaction)?;
            crate::services::world_runtime_versions::validate_graph_compatibility(
                &transaction, input.worldbook_id, branch.id, activation.target_version_id,
            )?;
        }
        if let Some(setup) = &initial_public_setup {
            setup.validate_baseline(&transaction)?;
        }
        if let Some(source) = &chapter_answer_source {
            source.validate_baseline(&transaction)?;
        }
        if let Some(author) = &initial_story_author {
            author.validate_baseline(&transaction)?;
        }
        if load_turn_schema_baseline(&transaction, runtime_version_id)?
            != schema_baseline
        {
            return Err("剧情生成期间世界属性或行动规则已变化，本轮未保存".into());
        }
        validate_turn_transition_rules(
            &transaction,
            runtime_version_id,
            &transition_rules,
        )?;
        story_continuation::validate_graph_baseline(
            &action_context,
            &load_entities(&transaction, input.worldbook_id, branch.id)?,
            &load_relations(&transaction, input.worldbook_id, branch.id)?,
        )?;
        if let Some(review_call_id) = input.continuation_revision_call_id {
            if continuation_revision_baseline.as_ref()
                != Some(&continuation_revision::raw_candidate(
                    &transaction,
                    review_call_id,
                    input.worldbook_id,
                    branch.id,
                )?)
            {
                return Err("修订期间原预案审计已变化，本轮未保存".into());
            }
            let (head, active) = continuation_revision::branch_scope(&transaction, input.worldbook_id, branch.id)?;
            let sources = story_continuation::authoring_sources(&action_context,
                continuation_revision::origin(input.worldbook_id, runtime_version_id, branch.id, head, None), private_answer_plan)?;
            let revision = continuation_revision::prepare_revision(&transaction, review_call_id,
                input.worldbook_id, branch.id, runtime_version_id, &sources, active == Some(branch.id))?;
            if continuation_context.as_ref().and_then(|value| value.get("revision")) != Some(&revision) {
                return Err("修订期间原预案已变化，本轮未保存".into());
            }
        }
        if crate::commands::state_machine::action_match::validate_action_match_confirmation(
            &transaction,
            &paths.database_path,
            &input,
        )? != intent_match_receipt
        {
            return Err("行动匹配预览已变化，请重新确认；本轮未保存".into());
        }

        audit.stage(TurnAuditStage::Commit);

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
        runtime_version_id,
        latest_node.as_ref().map(|node| node.id),
        actor.id,
        branch.id,
        node_type,
        node_mode,
        nonempty_original_input(input.custom_input.as_deref()),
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
        finalize_story_progression_source(&mut story_outcome, node_id)?;
        let continuation_commit = if continuing_story {
            Some(validate_story_continuation(
                &action_context,
                node_id,
                &runtime_result.data,
            )?)
        } else {
            None
        };
        if continuing_story {
            for change in &mut story_outcome.changes {
                if change.kind == "CHAPTER_STARTED" {
                    change.entity_key = format!("chapter-node-{node_id}");
                    change.evidence = Some(json!({"sourceNodeId":node_id,"mode":"CONTINUE_STORY"}));
                }
            }
        }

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
            if !opening_requested {
            global_state.insert("lastAction".to_string(), Value::String(action_text.clone()));
            }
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
        runtime_version_id,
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

        // Create the trusted chapter task before scene synchronization resolves
        // the player's focus. No model-authored generic patch is accepted here.
        if let Some(plan) = &continuation_commit {
            let applied = apply_state_change_proposal(
                &transaction,
                input.worldbook_id,
                branch.id,
                node_id,
                runtime_version_id,
                &plan.state_proposal,
            )?;
            if !applied.rejected.is_empty() {
                return Err(format!(
                    "续章任务未能完整保存，已回滚：{}",
                    applied.rejected.join("；")
                ));
            }
            if applied.entities_created != 1
                || applied.entities_updated != 0
                || applied.relations_created != 0
                || applied.relations_removed != 0
            {
                return Err("续章写入范围不符合单个新任务合同，已回滚".into());
            }
        }
        if !opening_requested { sync_turn_graph(
            &transaction,
            input.worldbook_id,
            branch.id,
            node_id,
            actor.id,
            actor.name.as_str(),
            &draft,
            action_text.as_str(),
            local_item_record_turn,
            mechanical_fallback,
            Some(&FreeInputGraphGuard {
                context: &context,
                selected_action: selected_action.as_ref(),
                effects: &effect_plan,
                story: &story_outcome,
                existing_turn: latest_node.is_some(),
                npc_interaction: npc_turn.is_some(),
                continuation: continuing_story,
            }),
        )?; }

        // Local costs are applied once, inside the same transaction as prose and
        // snapshots. The model patch below has overlapping fields removed.
        if !effect_plan.changes.is_empty() {
            let previous_snapshot_id: i64 = transaction
                .query_row(
                    "SELECT COALESCE(MAX(id),0) FROM SimulationEntityState",
                    [],
                    |row| row.get(0),
                )
                .map_err(|error| format!("读取行动快照边界失败：{error}"))?;
            let applied = apply_state_change_proposal(
                &transaction,
                input.worldbook_id,
                branch.id,
                node_id,
                runtime_version_id,
                &effect_plan.state_proposal,
            )?;
            let expected_count = effect_plan.state_proposal["entities"]
                .as_array()
                .map_or(0, Vec::len);
            if !applied.rejected.is_empty()
                || applied.entities_created != 0
                || applied.entities_updated as usize != expected_count
                || applied.relations_created != 0
                || applied.relations_removed != 0
            {
                return Err(format!(
                    "行动效果未能完整结算，已回滚：{}",
                    applied.rejected.join("；")
                ));
            }
            transaction.execute("UPDATE SimulationEntityState SET stateKind='ACTION_EFFECT',causedBy='local_action_effect' WHERE id>?1 AND worldbookId=?2 AND branchId=?3 AND nodeId=?4",
                params![previous_snapshot_id,input.worldbook_id,branch.id,node_id])
                .map_err(|error|format!("记录行动结算来源失败：{error}"))?;
        }
        let mut patch_apply_errors = Vec::new();
        if !continuing_story && patch_validation_errors.is_empty() {
            if let Some(state_proposal) = protected_proposal.as_ref() {
                match apply_state_change_proposal(
                    &transaction,
                    input.worldbook_id,
                    branch.id,
                    node_id,
                    runtime_version_id,
                    &state_proposal.proposal,
                ) {
                    Ok(result) => patch_apply_errors.extend(result.rejected),
                    Err(error) => patch_apply_errors.push(error),
                }
            }
        }
        if !patch_apply_errors.is_empty() {
            return Err(format!(
                "本轮状态变更未能完整保存，已回滚：{}",
                patch_apply_errors.join("；")
            ));
        }

        let story_applied = apply_state_change_proposal(
            &transaction,
            input.worldbook_id,
            branch.id,
            node_id,
            runtime_version_id,
            &story_outcome.state_proposal,
        )?;
        if !story_applied.rejected.is_empty() {
            return Err(format!(
                "目标进度未能完整保存，已回滚：{}",
                story_applied.rejected.join("；")
            ));
        }

        if let Some(turn) = npc_turn.as_ref() {
            persist_prepared_npc_turn(
                &transaction,
                turn,
                node_id,
                original_npc_reply
                    .as_deref()
                    .ok_or("NPC 交谈缺少原始回复")?,
                runtime_version_id,
            )?;
        }
        if let Some(result) = &npc_self_claim_audit {
            persist_npc_decision_audit(&transaction, input.worldbook_id, branch.id, runtime_version_id, result)?;
        }
        if let Some(result) = &npc_clue_audit {
            persist_npc_decision_audit(
                &transaction,
                input.worldbook_id,
                branch.id,
                runtime_version_id,
                result,
            )?;
        }
        if let Some(result) = &mechanical_review_audit {
            persist_npc_decision_audit(&transaction,input.worldbook_id,branch.id,
                runtime_version_id,result)?;
        }

        // Rebuild choices from the graph AFTER all state changes, including newly opened exits.
        let updated_context = RuntimeActionResolverContext {
            property_schemas: action_context.property_schemas.clone(),
            entities: load_entities(&transaction, input.worldbook_id, branch.id)?,
            relations: load_relations(&transaction, input.worldbook_id, branch.id)?,
            player_entity_key: format!("actor-{}", actor.id),
            current_scene: draft.current_scene.clone(),
            current_task: draft.current_task.clone(),
            known_regions: context.regions.clone(),
            transition_rules: transition_rules.clone(),
        };
        let mut next_actions = resolve_dynamic_actions(&updated_context);
        merge_narrative_choice_actions(&mut next_actions, &draft.choice_set, &updated_context);
        let objective_target = updated_context
            .entities
            .iter()
            .find(|e| e.entity_type == "TASK" && e.name == draft.current_task)
            .and_then(|task| {
                let progression = &task.payload["progression"];
                progression["objectives"]
                    .as_array()?
                    .iter()
                    .find(|objective| {
                        !progression["completedObjectiveIds"]
                            .as_array()
                            .is_some_and(|ids| ids.contains(&objective["id"]))
                    })
                    .and_then(|objective| objective["targetKey"].as_str())
            });
        next_actions.sort_by_key(|action| {
            (
                !action.availability.available,
                !objective_target.is_some_and(|key| {
                    action.target_actor_key.as_deref() == Some(key)
                        || action.target_location_key.as_deref() == Some(key)
                        || action.target_task_key.as_deref() == Some(key)
                }),
                action.label.clone(),
            )
        });
        draft.choice_set = build_choice_set_from_actions(&next_actions);
        draft.choice_set.truncate(6);
        let mut planning = build_planning_data(
            &draft.summary,
            &action_text,
            selected_action.as_ref(),
            &available_actions,
            &[],
            &[],
        );
        planning["progress"] = serde_json::to_value(&progress).map_err(|_| "序列化本轮进展失败")?;
        if let Some(receipt) = &intent_match_receipt {
            planning["intentMatch"] = receipt.clone();
        }
        planning["outcome"] = json!(if mechanical_fallback {
            NarrativeTurnOutcome::NotExecuted
        } else {
            NarrativeTurnOutcome::Completed
        });
        planning["actionEffects"] =
            serde_json::to_value(&effect_plan.changes).map_err(|_| "序列化行动结算失败")?;
        planning["ignoredModelEffectFields"] = protected_proposal
            .as_ref()
            .map(|proposal| json!(proposal.ignored_fields))
            .unwrap_or_else(|| json!([]));
        planning["objectiveEvidence"] =
            serde_json::to_value(&story_outcome.changes).map_err(|_| "序列化目标证据失败")?;
        // Host-only binding for an explicit later recheck of this exact saved
        // utterance. Never infer a source from log time or replay NPC effects.
        if story_outcome.changes.is_empty() {
            if let Some(request) = original_npc_reply.as_deref().and_then(|reply|
                pending_npc_clue_request(&action_context, selected_action.as_ref(), reply)
                    .map(|request| request.with_player_line(input.custom_input.as_deref()))) {
                planning["npcCluePending"] = json!({"version":1,"request":request,
                    "action":selected_action.as_ref().map(|action|action.to_prompt_value()),
                    "status": if npc_clue_decision.is_none() { "LEXICAL_UNCONFIRMED" }
                        else if npc_clue_audit.is_none() { "UNAVAILABLE" } else { "NOT_CONFIRMED" }});
            }
        }
        if continuing_story {
            planning["storyContinuation"] = json!({
                "mode":"CONTINUE_STORY", "sourceNodeId":node_id,
                "taskKey":format!("chapter-node-{node_id}"),
                "authoringReviewCallId":continuation_review_call_id,
            });
        }
        if let Some(activation) = &runtime_activation {
            planning["runtimeTransition"] = json!({"version":1,
                "kind":"CONTINUATION_RUNTIME_ADOPTION",
                "sourceWorldbookVersionId":latest_state.worldbook_version_id,
                "worldbookVersionId":activation.target_version_id,
                "branchId":branch.id,"sourceNodeId":node_id});
            transaction.execute(
                "UPDATE WorldbookVersion SET isPublished=1 WHERE id=?1 AND worldbookId=?2",
                params![activation.target_version_id,input.worldbook_id],
            ).map_err(|_| "保存阶段版本启用记录失败，本轮未保存")?;
        }
        if local_authored_turn {
            planning["authoredResult"] = runtime_result.data["authoredResult"].clone();
        }
        if local_inspection_turn {
            planning["inspectionResult"] = runtime_result.data["inspectionResult"].clone();
        }
        if local_item_record_turn {
            planning["itemRecordResult"] = runtime_result.data["itemRecordResult"].clone();
            planning["itemRecordResult"]["sourceNodeId"] = json!(node_id);
        }
        if local_initial_setup_turn {
            planning["initialPublicSetup"] = runtime_result.data["initialPublicSetup"].clone();
        } else if ai_opening {
            planning["openingPresentation"] = json!({"mode":"AI","originalOpeningNodeId":
                if opening_expansion {latest_node.as_ref().map(|node|node.id)} else {None},
                "source":initial_public_setup.as_ref().map(|setup|setup.projection())});
        }
        if local_travel_turn {
            planning["travelResult"] = runtime_result.data["travelResult"].clone();
        }
        if brief_effect_turn {
            planning["actionEffectResult"] = runtime_result.data["actionEffectResult"].clone();
        }
        if let Some(receipt) = &mechanical_receipt {
            planning["mechanicalReview"] = receipt.clone();
        }
        if let Some(receipt) = &writer_context_receipt {
            planning["writerContext"] = receipt.clone();
        }
        if let Some(receipt) = &npc_source_receipt {
            // Structural status only: no unpublished source text, references or
            // false assertion that an NPC's statements have been verified.
            planning["npcSourceContract"] = receipt.clone();
        }
        if let Some(policy) = &narrative_time_policy {
            planning["timeContract"] = policy.contract();
        }
        if let Some(normalization) = &time_normalization {
            planning["timeNormalization"] = normalization.clone();
        }
        if mechanical_fallback {
            planning["mechanicalFallback"] = runtime_result.data["mechanicalFallback"].clone();
        }
        transaction
            .execute(
                "UPDATE NarrativeNode SET choiceSet=?2,planningData=?3 WHERE id=?1",
                params![
                    node_id,
                    serde_json::to_string(&draft.choice_set).map_err(|_| "序列化新行动失败")?,
                    planning.to_string()
                ],
            )
            .map_err(|error| format!("保存本轮进展失败：{error}"))?;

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
        runtime_version_id,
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
        if !continuing_story && !local_item_record_turn && !opening_requested {
            if let Some(task_id) =
                enqueue_post_turn_memory_task(&connection, input.worldbook_id, branch.id)
            {
                task_ids.push(task_id);
            }
            let _ = auto_promote_important_memories(&connection, input.worldbook_id, branch.id);
        }

        (draft, node_id, task_ids, progress)
    }; // connection 和 transaction 在此作用域结束时释放

    if streaming && deferred_writer_chunks {
        // Only committed, accepted (or explicitly local) prose reaches the UI.
        on_chunk(json!({"prose":draft.prose}).to_string());
    }
    Ok(NarrativeTurnResultDto {
        node_id,
        branch_id: branch.id,
        outcome: if mechanical_fallback {
            NarrativeTurnOutcome::NotExecuted
        } else {
            NarrativeTurnOutcome::Completed
        },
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
        progress: Some(progress),
    })
}

fn generate_narrative_turn_inner(
    state: &AppState,
    input: GenerateNarrativeTurnInput,
) -> Result<NarrativeTurnResultDto, String> {
    tauri::async_runtime::block_on(run_narrative_turn(state, input, false, |_| {}))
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
    genre: String,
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
    recent_context: Vec<Value>,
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

fn load_world_context(
    connection: &Connection,
    worldbook_id: i64,
    worldbook_version_id: Option<i64>,
) -> Result<WorldContext, String> {
    // A branch's saved version is authoritative even when a different world
    // version is now published. Only genuinely unversioned legacy state reads
    // the mutable Worldbook row; an invalid pinned version never falls back.
    let sql = if worldbook_version_id.is_some() {
        r#"SELECT worldbookId, name, NULL, summary, regions, factions, rawDefinition
           FROM WorldbookVersion WHERE worldbookId = ?1 AND id = ?2 LIMIT 1"#
    } else {
        r#"SELECT id, name, genre, summary, regions, factions, rawDefinition
           FROM Worldbook WHERE id = ?1 AND ?2 IS NULL LIMIT 1"#
    };
    let row = connection
        .query_row(
            sql,
            params![worldbook_id, worldbook_version_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取世界观失败：{error}"))?
        .ok_or_else(|| {
            if worldbook_version_id.is_some() {
                "当前分支的固定世界版本不存在或不属于当前世界".to_string()
            } else {
                "请先创建世界观".to_string()
            }
        })?;
    let raw_definition = match row
        .6
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
    {
        Some(value) => value,
        None if worldbook_version_id.is_some() => {
            return Err("当前分支的固定世界原稿不是有效 JSON".to_string());
        }
        None => json!({}),
    };
    // WorldbookVersion has no genre column. Keep the genre from its complete
    // original draft, including the older top-level form, without borrowing a
    // newer global genre when this version did not declare one.
    let genre = if worldbook_version_id.is_some() {
        raw_definition
            .pointer("/meta/genre")
            .and_then(Value::as_str)
            .or_else(|| raw_definition.get("genre").and_then(Value::as_str))
            .unwrap_or_default()
            .to_string()
    } else {
        row.2.unwrap_or_default()
    };
    Ok(WorldContext {
        worldbook_id: row.0,
        name: row.1,
        genre,
        summary: row.3,
        regions: row
            .4
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok()),
        factions: row
            .5
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok()),
        raw_definition,
    })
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
        actor.role.clone().map(Value::String).unwrap_or(Value::Null),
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
        "tags",
        "relationshipHints",
        "secrets",
    ];

    let mut stable_profile = narrator_context::stable_identity_profile(&actor.profile);
    for key in IDENTITY_KEYS {
        if let Some(value) = stable_profile.remove(*key) {
            identity.insert((*key).to_string(), value);
        }
    }

    if !stable_profile.is_empty() {
        identity.insert("additionalIdentity".into(), Value::Object(stable_profile));
    }
    let identity_json = Value::Object(identity.clone()).to_string();

    let combined_text = [
        actor.role.as_deref().unwrap_or_default(),
        actor.biography.as_deref().unwrap_or_default(),
        identity_json.as_str(),
    ]
    .join("\n");
    if !identity.contains_key("desiredForm") {
        if let Some(form) = infer_desired_form(combined_text.as_str()) {
            identity.insert("desiredForm".to_string(), Value::String(form));
        }
    }
    // Role and biography remain present verbatim; do not duplicate the entire
    // profile as a guessed selfConcept merely because either mentions 成为.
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

fn append_narrative_guards(
    mut prepared: PreparedWorldRuntimeSkill,
    context: &NarrativeContext,
    variables: &HashMap<String, Value>,
) -> PreparedWorldRuntimeSkill {
    let sanitized_variables = variables
        .iter()
        .map(|(key, value)| (key.clone(), strip_authored_knowledge(value)))
        .collect::<HashMap<_, _>>();
    let variables = &sanitized_variables;
    let guard =
        "\n\n## 主控角色身份硬约束\n\
        playableActorIdentity 描述主控角色的稳定身份；当前数值以 currentPlayerAttributes 为准。\n\
        必须严格遵守该身份，不得把非人类、变身态、拟态、宠物态、妖物、AI、幽灵等主控角色默认写成人类。\
        desiredForm 或 selfConcept 中的愿望不等于已经完成变身，叙事应保持其身份和本轮获准行动一致。";
    prepared.rendered_system_prompt.push_str(guard);
    narrator_context::append_value_once(&prepared.rendered_system_prompt, &mut prepared.rendered_user_prompt,
        "playableActorIdentity", &context.playable_actor_identity);
    narrator_context::append_value_once(&prepared.rendered_system_prompt, &mut prepared.rendered_user_prompt,
        "currentTaskState", variables.get("currentTaskState").unwrap_or(&Value::Null));
    prepared.rendered_system_prompt.push_str(narrator_context::FACT_AUTHORITY);
    if variables.get("selectedAction").and_then(|v| v.get("kind")).and_then(Value::as_str) == Some("NARRATIVE_CHOICE") {
        prepared.rendered_system_prompt.push_str(
            "\n当前推荐项尚未绑定世界动作，只表示原地叙事意向；不可按其标签执行旅行、取得/使用物品、补充或消耗资源。\
            currentScene、currentTask、currentTime 原样保留，stateProposal 的 entities 和 relations 必须为空数组。",
        );
    }

    append_interaction_prompt(
        &mut prepared.rendered_system_prompt,
        &mut prepared.rendered_user_prompt,
        variables,
    );
    prepared.rendered_system_prompt.push_str(
        "\n## 可玩的剧情推进\n仅在 turnActionContract 获准的范围内描写本轮行动，不反复复述开场和追问玩家身份。\
         TRAVEL 移动轮可用一到三句简短路途与抵达过渡，不适用模板中的最低字数、每轮悬念或新后果要求，不必发明新线索、阻碍。\
         之前观察到某物不等于已经拿取、搬走、修好或处理过它；不得补写未经获准的既往行动，也不得改写此前已确认的时间。\
         sceneGraph 是当前分支已建立的地点和任务；观察地点时只能揭示该地点作者设置的细节，不凭空把另一地点的物品搬来。\
         有 progression 的任务由本地检查 objectives 后推进。不要输出这些任务的 status、progression 或解除地点锁的 stateProposal，\
         不在正文抢先宣告完成、解锁或切换任务；系统提交后会显示真实进展。\
         NPC 秘密不等于玩家已知事实。行动建议必须匹配本轮可用目标和已知地点，不推荐传送或重复前往当前地点。\
         最终只输出约定 JSON，prose 必须非空。",
    );
    prepared.rendered_user_prompt.push_str(&format!(
        "\n当前分支场景资料：{}",
        variables.get("sceneGraph").unwrap_or(&Value::Null)
    ));
    crate::services::narrative_patch_contract::append_patch_contract(
        &mut prepared.rendered_system_prompt,
        &mut prepared.rendered_user_prompt,
    );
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

#[path = "narrative_memory.rs"]
mod narrative_memory;

fn load_narrative_memory_context(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: i64,
    include_legacy: bool,
) -> Result<NarrativeMemoryContext, String> {
    narrative_memory::load_for_prompt(connection, worldbook_id, branch_id, actor_id, include_legacy)
}

fn resolve_style_guide(
    paths: &AppPaths,
    connection: &Connection,
    worldbook_version_id: Option<i64>,
    world_rules: &Value,
    context: &NarrativeContext,
    audit: &mut NarrativeCallAudit,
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
        world_rules.clone(),
    );
    let prepared =
        prepare_world_runtime_skill(connection, worldbook_version_id, "STYLE_GUARD", &variables)?;
    let Some(prepared) = prepared else {
        return Ok(default_text);
    };
    let result =
        tauri::async_runtime::block_on(execute_prepared_world_runtime_skill_audited(paths, prepared, audit))?;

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
    audit: &mut NarrativeCallAudit,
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
        tauri::async_runtime::block_on(execute_prepared_world_runtime_skill_audited(paths, prepared, audit))?;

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
      SELECT CASE
        WHEN NULLIF(TRIM(inputText), '') IS NOT NULL THEN inputText
        ELSE COALESCE(NULLIF(TRIM(selectedChoice), ''), '开场生成')
      END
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
    target_npc_context: Value,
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
    variables.insert("targetNpcContext".to_string(), target_npc_context);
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
                // Both manual and host-projected templates receive real action
                // candidates. A selected legacy intention stays separate below.
                .filter(|action| action.kind != "NARRATIVE_CHOICE"
                    && !crate::services::state_machine::is_item_record_action_id(&action.id))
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
        "recentContext".to_string(),
        Value::Array(memory_context.recent_context.clone()),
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

        // payloadSchema: 声明属性结构，不授予本轮写入权限。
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
        .into_iter()
        .map(|(key, value)| (key, strip_authored_knowledge(&value)))
        .collect()
}

fn task_entity_to_prompt_value(entity: &crate::models::InteractiveEntitySummaryDto) -> Value {
    narrator_context::task_context(entity)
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

fn persist_prepared_npc_turn(
    transaction: &rusqlite::Transaction<'_>,
    turn: &PreparedNpcTurn,
    node_id: i64,
    npc_reply: &str,
    worldbook_version_id: Option<i64>,
) -> Result<(), String> {
    let committed = commit_npc_turn(
        transaction,
        NpcTurnCommit {
            worldbook_id: turn.plan.worldbook_id,
            branch_id: turn.plan.branch_id,
            node_id,
            expected_head_node_id: turn.plan.expected_head_node_id,
            expected_active_branch_id: turn.plan.expected_active_branch_id,
            npc_entity_key: &turn.plan.npc_entity_key,
            player_entity_key: &turn.plan.player_entity_key,
            action_text: &turn.plan.action_text,
            npc_reply,
            expected_actor_payload: &turn.plan.actor_payload,
            expected_relationship_payload: &turn.plan.relationship_payload,
            expected_npc_state: turn.plan.actor_payload.get("npcState"),
            expected_npc_relationship: turn.plan.relationship_payload.get("npcRelationship"),
            transition: &turn.transition,
        },
    )?;
    if !committed {
        return Ok(());
    }
    persist_npc_decision_audit(
        transaction,
        turn.plan.worldbook_id,
        turn.plan.branch_id,
        worldbook_version_id,
        &turn.classification,
    )
}

fn persist_npc_decision_audit(
    transaction: &rusqlite::Transaction<'_>,
    worldbook_id: i64,
    branch_id: i64,
    worldbook_version_id: Option<i64>,
    result: &crate::services::world_runtime::RuntimeExecutionResult,
) -> Result<(), String> {
    transaction
        .execute(
            r#"INSERT INTO LlmCallLog (
            worldbookId, worldbookVersionId, branchId, worldSkillModuleKey,
            skillKey, skillVersion, modelName, providerName, skill, response,
            inputTokens, outputTokens, latencyMs, createdAt
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, CURRENT_TIMESTAMP)"#,
            params![
                worldbook_id,
                worldbook_version_id,
                branch_id,
                result.world_skill_module_key.as_deref(),
                result.skill_key,
                result.skill_version,
                result.model_name,
                result.provider_name.as_deref(),
                format!(
                    "{}\n\n{}",
                    result.rendered_system_prompt, result.rendered_user_prompt
                ),
                result.raw_content,
                result.input_tokens,
                result.output_tokens,
                result.latency_ms
            ],
        )
        .map_err(|error| format!("写入 NPC 判定日志失败：{error}"))?;
    Ok(())
}

fn enqueue_post_turn_memory_task(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
) -> Option<i64> {
    match enqueue_memory_compression_task_internal(connection, worldbook_id, Some(branch_id)) {
        Ok(task) => task,
        Err(error) => {
            // The narrative transaction is already committed. Do not invite a duplicate turn by
            // reporting an auxiliary queue failure as though the player's action failed.
            log::warn!("剧情已保存，记忆压缩任务暂未入队：{error}");
            None
        }
    }
}

fn normalize_mode(mode: &str) -> &str {
    match mode.trim().to_uppercase().as_str() {
        "DIALOGUE" => "DIALOGUE",
        _ => "CHOICE",
    }
}

// Compare definitions as well as transitions: a model response generated under
// a different attribute range/type must never settle into the edited world.
fn load_turn_schema_baseline(
    connection: &Connection,
    version_id: Option<i64>,
) -> Result<Option<Value>, String> {
    let Some(version_id) = version_id else {
        return Ok(None);
    };
    let raw=connection.query_row("SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1 LIMIT 1",[version_id],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?)))
        .optional().map_err(|error|format!("读取世界定义基线失败：{error}"))?;
    raw.map(|(entities,relations,rules)|Ok(json!({
        "entityTypes":serde_json::from_str::<Value>(&entities).map_err(|_|"世界属性定义格式无效，本轮未保存")?,
        "relationTypes":serde_json::from_str::<Value>(&relations).map_err(|_|"世界关系定义格式无效，本轮未保存")?,
        "transitionRules":serde_json::from_str::<Value>(&rules).map_err(|_|"行动规则格式无效，本轮未保存")?
    }))).transpose()
}

fn validate_turn_transition_rules(
    connection: &Connection,
    version_id: Option<i64>,
    expected: &TransitionRules,
) -> Result<(), String> {
    // Missing schemas retain the existing default. Read/parse failures must not
    // masquerade as that default when checking any narrative turn's baseline.
    let raw = match version_id {
        Some(version_id) => connection
            .query_row(
                "SELECT transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1 LIMIT 1",
                [version_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| "读取行动规则失败，本轮未保存")?,
        None => None,
    };
    let current = match raw {
        Some(raw) => serde_json::from_str::<TransitionRules>(&raw)
            .map_err(|_| "行动规则格式无效，本轮未保存")?,
        None => default_transition_rules(),
    };
    let current = serde_json::to_value(current).map_err(|_| "序列化当前行动规则失败")?;
    let expected = serde_json::to_value(expected).map_err(|_| "序列化原行动规则失败")?;
    if current != expected {
        return Err("剧情生成期间行动规则已变化，本轮结果未保存".into());
    }
    Ok(())
}

#[cfg(test)]
mod continuation_rule_tests {
    use super::*;

    #[test]
    fn ordinary_inspection_overrides_legacy_writer_dialogue_without_mutating_the_module() {
        let original = PreparedWorldRuntimeSkill {
            world_skill_pack_id: 13,
            world_skill_module_key: "NARRATIVE_WRITER".into(),
            world_skill_module_version_id: 30,
            skill_key: "meta.module.narrative_writer".into(),
            skill_version: 1,
            rendered_system_prompt: "丰富现场对话，让玩家向旁人追问并用人物回答推进剧情。".into(),
            rendered_user_prompt: "检查设备后写出玩家的问句和旁人的答复。".into(),
            params: None,
            selected_model: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        };
        let context = NarrativeContext {
            worldbook_name: String::new(),
            genre: String::new(),
            world_name: String::new(),
            world_summary: String::new(),
            world_tone: None,
            world_background: None,
            current_scene: "灌溉走廊".into(),
            current_task: "检查管段".into(),
            current_time: String::new(),
            playable_actor_name: "学徒".into(),
            playable_actor_role: None,
            playable_actor_biography: None,
            playable_actor_identity: json!({}),
            actor_tags: vec![],
            regions: vec![],
            factions: vec![],
        };
        let variables = HashMap::from([
            ("actionText".into(), json!("检查灌溉走廊")),
            (
                "selectedAction".into(),
                json!({"id":"inspect-corridor","intent":"inspect","kind":"LOCATION","targetLocationKey":"corridor","targetActorKey":null}),
            ),
            (
                "turnActionContract".into(),
                json!({"kind":"INSPECT","authority":"ONE_LOCALLY_VALIDATED_ACTION"}),
            ),
            (
                "publicScenePresence".into(),
                json!({"currentLocations":[{"entityKey":"corridor","presentActors":[{"entityKey":"actor-40","name":"安朵"}]}]}),
            ),
        ]);
        let guarded = append_narrative_guards(original.clone(), &context, &variables);
        assert_eq!(
            original.rendered_system_prompt,
            "丰富现场对话，让玩家向旁人追问并用人物回答推进剧情。"
        );
        assert_eq!(
            original.rendered_user_prompt,
            "检查设备后写出玩家的问句和旁人的答复。"
        );
        assert_eq!(
            guarded.world_skill_module_version_id,
            original.world_skill_module_version_id
        );
        let system = &guarded.rendered_system_prompt;
        assert!(
            system.find("普通叙述的行动与发言权限").unwrap() > system.find("丰富现场对话").unwrap()
        );
        for boundary in [
            "不得替玩家新增问句、对白、承诺、决定",
            "不得让旁人新说出知识、时间、线索、建议或对问题的回答",
            "不得代其宣称不知道、没看见、没看表或记不清",
            "由独立 NPC 对白管线依据本人知识生成",
        ] {
            assert!(system.contains(boundary), "{boundary}");
        }
        assert!(guarded.rendered_user_prompt.contains("检查灌溉走廊"));
        assert!(guarded.rendered_user_prompt.contains("actor-40"));
        assert!(!guarded.rendered_user_prompt.contains("knownFacts"));
        assert_eq!(variables["actionText"], "检查灌溉走廊");
    }

    #[test]
    fn published_legacy_writer_flags_contract_is_overridden_at_runtime_only() {
        use crate::services::narrative_patch_contract::NARRATIVE_PATCH_CONTRACT;
        let original = PreparedWorldRuntimeSkill {
            world_skill_pack_id: 13,
            world_skill_module_key: "NARRATIVE_WRITER".into(),
            world_skill_module_version_id: 30,
            skill_key: "meta.module.narrative_writer".into(),
            skill_version: 1,
            rendered_system_prompt: "stateProposal：{entities[],relations[],flags{}}".into(),
            rendered_user_prompt: "只输出 stateProposal:{entities,relations,flags}".into(),
            params: None,
            selected_model: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        };
        let context = NarrativeContext {
            worldbook_name: String::new(),
            genre: String::new(),
            world_name: String::new(),
            world_summary: String::new(),
            world_tone: None,
            world_background: None,
            current_scene: "灌溉走廊".into(),
            current_task: "检查管段".into(),
            current_time: String::new(),
            playable_actor_name: "学徒".into(),
            playable_actor_role: None,
            playable_actor_biography: None,
            playable_actor_identity: json!({}),
            actor_tags: vec![],
            regions: vec![],
            factions: vec![],
        };
        let graph = vec![crate::models::InteractiveEntitySummaryDto {
            id: 1,
            worldbook_id: 1,
            branch_id: 2,
            entity_type: "WORLD".into(),
            entity_key: "world".into(),
            name: "茶馆".into(),
            summary: None,
            status: "ACTIVE".into(),
            last_state_kind: None,
            last_state_label: None,
            updated_at: None,
            payload: json!({"authoredKnowledge":{"version":1,"entries":[
                {"id":"public","title":"借伞规矩","content":"借伞须登记，不可直接拿走。","keywords":[],"enabled":true,"activation":"ALWAYS","audience":"PUBLIC","npcEntityKeys":[],"priority":50}
            ]}}),
        }];
        let selected = select_world_knowledge(1, 2, &graph, None, "").unwrap();
        let variables = HashMap::from([
            ("worldKnowledge".into(), selected),
            (
                "sceneGraph".into(),
                json!({"entities":[{"entityType":"WORLD","payload":{"authoredKnowledge":{"entries":[{"content":"PRIVATE_WORLD_ONLY"}]},"description":"当前世界"}}],"currentTask":{"payload":{"authoredKnowledge":{"content":"PRIVATE_NESTED_COPY"}}}}),
            ),
        ]);
        let guarded = append_narrative_guards(original.clone(), &context, &variables);
        assert_eq!(
            original.rendered_system_prompt,
            "stateProposal：{entities[],relations[],flags{}}"
        );
        assert_eq!(
            guarded.world_skill_module_version_id,
            original.world_skill_module_version_id
        );
        assert!(guarded
            .rendered_user_prompt
            .contains("借伞须登记，不可直接拿走。"));
        assert!(guarded
            .rendered_system_prompt
            .contains(crate::services::world_knowledge::WORLD_KNOWLEDGE_PROMPT_GUARD));
        for prompt in [guarded.rendered_system_prompt, guarded.rendered_user_prompt] {
            assert!(prompt.ends_with(NARRATIVE_PATCH_CONTRACT));
            assert!(prompt.contains("禁止输出 flags、transitions、resourceDelta"));
            assert!(prompt.contains("fromEntityType、fromEntityKey、toEntityType、toEntityKey"));
            assert!(!prompt.contains("PRIVATE_WORLD_ONLY"));
            assert!(!prompt.contains("PRIVATE_NESTED_COPY"));
            // The host contract names this protected field, but its raw document must be absent.
            assert!(!prompt.contains("\"authoredKnowledge\":"));
        }
    }

    #[test]
    fn brief_settlement_preserves_time_and_all_turns_preserve_local_task_authority() {
        let context = NarrativeContext {
            worldbook_name: String::new(),
            genre: String::new(),
            world_name: String::new(),
            world_summary: String::new(),
            world_tone: None,
            world_background: None,
            current_scene: "柜台".into(),
            current_task: "问清分工".into(),
            current_time: "第一幕".into(),
            playable_actor_name: "许禾".into(),
            playable_actor_role: None,
            playable_actor_biography: None,
            playable_actor_identity: json!({}),
            actor_tags: vec![],
            regions: vec![],
            factions: vec![],
        };
        let action = RuntimeResolvedAction {
            id: "tidy".into(),
            label: "整理柜台".into(),
            intent: "arrange".into(),
            difficulty: "低".into(),
            kind: "SELF".into(),
            target_location_key: None,
            target_location_name: None,
            target_actor_key: None,
            target_actor_name: None,
            target_item_key: None,
            target_item_name: None,
            target_task_key: None,
            target_task_name: None,
            is_dialogue_action: false,
            availability: crate::services::state_machine::RuntimeActionAvailability {
                available: true,
                reasons: vec![],
            },
        };
        let draft = parse_narrative_draft(
            json!({"prose":"整理好柜台。","summary":"整理柜台。",
            "currentScene":"阅读角","currentTask":"新事件","currentTime":"五分钟后"}),
            &context,
        );
        for original in ["", "下午四点出头", "世界原本记录的一段很长的时间规则标签"]
        {
            let guarded = enforce_draft_action_guardrails(
                draft.clone(),
                &context,
                Some(&action),
                Some(original),
            );
            assert_eq!(guarded.current_time, original);
            assert_eq!(guarded.current_task, "问清分工");
            assert_eq!(guarded.current_scene, "柜台");
            assert!(!guarded.state_delta.task_changed);
        }
        let normal = enforce_draft_action_guardrails(draft, &context, Some(&action), None);
        assert_eq!(normal.current_time, "五分钟后");
        assert_eq!(normal.current_task, "问清分工");
        assert!(!normal.state_delta.task_changed);
    }

    #[test]
    fn attribute_definition_baseline_detects_edits_and_invalid_json() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE WorldStateSchema(worldbookVersionId INTEGER,entityTypes TEXT,relationTypes TEXT,transitionRules TEXT); INSERT INTO WorldStateSchema VALUES(1,'[{\"key\":\"ACTOR\",\"payloadSchema\":{\"attributes\":[{\"key\":\"qi\",\"max\":10}]}}]','[]','{}');").unwrap();
        let initial = load_turn_schema_baseline(&db, Some(1)).unwrap();
        assert_eq!(load_turn_schema_baseline(&db, Some(2)).unwrap(), None);
        db.execute(
            "UPDATE WorldStateSchema SET entityTypes=replace(entityTypes,'10','20')",
            [],
        )
        .unwrap();
        assert_ne!(load_turn_schema_baseline(&db, Some(1)).unwrap(), initial);
        db.execute("UPDATE WorldStateSchema SET entityTypes='invalid'", [])
            .unwrap();
        assert!(load_turn_schema_baseline(&db, Some(1)).is_err());
    }

    #[test]
    fn continuation_rechecks_changed_rules_without_hiding_read_or_parse_failures() {
        let connection = Connection::open_in_memory().unwrap();
        let original = default_transition_rules();
        validate_turn_transition_rules(&connection, None, &original).unwrap();
        assert!(validate_turn_transition_rules(&connection, Some(1), &original).is_err());
        connection
            .execute_batch(
                "CREATE TABLE WorldStateSchema(worldbookVersionId INTEGER, transitionRules TEXT);",
            )
            .unwrap();
        validate_turn_transition_rules(&connection, Some(1), &original).unwrap();
        connection
            .execute(
                "INSERT INTO WorldStateSchema VALUES(1,?1)",
                [serde_json::to_string(&original).unwrap()],
            )
            .unwrap();
        validate_turn_transition_rules(&connection, Some(1), &original).unwrap();
        connection
            .execute(
                "UPDATE WorldStateSchema SET transitionRules=?1",
                ["{\"actionTemplates\":[]}"],
            )
            .unwrap();
        assert!(validate_turn_transition_rules(&connection, Some(1), &original).is_err());
        connection
            .execute(
                "UPDATE WorldStateSchema SET transitionRules=?1",
                ["invalid json"],
            )
            .unwrap();
        assert!(
            validate_turn_transition_rules(&connection, Some(1), &TransitionRules::default())
                .is_err()
        );
    }
}

fn enforce_draft_action_guardrails(
    mut draft: NarrativeDraft,
    context: &NarrativeContext,
    selected_action: Option<&RuntimeResolvedAction>,
    brief_effect_time: Option<&str>,
) -> NarrativeDraft {
    // Fail closed even if a future action kind claims movement without a bound
    // destination, including an opening with no selected action. Scene/task
    // synchronization must never create a model's location or task as a side
    // effect of copying top-level narrative fields. Admitted local story and
    // continuation plans may replace current_task after this boundary.
    let destination = selected_action
        .filter(|action| action.availability.available
            && action.allows_location_change() && action.target_location_key.is_some())
        .and_then(|action| action.target_location_name.as_deref())
        .filter(|name| !name.trim().is_empty());
    draft.current_scene = destination.unwrap_or(&context.current_scene).to_string();
    draft.state_delta.scene_changed = draft.current_scene != context.current_scene;
    draft.current_task = context.current_task.clone();
    draft.state_delta.task_changed = false;
    if selected_action.is_none_or(|action| action.kind == "NARRATIVE_CHOICE") {
        // These top-level fields bypass stateProposal during graph sync, too.
        draft.current_time = context.current_time.clone();
    }
    if let Some(original_time) = brief_effect_time {
        draft.current_time = original_time.to_string();
        draft.current_task = context.current_task.clone();
        draft.state_delta.task_changed = false;
    }

    draft
}

/// Only local execution facts can make a free-input turn graph-neutral. The
/// accepted prose remains a narrative record, not a replacement observation or
/// source for existing actor/location/task records.
struct FreeInputGraphGuard<'a> {
    context: &'a NarrativeContext,
    selected_action: Option<&'a RuntimeResolvedAction>,
    effects: &'a crate::services::action_effects::ActionEffectPlan,
    story: &'a crate::services::story_progression::StoryProgressionOutcome,
    existing_turn: bool,
    npc_interaction: bool,
    continuation: bool,
}

impl FreeInputGraphGuard<'_> {
    fn preserves_graph(&self, draft: &NarrativeDraft) -> bool {
        let empty_patch = |patch: &Value| {
            patch.as_object().is_some_and(|object| {
                object.iter().all(|(key, value)| {
                    matches!(key.as_str(), "entities" | "relations" | "transitions")
                        && value.as_array().is_some_and(Vec::is_empty)
                })
            })
        };
        self.existing_turn
            && !self.npc_interaction
            && !self.continuation
            && self
                .selected_action
                .is_some_and(RuntimeResolvedAction::is_free_input_entry)
            && draft.current_scene == self.context.current_scene
            && draft.current_task == self.context.current_task
            && self.effects.changes.is_empty()
            && empty_patch(&self.effects.state_proposal)
            && self.story.changes.is_empty()
            && self.story.next_task_name.is_none()
            && self.story.narrative_addendum.is_none()
            && empty_patch(&self.story.state_proposal)
    }
}

fn sync_turn_graph(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    node_id: i64,
    actor_id: i64,
    actor_name: &str,
    draft: &NarrativeDraft,
    action_text: &str,
    local_item_record_turn: bool,
    mechanical_fallback: bool,
    free_input_guard: Option<&FreeInputGraphGuard<'_>>,
) -> Result<(), String> {
    // These are host-derived execution flags, never model output fields.
    // A saved NOT_EXECUTED record, like an inventory lookup, is not a new
    // observation or action source for the existing scene/task graph. Keep
    // its summaries, relation provenance and entity snapshots untouched.
    if local_item_record_turn
        || mechanical_fallback
        || free_input_guard.is_some_and(|guard| guard.preserves_graph(draft))
    {
        return Ok(());
    }
    sync_narrative_state_entities(
        connection,
        worldbook_id,
        branch_id,
        node_id,
        actor_id,
        actor_name,
        &draft.current_scene,
        &draft.current_task,
        action_text,
        &draft.summary,
    )
}

#[cfg(test)]
#[path = "narrative_action_authority_tests.rs"]
mod narrative_action_authority_tests;

#[cfg(test)]
#[path = "pinned_world_context_tests.rs"]
mod pinned_world_context_tests;

#[cfg(test)]
#[path = "runtime_stage_tests.rs"]
mod runtime_stage_tests;

pub(super) fn value_to_string_array(value: &Value) -> Vec<String> {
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
            // The projection includes source metadata and a complete quoted
            // body. Slicing here can drop a qualification or cut its envelope.
            user_parts.push(format!("上轮叙事资料：{prev}"));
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
                    .map(|value| value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string()))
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
                    .map(|value| value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string()))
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
    branch_id: Option<i64>,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    // Keep the display and current-resource projections on one read snapshot.
    let transaction = connection
        .unchecked_transaction()
        .map_err(|error| format!("读取人物状态快照失败：{error}"))?;
    let status = read_playable_actor_status(&transaction, worldbook_id, branch_id)?;
    transaction
        .commit()
        .map_err(|error| format!("结束人物状态读取失败：{error}"))?;
    Ok(status)
}

fn read_playable_actor_status(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<Value, String> {
    let actor = connection
        .query_row(
            r#"
      SELECT a.name, a.role, a.biography, a.resources, a.profile,
             wb.rawDefinition, a.id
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
                    row.get::<_, i64>(6)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取主控角色失败：{error}"))?
        .ok_or_else(|| "世界缺少主控角色".to_string())?;

    let (name, role, biography, resources_text, profile_text, raw_def_text, actor_id) = actor;
    let player_entity_key = format!("actor-{actor_id}");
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
    let branch_id: Option<i64> = if let Some(requested) = branch_id {
        Some(load_branch_context(&connection, worldbook_id, Some(requested))?.id)
    } else {
        connection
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
        .map_err(|error| format!("读取分支失败：{error}"))?
    };

    let latest_resource_state = load_branch_resource_state(&connection, worldbook_id, branch_id)?;

    // 从 SimulationEntity 读取玩家实体 payload（动态属性）
    let entity_payload: Value = if let Some(bid) = branch_id {
        connection
            .query_row(
                r#"SELECT payload FROM SimulationEntity
                  WHERE worldbookId = ?1 AND branchId = ?2 AND entityType = 'ACTOR'
                  AND entityKey = ?3
                  LIMIT 1"#,
                params![worldbook_id, bid, player_entity_key],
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
                        AND se.entityKey = ?3
                      LIMIT 1
                    )
                    AND e.status != 'CONSUMED'"#,
            )
            .map_err(|error| format!("准备物品查询失败：{error}"))?;
        let rows = stmt
            .query_map(params![worldbook_id, bid, player_entity_key], |row| {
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

    let projections = branch_id
        .map(|branch_id| {
            actor_status::build_status_projections(
                connection,
                worldbook_id,
                branch_id,
                &player_entity_key,
            )
        })
        .transpose()?;
    let (display, current_player_resources) = match projections {
        Some((display, resources)) => (Some(display), Some(resources)),
        None => (None, None),
    };
    Ok(json!({
        "display": display,
        "name": name,
        "role": role.unwrap_or_default(),
        "biography": biography.unwrap_or_default(),
        "profile": profile,
        "resources": if resources != json!([]) { resources } else { initial_resources },
        "stats": actor_stats,
        "currentPlayerResources": current_player_resources,
        // Compatibility only: this column historically stores world resources
        // or author item lists. Never label it as the player's current values.
        "resourceState": latest_resource_state,
        "legacyResourceState": latest_resource_state,
        "resourceStateSource": "LEGACY_WORLD_RESOURCES",
        "resourceStateUsage": "历史世界资源资料，不代表当前人物属性或可用背包",
        "entityPayload": display_entity_payload,
        "ownedItems": owned_items,
    }))
}

fn load_branch_resource_state(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: Option<i64>,
) -> Result<Value, String> {
    connection.query_row(
        "SELECT resourceState FROM SimulationState WHERE worldbookId=?1 AND branchId IS ?2 ORDER BY createdAt DESC,id DESC LIMIT 1",
        params![worldbook_id, branch_id],
        |row| row.get::<_, Option<String>>(0),
    ).optional()
        .map_err(|error| format!("读取当前分支资源失败：{error}"))
        .map(|text| text.flatten().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| json!({})))
}

#[cfg(test)]
mod branch_resource_tests {
    use super::*;

    fn resource_api_database() -> Connection {
        // Use the production schema and migrations, rather than a reduced API
        // fixture which could hide version or branch lookup mistakes.
        let db = crate::db::open_ephemeral_database().unwrap();
        db.execute_batch(r#"
            INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId,publishedVersionId)
            VALUES(1,'修复室','TEMPLATE_JSON','{}',11,10),(2,'另一世界','TEMPLATE_JSON','{}',21,30);
            INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition)
            VALUES(10,1,1,'原版','TEMPLATE_JSON','{}'),(20,1,2,'分支版本','TEMPLATE_JSON','{}'),
                  (30,2,1,'别的世界','TEMPLATE_JSON','{}');
            INSERT INTO Actor(id,worldbookId,name,isPlayable,resources,profile)
            VALUES(7,1,'旅人',1,'[{"name":"初始清单"}]','{"stats":{"battery":99}}');
            INSERT INTO NarrativeBranch(id,worldbookId,key,name)
            VALUES(11,1,'main','主线'),(12,1,'restored','恢复线'),(13,1,'legacy','旧线'),(21,2,'main','他界');
            INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,resourceState)
            VALUES(1,10,11,'{"battery":20}'),(1,20,12,'[{"name":"世界矿石","quantity":99}]'),
                  (1,NULL,13,'{"battery":88}');
            INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,payload)
            VALUES(1,11,'ACTOR','actor-7','旅人','{"isPlayable":true,"inventoryInitialized":true,"attributes":{"battery":18,"ready":false,"note":"未测量"},"profile":{"stats":{"battery":99}}}'),
                  (1,12,'ACTOR','actor-7','旅人','{"isPlayable":true,"inventoryInitialized":true,"attributes":{"battery":77,"oxygen":7}}'),
                  (1,13,'ACTOR','actor-7','旅人','{"isPlayable":true,"inventoryInitialized":true,"attributes":{"battery":88}}'),
                  (2,21,'ACTOR','actor-7','他人','{"isPlayable":true,"attributes":{"battery":100}}');
        "#).unwrap();
        for (version, attributes) in [
            (
                10,
                json!([
                    {"key":"battery","name":"电量","type":"number","default":100},
                    {"key":"ready","name":"准备就绪","type":"boolean"},
                    {"key":"note","name":"标记","type":"text"}
                ]),
            ),
            (
                20,
                json!([{"key":"oxygen","name":"氧量","type":"number","default":100}]),
            ),
        ] {
            let types = crate::commands::state_machine::schema::default_entity_types_with_payload(
                &json!({"payloadSchema":{"ACTOR":{"attributes":attributes}}}),
            )
            .unwrap();
            db.execute(
                "INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes) VALUES(?1,?2)",
                params![version, serde_json::to_string(&types).unwrap()],
            )
            .unwrap();
        }
        db
    }

    #[test]
    fn actor_status_api_labels_old_resources_separately_from_current_player_values() {
        let db = resource_api_database();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        let response = read_playable_actor_status(&db, 1, None).unwrap();
        assert_eq!(
            response["currentPlayerResources"],
            json!({
                "version":1,"worldbookId":1,"branchId":11,"playerEntityKey":"actor-7",
                "source":"CURRENT","attributes":{"battery":18,"ready":false,"note":"未测量"}
            })
        );
        assert_eq!(response["resourceState"], json!({"battery":20}));
        assert_eq!(response["legacyResourceState"], response["resourceState"]);
        assert_eq!(response["resourceStateSource"], "LEGACY_WORLD_RESOURCES");
        assert!(response["resourceStateUsage"]
            .as_str()
            .unwrap()
            .contains("不代表当前人物属性"));
        let display_battery = response["display"]["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|attribute| attribute["key"] == "battery")
            .unwrap();
        assert_eq!(display_battery["value"], 18);
        let stored: String = db
            .query_row(
                "SELECT resourceState FROM SimulationState WHERE branchId=11",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&stored).unwrap(),
            json!({"battery":20})
        );
    }

    #[test]
    fn actor_status_api_uses_requested_branch_schema_not_published_or_active_version() {
        let db = resource_api_database();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        let response = read_playable_actor_status(&db, 1, Some(12)).unwrap();
        assert_eq!(response["currentPlayerResources"]["branchId"], 12);
        assert_eq!(
            response["currentPlayerResources"]["attributes"],
            json!({"oxygen":7})
        );
        assert_eq!(response["display"]["worldbookVersionId"], 20);
        assert_eq!(
            response["legacyResourceState"],
            json!([{"name":"世界矿石","quantity":99}])
        );
        assert!(read_playable_actor_status(&db, 1, Some(21)).is_err());
        let old = read_playable_actor_status(&db, 1, Some(13)).unwrap();
        assert_eq!(old["currentPlayerResources"]["source"], "UNAVAILABLE");
        assert_eq!(old["currentPlayerResources"]["attributes"], json!({}));
        assert_eq!(old["legacyResourceState"], json!({"battery":88}));
    }

    #[test]
    fn actor_status_api_does_not_resurrect_removed_attributes_from_old_resource_fields() {
        let db = resource_api_database();
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.attributes',json('{}')) WHERE worldbookId=1 AND branchId=11",[]).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        let response = read_playable_actor_status(&db, 1, Some(11)).unwrap();
        assert_eq!(response["currentPlayerResources"]["source"], "CURRENT");
        assert_eq!(response["currentPlayerResources"]["attributes"], json!({}));
        assert_eq!(response["resourceState"], json!({"battery":20}));
        assert!(response["display"]["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|attribute| attribute["value"].is_null()));
    }

    #[test]
    fn actor_status_api_requires_the_selected_actor_key_and_preserves_legacy_marker_compatibility()
    {
        let db = resource_api_database();
        db.execute(
            "UPDATE SimulationEntity SET entityKey='actor-8' WHERE worldbookId=1 AND branchId=11",
            [],
        )
        .unwrap();
        // A different entity cannot become the selected Actor 7 merely by
        // claiming to be playable, even if it is the only marked entity.
        assert!(read_playable_actor_status(&db, 1, Some(11)).is_err());
        db.execute("UPDATE SimulationEntity SET entityKey='actor-7',payload=json_remove(payload,'$.isPlayable') WHERE worldbookId=1 AND branchId=11",[]).unwrap();
        let legacy = read_playable_actor_status(&db, 1, Some(11)).unwrap();
        assert_eq!(
            legacy["currentPlayerResources"]["playerEntityKey"],
            "actor-7"
        );
        assert_eq!(
            legacy["currentPlayerResources"]["attributes"]["battery"],
            18
        );
        db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.isPlayable',json('false')) WHERE worldbookId=1 AND branchId=11",[]).unwrap();
        assert!(read_playable_actor_status(&db, 1, Some(11)).is_err());
    }

    #[test]
    fn actor_status_api_uses_one_actor_identity_for_display_resources_payload_and_inventory() {
        let db = resource_api_database();
        db.execute_batch(r#"
            INSERT INTO Actor(id,worldbookId,name,isPlayable,profile,updatedAt)
            VALUES(8,1,'当前人物',1,'{"stats":{"battery":70}}','2099-01-01');
            INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,payload)
            VALUES(1,11,'ACTOR','actor-8','当前人物','{"inventoryInitialized":true,"attributes":{"battery":6}}'),
                  (1,11,'ITEM','old-tool','旧人物工具','{"quantity":1}'),
                  (1,11,'ITEM','current-tool','当前人物工具','{"quantity":2}');
            INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status)
            SELECT 1,11,actor.id,item.id,'ACTOR_OWNS_ITEM','ACTIVE'
            FROM SimulationEntity actor JOIN SimulationEntity item
            WHERE actor.worldbookId=1 AND actor.branchId=11 AND item.worldbookId=1 AND item.branchId=11
              AND ((actor.entityKey='actor-7' AND item.entityKey='old-tool')
                OR (actor.entityKey='actor-8' AND item.entityKey='current-tool'));
        "#).unwrap();
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        let response = read_playable_actor_status(&db, 1, Some(11)).unwrap();
        assert_eq!(response["name"], "当前人物");
        assert_eq!(response["display"]["name"], "当前人物");
        assert_eq!(
            response["currentPlayerResources"]["playerEntityKey"],
            "actor-8"
        );
        assert_eq!(
            response["currentPlayerResources"]["attributes"]["battery"],
            6
        );
        assert_eq!(response["entityPayload"]["attributes"]["battery"], 6);
        assert_eq!(response["ownedItems"].as_array().unwrap().len(), 1);
        assert_eq!(response["ownedItems"][0]["key"], "current-tool");
        assert_eq!(response["display"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(response["display"]["items"][0]["key"], "current-tool");
    }

    #[test]
    fn resource_panel_never_reads_a_later_state_from_a_different_branch() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(r#"
            CREATE TABLE SimulationState(id INTEGER PRIMARY KEY,worldbookId INTEGER,branchId INTEGER,createdAt TEXT,resourceState TEXT);
            INSERT INTO SimulationState VALUES
              (1,1,2,'2025-01-01','{"coins":5}'),
              (2,1,3,'2025-02-01','{"coins":99}'),
              (3,2,2,'2025-03-01','{"coins":888}'),
              (4,1,NULL,'2025-04-01','{"legacy":true}');
        "#).unwrap();
        assert_eq!(
            load_branch_resource_state(&connection, 1, Some(2)).unwrap(),
            json!({"coins":5})
        );
        assert_eq!(
            load_branch_resource_state(&connection, 1, Some(3)).unwrap(),
            json!({"coins":99})
        );
        assert_eq!(
            load_branch_resource_state(&connection, 1, Some(4)).unwrap(),
            json!({})
        );
        assert_eq!(
            load_branch_resource_state(&connection, 1, None).unwrap(),
            json!({"legacy":true})
        );
    }
}
