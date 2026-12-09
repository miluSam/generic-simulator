use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

#[path = "world_gameplay_design.rs"]
mod world_gameplay_design;
#[path = "authoring_span_repair.rs"]
pub(crate) mod authoring_span_repair;
#[cfg(test)]
use world_gameplay_design::execute_worldbuilding_dialogue_audited;
#[path = "authoring_pipeline.rs"]
pub(crate) mod authoring_pipeline;
#[path = "model_worldbuilding.rs"]
pub(crate) mod model_worldbuilding;
#[path = "model_continuation.rs"]
pub(crate) mod model_continuation;
use world_gameplay_design::{execute_world_design_audited, WorldbuildingPhaseCallback};

use crate::{
    app_state::AppState,
    commands::state_machine::graph::{load_entities, load_relations, sync_world_state_entities},
    commands::state_machine::schema::{
        default_entity_types_with_payload, default_transition_rules,
    },
    llm::{
        call_openai_compatible_model_observed, extract_json_payload, render_template,
        stream_openai_compatible_model, worldbuilding_json_params, ModelCallFailure,
        ModelCallResult, ResolvedModelConfig,
    },
    models::{
        CreateWorldbookInput, GenerateWorldbuildingDialogueTurnInput, PayloadAttributeType,
        PreconditionType, StreamProgressDto, StreamWorldbookGenerationInput,
        StreamWorldbuildingDialogueTurnInput, TransitionRules, WorldbookVersionSummaryDto,
        WorldbuildingDialogueMessageDto, WorldbuildingDialogueTurnDto,
    },
    services::{
        authoring_review::{self, AuthoringReviewRequest},
        state_machine::RuntimeActionResolverContext,
        world_blueprint,
        world_properties::{parse_property_schema, resolve_property_definition},
        world_runtime::load_default_chat_model,
        world_seed::{prepare_world_seed, validate_seed_runtime_actions, WorldSeed},
    },
};

struct PreparedActor {
    name: String,
    role: String,
    biography: String,
    profile: Value,
    resources: Value,
}

struct PreparedInitialState {
    current_scene: String,
    current_task: String,
    current_time: String,
    global_state: Value,
    resource_state: Value,
}

struct PreparedWorldbookPayload {
    world_name: String,
    source_type: String,
    summary: String,
    rules: Value,
    regions: Value,
    factions: Value,
    economy: Value,
    raw_definition: Value,
    playable_actor: PreparedActor,
    supporting_actors: Vec<PreparedActor>,
    initial_state: PreparedInitialState,
    world_seed: WorldSeed,
}

#[tauri::command]
pub fn list_worldbook_versions(
    state: State<'_, AppState>,
) -> Result<Vec<WorldbookVersionSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        wbv.id,
        wb.id,
        wb.name,
        wbv.version,
        wbv.name,
        wbv.sourceType,
        wbv.summary,
        (
          SELECT a.name
          FROM Actor a
          WHERE a.worldbookId = wb.id AND a.isPlayable = 1
          ORDER BY a.updatedAt DESC, a.id DESC
          LIMIT 1
        ) AS playableActorName,
        (
          SELECT COUNT(*)
          FROM WorldSkillModule wsm
          JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
          WHERE wsp.worldbookVersionId = wbv.id
        ) AS moduleCount,
        wbv.updatedAt
      FROM WorldbookVersion wbv
      JOIN Worldbook wb ON wb.id = wbv.worldbookId
      ORDER BY wbv.updatedAt DESC, wbv.id DESC
      "#,
        )
        .map_err(|error| format!("准备世界版本查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(WorldbookVersionSummaryDto {
                id: row.get(0)?,
                worldbook_id: row.get(1)?,
                worldbook_name: row.get(2)?,
                version_number: row.get(3)?,
                version_name: row.get(4)?,
                source_type: row.get(5)?,
                summary: row.get(6)?,
                playable_actor_name: row.get(7)?,
                module_count: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })
        .map_err(|error| format!("执行世界版本查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取世界版本列表失败：{error}"))
}

#[tauri::command]
pub fn create_worldbook(
    state: State<'_, AppState>,
    input: CreateWorldbookInput,
) -> Result<WorldbookVersionSummaryDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let model_draft = input.mode.trim().eq_ignore_ascii_case("AI_REVIEWED_JSON")
        .then(|| input.template_json.as_deref().and_then(|text| serde_json::from_str::<Value>(text).ok()))
        .flatten()
        .filter(crate::services::world_model::draft::is_model_draft);
    if model_draft.is_some() {
        let version_id = model_worldbuilding::create_model_world(&mut connection, input.template_json.as_deref().unwrap_or_default(), input.authoring_review_id)?;
        return get_worldbook_version_summary(&connection, version_id);
    }
    let genre = input.genre.clone().unwrap_or_default();
    let payload = prepare_worldbook_payload_for_creation(&connection, input, &genre)?;
    let worldbook_version_id = create_worldbook_in_connection(&mut connection, payload, &genre)?;
    get_worldbook_version_summary(&connection, worldbook_version_id)
}

fn new_world_review_request(draft: &Value) -> Result<AuthoringReviewRequest, String> {
    AuthoringReviewRequest::new(draft.clone(), json!({"kind":"NEW_WORLD"}))
}

/// 玩家只看到核验的概括说明；作者若也只拿到概括就得猜是哪句，草原世界因此连续多轮修订
/// （真实 618 的理由很具体：把北坡材料里的「石头堆附近」写成巴图原话、问题含「往哪儿赶」却标
/// ANSWERED）。修订轮按当前草案逐字找回上一次核验的具体问题，只放进作者提示，不经过前端。
fn previous_review_findings(connection: &Connection, current_draft: Option<&Value>) -> Vec<Value> {
    // 完整核验与只审改动处的复核都能找回
    current_draft
        .and_then(|draft| authoring_review::latest_rejected_chain(connection, draft))
        .map(|chain| chain.latest_findings)
        .unwrap_or_default()
}

/// AI creation accepts only the exact draft covered by a persisted approval.
/// Manual imports remain explicit and do not inherit an AI review claim.
fn prepare_worldbook_payload_for_creation(
    connection: &Connection,
    mut input: CreateWorldbookInput,
    genre: &str,
) -> Result<PreparedWorldbookPayload, String> {
    if input.mode.trim().eq_ignore_ascii_case("AI_REVIEWED_JSON") {
        let call_id = input
            .authoring_review_id
            .filter(|id| *id > 0)
            .ok_or("AI 共创草案缺少已通过的作者核验，请继续整理草案")?;
        let draft: Value = serde_json::from_str(
            input
                .template_json
                .as_deref()
                .ok_or("AI 共创草案不能为空")?,
        )
        .map_err(|_| "AI 共创草案不是有效 JSON")?;
        authoring_review::verify_new_world_receipt(connection, call_id, &draft)?;
        input.mode = "TEMPLATE_JSON".into();
    }
    prepare_worldbook_payload(input, genre)
}

/// Both the real create command and an isolated readiness check use this exact
/// transaction, graph seeding and runtime-action/resource-budget validation.
fn create_worldbook_in_connection(
    connection: &mut Connection,
    payload: PreparedWorldbookPayload,
    genre: &str,
) -> Result<i64, String> {
    world_blueprint::validate_world_binding(&payload.raw_definition)?;
    let transition_rules =
        extract_transition_rules_from_draft(&payload.raw_definition, &payload.world_seed)?;
    let entity_types = default_entity_types_with_payload(&payload.raw_definition)?;
    let property_schemas = crate::services::world_properties::schema_map(&entity_types)?;

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启世界观创建事务失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO Worldbook (
        name, genre, sourceType, summary, rules, regions, factions, economy, rawDefinition, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        payload.world_name.as_str(),
        genre,
        payload.source_type.as_str(),
        payload.summary.as_str(),
        to_pretty_json(&payload.rules)?,
        to_pretty_json(&payload.regions)?,
        to_pretty_json(&payload.factions)?,
        to_pretty_json(&payload.economy)?,
        to_pretty_json(&payload.raw_definition)?,
      ],
    )
    .map_err(|error| format!("创建世界观失败：{error}"))?;
    let worldbook_id = transaction.last_insert_rowid();

    let branch_id = ensure_worldbook_branch(&transaction, worldbook_id, None)?;

    transaction
    .execute(
      r#"
      INSERT INTO WorldbookVersion (
        worldbookId, version, isPublished, name, sourceType, sourceTemplateId, summary, rules, regions, factions, economy, rawDefinition, createdAt, updatedAt
      )
      VALUES (?1, 1, 1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        worldbook_id,
        payload.world_name.as_str(),
        payload.source_type.as_str(),
        payload.summary.as_str(),
        to_pretty_json(&payload.rules)?,
        to_pretty_json(&payload.regions)?,
        to_pretty_json(&payload.factions)?,
        to_pretty_json(&payload.economy)?,
        to_pretty_json(&payload.raw_definition)?,
      ],
    )
    .map_err(|error| format!("创建世界版本失败：{error}"))?;
    let worldbook_version_id = transaction.last_insert_rowid();

    transaction
    .execute(
      r#"UPDATE Worldbook SET publishedVersionId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      params![worldbook_id, worldbook_version_id],
    )
    .map_err(|error| format!("更新世界观发布版本失败：{error}"))?;

    transaction
        .execute(
            r#"
      INSERT INTO Actor (
        worldbookId, name, role, biography, profile, resources, isPlayable, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            params![
                worldbook_id,
                payload.playable_actor.name.as_str(),
                payload.playable_actor.role.as_str(),
                payload.playable_actor.biography.as_str(),
                to_pretty_json(&payload.playable_actor.profile)?,
                to_pretty_json(&payload.playable_actor.resources)?,
            ],
        )
        .map_err(|error| format!("创建主控角色失败：{error}"))?;
    let playable_actor_id = transaction.last_insert_rowid();

    for actor in payload.supporting_actors {
        transaction
            .execute(
                r#"
        INSERT INTO Actor (
          worldbookId, name, role, biography, profile, resources, isPlayable, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
        "#,
                params![
                    worldbook_id,
                    actor.name.as_str(),
                    actor.role.as_str(),
                    actor.biography.as_str(),
                    to_pretty_json(&actor.profile)?,
                    to_pretty_json(&actor.resources)?,
                ],
            )
            .map_err(|error| format!("创建配角失败：{error}"))?;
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
        worldbook_id,
        worldbook_version_id,
        branch_id,
        payload.initial_state.current_scene.as_str(),
        payload.initial_state.current_task.as_str(),
        payload.initial_state.current_time.as_str(),
        to_pretty_json(&payload.initial_state.global_state)?,
        to_pretty_json(&payload.initial_state.resource_state)?,
      ],
    )
    .map_err(|error| format!("创建初始模拟状态失败：{error}"))?;

    upsert_permanent_memory(
        &transaction,
        worldbook_id,
        branch_id,
        playable_actor_id,
        format!("world-core-{worldbook_id}"),
        format!("{}：{}", payload.world_name, payload.summary),
        100,
    )?;

    upsert_permanent_memory(
        &transaction,
        worldbook_id,
        branch_id,
        playable_actor_id,
        format!("playable-actor-{playable_actor_id}"),
        format!(
            "{} / {}：{}",
            payload.playable_actor.name,
            payload.playable_actor.role,
            payload.playable_actor.biography
        ),
        96,
    )?;

    // ── Phase 4: 从 rawDefinition 提取 actionTemplates 和 payloadSchema 写入 WorldStateSchema ──
    let entity_types_json = serde_json::to_string_pretty(&entity_types)
        .map_err(|error| format!("序列化实体类型失败：{error}"))?;
    let relation_types_json = serde_json::to_string_pretty(
        &crate::commands::state_machine::schema::default_relation_types(),
    )
    .map_err(|error| format!("序列化关系类型失败：{error}"))?;
    let transition_rules_json = serde_json::to_string_pretty(&transition_rules)
        .map_err(|error| format!("序列化转换规则失败：{error}"))?;

    transaction
        .execute(
            r#"
            INSERT INTO WorldStateSchema (worldbookVersionId, entityTypes, relationTypes, transitionRules, createdAt, updatedAt)
            VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            ON CONFLICT(worldbookVersionId) DO UPDATE SET
                entityTypes = excluded.entityTypes,
                relationTypes = excluded.relationTypes,
                transitionRules = excluded.transitionRules,
                updatedAt = CURRENT_TIMESTAMP
            "#,
            params![
                worldbook_version_id,
                entity_types_json,
                relation_types_json,
                transition_rules_json,
            ],
        )
        .map_err(|error| format!("写入世界状态 schema 失败：{error}"))?;

    sync_world_state_entities(
        &transaction,
        worldbook_id,
        worldbook_version_id,
        branch_id,
        playable_actor_id,
        payload.world_name.as_str(),
        payload.summary.as_str(),
        payload.playable_actor.name.as_str(),
        payload.playable_actor.role.as_str(),
        payload.playable_actor.biography.as_str(),
        payload.initial_state.current_scene.as_str(),
        payload.initial_state.current_task.as_str(),
        &payload.world_seed,
    )?;

    validate_seed_runtime_actions(
        &payload.world_seed,
        &RuntimeActionResolverContext {
            entities: load_entities(&transaction, worldbook_id, branch_id)?,
            relations: load_relations(&transaction, worldbook_id, branch_id)?,
            player_entity_key: format!("actor-{playable_actor_id}"),
            current_scene: payload.initial_state.current_scene.clone(),
            current_task: payload.initial_state.current_task.clone(),
            known_regions: payload
                .world_seed
                .locations
                .iter()
                .map(|location| location.name.clone())
                .collect(),
            transition_rules,
            property_schemas,
        },
    )?;

    transaction
        .commit()
        .map_err(|error| format!("提交世界观创建事务失败：{error}"))?;

    Ok(worldbook_version_id)
}

#[tauri::command]
pub async fn stream_worldbook_generation(
    app: AppHandle,
    state: State<'_, AppState>,
    input: StreamWorldbookGenerationInput,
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

        let result = async {
            let paths = app_state.current_paths()?;
            let connection = Connection::open(&paths.database_path)
                .map_err(|error| format!("打开数据库失败：{error}"))?;
            let brief = input.brief.trim().to_string();
            if brief.is_empty() {
                return Err("世界观设定不能为空".to_string());
            }
            let world_defaults = (derive_world_name_from_brief(brief.as_str()), "自由".to_string());

            let skill = load_world_generation_skill(&connection)?;
            let resolved_model = skill
                .as_ref()
                .and_then(|s| s.model.clone())
                .or_else(|| load_default_chat_model(&connection).ok().flatten());

            let rendered = if let Some(model) = resolved_model {
                let mut vars = HashMap::new();
                vars.insert("worldName".to_string(), Value::String(world_defaults.0.clone()));
                vars.insert("genre".to_string(), Value::String(world_defaults.1.clone()));
                vars.insert("brief".to_string(), Value::String(brief.clone()));

                let system_prompt = skill
                    .as_ref()
                    .and_then(|s| s.system_prompt.clone())
                    .unwrap_or_default();
                let system_prompt = format!(
                    "{system_prompt}\n{}\n{}\n{}",
                    world_seed_prompt_contract(),
                    world_property_prompt_contract(),
                    worldbuilding_example_prompt()
                );
                let user_template = skill
                    .as_ref()
                    .map(|s| s.user_prompt.as_str())
                    .unwrap_or("世界名：{{worldName}}\n题材：{{genre}}\n世界设定：{{brief}}\n\n请根据以上信息生成完整的世界观 JSON。");
                let user_prompt = render_template(user_template, &vars);
                let messages = vec![
                    json!({ "role": "system", "content": system_prompt }),
                    json!({ "role": "user", "content": user_prompt }),
                ];

                let params = worldbuilding_json_params(
                    &model,
                    skill.as_ref().and_then(|s| s.params.clone()),
                )?;
                let streamed = stream_openai_compatible_model(
                    &model,
                    messages,
                    params,
                    &paths.encryption_key_path,
                    |chunk| {
                        emit(StreamProgressDto {
                            request_id: request_id.clone(),
                            stage: "chunk".to_string(),
                            chunk: Some(chunk),
                            content: None,
                            error: None,
                        });
                    },
                )
                .await?;
                let payload = extract_json_payload(streamed.as_str())?;
                (
                    serde_json::to_string_pretty(&payload)
                        .map_err(|error| format!("格式化世界模板 JSON 失败：{error}"))?,
                    true,
                )
            } else {
                (
                    serde_json::to_string_pretty(&build_worldbook_draft_template(
                        world_defaults.0.as_str(),
                        world_defaults.1.as_str(),
                        brief.as_str(),
                    ))
                    .map_err(|error| format!("格式化世界模板草案失败：{error}"))?,
                    false,
                )
            };

            Ok::<(String, bool), String>(rendered)
        }
        .await;

        match result {
            Ok((content, used_live_stream)) => {
                if !used_live_stream {
                    for chunk in chunk_string(content.as_str(), 120) {
                        emit(StreamProgressDto {
                            request_id: request_id.clone(),
                            stage: "chunk".to_string(),
                            chunk: Some(chunk),
                            content: None,
                            error: None,
                        });
                    }
                }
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

#[tauri::command]
pub async fn generate_worldbuilding_dialogue_turn(
    state: State<'_, AppState>,
    input: GenerateWorldbuildingDialogueTurnInput,
) -> Result<WorldbuildingDialogueTurnDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let brief = build_worldbuilding_brief(&input.history, input.user_message.as_str());
    let world_defaults = (
        derive_world_name_from_brief(brief.as_str()),
        "自由".to_string(),
    );
    let mut working_draft = build_worldbook_draft_template(
        world_defaults.0.as_str(),
        world_defaults.1.as_str(),
        brief.as_str(),
    );
    let current_draft = parse_optional_json_object(input.current_draft_json.as_deref());
    if let Some(existing_draft) = current_draft.as_ref() {
        merge_json_value(&mut working_draft, existing_draft);
    }

    let skill = load_world_generation_skill(&connection)?;

    // 解析模型：优先使用技能绑定的模型，否则回退到默认对话模型
    let resolved_model = skill
        .as_ref()
        .and_then(|s| s.model.clone())
        .or_else(|| load_default_chat_model(&connection).ok().flatten());

    if let Some(model) = resolved_model {
        let system_prompt = match skill.as_ref() {
            Some(s) => build_worldbuilding_dialogue_system_prompt(
                s.system_prompt.as_deref(),
                s.user_prompt.as_str(),
            ),
            None => build_worldbuilding_dialogue_system_prompt(
                None,
                "根据用户提供的信息，构建一个完整的世界观草案。",
            ),
        };

        let mut messages = vec![json!({
            "role": "system",
            "content": system_prompt,
        })];

        for message in sanitize_worldbuilding_history(&input.history) {
            messages.push(json!({
                "role": message.role,
                "content": message.content,
            }));
        }

        let blueprint_dialogue = build_blueprint_dialogue(&input.history, &input.user_message);
        messages.push(json!({
            "role": "user",
            "content": build_worldbuilding_dialogue_user_prompt(
                world_defaults.0.as_str(),
                world_defaults.1.as_str(),
                current_draft.as_ref(),
                &previous_review_findings(&connection, current_draft.as_ref()),
                input.user_message.as_str(),
            ),
        }));

        let (dialogue, _) = execute_world_design_audited(
            &mut connection,
            model,
            messages,
            blueprint_dialogue,
            skill.as_ref().and_then(|s| s.params.clone()),
            &paths.encryption_key_path,
            working_draft,
            current_draft,
            None::<fn(String)>,
            None,
        )
        .await?;
        Ok(dialogue)
    } else {
        Err("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".to_string())
    }
}

/// 作者核验没能完成（如推理用尽输出上限、连接失败）时，草案本身没有问题。原先只能整轮重发：
/// 再走一遍玩法设计与世界构建，模型还可能改坏已经没问题的草案。这里只对原草案重新核验一次：
/// 先做与正常回合相同的本地完整性检查，再调用同一核验；创建时后端仍按原草案逐字核对凭据。不自动重试。
#[tauri::command]
pub async fn retry_worldbuilding_review(
    state: State<'_, AppState>,
    draft_json: String,
) -> Result<WorldbuildingDialogueTurnDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    let draft = parse_optional_json_object(Some(draft_json.as_str())).ok_or("草案不是有效的 JSON 对象")?;
    let skill = load_world_generation_skill(&connection)?;
    let model = skill
        .as_ref()
        .and_then(|s| s.model.clone())
        .or_else(|| load_default_chat_model(&connection).ok().flatten())
        .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?;
    if crate::services::world_model::draft::is_model_draft(&draft) {
        return Ok(model_worldbuilding::review_again(&mut connection, &model, &paths.encryption_key_path, draft).await);
    }
    let mut dialogue = reviewable_draft_turn(draft);
    if dialogue.ready_to_create {
        // 「重新检查」承诺不改写草案：只核验，不自动修订措辞
        review_worldbuilding_draft(&mut connection, &model, &paths.encryption_key_path, &mut dialogue, None, None).await;
    }
    Ok(dialogue)
}

/// 新模型世界的公开概览（游玩接入前在游戏页显示）：开场、第一章的步骤、地点与人物。不含材料、
/// 陈述、作者私有设定与解答计划。不是新模型世界时返回空。
#[tauri::command]
pub fn get_world_model_overview(state: State<'_, AppState>, worldbook_id: i64) -> Result<Option<Value>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    model_worldbuilding::overview(&connection, worldbook_id)
}

/// 重新核验前的本地检查：缺字段时不调用模型，直接把缺口告诉玩家。
fn reviewable_draft_turn(draft: Value) -> WorldbuildingDialogueTurnDto {
    let missing_fields = collect_missing_world_fields(&draft);
    let ready_to_create = missing_fields.is_empty();
    WorldbuildingDialogueTurnDto {
        assistant_reply: if ready_to_create {
            "草案没有改动，已重新提交检查。".into()
        } else {
            format!("这份草案还不完整，暂时不能检查：{}。", missing_fields.join("、"))
        },
        ready_to_create,
        missing_fields,
        world_draft: draft,
        authoring_review_id: None,
    }
}

#[tauri::command]
pub async fn stream_worldbuilding_dialogue_turn(
    app: AppHandle,
    state: State<'_, AppState>,
    input: StreamWorldbuildingDialogueTurnInput,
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

        let result: Result<String, String> = async {
            let paths = app_state.current_paths()?;
            let mut connection = Connection::open(&paths.database_path)
                .map_err(|error| format!("打开数据库失败：{error}"))?;

            let world_defaults = ("新世界".to_string(), "自由".to_string());

            let brief = build_worldbuilding_brief(&input.history, input.user_message.as_str());
            let mut working_draft = build_worldbook_draft_template(
                world_defaults.0.as_str(),
                world_defaults.1.as_str(),
                brief.as_str(),
            );
            let current_draft = parse_optional_json_object(input.current_draft_json.as_deref());
            if let Some(existing_draft) = current_draft.as_ref() {
                merge_json_value(&mut working_draft, existing_draft);
            }

            let skill = load_world_generation_skill(&connection)?;
            let resolved_model = skill
                .as_ref()
                .and_then(|s| s.model.clone())
                .or_else(|| load_default_chat_model(&connection).ok().flatten());

            let model = resolved_model.ok_or_else(|| {
                "未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".to_string()
            })?;

            let system_prompt = match skill.as_ref() {
                Some(s) => build_worldbuilding_dialogue_system_prompt(
                    s.system_prompt.as_deref(),
                    s.user_prompt.as_str(),
                ),
                None => build_worldbuilding_dialogue_system_prompt(
                    None,
                    "根据用户提供的信息，构建一个完整的世界观草案。",
                ),
            };

            if input.world_model || current_draft.as_ref().is_some_and(crate::services::world_model::draft::is_model_draft) {
                let effective_mask = input
                    .enabled_modules
                    .unwrap_or_default()
                    .union(&crate::services::world_model::modules::EnabledModulesMask::from_draft_value(
                        current_draft.as_ref(),
                    ));
                let system = model_worldbuilding::system_prompt_with_modules_and_preset(
                    skill.as_ref().and_then(|s| s.system_prompt.as_deref()),
                    skill.as_ref().map_or("根据用户提供的信息，构建一个完整的世界观草案。", |s| s.user_prompt.as_str()),
                    &effective_mask,
                    input.genre_preset.as_deref(),
                );
                let mut messages = vec![json!({"role": "system", "content": system})];
                for message in sanitize_worldbuilding_history(&input.history) {
                    messages.push(json!({"role": message.role, "content": message.content}));
                }
                let rid = request_id.clone();
                let mut on_phase = |stage: &'static str| {
                    emit(StreamProgressDto { request_id: request_id.clone(), stage: stage.to_string(), chunk: None, content: None, error: None });
                };
                let dialogue = model_worldbuilding::run_model_dialogue_with_preset(
                    &mut connection,
                    model,
                    messages,
                    input.user_message.as_str(),
                    skill.as_ref().and_then(|s| s.params.clone()),
                    &paths.encryption_key_path,
                    current_draft,
                    input.genre_preset.as_deref(),
                    Some(|chunk| {
                        emit(StreamProgressDto { request_id: rid.clone(), stage: "chunk".to_string(), chunk: Some(chunk), content: None, error: None });
                    }),
                    &mut on_phase,
                )
                .await?;
                return serde_json::to_string(&dialogue).map_err(|_| "格式化世界共创结果失败；原始响应已记录，请查看运行观测".to_string());
            }

            let mut messages = vec![json!({
                "role": "system",
                "content": system_prompt,
            })];

            for message in sanitize_worldbuilding_history(&input.history) {
                messages.push(json!({
                    "role": message.role,
                    "content": message.content,
                }));
            }

            let blueprint_dialogue = build_blueprint_dialogue(&input.history, &input.user_message);
            messages.push(json!({
                "role": "user",
                "content": build_worldbuilding_dialogue_user_prompt(
                    world_defaults.0.as_str(),
                    world_defaults.1.as_str(),
                    current_draft.as_ref(),
                    &previous_review_findings(&connection, current_draft.as_ref()),
                    input.user_message.as_str(),
                ),
            }));

            let rid = request_id.clone();
            let (_, result_json) = execute_world_design_audited(
                &mut connection,
                model,
                messages,
                blueprint_dialogue,
                skill.as_ref().and_then(|s| s.params.clone()),
                &paths.encryption_key_path,
                working_draft,
                current_draft,
                Some(|chunk| {
                    emit(StreamProgressDto {
                        request_id: rid.clone(),
                        stage: "chunk".to_string(),
                        chunk: Some(chunk),
                        content: None,
                        error: None,
                    });
                }),
                Some(&mut |stage, checkpoint| {
                    emit(StreamProgressDto {
                        request_id: request_id.clone(),
                        stage: stage.to_string(),
                        chunk: None,
                        content: checkpoint.map(|value: Value| value.to_string()),
                        error: None,
                    });
                }),
            )
            .await?;
            Ok(result_json)
        }
        .await;

        match result {
            Ok(content) => {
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

const WORLDBUILDING_AUDIT_TEXT_LIMIT: usize = 64_000;

enum WorldbuildingCallFailure {
    Provider(String),
    Json,
    Output,
    Serialization,
}

impl WorldbuildingCallFailure {
    fn fields(&self) -> (&'static str, &str) {
        match self {
            Self::Provider(message) => ("PROVIDER_CALL_FAILED", message),
            Self::Json => (
                "MODEL_JSON_INVALID",
                "共创响应不是有效 JSON；原响应已保留，未自动重试。",
            ),
            Self::Output => (
                "MODEL_OUTPUT_INVALID",
                "共创响应未提供有效草案或未通过其声称可创建的校验；原响应已保留，未自动重试。",
            ),
            Self::Serialization => (
                "MODEL_OUTPUT_INVALID",
                "提供方已返回，但共创结果无法转换为输出；原响应已保留，未自动重试。",
            ),
        }
    }
}

fn safe_worldbuilding_provider_error(error: &str) -> String {
    // Only recognize complete host-produced errors. In particular, do not
    // forward provider bodies or infer a specific finish reason from the
    // legacy adapter's combined completion error. New explicit sync and stream
    // finish reasons can be classified without inferring unavailable detail.
    let status = error
        .strip_prefix("模型调用失败：")
        .and_then(|rest| rest.split_once(' '))
        .and_then(|(word, detail)| {
            let code = word
                .parse::<u16>()
                .ok()
                .filter(|code| (100..600).contains(code))?;
            let valid_detail = match code {
                400 => matches!(
                    detail,
                    "模型服务拒绝请求，请检查协议与参数配置"
                        | "认证失败或无模型访问权限，请检查 API Key"
                ),
                401 | 403 => detail == "认证失败或无模型访问权限，请检查 API Key",
                402 => detail == "账户余额或计费额度不足，请检查服务商账户，或切换可用模型",
                404 => detail == "接口地址或模型 ID 不存在",
                429 => detail == "服务限流或额度不足",
                500..=599 => detail == "模型服务暂时不可用",
                _ => detail == "模型服务拒绝请求，请检查协议与参数配置",
            };
            valid_detail.then_some(code)
        });
    let timeout = error
        .strip_prefix("模型请求超时（")
        .and_then(|rest| rest.strip_suffix("秒），请稍后重试或检查模型响应速度"))
        .is_some_and(|seconds| !seconds.is_empty() && seconds.bytes().all(|b| b.is_ascii_digit()));
    let detail = if let Some(status) = status {
        format!("HTTP {status}")
    } else if timeout {
        "请求超时".into()
    } else {
        match error {
            "无法连接到模型服务，请检查 API 地址与网络" => "连接失败",
            "模型 HTTP 请求或响应读取失败，请检查协议与服务状态" => {
                "HTTP 请求或响应读取失败"
            }
            "模型正文未正常完成（finish_reason=length），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=length），本轮结果无效"
            | "Claude 输出达到长度限制，本轮结果无效，请提高输出上限"
            | "Gemini 输出达到长度上限，本轮结果无效"
            | "Gemini 思考耗尽输出上限，返回空正文"
            | "Ollama 输出达到长度上限，本轮结果无效" => "输出达到长度上限",
            "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效" => {
                "正文未正常完成：可能为长度限制、工具调用或内容过滤，当前响应无法区分"
            }
            "模型正文未正常完成（finish_reason=content_filter），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=content_filter），本轮结果无效" => {
                "正文被内容过滤终止"
            }
            "模型正文未正常完成（finish_reason=tool_calls），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=tool_calls），本轮结果无效"
            | "Ollama 返回工具调用，文字轮次无法完成" => {
                "服务返回工具调用，文字回答未完成"
            }
            "模型正文未正常完成（finish_reason=unknown），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=unknown），本轮结果无效"
            | "Claude 未正常完成文字回答，本轮结果无效"
            | "Gemini 输出未正常完成，本轮结果无效"
            | "Ollama 输出未正常完成，本轮结果无效" => {
                "服务返回未识别的结束原因"
            }
            "Claude 拒绝了本次请求，本轮结果无效"
            | "Gemini 拒绝生成此请求，本轮结果无效" => "服务拒绝生成本次请求",
            "模型返回空正文，未收到有效的 message.content"
            | "模型返回空正文，未收到有效的 delta.content"
            | "Claude 返回空正文"
            | "Gemini 返回空正文"
            | "Gemini 仅返回思考内容，返回空正文"
            | "Ollama 返回空正文" => "模型返回空正文",
            "模型流式响应意外结束，未收到结束标记，本轮结果无效"
            | "Claude 流式响应意外结束，本轮结果无效"
            | "Gemini 流意外结束，未收到正常结束标记"
            | "Ollama 流意外结束，未收到 done 标记" => {
                "流式响应意外结束，未收到结束标记"
            }
            "解析模型流式事件失败：服务返回无效 JSON"
            | "Claude 流式事件 JSON 无效"
            | "Gemini 流包含无效 JSON 事件"
            | "Ollama 流包含无效 JSON 事件" => "流式事件不是有效 JSON",
            "模型流式响应包含无效 UTF-8 字节"
            | "Claude 流式响应包含无效 UTF-8 字节"
            | "Gemini 流包含无效 UTF-8"
            | "Ollama 流包含无效 UTF-8" => "流式响应包含无效 UTF-8 字节",
            "模型流式调用失败：服务端返回错误事件，本轮结果无效"
            | "Claude 流式服务返回错误，本轮结果无效"
            | "Gemini 流返回错误事件，本轮结果无效" => "服务端返回流式错误事件",
            "Claude 服务返回错误，本轮结果无效"
            | "Gemini 服务端返回错误，本轮结果无效"
            | "Ollama 服务端返回错误，本轮结果无效" => "服务端返回错误响应",
            "解析模型响应失败：服务未返回兼容的 JSON"
            | "解析模型响应失败：Claude 未返回兼容的 JSON"
            | "Gemini 返回无效 JSON"
            | "Ollama 返回无效 JSON" => "服务响应不是有效 JSON",
            "Gemini 响应缺少正常结束标记，本轮结果无效"
            | "Ollama 响应缺少 done 标记"
            | "Ollama 响应未正常完成，本轮结果无效" => "响应缺少有效的正常结束标记",
            "Gemini 结束后仍返回正文，本轮结果无效"
            | "Ollama 结束后仍返回事件，本轮结果无效" => "正常结束后仍返回内容或事件",
            "Gemini 返回非文字内容，本轮结果无效" | "Ollama 返回非文字正文" => {
                "文字调用返回非文字内容"
            }
            _ => "请求或响应协议未成功",
        }
        .into()
    };
    // Do not copy error bodies, credentials, endpoint URLs or adapter details.
    format!("世界共创模型调用失败（{detail}）；正文和用量仅记录实际可得值，未自动重试。")
}

fn bounded_worldbuilding_audit_text(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars
        .by_ref()
        .take(WORLDBUILDING_AUDIT_TEXT_LIMIT)
        .collect();
    if chars.next().is_some() {
        result.push_str("\n[审计内容已截断]");
    }
    result
}

struct WorldbuildingCallReceipt {
    prompt: String,
    response: Option<String>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    failure: Option<WorldbuildingCallFailure>,
}

impl WorldbuildingCallReceipt {
    fn save(
        &self,
        connection: &Connection,
        model: &ResolvedModelConfig,
        latency_ms: i64,
    ) -> Result<(), String> {
        self.save_as(
            connection,
            model,
            latency_ms,
            "world_generation_dialogue",
            1,
            None,
        )
    }

    fn save_as(
        &self,
        connection: &Connection,
        model: &ResolvedModelConfig,
        latency_ms: i64,
        skill_key: &str,
        skill_version: i64,
        module_key: Option<&str>,
    ) -> Result<(), String> {
        self.save_scoped(
            connection,
            None,
            model,
            latency_ms,
            skill_key,
            skill_version,
            module_key,
        )
    }

    fn save_scoped(
        &self,
        connection: &Connection,
        scope: Option<(i64, i64)>,
        model: &ResolvedModelConfig,
        latency_ms: i64,
        skill_key: &str,
        skill_version: i64,
        module_key: Option<&str>,
    ) -> Result<(), String> {
        let failure = self.failure.as_ref().map(WorldbuildingCallFailure::fields);
        let (worldbook_id, branch_id) = scope
            .map(|(world, branch)| (Some(world), Some(branch)))
            .unwrap_or((None, None));
        // Co-creation calls pass None so unbound drafts never write placeholder IDs;
        // existing-world chapter continuation passes Some((worldbook_id, branch_id)).
        connection.execute(r#"INSERT INTO LlmCallLog (
            worldbookId,worldbookVersionId,branchId,skillKey,skillVersion,worldSkillModuleKey,
            modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage
        ) VALUES (?13,NULL,?14,?10,?11,?12,?1,?2,?3,?4,?5,?6,?7,?8,?9)"#,
            params![model.name,model.provider,bounded_worldbuilding_audit_text(&self.prompt),
                self.response.as_deref().map(bounded_worldbuilding_audit_text),
                self.input_tokens.filter(|value| *value >= 0),self.output_tokens.filter(|value| *value >= 0),
                latency_ms,failure.map(|value|value.0),failure.map(|value|value.1),skill_key,skill_version,module_key,
                worldbook_id,branch_id])
            .map_err(|_| "保存世界共创调用审计失败；请先查看运行观测，勿自动重复请求".to_string())?;
        Ok(())
    }
}

/// Both transports share one receipt and preserve it even when parsing or DTO
/// conversion cannot succeed. Structurally ready drafts receive one separately
/// audited authoring review. This function never creates a world or retries.
async fn execute_worldbuilding_dialogue_with_phase<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    messages: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    working_draft: Value,
    current_draft: Option<Value>,
    on_chunk: Option<F>,
    mut on_phase: WorldbuildingPhaseCallback<'_>,
) -> Result<(WorldbuildingDialogueTurnDto, String), String>
where
    F: FnMut(String) + Send,
{
    // 本轮之前的草案：它若刚被核验拒过，本轮核验以那次完整核验为基准只审改动处
    let previous_draft = current_draft.clone();
    let request_params = worldbuilding_json_params(&model, request_params)?;
    let mut receipt = WorldbuildingCallReceipt {
        // Capture the actual role/content messages, including the current draft
        // and system contract, not a reconstructed summary or provider config.
        prompt: serde_json::to_string(&messages).map_err(|_| "序列化共创提示失败")?,
        response: None,
        input_tokens: None,
        output_tokens: None,
        failure: None,
    };
    let started = Instant::now();
    let called = if let Some(mut emit) = on_chunk {
        let mut partial = String::new();
        let mut remaining = WORLDBUILDING_AUDIT_TEXT_LIMIT + 1;
        let result = stream_openai_compatible_model(
            &model,
            messages,
            request_params,
            encryption_key_path,
            |chunk| {
                let retained: String = chunk.chars().take(remaining).collect();
                remaining -= retained.chars().count();
                partial.push_str(&retained);
                emit(chunk);
            },
        )
        .await;
        if !partial.is_empty() {
            receipt.response = Some(partial);
        }
        // The adapter's stream API exposes text, not usage. Estimates must not
        // masquerade as provider measurements, on success or on failure.
        result
            .map(|content| ModelCallResult {
                content,
                prompt_tokens: None,
                completion_tokens: None,
            })
            .map_err(ModelCallFailure::from)
    } else {
        call_openai_compatible_model_observed(&model, messages, request_params, encryption_key_path)
            .await
    };
    let latency_ms = started.elapsed().as_millis() as i64;
    let result = match called {
        Err(error) => {
            if let Some(response) = error.response {
                receipt.response = Some(response.content);
                receipt.input_tokens = response.prompt_tokens;
                receipt.output_tokens = response.completion_tokens;
            }
            let message = safe_worldbuilding_provider_error(&error.message);
            receipt.failure = Some(WorldbuildingCallFailure::Provider(message.clone()));
            Err(message)
        }
        Ok(result) => {
            receipt.response = Some(result.content.clone());
            receipt.input_tokens = result.prompt_tokens;
            receipt.output_tokens = result.completion_tokens;
            let (dialogue, failure) = finalize_worldbuilding_dialogue_with_audit(
                &result.content,
                working_draft,
                current_draft.as_ref(),
            );
            receipt.failure = failure;
            match serde_json::to_string(&dialogue) {
                Ok(serialized) => Ok((dialogue, serialized)),
                Err(_) => {
                    receipt.failure = Some(WorldbuildingCallFailure::Serialization);
                    Err("格式化世界共创结果失败；原始响应已记录，请查看运行观测".into())
                }
            }
        }
    };
    receipt.save(connection, &model, latency_ms)?;
    let (mut dialogue, _) = result?;
    if dialogue.ready_to_create {
        if let Some(emit) = on_phase.as_mut() {
            emit("world_review", None);
        }
        review_worldbuilding_draft(connection, &model, encryption_key_path, &mut dialogue, Some(&mut on_phase), previous_draft.as_ref()).await;
    }
    let serialized = serde_json::to_string(&dialogue)
        .map_err(|_| "格式化世界共创结果失败；原始响应已记录，请查看运行观测")?;
    Ok((dialogue, serialized))
}

fn block_worldbuilding_creation(dialogue: &mut WorldbuildingDialogueTurnDto, issues: Vec<String>) {
    dialogue.ready_to_create = false;
    dialogue.authoring_review_id = None;
    let issues = if issues.is_empty() {
        vec!["作者结局核验尚未通过，请继续修订草案".to_string()]
    } else {
        issues
    };
    for issue in &issues {
        if !dialogue.missing_fields.contains(issue) {
            dialogue.missing_fields.push(issue.clone());
        }
    }
    // 每条说明自带句号，拼接前去掉，避免「……线索。；……。。」
    let joined = issues
        .iter()
        .map(|issue| issue.trim_end_matches('。'))
        .collect::<Vec<_>>()
        .join("；");
    dialogue.assistant_reply.push_str(&format!(
        "\n\n创建前还需处理：{joined}。草案已保留。"
    ));
}

/// 核验指出的措辞问题自动只改那几段、再核验，最多两轮；两轮仍不过才交给玩家。每轮多一次修订调用和一次核验。
const AUTO_SPAN_REPAIR_ROUNDS: usize = 2;

async fn review_worldbuilding_draft(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    dialogue: &mut WorldbuildingDialogueTurnDto,
    mut auto_repair: Option<&mut WorldbuildingPhaseCallback<'_>>,
    previous_draft: Option<&Value>,
) {
    let mut repaired_spans = 0;
    // 基准完整核验（被拒时）：之后的复核只看相对它改动过的字段与所在章节。玩家修正轮沿用修正前
    // 那份草案最近一次被拒的核验链；没有就等本轮第一次完整核验。
    let chain = previous_draft.and_then(|draft| authoring_review::latest_rejected_chain(connection, draft));
    let mut flagged = chain.as_ref().map(|chain| chain.flagged.clone()).unwrap_or_default();
    let mut base: Option<(i64, Value)> = chain.map(|chain| (chain.base_id, chain.base_plan));
    for round in 0..=AUTO_SPAN_REPAIR_ROUNDS {
        let full = new_world_review_request(&dialogue.world_draft);
        let recheck = match (&base, &full) {
            (Some((base_id, base_plan)), Ok(full)) => {
                let claims = full.claim_paths().into_iter().collect::<BTreeSet<_>>();
                let changed = authoring_review::changed_plan_paths(base_plan, &dialogue.world_draft);
                // 改到不是核验字段的地方（名称、id 等）时不缩范围，整份重审
                changed.iter().all(|path| claims.contains(path) || authoring_review::recheck_exempt(path)).then(|| {
                    let seeds = changed.into_iter().filter(|path| claims.contains(path))
                        .chain(flagged.iter().cloned()).collect::<BTreeSet<_>>();
                    AuthoringReviewRequest::new_world_recheck(dialogue.world_draft.clone(), *base_id, &seeds).ok()
                }).flatten()
            }
            _ => None,
        };
        let request = match recheck.map(Ok).unwrap_or(full) {
            Ok(request) => request,
            Err(_) => {
                block_worldbuilding_creation(
                    dialogue,
                    vec!["草案无法形成完整的作者核验请求，请检查章节与材料或精简草案".into()],
                );
                return;
            }
        };
        let outcome = authoring_review::execute_review(model, &request, encryption_key_path).await;
        let call_id = match outcome.save(connection, model, None) {
            Ok(call_id) => call_id,
            Err(_) => {
                block_worldbuilding_creation(
                    dialogue,
                    vec!["作者核验记录保存失败，当前不能创建世界，请先检查运行观测".into()],
                );
                return;
            }
        };
        if outcome.approved {
            dialogue.authoring_review_id = Some(call_id);
            if repaired_spans > 0 {
                dialogue.assistant_reply.push_str(&format!("

（核验指出的 {repaired_spans} 处措辞已自动改好。）"));
            }
            return;
        }
        let findings = outcome.findings();
        flagged.extend(findings.iter().filter_map(|finding| finding["path"].as_str().map(|path| format!("/plan{path}"))));
        if base.is_none() && outcome.has_verdict() {
            base = Some((call_id, dialogue.world_draft.clone()));
        }
        let Some(emit) = auto_repair.as_mut().filter(|_| round < AUTO_SPAN_REPAIR_ROUNDS && !findings.is_empty()) else {
            block_worldbuilding_creation(dialogue, outcome.issue_messages());
            if repaired_spans > 0 {
                dialogue.assistant_reply.push_str(&format!("（已自动调整 {repaired_spans} 处措辞，仍有上面这些问题。）"));
            }
            return;
        };
        if let Some(emit) = emit.as_mut() {
            emit("world_repair", None);
        }
        match authoring_span_repair::repair_reviewed_spans(connection, model, encryption_key_path, &dialogue.world_draft, &findings).await {
            Ok((repaired, applied)) if applied > 0 => {
                // 改过的草案必须仍通过全部本地检查，才拿去再核验
                let missing = collect_missing_world_fields(&repaired);
                dialogue.world_draft = repaired;
                if !missing.is_empty() {
                    dialogue.missing_fields = Vec::new();
                    block_worldbuilding_creation(dialogue, missing);
                    return;
                }
                repaired_spans += applied;
                if let Some(emit) = emit.as_mut() {
                    emit("world_review", None);
                }
            }
            _ => {
                block_worldbuilding_creation(dialogue, outcome.issue_messages());
                return;
            }
        }
    }
}

fn ensure_worldbook_branch(
    connection: &Connection,
    worldbook_id: i64,
    active_branch_id: Option<i64>,
) -> Result<i64, String> {
    if let Some(branch_id) = active_branch_id {
        return Ok(branch_id);
    }

    connection
        .execute(
            r#"
      INSERT OR IGNORE INTO NarrativeBranch (worldbookId, key, name, createdAt, updatedAt)
      VALUES (?1, 'main', '主线分支', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            [worldbook_id],
        )
        .map_err(|error| format!("创建世界主分支失败：{error}"))?;

    let branch_id = connection
        .query_row(
            r#"SELECT id FROM NarrativeBranch WHERE worldbookId = ?1 AND key = 'main' LIMIT 1"#,
            [worldbook_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界主分支失败：{error}"))?
        .ok_or_else(|| "世界主分支不存在".to_string())?;

    connection
    .execute(
      r#"UPDATE Worldbook SET activeBranchId = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      params![worldbook_id, branch_id],
    )
    .map_err(|error| format!("回填世界活动分支失败：{error}"))?;

    Ok(branch_id)
}

fn upsert_permanent_memory(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    actor_id: i64,
    memory_key: String,
    content: String,
    importance: i64,
) -> Result<(), String> {
    connection
    .execute(
      r#"
      INSERT INTO MemoryEntry (
        worldbookId, branchId, actorId, type, memoryKey, content, importance, isCompressed, isPermanent, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, 'PERMANENT_MEMORY', ?4, ?5, ?6, 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      ON CONFLICT(worldbookId, type, memoryKey) DO UPDATE SET
        branchId = excluded.branchId,
        actorId = excluded.actorId,
        content = excluded.content,
        importance = excluded.importance,
        isCompressed = 0,
        isPermanent = 1,
        updatedAt = CURRENT_TIMESTAMP
      "#,
      params![worldbook_id, branch_id, actor_id, memory_key, json!(content).to_string(), importance],
    )
    .map_err(|error| format!("写入永久记忆失败：{error}"))?;
    Ok(())
}

fn get_worldbook_version_summary(
    connection: &Connection,
    worldbook_version_id: i64,
) -> Result<WorldbookVersionSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT
        wbv.id,
        wb.id,
        wb.name,
        wbv.version,
        wbv.name,
        wbv.sourceType,
        wbv.summary,
        (
          SELECT a.name
          FROM Actor a
          WHERE a.worldbookId = wb.id AND a.isPlayable = 1
          ORDER BY a.updatedAt DESC, a.id DESC
          LIMIT 1
        ) AS playableActorName,
        (
          SELECT COUNT(*)
          FROM WorldSkillModule wsm
          JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
          WHERE wsp.worldbookVersionId = wbv.id
        ) AS moduleCount,
        wbv.updatedAt
      FROM WorldbookVersion wbv
      JOIN Worldbook wb ON wb.id = wbv.worldbookId
      WHERE wbv.id = ?1
      "#,
            [worldbook_version_id],
            |row| {
                Ok(WorldbookVersionSummaryDto {
                    id: row.get(0)?,
                    worldbook_id: row.get(1)?,
                    worldbook_name: row.get(2)?,
                    version_number: row.get(3)?,
                    version_name: row.get(4)?,
                    source_type: row.get(5)?,
                    summary: row.get(6)?,
                    playable_actor_name: row.get(7)?,
                    module_count: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            },
        )
        .map_err(|error| format!("读取世界版本详情失败：{error}"))
}

fn prepare_worldbook_payload(
    input: CreateWorldbookInput,
    genre: &str,
) -> Result<PreparedWorldbookPayload, String> {
    let mode = input.mode.trim().to_uppercase();
    if mode == "TEMPLATE_JSON" {
        return prepare_template_worldbook(input.template_json);
    }

    prepare_brief_worldbook(input, genre)
}

fn prepare_brief_worldbook(
    input: CreateWorldbookInput,
    genre: &str,
) -> Result<PreparedWorldbookPayload, String> {
    let world_name = required_text(input.world_name, "世界名称")?;
    let world_summary = required_text(input.world_summary, "世界简介")?;
    let world_tone = required_text(input.world_tone, "叙事基调")?;
    let world_background = required_text(input.world_background, "时代背景")?;
    let current_location = required_text(input.current_location, "初始地点")?;
    let current_task = required_text(input.current_task, "初始任务")?;
    let playable_actor_name = required_text(input.playable_actor_name, "主控角色名称")?;
    let playable_actor_role = required_text(input.playable_actor_role, "主控角色身份")?;
    let playable_actor_biography = required_text(input.playable_actor_biography, "主控角色背景")?;
    let source_brief = required_text(input.source_brief, "世界观设定说明")?;
    let time_scale = optional_text(input.time_scale).unwrap_or_else(|| "按场景推进".to_string());
    let genre = optional_text(input.genre).unwrap_or_else(|| genre.to_string());
    let geography = split_line_or_comma(input.geography_text.as_deref().unwrap_or_default());
    let factions = split_line_or_comma(input.factions_text.as_deref().unwrap_or_default());
    let actor_tags = split_line_or_comma(input.actor_tags_text.as_deref().unwrap_or_default());
    let rules = split_line_or_comma(input.rules_text.as_deref().unwrap_or_default())
        .into_iter()
        .enumerate()
        .map(|(index, description)| {
            json!({
              "key": format!("rule_{}", index + 1),
              "description": description,
              "priority": "medium",
            })
        })
        .collect::<Vec<_>>();

    let playable_actor_profile = normalize_playable_actor_profile(
        json!({
          "tags": actor_tags,
          "sourceBrief": source_brief,
        }),
        [
            playable_actor_role.as_str(),
            playable_actor_biography.as_str(),
            source_brief.as_str(),
            genre.as_str(),
        ],
    );

    Ok(PreparedWorldbookPayload {
        world_name,
        source_type: "TEXT_BRIEF".to_string(),
        world_seed: prepare_world_seed(
            &json!({"world":{"geography":geography}}),
            &current_location,
            false,
        )?,
        summary: world_summary.clone(),
        rules: Value::Array(rules),
        regions: Value::Array(geography.into_iter().map(Value::String).collect()),
        factions: Value::Array(factions.into_iter().map(Value::String).collect()),
        economy: Value::Array(Vec::new()),
        raw_definition: json!({
          "sourceBrief": source_brief,
          "genre": genre,
          "worldTone": world_tone,
          "worldBackground": world_background,
        }),
        playable_actor: PreparedActor {
            name: playable_actor_name,
            role: playable_actor_role,
            biography: playable_actor_biography,
            profile: playable_actor_profile,
            resources: Value::Array(Vec::new()),
        },
        supporting_actors: Vec::new(),
        initial_state: PreparedInitialState {
            current_scene: current_location,
            current_task,
            current_time: time_scale,
            global_state: json!({
              "worldTone": world_tone,
              "worldBackground": world_background,
              "sourceBrief": source_brief,
            }),
            resource_state: Value::Array(Vec::new()),
        },
    })
}

fn prepare_template_worldbook(
    template_json: Option<String>,
) -> Result<PreparedWorldbookPayload, String> {
    let template_text = required_text(template_json, "模板 JSON")?;
    let parsed: Value = serde_json::from_str(&template_text)
        .map_err(|error| format!("模板 JSON 解析失败：{error}"))?;

    let raw_world_name = first_optional_string_at(
        &parsed,
        &[
            &["world", "name"],
            &["world", "title"],
            &["meta", "name"],
            &["meta", "worldName"],
            &["meta", "title"],
            &["worldName"],
            &["name"],
            &["title"],
        ],
    )
    .unwrap_or_else(|| "未命名世界".to_string());
    let world_name = sanitize_world_name(raw_world_name.as_str(), &parsed);
    let world_summary = first_optional_string_at(
        &parsed,
        &[
            &["world", "summary"],
            &["world", "description"],
            &["meta", "summary"],
            &["summary"],
        ],
    )
    .unwrap_or_else(|| "由对话共创生成的世界。".to_string());
    let current_scene = optional_string_at(&parsed, &["initialState", "location"])
        .unwrap_or_else(|| "主场景".to_string());
    let current_task = optional_string_at(&parsed, &["initialState", "task"])
        .unwrap_or_else(|| "确认第一轮最值得推进的冲突".to_string());
    let current_time = optional_string_at(&parsed, &["world", "timeScale"])
        .unwrap_or_else(|| "按场景推进".to_string());
    let playable_actor_name = optional_string_at(&parsed, &["playableActor", "name"])
        .unwrap_or_else(|| "主控角色".to_string());
    let playable_actor_role = optional_string_at(&parsed, &["playableActor", "role"])
        .unwrap_or_else(|| "局中人".to_string());
    let playable_actor_biography = optional_string_at(&parsed, &["playableActor", "biography"])
        .unwrap_or_else(|| "角色身处世界核心漩涡。".to_string());

    let regions = value_at(&parsed, &["world", "geography"])
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let factions = value_at(&parsed, &["world", "factions"])
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let rules = value_at(&parsed, &["world", "rules"])
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let resource_state = value_at(&parsed, &["initialState", "resources"])
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let supporting_actors = value_at(&parsed, &["supportingActors"])
        .and_then(Value::as_array)
        .map(|actors| {
            actors
                .iter()
                .filter_map(|actor| {
                    let name = optional_string_at(actor, &["name"])?;
                    let role =
                        optional_string_at(actor, &["role"]).unwrap_or_else(|| "配角".to_string());
                    let biography = optional_string_at(actor, &["biography"])
                        .unwrap_or_else(|| "暂无详细背景。".to_string());
                    Some(PreparedActor {
                        name,
                        role,
                        biography,
                        profile: actor.clone(),
                        resources: value_at(actor, &["initialResources"])
                            .cloned()
                            .unwrap_or_else(|| Value::Array(Vec::new())),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    // Infer missing identity only from this actor's authored description. A
    // world secret or another character's wish must not transform the player.
    let self_concept =
        optional_string_at(&parsed, &["playableActor", "selfConcept"]).unwrap_or_default();
    let motivation =
        optional_string_at(&parsed, &["playableActor", "motivation"]).unwrap_or_default();
    let playable_actor_profile = normalize_playable_actor_profile(
        value_at(&parsed, &["playableActor"])
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default())),
        [
            playable_actor_role.as_str(),
            playable_actor_biography.as_str(),
            self_concept.as_str(),
            motivation.as_str(),
        ],
    );

    Ok(PreparedWorldbookPayload {
        world_name,
        source_type: "TEMPLATE_JSON".to_string(),
        world_seed: prepare_world_seed(&parsed, &current_scene, false)?,
        summary: world_summary,
        rules,
        regions,
        factions,
        economy: resource_state.clone(),
        raw_definition: parsed.clone(),
        playable_actor: PreparedActor {
            name: playable_actor_name,
            role: playable_actor_role,
            biography: playable_actor_biography,
            profile: playable_actor_profile,
            resources: value_at(&parsed, &["playableActor", "initialResources"])
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
        },
        supporting_actors,
        initial_state: PreparedInitialState {
            current_scene,
            current_task,
            current_time,
            global_state: json!({
              "worldTone": optional_string_at(&parsed, &["world", "tone"]),
              "worldBackground": optional_string_at(&parsed, &["world", "background"]),
              "flags": value_at(&parsed, &["initialState", "flags"]).cloned().unwrap_or_else(|| json!({})),
              "coreConflict": value_at(&parsed, &["world", "coreConflict"]).cloned(),
              "atmosphereDetails": optional_string_at(&parsed, &["world", "atmosphereDetails"]),
              "keyEvents": value_at(&parsed, &["world", "keyEvents"]).cloned().unwrap_or_else(|| Value::Array(Vec::new())),
              "worldSecrets": value_at(&parsed, &["world", "worldSecrets"]).cloned().unwrap_or_else(|| Value::Array(Vec::new())),
              "taskContext": optional_string_at(&parsed, &["initialState", "taskContext"]),
            }),
            resource_state,
        },
    })
}

fn normalize_playable_actor_profile<'a>(
    profile: Value,
    identity_sources: impl IntoIterator<Item = &'a str>,
) -> Value {
    let mut profile_object = profile.as_object().cloned().unwrap_or_default();
    let combined_text = identity_sources
        .into_iter()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let inferred_form = infer_desired_form_from_text(combined_text.as_str());
    if !profile_object.contains_key("selfConcept") && combined_text.contains("成为") {
        profile_object.insert(
            "selfConcept".to_string(),
            Value::String(combined_text.clone()),
        );
    }
    // These fields come from the authored actor, never the synthetic prompt
    // template. Preserve them even when a later wish describes a different form.
    let current_form = ["currentForm", "bodyForm", "species"]
        .iter()
        .find_map(|key| {
            profile_object
                .get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
        .or_else(|| inferred_form.clone())
        .unwrap_or_else(|| "人类".to_string());
    for key in ["currentForm", "bodyForm", "species"] {
        insert_string_if_missing(&mut profile_object, key, &current_form);
    }
    insert_string_if_missing(
        &mut profile_object,
        "desiredForm",
        inferred_form.as_deref().unwrap_or(&current_form),
    );

    // Only known current forms receive inferred tags. A desire to become a cat
    // does not make an explicitly human actor an animal, and authored tags stay.
    if matches!(
        current_form.as_str(),
        "狗" | "猫" | "龙" | "鸟" | "狐狸" | "AI" | "幽灵" | "妖"
    ) {
        let tags = profile_object
            .entry("tags".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        append_unique_tag(tags, "非人");
        if matches!(current_form.as_str(), "狗" | "猫" | "龙" | "鸟" | "狐狸") {
            append_unique_tag(tags, "动物");
        }
        if current_form == "AI" {
            append_unique_tag(tags, "AI");
        }
    }

    Value::Object(profile_object)
}

fn insert_string_if_missing(
    profile_object: &mut serde_json::Map<String, Value>,
    key: &str,
    value: &str,
) {
    let should_insert = profile_object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .map(str::is_empty)
        .unwrap_or(true);
    if should_insert {
        profile_object.insert(key.to_string(), Value::String(value.to_string()));
    }
}

fn append_unique_tag(tags: &mut Value, tag: &str) {
    let Some(items) = tags.as_array_mut() else {
        *tags = Value::Array(vec![Value::String(tag.to_string())]);
        return;
    };
    if !items
        .iter()
        .filter_map(Value::as_str)
        .any(|item| item.eq_ignore_ascii_case(tag))
    {
        items.push(Value::String(tag.to_string()));
    }
}

fn infer_desired_form_from_text(text: &str) -> Option<String> {
    let normalized = text.to_lowercase();
    let candidates: [(&str, &[&str]); 7] = [
        ("狗", &["成为一只狗", "成为狗", "当狗", "做狗", "变成狗"]),
        ("猫", &["成为一只猫", "成为猫", "当猫", "做猫", "变成猫"]),
        ("龙", &["成为龙", "变成龙"]),
        (
            "AI",
            &["成为ai", "成为 ai", "变成ai", "变成 ai", "成为人工智能"],
        ),
        ("幽灵", &["成为幽灵", "变成幽灵"]),
        ("妖", &["成为妖", "变成妖", "成为妖物", "变成妖怪"]),
        ("狐狸", &["成为狐狸", "变成狐狸", "成为狐妖", "变成狐妖"]),
    ];
    candidates.iter().find_map(|(form, patterns)| {
        patterns
            .iter()
            .any(|pattern| normalized.contains(&pattern.to_lowercase()))
            .then(|| (*form).to_string())
    })
}

fn required_text(value: Option<String>, label: &str) -> Result<String, String> {
    optional_text(value).ok_or_else(|| format!("{label}不能为空"))
}

fn optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn sanitize_world_name(candidate: &str, parsed: &Value) -> String {
    let trimmed = candidate.trim();
    if !is_placeholder_world_name(trimmed) {
        // An explicit authored title is not a brief to summarize. The compact
        // 12-character fallback below is only for absent/request-like titles.
        return trimmed.to_string();
    }

    let source = first_optional_string_at(
        parsed,
        &[
            &["world", "summary"],
            &["world", "background"],
            &["sourceBrief"],
            &["summary"],
        ],
    )
    .unwrap_or_else(|| "互动世界".to_string());
    derive_world_name_from_brief(source.as_str())
}

fn is_placeholder_world_name(name: &str) -> bool {
    let normalized = name.trim();
    normalized.is_empty()
        || normalized.starts_with("我想")
        || normalized.starts_with("我想体验")
        || normalized.starts_with("我想要")
        || normalized.starts_with("体验")
        || normalized.contains("别的随机")
        || normalized.contains("主角叫")
        || [
            "请帮我",
            "帮我创建",
            "帮我生成",
            "请创建",
            "请生成",
            "创建一个",
            "生成一个",
            "设计一个",
        ]
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
        || (normalized
            .chars()
            .filter(|character| matches!(character, '\n' | '\r' | '。' | '！' | '？'))
            .count()
            >= 2
            && ["世界", "主角", "剧情", "设定", "创建", "生成"]
                .iter()
                .any(|word| normalized.contains(word)))
        || matches!(
            normalized,
            "新世界" | "未命名世界" | "无名世界" | "互动世界" | "默认世界"
        )
}

fn derive_world_name_from_brief(brief: &str) -> String {
    if let Some(name) = derive_keyword_world_name(brief) {
        return name;
    }
    let first_line = brief
        .split(['\n', '。', '！', '？', '.', '!', '?'])
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or("未知设定");
    let cleaned = first_line
        .trim_matches(['「', '」', '《', '》', '"', '\'', '“', '”', ' '])
        .chars()
        .filter(|ch| !matches!(ch, ':' | '：' | ',' | '，' | ';' | '；'))
        .take(12)
        .collect::<String>();
    if cleaned.is_empty() {
        "未命名冒险".to_string()
    } else if cleaned.chars().count() <= 6 {
        clamp_world_name(format!("{cleaned}之梦").as_str())
    } else {
        clamp_world_name(cleaned.as_str())
    }
}

fn derive_keyword_world_name(brief: &str) -> Option<String> {
    let normalized = brief.to_lowercase();
    let has_world_cup = brief.contains("世界杯") || normalized.contains("world cup");
    let has_debt = brief.contains("贷款") || brief.contains("借贷") || brief.contains("高利贷");
    let has_bet = brief.contains("梭哈") || brief.contains("赌球") || brief.contains("押");
    let has_lost = brief.contains("全输") || brief.contains("输光") || brief.contains("血本无归");
    let has_spain = brief.contains("西班牙") || normalized.contains("spain");

    if has_world_cup && has_debt && has_bet && has_lost {
        return Some("百万赌球余波".to_string());
    }
    if has_world_cup && has_spain && has_bet {
        return Some("西班牙赌局".to_string());
    }
    if has_debt && has_lost {
        return Some("债务余生".to_string());
    }
    None
}

fn clamp_world_name(name: &str) -> String {
    let cleaned = name
        .trim()
        .trim_matches(['「', '」', '《', '》', '"', '\'', '“', '”', ' '])
        .chars()
        .filter(|ch| {
            !matches!(
                ch,
                ':' | '：' | ',' | '，' | ';' | '；' | '\n' | '\r' | '\t'
            )
        })
        .take(12)
        .collect::<String>();
    if cleaned.is_empty() {
        "未命名冒险".to_string()
    } else {
        cleaned
    }
}

fn split_line_or_comma(value: &str) -> Vec<String> {
    value
        .split(['\n', ',', '，'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn to_pretty_json(value: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(value).map_err(|error| format!("序列化 JSON 失败：{error}"))
}

fn value_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn optional_string_at(value: &Value, path: &[&str]) -> Option<String> {
    value_at(value, path)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn first_optional_string_at(value: &Value, paths: &[&[&str]]) -> Option<String> {
    paths
        .iter()
        .find_map(|path| optional_string_at(value, path))
}

pub(super) struct LoadedSkill {
    pub(super) version: i64,
    pub(super) system_prompt: Option<String>,
    pub(super) user_prompt: String,
    pub(super) params: Option<Value>,
    pub(super) model: Option<ResolvedModelConfig>,
}

fn load_world_generation_skill(connection: &Connection) -> Result<Option<LoadedSkill>, String> {
    load_world_author_skill(connection, "world_generation_dialogue")
}

pub(super) fn load_world_author_skill(
    connection: &Connection,
    key: &str,
) -> Result<Option<LoadedSkill>, String> {
    let row = connection
        .query_row(
            r#"
      SELECT
        sv.systemPrompt,
        sv.userPrompt,
        sv.params,
        mc.name,
        mc.provider,
        mc.apiUrl,
        mc.apiKey,
        mc.callMethod,
        mc.networkMode,
        sv.version,
        mc.maxTokens,
        mc.thinkingMode
      FROM SkillTemplate st
      JOIN SkillVersion sv
        ON sv.templateId = st.id AND sv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
        AND mc.isActive = 1 AND mc.modelType = 'CHAT' AND TRIM(COALESCE(mc.apiUrl, '')) <> ''
      WHERE st.key = ?1
      ORDER BY sv.version DESC
      LIMIT 1
      "#,
            [key],
            |row| {
                let params_text: Option<String> = row.get(2)?;
                let model_name: Option<String> = row.get(3)?;
                let network_mode: Option<String> = row.get(8)?;
                let max_tokens = row
                    .get::<_, Option<i64>>(10)
                    .ok()
                    .flatten()
                    .and_then(|v| u32::try_from(v).ok());
                let thinking_mode = row.get::<_, Option<String>>(11).ok().flatten();
                Ok(LoadedSkill {
                    version: row.get(9)?,
                    system_prompt: row.get(0)?,
                    user_prompt: row.get(1)?,
                    params: params_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    model: model_name.map(|name| ResolvedModelConfig {
                        name,
                        provider: row.get::<_, Option<String>>(4).ok().flatten(),
                        api_url: row
                            .get::<_, Option<String>>(5)
                            .ok()
                            .flatten()
                            .unwrap_or_default(),
                        api_key: row.get::<_, Option<String>>(6).ok().flatten(),
                        protocol: row.get::<_, Option<String>>(7).ok().flatten(),
                        network_mode,
                        max_tokens,
                        thinking_mode,
                    }),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取世界生成技能失败：{error}"))?;

    Ok(row)
}

fn build_worldbook_draft_template(world_name: &str, genre: &str, brief: &str) -> Value {
    let headline = brief
        .split(['\n', '。', '！', '？'])
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or("通用世界的开场冲突");

    json!({
      "meta": {
        "templateVersion": "3.0.0",
        "genre": genre,
        "language": "zh-CN"
      },
      "world": {
        "name": world_name,
        "summary": headline,
        "tone": "紧张、悬念、充满张力",
        "background": format!("{genre}题材下的叙事世界。{brief}"),
        "timeScale": "按场景推进",
        "coreConflict": {
          "description": headline,
          "history": format!("在{genre}世界中，一场关键冲突正在酝酿。"),
          "stakes": "失败意味着失去最重要的东西。",
          "keyFactions": ["主角阵营", "对立势力", "中立观察者"]
        },
        "atmosphereDetails": "整个世界弥漫着紧张与不确定的气息。",
        "geography": [
          { "name": "主场景", "type": "neutral", "description": "故事起点", "atmosphere": "表面平静，暗藏危机", "notableFeatures": ["核心地标"] },
          { "name": "风险地带", "type": "dangerous", "description": "危险区域", "atmosphere": "压抑", "notableFeatures": ["危险标记"] },
          { "name": "安全角落", "type": "safe", "description": "暂时庇护所", "atmosphere": "相对安宁", "notableFeatures": ["休憩点"] }
        ],
        "factions": [
          { "name": "主角阵营", "type": "ally", "description": "与主控角色立场相近的力量", "agenda": "追求真相", "keyMembers": ["主控角色"], "relationToPlayable": "直接关联" },
          { "name": "对立势力", "type": "enemy", "description": "阻挠主角目标的力量", "agenda": "隐藏真相", "keyMembers": ["核心对手"], "relationToPlayable": "敌对" }
        ],
        "rules": [
          { "key": "推进约束", "description": "每一轮行动都必须推动任务状态发生变化。", "priority": "high" },
          { "key": "信息代价", "description": "获取关键信息需要付出代价。", "priority": "medium" }
        ],
        "keyEvents": [format!("故事开始前，{headline}已经发生。")],
        "worldSecrets": ["世界隐藏着一个尚未暴露的真相。"]
      },
      "playableActor": {
        "name": "主控角色",
        "role": "局中人",
        "biography": format!("{brief}。角色身处世界核心漩涡。"),
        "motivation": {
          "primaryGoal": "揭开真相",
          "hiddenGoals": ["寻找答案"],
          "fears": ["失去重要之人"],
          "values": ["真相", "责任"]
        },
        "relationshipHints": ["与关键角色存在未解纠葛"],
        "initialResources": [],
        "tags": ["可塑", "有目标"],
        "initialStatus": { "health": "正常", "mood": "紧张", "condition": [] },
        "secrets": ["知道某个不该知道的事"]
      },
      "supportingActors": [
        {
          "name": "关键对手",
          "role": "阻力来源",
          "biography": "掌握主线冲突另一端的重要线索。",
          "relationshipWithPlayable": "立场对立",
          "agenda": "阻止主角达成目标",
          "initialLocation": "主场景",
          "knownFacts": ["风险地带留有主角正在追寻的线索"],
          "secrets": ["知道一个关键秘密"],
          "relationshipHints": ["与主控角色存在明确利益冲突"],
          "initialResources": [],
          "tags": ["强势", "有隐藏动机"]
        }
      ],
      "locations": [
        {"name":"主场景","description":"故事起点","connections":["风险地带","安全角落"]},
        {"name":"风险地带","description":"可以调查线索的区域","connections":["主场景"]},
        {"name":"安全角落","description":"暂时庇护所","connections":["主场景"]}
      ],
      "initialQuest": {
        "name":"先确认第一轮最值得推进的冲突","description":"向关键角色询问可以调查的地点",
        "objectives":[{"id":"opening_clue","kind":"TALK","targetName":"关键对手","description":"听到风险地带的线索","requiredReplyText":"风险地带"}],
        "nextQuest":{"name":"前往风险地带","description":"按线索到达风险地带",
          "objectives":[{"id":"reach_location","kind":"TRAVEL","targetName":"风险地带","description":"到达风险地带"}],
          "nextQuest":{"name":"调查风险地带","description":"检查该处留下的线索",
            "chapter":{"question":"这里留下了什么可供核对的材料？","resolution":"找到一张写有交接地点的纸片；纸上内容仍需向有关人物核实。","nextHook":"询问纸片上的交接地点。"},
            "objectives":[{"id":"inspect_location","kind":"INSPECT","targetName":"风险地带","description":"观察风险地带",
              "authoredFinding":{"id":"handover-note","title":"交接纸片","content":"墙角的纸片上写着：下次交接在安全角落，只带空信封。"}}]}}
      },
      "initialState": {
        "location": "主场景",
        "task": "先确认第一轮最值得推进的冲突",
        "taskContext": "故事开端需要明确最紧迫的目标。",
        "initialItems": [],
        "resources": [],
        "flags": { "source": "draft-template" }
      },
      "actionTemplates": [],
      "payloadSchema": {
        "ACTOR": { "attributes": [] },
        "ITEM": { "attributes": [] }
      }
    })
}

fn build_worldbuilding_brief(
    history: &[WorldbuildingDialogueMessageDto],
    user_message: &str,
) -> String {
    let mut parts = history
        .iter()
        .filter(|message| message.role.trim().eq_ignore_ascii_case("user"))
        .map(|message| message.content.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>();
    let current_message = user_message.trim();
    if !current_message.is_empty() {
        parts.push(current_message.to_string());
    }
    parts.join("\n")
}

fn sanitize_worldbuilding_history(
    history: &[WorldbuildingDialogueMessageDto],
) -> Vec<WorldbuildingDialogueMessageDto> {
    history
        .iter()
        .filter_map(|message| {
            let role = message.role.trim().to_lowercase();
            let content = message.content.trim();
            if content.is_empty() {
                return None;
            }
            match role.as_str() {
                "user" | "assistant" => Some(WorldbuildingDialogueMessageDto {
                    role,
                    content: content.to_string(),
                }),
                _ => None,
            }
        })
        .collect()
}

/// The gameplay designer receives the conversation, never the world author's
/// JSON wrapper or its entity/initial-state output instructions.
fn build_blueprint_dialogue(
    history: &[WorldbuildingDialogueMessageDto],
    user_message: &str,
) -> Vec<Value> {
    let mut dialogue = sanitize_worldbuilding_history(history)
        .into_iter()
        .map(|message| json!({"role":message.role,"content":message.content}))
        .collect::<Vec<_>>();
    dialogue.push(json!({"role":"user","content":user_message}));
    dialogue
}

fn parse_optional_json_object(raw: Option<&str>) -> Option<Value> {
    raw.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        serde_json::from_str::<Value>(trimmed)
            .ok()
            .filter(|value| value.is_object())
    })
}

fn world_seed_prompt_contract() -> &'static str {
    r#"初始可玩世界的结构合同（写入 worldDraft；直接生成世界时写入根对象）：
- locations 是具体可到达的场景数组，至少提供能支撑剧情的几个场景；每项 {name,description,connections:[其他场景名],unlocked:true|false}。名称唯一，connections 表示双向实际路线；全部场景须经路线连接开场地点。world.geography 可保留宏观地理，不能替代 locations。
- initialState.location 必须精确引用某个已解锁场景。supportingActors 每人必须有 initialLocation 精确引用场景，勿把异地角色都放在主角旁边。
- 同一待调查物件/材料在开场、地点描述、NPC完整说法与调查目标中的指代和位置要一致：主角在甲地时“眼前这盒”不能又无说明地成为乙地待查的同一盒。若是不同相似物、远处可见、旧说法或人物误信，明确对象/时点/说法归属，不替人物把猜测当世界事实。普通背景物无需逐件建实体。TRAVEL只移动人物，不能靠“带过去”补造持有、取物或搬运权限；让目标在真实可调查地点已有，或只承诺现有规则确能完成的转移。
- initialQuest 为 {name,description,objectives:[{id,kind,targetName,description,requiredReplyText?,authoredFinding?,toolAction?}],chapter?:{question,resolution,nextHook,answer?},unlockLocations:[场景名],nextQuest?:同结构}。initialState.task 必须等于 initialQuest.name。
- 建世界时只写第一章：initialQuest 是一项任务，nextQuest 写 null；objectives 2 至 4 步有序且可完成的小目标，例如交谈获得线索 → 到达线索地点 → 观察地点，名称与目标 id 唯一。后面的章节在游玩时按玩家的进度一章一章续写，不在这里预写；还没揭开的谜底与后面才查到的材料可以放进 world.answerPlan，第一章不要提前写进调查材料、问题或答案。不要只有“追寻真相”等无法验证的大目标，也不要让整章只能聊天。
- kind 只允许 TALK、TRAVEL、INSPECT。TALK.targetName 是某个 supportingActor.name；TRAVEL.targetName 是地点名；INSPECT.targetName 是本任务名（检查任务）或地点名（观察地点）。不要写数据库 ID。
- 获取线索的 TALK 目标先写该 NPC 自己的 knownFacts，再从其中一条原文逐字复制连续短语到 requiredReplyText（最多32字，如“接收簿”）；这里是创作时的引用绑定，不可改写成语义相似的另一句话。人物后续对白可以自然表达。本人不知道的事不能成为必说线索，worldSecrets 或别人的事实不能代替本人知识。knownFacts 必须是平铺字符串数组，每条≤512字。第一项交谈目标应为开场同地可交谈角色。
- unlockLocations 只能引用已存在且有路线的场景，可先设 unlocked:false，完成当前任务才解锁。后续任务目标需能够在前序步骤解锁后到达。公开任务描述不能泄露 NPC 私密动机或世界谜底。
- 整条初始任务链至少安排一处真正有产出的地点 INSPECT。需要得到具体材料的每项调查，必须在该目标上写 authoredFinding:{id,title,content}，完整给出届时能观察到的材料/痕迹（id≤100字、title≤120字、content≤1200字）。含发现的任务必须有 chapter:{question,resolution,nextHook}（分别≤300/1200/500字），有 chapter 的任务也必须有真实 finding，最后一个目标须为调查或交谈。chapter 可归纳本任务调查材料及固定前序任务实际取得的材料，不能借未来任务定义提前获得发现。带 authoredFinding 的 INSPECT 只能绑定地点，不能绑定任务自身；汇总答案由 chapter.answer 给出，不再造“回答问题”等 TASK 调查或重复的 final-answer 发现。只有实际完成调查才揭示材料，完成整项任务才给出阶段结局；公开任务及目标描述也不得提前写出编号、姓名等未取得的具体值，可写“已取得的编号”，不能将具体值提前写进 assistantReply、开场或地点描述。
- 发现只表示观察到了材料，不保证材料所述为真；人物原话也不能写成已证实世界真相。日常题材里由所见作出的判断很自然，但要写成角色的判断而不是事实：写「水边没见到蹄印，看样子羊群这两天没往这边来」，不写「没有蹄印，说明羊群没被赶过来」；没看到某样东西，只能说没看到。结局只归纳到本任务完成时实际取得的本章与前序材料，保留原范围；nextHook 是未验证线索。不要承诺无规则支持的修复、换零件、测量数值、获得物品或系统恢复；单纯扣资源的工具动作不会自动产生这些结果。新发现 id/内容不重复，不允许在 authoredFinding/chapter 中夹带状态修改字段。
- 章节调查承诺得到编号、姓名、书名、数量等具体内容时，给 chapter 增加 answer:{version:1,questionId?:计划问题id,status:"ANSWERED"|"PARTIAL",values:[{key,label,value,findingId,quote}],remainingUnknowns:[文字]}。values 1至8项，value必须是实际具体值并逐字位于quote（直接从quote里摘词，不改写、不加字：quote「灶台边地上有个浅口食盆」时value可写「浅口食盆」，不能写「厨房灶台边的食盆」），quote逐字引用本章或固定前序任务的 INSPECT authoredFinding.content；前序引用只声明依赖，运行时须先实际完成该前序调查，不能创建时当作已取得。不是“编号写全了”“可以看见书名”等承诺。ANSWERED无剩余未知；PARTIAL明确列出还缺什么。回答范围是观察材料所载内容，不等于材料讲的事真实发生；TALK不能代替调查材料，不要求重复调查前章材料。
- 对围绕固定谜底、编号或归属展开的世界，在 world.answerPlan 保存有界私有计划：{version:1,questions:[{id,question,values:[{key,label,value}],materials:[{id,title,content,locationName}]}]}。问题最多8个、每个答案字段最多8个、揭示材料最多12份；id/key最多80字，label最多100字，value最多500字，question最多300字，材料title/content最多120/1200字。locationName引用已有地点，每个具体值必须逐字出现在至少一份材料中。创作时固定实际答案与全文材料，后续不能临时改号或补造对应关系。它不进入NPC知识、开场或公开描述，也不是玩家已知事实。
- 章节回答某个计划问题时，在answer加questionId引用它，并原样使用该question；value/label及被引用材料的id/title/content/地点必须与固定计划完全一致。ANSWERED必须覆盖该问题全部字段，PARTIAL只陈述取得的部分及未知。每项值须绑定本章可执行 INSPECT 或固定前序任务实际取得的 INSPECT 材料及逐字quote；例如前章 PARTIAL 取得 A，后章新增 B 后用原 findingId 引用 A 并给出 ANSWERED A+B。私有答案本身不能直接当公开证据，也不能以无 answer 的结局文字替代结构化答案。无关旁支允许不关联questionId；不得借此改写或绕过已有固定答案。没有写 world.answerPlan 时，所有 answer 都不要写 questionId；写了 questionId，就必须在 world.answerPlan.questions 中有同 id 的问题。
- 若调查需要使用已有工具，给该地点 INSPECT 增加 toolAction:{actionId,itemKey}，并定义它实际产生的 authoredFinding 和所在任务的 chapter。itemKey 必须是玩家真实初始物品 key，actionId 必须是合法 ITEM/use_item 动作的具体展开 ID（如模板 scan_{itemKey} 对 scanner 的 ID 为 scan_scanner），不能保留占位符或使用宿主资料查看 ID。仅绑定低/中难度、没有独立事件门槛的确定性工具调查；不能用预设发现跳过风险或事件。目标地点仍由 targetName 指定，使用地点与成本均参与初始可达性及累计预算预检。普通观察、查看工具资料或其他物品使用不能完成该目标。
- 工具发现可以是明确预设的纸面/屏幕/样本观察结果，应说明读数或材料的局限；它不会自动修改设备状态，也不是连续物理模拟。若要玩家实际取物、修理或使供水恢复，不能仅写一句发现/结局替代未定义的效果。任务名称及描述只承诺已定义目标确实能完成的事。
- actionTemplates 必须让每种任务目标实际可操作。TALK 必须有针对人物的 INTERACT 模板：targetEntityType:"ACTOR"、intent:"talk"、SAME_LOCATION、isDialogueAction:false。SELF 的 dialogue 只是自由输入，不能完成指定 NPC 的 TALK；engage 也不能替代交谈。地点 INSPECT 必须有 INTERACT 模板：targetEntityType:"LOCATION"、intent:"inspect"或"inspect_location"、SAME_LOCATION，实际绑定该地点；两种意图均受宿主支持，有本轮玩法蓝图时必须原样采用其中的值，不按示例改写。SELF 的 observe（包括泛观察、回忆或翻阅个人档案）不算地点调查，不能代替任务 INSPECT。LOCATION / travel 只用于移动，不能代替观察。
- 通用交谈、调查、移动各定义一份带 {targetKey}/{targetName} 占位符的模板，系统会展开到所有符合条件的对象。只改 id/name 为某人某地不会限制目标，不要按人物/地点复制相同通用模板，避免重复和歧义；真正特例必须用实际条件区分。完整示例展示这些模板和特定工具动作。
这些字段必须由本轮实际草案提供；缺少地点位置或可完成目标时 readyToCreate 必须为 false。"#
}

fn world_property_prompt_contract() -> &'static str {
    r#"## 可执行的属性与物品合同
- 根据这个世界的身份、玩法与风险，设计少量有意义的人物状态属性、带题材特性的初始随身物品，以及实际消耗/恢复这些资源的可用动作。选择属于本世界的变量与物品，不要给所有世界套同一组 RPG 数值、饮品或恢复道具；用户明确约束优先。
- payloadSchema.ACTOR/ITEM.attributes 每项必须有唯一稳定 key、中文 name、type(number/text/enum/boolean)，可有合法 default/min/max；enum 使用 values 数组，不用 options。
- 所有人物的 stats 或 attributes 必须只用已声明的 key，初始值符合类型/范围；名字只用于显示。不要再一处写 stamina、另一处写体力。schema default 只用于创建时缺省，不代表每轮恢复。ITEM 是所有物品共用的 schema，只有适用于每件物品的属性才可设置 default；仅某类物品适用的特性应省略全局 default，并只填在相应物品的 attributes 中，不能给扳手、垫片也填上氧气瓶容量。
- playableActor.initialResources、配角 initialResources 和 initialState.initialItems 只放明确随身物品对象：{key:稳定标识,name,quantity:正整数,description,tags:[],attributes:{已声明的物品属性key:值}}；initialState.initialItems 归主角，不可同时指定别的拥有者或地点。货币、体力等数值放人物属性，不能混入物品数组。quantity 是库存内置字段，不再放进 ITEM.attributes 或 stats。
- 动作前置条件 PLAYER_RESOURCE_GTE 的 resource 和数值 effects 的 resource 必须引用 ACTOR 中 number 属性的 key；value 非负，amount 为正整数。PLAYER_ATTRIBUTE_IS 的 attribute 必须引用已声明 key；number 等值用数值 value，text/enum 用 status 字符串，boolean 用 status 为 "true" 或 "false"。
- PLAYER_RESOURCE_GTE、CONSUME_RESOURCE、RESTORE_RESOURCE 当前只读取/结算玩家人物属性，即使动作目标是工具也如此。为同一份可消耗资源明确唯一拥有者，不要又在工具属性中镜像一份不会随结算更新的数值；若设计的是人物携带电源，就只在玩家 stats 保存余量，工具保存静态特性。不同主体的独立属性可以同名，不能把 schema default 给所有 NPC/物品补成同一工具的电量。
- PLAYER_HAS_ITEM 的 itemKey 只引用玩家初始物品的 key 或唯一名称；它只表示背包里持有某件工具，不限制本次选中的目标。对某个物品执行使用并消耗、同时恢复人物资源的 ITEM 动作，必须另用 {type:"TARGET_ITEM_IS",itemKey:"该物品的稳定key"} 或 {type:"TARGET_HAS_TAG",tag:"对应物品实际具备的非空标签"} 限定本次目标。TARGET_ITEM_IS 仅用于 ITEM 动作。不能把“持有气瓶”当成“正在使用气瓶”，否则会错误地让所有物品都恢复氧气。通用丢弃类仅 CONSUME_ITEM 动作不要求绑定某一种物品。
- 随身 ITEM 动作不要使用 SAME_LOCATION：物品的拥有关系不是地点关系，该条件会使随身工具不可用。工具调查的实际地点由 INSPECT.targetName 与 toolAction 绑定校验；ITEM 模板使用持有、目标物品和资源条件。
- 资源 effects 只使用 CONSUME_RESOURCE/RESTORE_RESOURCE；消耗物品只在 ITEM 动作中使用 {type:"CONSUME_ITEM",amount:正整数}，不得带 resource，只消费本次选定且拥有的物品。不要输出 SET_FLAG 或任意未支持效果。初始资源与行动条件/累计成本必须足够完成主线目标；不能依赖未定义或无法执行的恢复动作。不能为迎合剧情而虚构有效动作：不支持的动作定义会在创建前报错，题材特色须用当前支持的条件与效果表达。"#
}

// Prompt-only reference. Never merge this example into an authored draft or runtime world.
const WORLDBUILDING_EXAMPLE: &str = include_str!("worldbuilding_example.json");
/// 第二个示例题材、行动、工具和答案类型都与第一个完全不同（找回走失的小羊，靠声音与蹄印，
/// 答案是去向与地点而非编号）。只有一个“记录站”示例时，生成的世界反复落到档案、登记、编号与检验灯上。
/// 两个示例都是固定文本，位于系统提示前部，可被前缀缓存，额外开销很小。
const WORLDBUILDING_EXAMPLE_PASTURE: &str = include_str!("worldbuilding_example_pasture.json");

fn worldbuilding_example_prompt() -> String {
    format!(
        "## 两个完整可执行结构示例（只借鉴字段与关联，不复制题材）\n\
下面两个完整 worldDraft 都展示人物原文锚点、固定答案计划、前章 PARTIAL 与后章累积 ANSWERED、通用动作和单一资源归属。后章直接引用前章材料，不重复调查；公开目标不含未取得的值，玩家资源仅在自己的 stats 初始化，不设全体 ACTOR 的 default。它们通过本地创建预检，但只是虚构创作示例，不是用户世界的默认值或事实。\n\
两个示例的题材、地点、职业、工具、调查方式和答案类型完全不同（一个核对纸签编号，一个循声找走失的小羊），说明同一结构可以承载任何题材。按用户的想法从头设计题材、名字、人物知识、属性、工具、材料与任务：不要沿用任一示例的记录站、牧场、编号、登记、纸签、检验灯、铜哨等内容；答案也不必是编号或日期，可以是方向、地点、人物、物品、气味、颜色、原因等用户题材里自然会追问的东西。没有工具玩法时不用照搬工具。\n\
示例一：\n{WORLDBUILDING_EXAMPLE}\n\n示例二：\n{WORLDBUILDING_EXAMPLE_PASTURE}"
    )
}

fn build_worldbuilding_dialogue_system_prompt(
    base_system_prompt: Option<&str>,
    base_user_prompt: &str,
) -> String {
    format!(
        r#"{base}

## 平台创作偏好
以下已发布提示保留设定、风格及非冲突偏好。旧输出结构、至少五动作、所有数组非空、固定 engage 或 enum.options 均由后面的当前宿主合同取代；不修改已存配置。
{task}

## 当前任务：世界共创
你是合作编剧，主动提出具体人物、场景和可执行的小目标。根据用户题材创作，不要求所有世界都有阴谋。一次最多问一个关键问题，信息足够就完成草案，不反复追问。
每轮只输出一个 JSON 对象：
{{"assistantReply":"面向玩家的自然中文回复","readyToCreate":false,"missingFields":[],"worldDraft":{{}}}}
assistantReply 不谈 JSON/schema/字段等技术术语，只说明公开设定、用户已知人物及开场目标。不要泄露秘密、隐藏议程、未触发发现或谜底，即使玩家直接追问也保留探索空间。
worldDraft 必须是实际的非空完整对象。保留本轮未修改的用户设定，修订时同步更新所有引用；不能只在回复中叙述、返回字符串或把示例当默认草案。

## 草案组成
- meta: 题材 genre、语言等元数据。
- world: name（具体名称）、summary、tone、background、timeScale、coreConflict。coreConflict 含 description/history/stakes/keyFactions。geography 和 factions 提供实际地点和群体；rules/keyEvents/worldSecrets 按需，可为空。秘密在草案中保存但不在公开回复中透露。
- playableActor: name/role/biography/motivation、species/bodyForm/currentForm/desiredForm/selfConcept、tags、initialStatus、stats、initialResources。身份愿望直接写入身份字段；stats 使用本世界已声明属性，物品按下面统一合同填写。
- supportingActors: 至少一人，每人 name/role/biography/agenda/initialLocation/knownFacts；独立议程可以是日常动机。本人知识、公开资料、未知与秘密分清。
- locations、initialQuest、initialState 按下方可执行合同填写；initialState 必须有 location/task/taskContext/resources/flags，数值资源放人物属性。taskContext 是玩家进入世界读到的第一段文字：先用一两句写此刻身在何处、眼前有什么、为什么要做这件事（只写开场已知、可见的内容，与地点描述和人物资料一致，不提前透露调查结果），最后一句点出眼下第一件事。本轮提供了固定 worldSkillBlueprint 时，省略 worldSkillBlueprint、payloadSchema、actionTemplates，宿主会逐值绑定已确认规则后检查和审核完整草案；不能输出空对象或自行修改规则。只有未提供玩法蓝图时才自行填写 payloadSchema、actionTemplates。

{initial_graph}

{property_contract}

{example}

## 提交前逐项对照实际草案
1. 每项 TALK 的短锚点逐字存在于目标本人 knownFacts，不能凭改写或他人知识满足绑定。
2. 每个承诺具体调查结果的 INSPECT 绑定真实地点并自带 authoredFinding；chapter.answer 汇总本章及已完成前序任务实际材料，保留未解字段，不另造任务自身调查。区分人物说法与可观察内容，不把缺少记录扩大为从未发生，也不在公开目标提前泄露具体值。
3. 所有引用、路线、工具展开 ID、目标条件、累计资源都可执行；没有按人物/地点重复定义同一通用动作，也没有给同一资源造不结算的副本。
4. readyToCreate=true 仅在完整草案满足全部合同后；否则 false，missingFields 列最多三项关键缺口。任何缺项都由本轮实际草案补齐，不能依赖系统填入示例。"#,
        base = base_system_prompt.unwrap_or("你是叙事模拟器的世界共创助手。"),
        task = base_user_prompt,
        initial_graph = world_seed_prompt_contract(),
        property_contract = world_property_prompt_contract(),
        example = worldbuilding_example_prompt(),
    )
}

fn build_worldbuilding_dialogue_user_prompt(
    world_name: &str,
    genre: &str,
    current_draft: Option<&Value>,
    review_findings: &[Value],
    user_message: &str,
) -> String {
    let draft_text = current_draft
        .map(|value| value.to_string())
        .unwrap_or_else(|| "null".to_string());
    let diagnostics = current_draft
        .filter(|draft| draft.is_object())
        .map(collect_missing_world_fields)
        .unwrap_or_default();
    let mut revision_feedback = if diagnostics.is_empty() {
        String::new()
    } else {
        format!(
            "\n当前草案的本地创建检查（请按当前用户要求修订，不自动填入示例）：{}\n",
            serde_json::to_string(&diagnostics).unwrap_or_default()
        )
    };
    if !review_findings.is_empty() {
        revision_feedback.push_str(&format!(
            "\n上一轮作者核验对当前草案指出的具体问题（path 指向草案字段，quote 是被指出的原文，reason 是理由；\
             修订时逐条处理；玩家只看到了概括说明，回复里不要复述材料原文或未来章节内容）：{}\n",
            Value::Array(review_findings.to_vec())
        ));
    }
    let theme_note = example_theme_note(current_draft, user_message);
    // 只传占位名「新世界」时模型会原样抄进 world.name，建出来的世界只能截简介当名字
    // （草原世界叫「十二岁的放羊孩子小禾独自」）。草案还没有真名时明确请它起一个。
    let drafted_name = current_draft
        .and_then(|draft| draft.pointer("/world/name"))
        .and_then(Value::as_str)
        .filter(|name| !is_placeholder_world_name(name));
    let name_line = if is_placeholder_world_name(world_name) && drafted_name.is_none() {
        "世界名：尚未命名。请按题材和基调在 world.name 起一个2–8字的具体名称（像书名或地名），不要写「新世界」这类占位词".to_string()
    } else {
        format!("世界名：{}", drafted_name.unwrap_or(world_name))
    };
    // 「按这些问题修正」时作者每轮都整份重写（风脊站 6600 多字），结尾括号写错，改动落不到原处，
    // 同一问题连报五轮。这种轮次只写要改的部分，宿主按当前草案深合并。
    let closing = if current_draft.is_some()
        && user_message.trim_start().starts_with(world_gameplay_design::FIX_ONLY_REVISION_PREFIX)
    {
        "这一轮只修正上面列出的问题：worldDraft 只写需要改动的顶层部分及其中改动的字段（例如只改第一章就只写 initialQuest.chapter，未改的 objectives、nextQuest 省略），没写的部分宿主按当前草案原样保留；不要整份重写。"
    } else {
        "请继续和用户共创世界，并返回更新后的完整 worldDraft。"
    };
    format!(
        "{name_line}\n题材：{genre}\n当前世界草案：{draft_text}\n{revision_feedback}{theme_note}\n本轮用户输入：{}\n\n{closing}",
        user_message.trim()
    )
}

/// 用户题材与某个内置示例相近时（例如「草原上放羊」对上牧场示例），模型会连核心事件一起照搬
/// （真实587：又是「走失的小羊羔」+ 循蹄印找去向）。题材本身是用户要的，不能回避；
/// 这里只在还没有任务草案的首轮点名那个示例的核心事件，要求换一个。不进入固定系统提示，不影响前缀缓存。
const EXAMPLE_THEMES: &[(&[&str], &str)] = &[
    (&["档案", "登记", "记录站", "编号", "纸签", "资料室"],
        "示例一的核心事件是「按纸签编号核对登记簿、用检验灯读出褪色字迹」"),
    (&["牧", "羊", "草原", "放牧"],
        "示例二的核心事件是「循声音和蹄印找回走失的小羊、答出它的去向」"),
];

fn example_theme_note(current_draft: Option<&Value>, user_message: &str) -> String {
    if current_draft.and_then(|draft| draft.get("initialQuest")).is_some_and(Value::is_object) {
        return String::new();
    }
    let events: Vec<&str> = EXAMPLE_THEMES
        .iter()
        .filter(|(words, _)| words.iter().any(|word| user_message.contains(word)))
        .map(|(_, event)| *event)
        .collect();
    if events.is_empty() {
        return String::new();
    }
    format!(
        "\n题材提醒：用户的题材与内置示例相近。{}。保留用户要的题材，但开局事件、要追问的问题、线索类型和答案都换成别的，不要再写这个核心事件或它的变体；同一题材里还有很多别的日常事、麻烦和小秘密可写。\n",
        events.join("；")
    )
}

/// Both response modes validate authored data before using any template defaults.
#[cfg(test)]
fn finalize_worldbuilding_dialogue_response(
    content: &str,
    working_draft: Value,
    current_draft: Option<&Value>,
) -> WorldbuildingDialogueTurnDto {
    finalize_worldbuilding_dialogue_with_audit(content, working_draft, current_draft).0
}

/// 答案 value / quote / 计划值与材料原文之间的本地修整（只换成材料里逐字存在的原句，不新增说法）。
fn repair_answer_quotes(draft: &mut Value) {
    use crate::services::world_answer_plan as plan;
    let requoted = plan::repair_quotes_from_values(draft);
    let chapter = plan::align_chapter_values_to_quotes(draft);
    let aligned = plan::align_answer_values_to_quotes(draft);
    if requoted + chapter + aligned > 0 {
        log::warn!("共创答案与材料原句不一致：quote 抄错 {requoted} 处、答案值改写 {chapter} 处、计划值改写 {aligned} 处，已换成材料原句后照常校验");
    }
}

fn finalize_worldbuilding_dialogue_with_audit(
    content: &str,
    working_draft: Value,
    current_draft: Option<&Value>,
) -> (
    WorldbuildingDialogueTurnDto,
    Option<WorldbuildingCallFailure>,
) {
    match extract_json_payload(content) {
        Ok(mut payload) => {
            if let Some(draft) = payload.get_mut("worldDraft").filter(|draft| draft.is_object()) {
                let hoisted = hoist_misplaced_draft_keys(draft);
                if hoisted > 0 {
                    log::warn!("共创草案有 {hoisted} 个键因括号错位落在下一层，已原样挪回后照常校验");
                }
                let requoted = crate::services::world_answer_plan::repair_quotes_from_values(draft);
                if requoted > 0 {
                    log::warn!("共创章节答案有 {requoted} 处 quote 抄错字，已换成逐字出现在材料中的答案值后照常校验");
                }
                let aligned = crate::services::world_answer_plan::align_answer_values_to_quotes(draft);
                if aligned > 0 {
                    log::warn!("共创答案值有 {aligned} 处轻微改写，已在本地换成章节引用的材料原句后照常校验");
                }
                let dropped = crate::services::world_answer_plan::drop_question_ids_without_plan(draft);
                if dropped > 0 {
                    log::warn!("共创草案没有解答计划，已去掉 {dropped} 个悬空的章节 questionId 后照常校验");
                }
            }
            let has_draft = authored_dialogue_draft(&payload).is_some();
            let claims_ready = payload.get("readyToCreate").and_then(Value::as_bool) == Some(true);
            let clarifying = !has_draft && is_clarifying_turn(&payload);
            let turn = parse_worldbuilding_dialogue_response(payload, working_draft, current_draft);
            let failure = ((!has_draft && !clarifying) || (claims_ready && !turn.ready_to_create))
                .then_some(WorldbuildingCallFailure::Output);
            (turn, failure)
        }
        Err(_) if close_unbalanced_json_tail(content).is_some() => {
            let (closed, added) = close_unbalanced_json_tail(content).expect("checked above");
            log::warn!("共创 JSON 正常结束但末尾缺少 {added} 个闭合符号，已在本地补全后照常校验");
            finalize_worldbuilding_dialogue_with_audit(&closed, working_draft, current_draft)
        }
        Err(_) if drop_extra_json_tail(content).is_some() => {
            let (complete, dropped) = drop_extra_json_tail(content).expect("checked above");
            log::warn!("共创 JSON 已完整结束，末尾多出 {dropped} 个闭合符号，已在本地去掉后照常校验");
            finalize_worldbuilding_dialogue_with_audit(&complete, working_draft, current_draft)
        }
        Err(_) => {
            // Raw output may contain unpublished secrets or partial internal fields.
            // Preserve it only in the call audit, never expose it as a chat reply.
            let mut turn = incomplete_worldbuilding_turn("", current_draft);
            turn.assistant_reply = "模型已返回，但世界草案格式不完整，暂时不能创建。已有草案与玩法蓝图已保留；你可以再次发送修订要求，本轮不会自动重试。".into();
            (turn, Some(WorldbuildingCallFailure::Json))
        }
    }
}

/// 深层嵌套的完整草案偶尔在结尾少写一两个 `}`/`]`（真实调用 533：5238 字内容完整，只缺最后一个 `}`）。
/// 仅当整段是一个 JSON 对象、所有字符串已闭合、括号从未错配、且只是结尾缺少至多 3 个闭合符号时，
/// 按顺序补全并返回补全后的文本与补了几个。不改任何内容；补全结果仍走完整的草案校验与审核。
/// 长度截断等非正常结束在适配器层已判为失败，不会到达这里。
fn close_unbalanced_json_tail(content: &str) -> Option<(String, usize)> {
    let text = content.trim();
    if !text.starts_with('{') {
        return None;
    }
    let mut stack = Vec::new();
    let (mut in_string, mut escaped) = (false, false);
    for c in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                if stack.pop() != Some(c) {
                    return None;
                }
                if stack.is_empty() {
                    return None; // 已经闭合却解析失败：不是缺尾问题
                }
            }
            _ => {}
        }
    }
    if in_string || stack.is_empty() || stack.len() > 3 {
        return None;
    }
    let added = stack.len();
    let closed: String = text.chars().chain(stack.into_iter().rev()).collect();
    serde_json::from_str::<Value>(&closed).ok()?;
    Some((closed, added))
}

/// 与缺尾相反：整段对象已经完整结束，后面只多出至多 3 个 `}`/`]`（真实调用 718：5789 字草案
/// 结构完全正确，结尾多写一个 `}`）。只去掉这些多余符号，不改任何内容；结果仍走完整校验与审核。
fn drop_extra_json_tail(content: &str) -> Option<(String, usize)> {
    let text = content.trim();
    if !text.starts_with('{') {
        return None;
    }
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    values.next()?.ok()?.as_object()?;
    let end = values.byte_offset();
    let extra: Vec<char> = text[end..].chars().filter(|c| !c.is_whitespace()).collect();
    if extra.is_empty() || extra.len() > 3 || extra.iter().any(|c| !matches!(c, '}' | ']')) {
        return None;
    }
    Some((text[..end].to_string(), extra.len()))
}

const QUEST_LEVEL_KEYS: [&str; 6] = ["name", "description", "objectives", "unlockLocations", "chapter", "nextQuest"];
const DRAFT_LEVEL_KEYS: [&str; 6] = ["meta", "world", "playableActor", "supportingActors", "locations", "initialState"];

/// 深层嵌套里少写的 `}` 不一定在结尾（真实调用 611：第二章 answer 后少一个 `}`，结尾补全后
/// `nextQuest` 落进 chapter、`initialState` 落进 initialQuest）。只处理明确属于上一层的键：
/// 上一层还没有就原样挪回去，已有就丢掉下一层这份（它在下一层本就非法，多半是修订前草案
/// 合并留下的旧副本）。不改任何值；处理后照常完整校验。返回处理了几个键。
fn hoist_misplaced_draft_keys(draft: &mut Value) -> usize {
    fn hoist(from: &mut Value, to: &mut serde_json::Map<String, Value>, keys: &[&str], present: &[&str]) -> usize {
        let Some(from) = from.as_object_mut() else { return 0 };
        let mut moved = 0;
        for key in keys {
            if let Some(value) = from.remove(*key) {
                if !to.contains_key(*key) && !present.contains(key) {
                    to.insert((*key).to_string(), value);
                }
                moved += 1;
            }
        }
        moved
    }
    let Some(root) = draft.as_object_mut() else { return 0 };
    let present: Vec<&str> = DRAFT_LEVEL_KEYS.into_iter().filter(|key| root.contains_key(*key)).collect();
    let mut lifted = serde_json::Map::new();
    let mut moved = 0;
    let mut quest = root.get_mut("initialQuest");
    while let Some(current) = quest.filter(|q| q.is_object()) {
        if let Some(mut chapter) = current.get_mut("chapter").map(std::mem::take) {
            let keys = QUEST_LEVEL_KEYS.into_iter().filter(|key| *key != "chapter").collect::<Vec<_>>();
            moved += hoist(&mut chapter, current.as_object_mut().expect("checked object"), &keys, &[]);
            current["chapter"] = chapter;
        }
        moved += hoist(current, &mut lifted, &DRAFT_LEVEL_KEYS, &present);
        quest = current.get_mut("nextQuest");
    }
    root.extend(lifted);
    moved
}

/// 输入很模糊时，共创助手先追问一句是正常的共创步骤（真实调用546/550：「来一个有点神秘的小故事」
/// 后反问主角身份或神秘方向）。没有草案、没有声称可创建、且回复以问句结尾时按追问处理：
/// 只显示问题，不追加“未形成草案”的致歉，不列待调整项，也不记为失败。
fn is_clarifying_turn(payload: &Value) -> bool {
    if payload.get("readyToCreate").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let Some(reply) = payload.get("assistantReply").and_then(Value::as_str) else {
        return false;
    };
    let tail = reply.trim_end().trim_end_matches(|c: char| matches!(c, '”' | '"' | '」' | '）' | ')' | '…'));
    tail.ends_with('？') || tail.ends_with('?')
}

fn clarifying_worldbuilding_turn(question: &str, current_draft: Option<&Value>) -> WorldbuildingDialogueTurnDto {
    WorldbuildingDialogueTurnDto {
        assistant_reply: question.to_string(),
        ready_to_create: false,
        missing_fields: Vec::new(),
        world_draft: current_draft.cloned().unwrap_or_else(|| json!({})),
        authoring_review_id: None,
    }
}

fn incomplete_worldbuilding_turn(
    reply: &str,
    current_draft: Option<&Value>,
) -> WorldbuildingDialogueTurnDto {
    let notice = "这轮回复还没有形成可创建的世界草案，请让我重新整理。";
    let reply = reply.trim();
    WorldbuildingDialogueTurnDto {
        assistant_reply: if reply.is_empty() {
            notice.to_string()
        } else {
            format!("{reply}\n\n{notice}")
        },
        ready_to_create: false,
        missing_fields: vec!["可创建的世界草案".to_string()],
        // Never feed a synthetic complete template back as the next turn's authored draft.
        world_draft: current_draft.cloned().unwrap_or_else(|| json!({})),
        authoring_review_id: None,
    }
}

fn authored_dialogue_draft(payload: &Value) -> Option<&Value> {
    payload.get("worldDraft").filter(|draft| {
        draft.as_object().is_some_and(|object| {
            [
                "meta",
                "world",
                "playableActor",
                "supportingActors",
                "initialState",
                "locations",
                "initialQuest",
                "actionTemplates",
                "payloadSchema",
            ]
            .iter()
            .any(|key| object.contains_key(*key))
        })
    })
}

fn parse_worldbuilding_dialogue_response(
    payload: Value,
    _working_draft: Value,
    current_draft: Option<&Value>,
) -> WorldbuildingDialogueTurnDto {
    let reply = payload
        .get("assistantReply")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let Some(model_draft) = authored_dialogue_draft(&payload) else {
        if let Some(question) = reply.filter(|_| is_clarifying_turn(&payload)) {
            return clarifying_worldbuilding_turn(question, current_draft);
        }
        return incomplete_worldbuilding_turn(reply.unwrap_or_default(), current_draft);
    };

    // Check explicit author changes before recursive merge can conceal an empty
    // or partial schema. Omitted fixed rules are supplied by the host.
    let changed_rules = current_draft
        .and_then(|draft| draft.get("worldSkillBlueprint"))
        .is_some_and(|blueprint| {
            ["actionTemplates", "payloadSchema"].iter().any(|key| {
                model_draft
                    .get(*key)
                    .is_some_and(|value| Some(value) != blueprint.get(*key))
            })
        });

    // Merge only actual authored revisions. A default template must never append
    // its own nextQuest, inventory, people or secrets to a complete AI world.
    // Readiness validates exactly the draft returned to the create command.
    let mut world_draft = current_draft.cloned().unwrap_or_else(|| json!({}));
    merge_json_value(&mut world_draft, model_draft);
    // 修正轮作者只交回改动部分，材料原文不在其中；答案值与引用的本地修整要在合并后的完整草案上再做一次
    repair_answer_quotes(&mut world_draft);
    // 修订前的草案若带着括号错位留下的键，深合并会一直保留它们（真实 614 在 611 之后格式已正确，
    // 仍报「章节结果只能包含…」），合并后再整理一次。
    hoist_misplaced_draft_keys(&mut world_draft);
    let changed_blueprint = current_draft
        .and_then(|draft| draft.get("worldSkillBlueprint"))
        .is_some_and(|blueprint| world_draft.get("worldSkillBlueprint") != Some(blueprint));
    if let Some(blueprint) = current_draft.and_then(|draft| draft.get("worldSkillBlueprint")) {
        world_draft["worldSkillBlueprint"] = blueprint.clone();
    }
    // 助手带着半成品草案向玩家提问时，缺字段只是还没谈到，不是问题；列出「世界势力」等
    // 只会让玩家以为出错，且会把提问挤离回复末尾。下一轮的本地检查仍会把缺口告诉模型。
    let asking = is_clarifying_turn(&payload);
    let mut missing_fields = if asking { Vec::new() } else { collect_missing_world_fields(&world_draft) };
    if changed_blueprint || changed_rules {
        missing_fields.push("世界作者改写了本轮固定玩法蓝图，请明确修订后再创建".into());
    }

    let ready_to_create = payload
        .get("readyToCreate")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && missing_fields.is_empty();
    let mut assistant_reply = reply
        .unwrap_or("我已经更新了世界设定。请确认是否还需要调整。")
        .to_string();
    if !missing_fields.is_empty() {
        assistant_reply.push_str(&format!(
            "\n\n创建前还需要补充：{}。",
            missing_fields.join("、")
        ));
    }

    WorldbuildingDialogueTurnDto {
        assistant_reply,
        ready_to_create,
        missing_fields,
        world_draft,
        authoring_review_id: None,
    }
}

fn collect_missing_world_fields(world_draft: &Value) -> Vec<String> {
    let checks = [
        ("world.name", "世界名称"),
        ("world.summary", "世界简介"),
        ("world.background", "世界背景"),
        ("world.timeScale", "时间尺度"),
        ("playableActor.name", "主控角色名称"),
        ("playableActor.role", "主控角色身份"),
        ("playableActor.biography", "主控角色背景"),
        ("initialState.location", "开场地点"),
        ("initialState.task", "初始任务"),
        ("initialState.taskContext", "任务上下文"),
    ];

    let mut missing: Vec<String> = checks
        .iter()
        .filter_map(|(path, label)| {
            let value = value_at_path(world_draft, path)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty());
            if value.is_some() {
                None
            } else {
                Some((*label).to_string())
            }
        })
        .collect();
    if let Err(error) = world_blueprint::validate_world_binding(world_draft) {
        missing.push(error);
    }
    for (key, label) in [("geography", "世界地点"), ("factions", "世界势力")] {
        if !world_draft
            .get("world")
            .and_then(|world| world.get(key))
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
        {
            missing.push(label.to_string());
        }
    }
    if !world_draft
        .get("supportingActors")
        .and_then(Value::as_array)
        .is_some_and(|actors| {
            !actors.is_empty()
                && actors.iter().all(|actor| {
                    ["name", "role", "biography", "agenda"].iter().all(|key| {
                        actor.get(*key).is_some_and(|value| match value {
                            Value::String(text) => !text.trim().is_empty(),
                            Value::Object(fields) if *key == "agenda" => !fields.is_empty(),
                            _ => false,
                        })
                    })
                })
        })
    {
        missing.push("配角身份与独立议程".to_string());
    }
    let current_scene = world_draft
        .pointer("/initialState/location")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match prepare_world_seed(world_draft, current_scene, true) {
        Ok(seed) => {
            if let Err(error) = extract_transition_rules_from_draft(world_draft, &seed) {
                missing.push(error);
            }
        }
        Err(error) => missing.push(error),
    }
    if let Err(error) = default_entity_types_with_payload(world_draft) {
        missing.push(error);
    }
    if missing.is_empty() {
        if let Err(error) = validate_worldbuilding_runtime(world_draft) {
            missing.push(error);
        }
    }
    missing
}

fn validate_worldbuilding_runtime(world_draft: &Value) -> Result<(), String> {
    let payload = prepare_template_worldbook(Some(world_draft.to_string()))?;
    if !payload
        .world_seed
        .quests
        .iter()
        .any(|quest| quest.chapter.is_some())
    {
        return Err("至少一处有具体发现和阶段结局的地点调查".into());
    }
    let mut preview = crate::db::open_ephemeral_database()?;
    let genre = world_draft
        .pointer("/meta/genre")
        .and_then(Value::as_str)
        .unwrap_or("");
    create_worldbook_in_connection(&mut preview, payload, genre).map(|_| ())
}

fn value_at_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for key in path.split('.') {
        current = current.get(key)?;
    }
    Some(current)
}

const WHOLE_VALUE_KEYS: [&str; 2] = ["answer", "authoredFinding"];

fn merge_json_value(target: &mut Value, source: &Value) {
    match (target, source) {
        (Value::Object(target_map), Value::Object(source_map)) => {
            for (key, source_value) in source_map {
                // 章节解答与调查材料是整体：作者交回新的就整份替换。逐字段合并会留下作者已去掉的
                // questionId（风脊站：第一章改问本章能答的问题，旧 questionId 被合并保留，又连报五轮）。
                if WHOLE_VALUE_KEYS.contains(&key.as_str()) && source_value.is_object() {
                    let mut whole = source_value.clone();
                    // 合同版本号不是作者要改的内容，省略时沿用原值
                    if let (Some(version), None) = (target_map.get(key).and_then(|old| old.get("version")).cloned(), whole.get("version")) {
                        whole["version"] = version;
                    }
                    target_map.insert(key.clone(), whole);
                    continue;
                }
                match target_map.get_mut(key) {
                    Some(target_value) => merge_json_value(target_value, source_value),
                    None => {
                        target_map.insert(key.clone(), source_value.clone());
                    }
                }
            }
        }
        (target_val, source_val) => {
            // Explicit arrays (including []) and null clear an old value; omitted keys remain.
            *target_val = source_val.clone();
        }
    }
}

#[tauri::command]
pub fn delete_worldbook(state: State<'_, AppState>, worldbook_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    delete_worldbook_with_conn(&connection, worldbook_id)
}

pub(crate) fn delete_worldbook_with_conn(connection: &Connection, worldbook_id: i64) -> Result<(), String> {

    let exists: bool = connection
        .query_row(
            "SELECT COUNT(*) > 0 FROM Worldbook WHERE id = ?1",
            [worldbook_id],
            |row| row.get(0),
        )
        .map_err(|error| format!("查询世界失败：{error}"))?;

    if !exists {
        return Err(format!("世界 (id={worldbook_id}) 不存在"));
    }

    // 先删除世界技能（通过 WorldbookVersion → WorldSkillPack → WorldSkillModule 关联）
    connection
        .execute(
            r#"DELETE FROM WorldSkillModuleVersion WHERE moduleId IN (
            SELECT wsm.id FROM WorldSkillModule wsm
            JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
            JOIN WorldbookVersion wbv ON wbv.id = wsp.worldbookVersionId
            WHERE wbv.worldbookId = ?1
        )"#,
            [worldbook_id],
        )
        .map_err(|error| format!("删除世界技能版本失败：{error}"))?;

    connection
        .execute(
            r#"DELETE FROM WorldSkillModule WHERE packId IN (
            SELECT wsp.id FROM WorldSkillPack wsp
            JOIN WorldbookVersion wbv ON wbv.id = wsp.worldbookVersionId
            WHERE wbv.worldbookId = ?1
        )"#,
            [worldbook_id],
        )
        .map_err(|error| format!("删除世界技能模块失败：{error}"))?;

    connection
        .execute(
            r#"DELETE FROM WorldSkillPack WHERE worldbookVersionId IN (
            SELECT id FROM WorldbookVersion WHERE worldbookId = ?1
        )"#,
            [worldbook_id],
        )
        .map_err(|error| format!("删除世界技能包失败：{error}"))?;

    // NarrativeSegment 通过 nodeId 关联到 NarrativeNode
    connection
        .execute(
            r#"DELETE FROM NarrativeSegment WHERE nodeId IN (
            SELECT id FROM NarrativeNode WHERE worldbookId = ?1
        )"#,
            [worldbook_id],
        )
        .map_err(|error| format!("删除 NarrativeSegment 数据失败：{error}"))?;

    // WorldStateSchema 通过 worldbookVersionId 关联
    connection
        .execute(
            r#"DELETE FROM WorldStateSchema WHERE worldbookVersionId IN (
            SELECT id FROM WorldbookVersion WHERE worldbookId = ?1
        )"#,
            [worldbook_id],
        )
        .map_err(|error| format!("删除 WorldStateSchema 数据失败：{error}"))?;

    // 删除直接包含 worldbookId 的表
    let tables_with_worldbook_id = [
        "WorldbookVersion",
        "Actor",
        "SimulationEntityState",
        "SimulationRelation",
        "SimulationEntity",
        "SimulationState",
        "NarrativeNode",
        "MemoryEntry",
        "LlmCallLog",
        "NarrativeBranch",
        "WorldbookSnapshot",
        "AsyncTask",
        "PreparedContinuation",
        "WorldStateCheckpoint",
        "DirectorAuditLog",
        "WorldChronicle",
        "SimulationEvent",
        "WorldTurn",
        "WorldChapter",
        "WorldModel",
    ];

    for table in &tables_with_worldbook_id {
        connection
            .execute(
                &format!("DELETE FROM \"{table}\" WHERE worldbookId = ?1"),
                [worldbook_id],
            )
            .map_err(|error| format!("删除 {table} 数据失败：{error}"))?;
    }

    // 删除已建世界时仅解除 NovelImportJob 引用，保留本地小说拆解暂存缓存供独立清理
    connection
        .execute(
            "UPDATE NovelImportJob SET createdWorldbookId = NULL, updatedAt = CURRENT_TIMESTAMP WHERE createdWorldbookId = ?1",
            [worldbook_id],
        )
        .map_err(|error| format!("解除小说导入任务关联失败：{error}"))?;

    connection
        .execute("DELETE FROM Worldbook WHERE id = ?1", [worldbook_id])
        .map_err(|error| format!("删除世界失败：{error}"))?;

    Ok(())
}

fn chunk_string(content: &str, size: usize) -> Vec<String> {
    let chars = content.chars().collect::<Vec<_>>();
    chars
        .chunks(size.max(1))
        .map(|chunk| chunk.iter().collect::<String>())
        .collect()
}

/// 从 worldDraft rawDefinition 中提取 actionTemplates，构建 TransitionRules。
/// LLM 输出的 actionTemplates 字段经过 serde 反序列化为强类型结构。
pub(crate) fn extract_transition_rules_from_draft(
    raw_definition: &Value,
    seed: &WorldSeed,
) -> Result<TransitionRules, String> {
    let templates_value = raw_definition.get("actionTemplates");
    let actor_schema = parse_property_schema(
        raw_definition
            .pointer("/payloadSchema/ACTOR")
            .unwrap_or(&json!({})),
    )?;
    if let Some(value) = templates_value {
        let arr = value.as_array().ok_or("actionTemplates 必须是动作数组")?;
        let mut templates = Vec::new();
        let mut ids = std::collections::HashSet::new();
        for (index, item) in arr.iter().enumerate() {
            let path = format!(
                "actionTemplates[{index}]（{}）",
                item.get("id").and_then(Value::as_str).unwrap_or("无 id")
            );
            let mut template: crate::models::ActionTemplate = serde_json::from_value(item.clone())
                .map_err(|error| {
                    format!("{path} 定义无效：{error}；请使用已支持的条件与效果，不能静默丢弃动作")
                })?;
            if template.id.trim().is_empty()
                || template.name.trim().is_empty()
                || template.intent.trim().is_empty()
                || template.label_template.trim().is_empty()
                || !ids.insert(template.id.clone())
            {
                return Err(format!("{path} 缺少必要文本或动作 id 重复"));
            }
            for condition in &mut template.preconditions {
                let key = match condition.condition_type {
                    PreconditionType::PlayerResourceGte => condition.resource.as_ref(),
                    PreconditionType::PlayerAttributeIs => condition.attribute.as_ref(),
                    _ => None,
                };
                if matches!(
                    condition.condition_type,
                    PreconditionType::PlayerResourceGte | PreconditionType::PlayerAttributeIs
                ) {
                    let definition = key
                        .and_then(|key| resolve_property_definition(&actor_schema, key))
                        .ok_or_else(|| format!("{path} 前置条件引用未定义或有歧义的人物属性"))?;
                    if condition.condition_type == PreconditionType::PlayerResourceGte {
                        if definition.attr_type != PayloadAttributeType::Number
                            || condition
                                .value
                                .as_ref()
                                .and_then(|value| value.as_f64())
                                .is_none_or(|value| !value.is_finite() || value < 0.0)
                        {
                            return Err(format!("{path} 资源条件须引用数值属性并提供非负 value"));
                        }
                        condition.resource = Some(definition.key.clone());
                    } else {
                        let required =
                            match definition.attr_type {
                                PayloadAttributeType::Number => {
                                    let value = condition
                                        .value
                                        .clone()
                                        .or_else(|| {
                                            condition
                                                .status
                                                .as_deref()
                                                .and_then(|text| text.parse::<f64>().ok())
                                                .and_then(serde_json::Number::from_f64)
                                        })
                                        .ok_or_else(|| {
                                            format!("{path} 数值属性等值条件必须提供数值 value")
                                        })?;
                                    condition.value = Some(value.clone());
                                    Value::Number(value)
                                }
                                PayloadAttributeType::Boolean => {
                                    Value::Bool(match condition.status.as_deref() {
                                        Some("true") => true,
                                        Some("false") => false,
                                        _ => {
                                            return Err(format!(
                                                "{path} 布尔属性条件 status 只能是 true 或 false"
                                            ))
                                        }
                                    })
                                }
                                PayloadAttributeType::Text | PayloadAttributeType::Enum => {
                                    Value::String(condition.status.clone().ok_or_else(|| {
                                        format!("{path} 文字或枚举条件缺少 status")
                                    })?)
                                }
                            };
                        crate::services::world_properties::validate_attributes_patch(
                            &actor_schema,
                            &json!({definition.key.clone():required}),
                        )
                        .map_err(|error| format!("{path} 属性条件值无效：{error}"))?;
                        condition.attribute = Some(definition.key.clone());
                    }
                }
                if condition.condition_type == PreconditionType::TargetItemIs
                    && (template.kind != crate::models::ActionTemplateKind::Item
                        || condition
                            .item_key
                            .as_ref()
                            .is_none_or(|key| key.trim().is_empty()))
                {
                    return Err(format!(
                        "{path} 的 TARGET_ITEM_IS 仅限 ITEM 动作且必须提供非空 itemKey"
                    ));
                }
                if matches!(
                    condition.condition_type,
                    PreconditionType::PlayerHasItem | PreconditionType::TargetItemIs
                ) {
                    if let Some(reference) = condition.item_key.as_ref() {
                        let player_name = raw_definition
                            .pointer("/playableActor/name")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let matched = seed
                            .items
                            .iter()
                            .filter(|item| {
                                item.owner_name == player_name
                                    && (&item.key == reference || &item.name == reference)
                            })
                            .collect::<Vec<_>>();
                        if matched.len() != 1 {
                            return Err(format!(
                                "{path} 的 itemKey 未引用唯一的玩家初始物品：{reference}"
                            ));
                        }
                        condition.item_key = Some(matched[0].key.clone());
                    }
                }
            }
            for effect in &mut template.effects {
                if effect.effect_type == crate::models::ActionEffectType::ConsumeItem {
                    if template.kind != crate::models::ActionTemplateKind::Item
                        || effect.resource.is_some()
                        || effect.amount.is_none_or(|amount| amount <= 0)
                    {
                        return Err(format!("{path} 的 CONSUME_ITEM 仅限 ITEM 动作，amount 须为正整数且不能带 resource"));
                    }
                    continue;
                }
                let definition = effect
                    .resource
                    .as_ref()
                    .and_then(|key| resolve_property_definition(&actor_schema, key))
                    .ok_or_else(|| format!("{path} 效果引用未定义或有歧义的人物资源"))?;
                if definition.attr_type != PayloadAttributeType::Number
                    || effect.amount.is_none_or(|amount| amount <= 0)
                {
                    return Err(format!(
                        "{path} 消耗/恢复效果须引用数值属性，amount 必须为正整数"
                    ));
                }
                effect.resource = Some(definition.key.clone());
            }
            let restores_consumed_item = template.kind == crate::models::ActionTemplateKind::Item
                && template.effects.iter().any(|effect| {
                    effect.effect_type == crate::models::ActionEffectType::ConsumeItem
                })
                && template.effects.iter().any(|effect| {
                    effect.effect_type == crate::models::ActionEffectType::RestoreResource
                });
            let guards_selected_item =
                template
                    .preconditions
                    .iter()
                    .any(|condition| match condition.condition_type {
                        PreconditionType::TargetItemIs => condition
                            .item_key
                            .as_ref()
                            .is_some_and(|key| !key.trim().is_empty()),
                        PreconditionType::TargetHasTag => condition
                            .tag
                            .as_ref()
                            .is_some_and(|tag| !tag.trim().is_empty()),
                        _ => false,
                    });
            if restores_consumed_item && !guards_selected_item {
                return Err(format!("{path} 恢复资源并消耗物品的动作必须用 TARGET_ITEM_IS 或非空 TARGET_HAS_TAG 限定本次目标；PLAYER_HAS_ITEM 只检查背包持有"));
            }
            templates.push(template);
        }
        if !templates.is_empty() {
            return Ok(TransitionRules {
                action_templates: templates,
            });
        }
    }
    Ok(default_transition_rules())
}

#[cfg(test)]
#[path = "worldbuilding_audit_tests.rs"]
mod worldbuilding_audit_tests;

#[cfg(test)]
#[path = "worldbuilding_authoring_tests.rs"]
mod worldbuilding_authoring_tests;
#[cfg(test)]
#[path = "world_gameplay_design_tests.rs"]
mod world_gameplay_design_tests;

#[cfg(test)]
#[path = "world_design_live_tests.rs"]
mod world_design_live_tests;

#[cfg(test)]
mod worldbuilding_dialogue_tests {
    use super::*;

    #[test]
    fn explicit_long_world_titles_survive_creation_even_when_their_summaries_match() {
        for title in [
            "山岚书店 · 属性与背包验收",
            "云岚书阁 · 独立属性验收",
            "雨灯下的独立书店：写给归乡人的第七封信",
            "The Bookshop Beyond the Last Autumn Rain",
        ] {
            let mut draft = authored_world();
            draft["world"]["name"] = json!(title);
            draft["world"]["summary"] = json!("南方小镇上的一间独立书店，雨夜仍为归人留灯。");
            let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
            assert_eq!(prepared.world_name, title);
            assert_eq!(prepared.raw_definition["world"]["name"], title);
        }
    }

    #[test]
    fn placeholder_or_pasted_creation_requests_still_use_a_brief_title_without_rewriting_the_draft()
    {
        for title in [
            "未命名世界",
            "我想体验一个雨夜书店世界，主角叫林舟，其他随机",
            "请帮我创建一个有独立人物和背包属性的悬疑书店世界",
            "世界设定在南方的一间书店。主角在雨夜收到旧信。剧情从寻找失主开始。",
        ] {
            let mut draft = authored_world();
            draft["world"]["name"] = json!(title);
            draft["world"]["summary"] = json!("南方小镇上的一间独立书店，雨夜仍为归人留灯。");
            let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
            assert_eq!(
                prepared.world_name,
                derive_world_name_from_brief(draft["world"]["summary"].as_str().unwrap())
            );
            assert_ne!(prepared.world_name, title);
            assert_eq!(
                prepared.raw_definition["world"]["name"], title,
                "source definitions are not silently renamed"
            );
        }
    }

    fn property_action_draft() -> Value {
        json!({"playableActor":{"name":"旅人","initialResources":[{"key":"tea","name":"茶叶","quantity":2}]},
            "payloadSchema":{"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100,"default":50}]}},
            "actionTemplates":[{"id":"use_{itemKey}","name":"使用物品","intent":"use_item","kind":"ITEM","labelTemplate":"使用{itemName}",
                "preconditions":[{"type":"PLAYER_RESOURCE_GTE","resource":"体力","value":5},{"type":"PLAYER_HAS_ITEM","itemKey":"茶叶"}],
                "effects":[{"type":"CONSUME_RESOURCE","resource":"体力","amount":5},{"type":"CONSUME_ITEM","amount":1}]}]})
    }

    #[test]
    fn authored_actions_resolve_declared_properties_and_owned_items_without_dropping_effects() {
        let draft = property_action_draft();
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        let rules = extract_transition_rules_from_draft(&draft, &seed).unwrap();
        let action = &rules.action_templates[0];
        assert_eq!(action.preconditions[0].resource.as_deref(), Some("stamina"));
        assert_eq!(action.preconditions[1].item_key.as_deref(), Some("tea"));
        assert_eq!(action.effects[0].resource.as_deref(), Some("stamina"));
        assert_eq!(
            action.effects[1].effect_type,
            crate::models::ActionEffectType::ConsumeItem
        );
    }

    fn consumable_restore_draft() -> Value {
        let mut draft = property_action_draft();
        draft["actionTemplates"][0]["effects"] = json!([
            {"type":"RESTORE_RESOURCE","resource":"stamina","amount":5},
            {"type":"CONSUME_ITEM","amount":1}
        ]);
        draft["actionTemplates"][0]["preconditions"] =
            json!([{ "type":"PLAYER_HAS_ITEM","itemKey":"茶叶"}]);
        draft
    }

    #[test]
    fn consuming_a_restorative_requires_the_selected_item_not_merely_inventory_ownership() {
        let mut draft = consumable_restore_draft();
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        let error = extract_transition_rules_from_draft(&draft, &seed).unwrap_err();
        assert!(error.contains("TARGET_ITEM_IS"), "{error}");
        assert!(error.contains("PLAYER_HAS_ITEM 只检查背包持有"));
        draft["actionTemplates"][0]["preconditions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"TARGET_ITEM_IS","itemKey":"茶叶"}));
        let rules = extract_transition_rules_from_draft(&draft, &seed).unwrap();
        let conditions = &rules.action_templates[0].preconditions;
        assert_eq!(
            conditions[0].condition_type,
            PreconditionType::PlayerHasItem
        );
        assert_eq!(conditions[1].condition_type, PreconditionType::TargetItemIs);
        assert_eq!(conditions[1].item_key.as_deref(), Some("tea"));
        assert_eq!(conditions[0].item_key.as_deref(), Some("tea"));
    }

    #[test]
    fn specific_item_guards_require_an_owned_item_reference_and_item_action() {
        let mut draft = consumable_restore_draft();
        draft["supportingActors"] = json!([{"name":"老板","initialResources":[{"key":"npc_tool","name":"私人工具","quantity":1}]}]);
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        for guard in [
            json!({"type":"TARGET_ITEM_IS"}),
            json!({"type":"TARGET_ITEM_IS","itemKey":" "}),
            json!({"type":"TARGET_ITEM_IS","itemKey":"茶叶 "}),
            json!({"type":"TARGET_ITEM_IS","itemKey":"npc_tool"}),
            json!({"type":"TARGET_ITEM_IS","itemKey":"unknown"}),
        ] {
            draft["actionTemplates"][0]["preconditions"] = json!([guard]);
            assert!(extract_transition_rules_from_draft(&draft, &seed).is_err());
        }
        draft["actionTemplates"][0]["preconditions"] =
            json!([{ "type":"TARGET_ITEM_IS","itemKey":"tea"}]);
        draft["actionTemplates"][0]["kind"] = json!("SELF");
        assert!(extract_transition_rules_from_draft(&draft, &seed)
            .unwrap_err()
            .contains("TARGET_ITEM_IS 仅限 ITEM"));
    }

    #[test]
    fn nonempty_target_tags_can_guard_restoratives_and_generic_discard_remains_valid() {
        let mut draft = consumable_restore_draft();
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        draft["actionTemplates"][0]["preconditions"] =
            json!([{ "type":"TARGET_HAS_TAG","tag":"restorative"}]);
        extract_transition_rules_from_draft(&draft, &seed).unwrap();
        draft["actionTemplates"][0]["preconditions"][0]["tag"] = json!(" ");
        assert!(extract_transition_rules_from_draft(&draft, &seed).is_err());
        draft["actionTemplates"][0]["preconditions"] = json!([]);
        draft["actionTemplates"][0]["effects"] = json!([{ "type":"CONSUME_ITEM","amount":1}]);
        extract_transition_rules_from_draft(&draft, &seed).unwrap();
    }

    #[test]
    fn unsafe_generated_spare_bottle_action_is_returned_for_explicit_author_correction() {
        let mut draft = authored_world();
        draft["payloadSchema"]["ACTOR"]["attributes"] = json!([
            {"key":"oxygen","name":"氧气","type":"number","min":0,"max":100}
        ]);
        draft["playableActor"]["stats"] = json!({"oxygen":60});
        draft["playableActor"]["initialResources"] = json!([
            {"key":"spare_bottle","name":"备用气瓶","quantity":1},
            {"key":"wrench","name":"扳手","quantity":1}
        ]);
        let mut actions =
            serde_json::to_value(default_transition_rules().action_templates).unwrap();
        actions.as_array_mut().unwrap().push(json!({
            "id":"use_spare_bottle_{itemKey}","name":"使用备用气瓶","intent":"use_item","kind":"ITEM","labelTemplate":"使用{itemName}",
            "preconditions":[{"type":"PLAYER_HAS_ITEM","itemKey":"spare_bottle"}],
            "effects":[{"type":"RESTORE_RESOURCE","resource":"oxygen","amount":20},{"type":"CONSUME_ITEM","amount":1}]
        }));
        draft["actionTemplates"] = actions;
        let turn =
            finalize_worldbuilding_dialogue_response(&response(draft.clone()), template(), None);
        assert!(!turn.ready_to_create);
        assert!(turn
            .missing_fields
            .iter()
            .any(|message| message.contains("TARGET_ITEM_IS")));
        assert_eq!(
            turn.world_draft, draft,
            "validation must not change a holding condition into a target condition"
        );
        draft["actionTemplates"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["preconditions"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"TARGET_ITEM_IS","itemKey":"spare_bottle"}));
        let repaired = finalize_worldbuilding_dialogue_response(&response(draft), template(), None);
        assert!(repaired.ready_to_create, "{:?}", repaired.missing_fields);
    }

    #[test]
    fn world_authoring_prompt_uses_one_world_specific_property_and_target_contract() {
        let contract = world_property_prompt_contract();
        let dialogue = build_worldbuilding_dialogue_system_prompt(None, "自由题材");
        assert!(dialogue.contains(contract));
        assert!(contract.contains("属于本世界的变量与物品"));
        assert!(contract.contains("省略全局 default"));
        assert!(contract.contains("TARGET_ITEM_IS"));
        assert!(contract.contains("不限制本次选中的目标"));
    }

    #[test]
    fn second_prompt_example_also_passes_real_creation_with_a_different_genre() {
        let draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE_PASTURE).unwrap();
        let turn =
            finalize_worldbuilding_dialogue_response(&response(draft.clone()), template(), None);
        assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
        assert_eq!(turn.world_draft, draft);
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        let quests = &prepared.world_seed.quests;
        // 只写第一章，后面的章节游玩时续写
        assert_eq!(quests.len(), 1);
        assert_eq!(quests[0].chapter.as_ref().unwrap()["answer"]["status"], "PARTIAL");
        // 两个示例不能共用题材元素，否则失去“只借鉴结构”的意义
        for anchor in ["记录站", "纸签", "登记", "检验灯", "编号"] {
            assert!(!WORLDBUILDING_EXAMPLE_PASTURE.contains(anchor), "{anchor}");
        }
        let prompt = worldbuilding_example_prompt();
        assert!(prompt.contains(WORLDBUILDING_EXAMPLE) && prompt.contains(WORLDBUILDING_EXAMPLE_PASTURE));
    }

    #[test]
    fn same_theme_first_drafts_are_told_which_example_event_to_avoid() {
        let blueprint_only = json!({"worldSkillBlueprint":{}});
        let note = example_theme_note(Some(&blueprint_only), "我想在草原上当一个放羊的孩子");
        assert!(note.contains("走失的小羊") && !note.contains("纸签"));
        assert!(example_theme_note(None, "旧档案室里的一盒磁带").contains("纸签编号"));
        assert!(example_theme_note(None, "我想当太空货船的值班员").is_empty());
        // 已有任务草案后不再提醒，避免推翻用户已认可的设定
        let drafted = json!({"initialQuest":{"name":"找小羊"}});
        assert!(example_theme_note(Some(&drafted), "我想在草原上放羊").is_empty());
        assert!(build_worldbuilding_dialogue_user_prompt("草原", "放牧", None, &[], "我想在草原上放羊").contains("题材提醒"));
    }

    #[test]
    fn prompt_example_passes_real_creation_with_cumulative_answers_and_one_owned_resource() {
        // 给作者看的示例只写第一章；两章累积作答仍受支持，用旧的两章示例作夹具验证
        let example: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
        assert!(example["initialQuest"]["nextQuest"].is_null());
        assert!(finalize_worldbuilding_dialogue_response(&response(example.clone()), template(), None).ready_to_create);
        let draft: Value = serde_json::from_str(include_str!("worldbuilding_two_chapter_fixture.json")).unwrap();
        let turn =
            finalize_worldbuilding_dialogue_response(&response(draft.clone()), template(), None);
        assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
        assert_eq!(turn.world_draft, draft);
        let mut database = crate::db::open_ephemeral_database().unwrap();
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        assert_eq!(prepared.world_seed.quests.len(), 2);
        let quests = &prepared.world_seed.quests;
        let first = quests[0].chapter.as_ref().unwrap();
        let last = quests[1].chapter.as_ref().unwrap();
        let question = &draft["world"]["answerPlan"]["questions"][0];
        assert_eq!(first["answer"]["status"], "PARTIAL");
        assert_eq!(last["answer"]["status"], "ANSWERED");
        assert_eq!(first["question"], question["question"]);
        assert_eq!(last["question"], question["question"]);
        assert_eq!(first["answer"]["questionId"], question["id"]);
        assert_eq!(last["answer"]["questionId"], question["id"]);
        assert_eq!(first["answer"]["values"].as_array().unwrap().len(), 1);
        assert_eq!(last["answer"]["values"].as_array().unwrap().len(), 2);
        assert_eq!(last["answer"]["values"][0], first["answer"]["values"][0]);
        assert!(!first["answer"]["remainingUnknowns"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(last["answer"]["remainingUnknowns"], json!([]));
        assert!(
            quests[1].objectives.iter().all(|objective| {
                objective.authored_finding.as_ref().is_none_or(|finding| {
                    finding["id"] != first["answer"]["values"][0]["findingId"]
                })
            }),
            "the later chapter must reuse earned material, not repeat its investigation"
        );
        for quest in quests {
            for objective in &quest.objectives {
                if objective.authored_finding.is_some() {
                    assert_eq!(objective.kind, "INSPECT");
                    assert!(prepared
                        .world_seed
                        .locations
                        .iter()
                        .any(|location| location.name == objective.target_name));
                    assert_ne!(
                        objective.target_name, quest.name,
                        "no final-answer TASK investigation"
                    );
                }
            }
            for answer in question["values"].as_array().unwrap() {
                let concrete = answer["value"].as_str().unwrap();
                assert!(!quest.description.contains(concrete));
                assert!(quest
                    .objectives
                    .iter()
                    .all(|objective| !objective.description.contains(concrete)));
            }
        }
        let version = create_worldbook_in_connection(&mut database, prepared, "日常记录").unwrap();
        let task_payloads: Vec<Value> = database
            .prepare("SELECT payload FROM SimulationEntity WHERE entityType='TASK'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
            .collect();
        assert!(
            task_payloads.iter().all(|payload| {
                payload["progression"].get("answerPriorEvidence").is_none()
                    && payload["progression"].get("chapterResolution").is_none()
                    && payload["progression"]["completedObjectiveIds"] == json!([])
            }),
            "creation records author dependencies, never earned answers"
        );
        let payloads: Vec<(String, Value)> = database.prepare(
            "SELECT entityType,payload FROM SimulationEntity WHERE entityType IN ('ACTOR','ITEM')"
        ).unwrap().query_map([], |row| {
            let payload: String = row.get(1)?;
            Ok((row.get(0)?, serde_json::from_str(&payload).unwrap()))
        }).unwrap().collect::<Result<_, _>>().unwrap();
        let resource_owners: Vec<_> = payloads
            .iter()
            .filter(|(_, payload)| payload.pointer("/attributes/powerReserve").is_some())
            .collect();
        assert_eq!(
            resource_owners.len(),
            1,
            "NPCs and tools must not inherit the player's supply"
        );
        assert_eq!(resource_owners[0].0, "ACTOR");
        assert_eq!(resource_owners[0].1["attributes"]["powerReserve"], 20);
        let item = payloads.iter().find(|(kind, _)| kind == "ITEM").unwrap();
        assert_eq!(item.1["attributes"], json!({"lightBand":"紫外"}));
        let rules: Value = serde_json::from_str(
            &database
                .query_row(
                    "SELECT transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",
                    [version],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(rules["actionTemplates"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn private_answer_plan_is_version_saved_without_becoming_runtime_or_npc_knowledge() {
        let mut draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
        let location = draft["locations"][0]["name"].clone();
        draft["world"]["answerPlan"]["questions"].as_array_mut().unwrap().push(json!({
            "id":"private-register","question":"登记页的编号是什么？",
            "values":[{"key":"number","label":"编号","value":"PRIVATE-024"}],
            "materials":[{"id":"private-record","title":"待调查登记页","content":"登记页编号PRIVATE-024。","locationName":location}]
        }));
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let version = create_worldbook_in_connection(&mut db, prepared, "日常记录").unwrap();
        let raw: String = db
            .query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
                [version],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["world"]["answerPlan"],
            draft["world"]["answerPlan"]
        );
        for (table, column) in [
            ("SimulationState", "globalState"),
            ("SimulationEntity", "payload"),
            ("Actor", "profile"),
        ] {
            let rows = db
                .prepare(&format!("SELECT {column} FROM {table}"))
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(rows
                .iter()
                .all(|row| !row.contains("PRIVATE-024") && !row.contains("answerPlan")));
        }
    }

    #[test]
    fn prompt_example_broken_links_and_costs_are_rejected_without_rewriting_the_draft() {
        for case in ["anchor", "finding", "owned_item_location", "budget"] {
            let mut draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
            match case {
                "anchor" => {
                    draft["initialQuest"]["objectives"][0]["requiredReplyText"] =
                        json!("纸签已确认来自登记簿")
                }
                "finding" => {
                    draft["initialQuest"]["objectives"][1]
                        .as_object_mut()
                        .unwrap()
                        .remove("authoredFinding");
                }
                "owned_item_location" => draft["actionTemplates"][3]["preconditions"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"type":"SAME_LOCATION"})),
                "budget" => draft["playableActor"]["stats"]["powerReserve"] = json!(1),
                _ => unreachable!(),
            }
            let turn = finalize_worldbuilding_dialogue_response(
                &response(draft.clone()),
                template(),
                None,
            );
            assert!(!turn.ready_to_create, "{case}");
            assert!(!turn.missing_fields.is_empty(), "{case}");
            assert_eq!(
                turn.world_draft, draft,
                "{case}: no silent repair from the example"
            );
            assert!(validate_worldbuilding_runtime(&draft).is_err(), "{case}");
        }
    }

    #[test]
    fn explicit_author_revision_receives_local_diagnostics_without_example_patching() {
        let mut draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
        draft["initialQuest"]["objectives"][0]["requiredReplyText"] = json!("本人未知的线索");
        let original = draft.clone();
        let prompt = build_worldbuilding_dialogue_user_prompt(
            "用户世界",
            "自由",
            Some(&draft),
            &[],
            "请整理这些关联",
        );
        for diagnostic in collect_missing_world_fields(&draft) {
            assert!(prompt.contains(&diagnostic), "{diagnostic}");
        }
        assert!(prompt.contains("请整理这些关联"));
        assert_eq!(draft, original);
        let fresh =
            build_worldbuilding_dialogue_user_prompt("新设定", "自由", None, &[], "创造一个世界");
        assert!(!fresh.contains("当前草案的本地创建检查"));
        assert!(!fresh.contains("岸边记录站"));
    }

    #[test]
    fn previous_review_findings_go_into_the_author_prompt_only() {
        let draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
        let findings = [json!({ "path": "/initialQuest/chapter/resolution", "quote": "原句甲", "reason": "理由乙" })];
        let prompt = build_worldbuilding_dialogue_user_prompt("用户世界", "自由", Some(&draft), &findings, "按问题修正");
        assert!(prompt.contains("上一轮作者核验对当前草案指出的具体问题"));
        assert!(prompt.contains("理由乙") && prompt.contains("/initialQuest/chapter/resolution"));
        let plain = build_worldbuilding_dialogue_user_prompt("用户世界", "自由", Some(&draft), &[], "按问题修正");
        assert!(!plain.contains("上一轮作者核验"));
    }

    #[test]
    fn fix_only_rounds_ask_for_just_the_changed_parts_and_keep_the_rest() {
        let current = json!({"world":{"name":"风脊站","summary":"山脊气象站"},
            "initialQuest":{"name":"第一天","description":"观测","objectives":[{"id":"a"}],
                "chapter":{"question":"旧问题"},"nextQuest":{"name":"第二天"}}});
        let fix = format!("{}：\n- 第 1 章：缺具体值", world_gameplay_design::FIX_ONLY_REVISION_PREFIX);
        let prompt = build_worldbuilding_dialogue_user_prompt("风脊站", "日常", Some(&current), &[], &fix);
        assert!(prompt.contains("只写需要改动的顶层部分"));
        assert!(!prompt.contains("返回更新后的完整 worldDraft"));
        let normal = build_worldbuilding_dialogue_user_prompt("风脊站", "日常", Some(&current), &[], "加一个钓鱼玩法");
        assert!(normal.contains("返回更新后的完整 worldDraft"));
        // 只交回改动的章节时，其余部分按当前草案保留
        let payload = json!({"assistantReply":"改好了。","readyToCreate":false,"missingFields":[],
            "worldDraft":{"initialQuest":{"chapter":{"question":"新问题"}}}});
        let turn = parse_worldbuilding_dialogue_response(payload, json!({}), Some(&current));
        assert_eq!(turn.world_draft["initialQuest"]["chapter"]["question"], "新问题");
        assert_eq!(turn.world_draft["initialQuest"]["objectives"], current["initialQuest"]["objectives"]);
        assert_eq!(turn.world_draft["initialQuest"]["nextQuest"], current["initialQuest"]["nextQuest"]);
        assert_eq!(turn.world_draft["world"], current["world"]);
        // 章节解答整份替换：作者去掉的 questionId 不会被合并留下
        let mut answered = current.clone();
        answered["initialQuest"]["chapter"]["answer"] = json!({"version":1,"questionId":"later","status":"PARTIAL",
            "values":[],"remainingUnknowns":["x"]});
        let payload = json!({"assistantReply":"改好了。","readyToCreate":false,"missingFields":[],
            "worldDraft":{"initialQuest":{"chapter":{"answer":{"version":1,"status":"ANSWERED",
                "values":[{"key":"k"}],"remainingUnknowns":[]}}}}});
        let turn = parse_worldbuilding_dialogue_response(payload, json!({}), Some(&answered));
        let answer = &turn.world_draft["initialQuest"]["chapter"]["answer"];
        assert!(answer.get("questionId").is_none(), "{answer}");
        assert_eq!(answer["status"], "ANSWERED");
        assert_eq!(turn.world_draft["initialQuest"]["chapter"]["question"], "旧问题");
    }

    #[test]
    fn a_paraphrased_answer_value_in_a_partial_fix_is_aligned_after_merging() {
        // 灯塔：修正轮只交回第一章答案，value 写成概括、quote 是材料原句；材料只在合并后的草案里
        let current = json!({"initialQuest":{"name":"缺页","objectives":[{"id":"look","kind":"INSPECT",
            "authoredFinding":{"id":"torn-edge","title":"撕痕","content":"缺页前后的日期是三月十六和三月十八，中间空了一天。"}}],
            "chapter":{"question":"缺的是哪一天？","resolution":"前后日期之间空了一天。","nextHook":"再找找"}}});
        let payload = json!({"assistantReply":"改好了。","readyToCreate":false,"missingFields":[],
            "worldDraft":{"initialQuest":{"chapter":{"answer":{"version":1,"status":"ANSWERED","remainingUnknowns":[],
                "values":[{"key":"date-gap","label":"缺页的那一天","value":"三月十六和三月十八中间那一天",
                    "findingId":"torn-edge","quote":"缺页前后的日期是三月十六和三月十八，中间空了一天"}]}}}}});
        let turn = parse_worldbuilding_dialogue_response(payload, json!({}), Some(&current));
        let value = &turn.world_draft["initialQuest"]["chapter"]["answer"]["values"][0];
        assert_eq!(value["value"], value["quote"]);
        // quote 不是材料原句时不动，交给正常校验报错
        let mut wrong = current.clone();
        wrong["initialQuest"]["objectives"][0]["authoredFinding"]["content"] = json!("另一段材料。");
        let payload = json!({"assistantReply":"改好了。","readyToCreate":false,"missingFields":[],
            "worldDraft":{"initialQuest":{"chapter":{"answer":{"version":1,"status":"ANSWERED","remainingUnknowns":[],
                "values":[{"key":"date-gap","label":"缺页的那一天","value":"中间那一天","findingId":"torn-edge","quote":"不在材料里的话"}]}}}}});
        let turn = parse_worldbuilding_dialogue_response(payload, json!({}), Some(&wrong));
        assert_eq!(turn.world_draft["initialQuest"]["chapter"]["answer"]["values"][0]["value"], "中间那一天");
    }

    #[test]
    fn a_placeholder_world_name_asks_the_author_for_a_real_one() {
        let fresh = build_worldbuilding_dialogue_user_prompt("新世界", "自由", None, &[], "我想在草原上放羊");
        assert!(fresh.contains("尚未命名") && !fresh.starts_with("世界名：新世界"));
        let unnamed = json!({ "world": { "name": "新世界" } });
        assert!(build_worldbuilding_dialogue_user_prompt("新世界", "自由", Some(&unnamed), &[], "继续").contains("尚未命名"));
        let named = json!({ "world": { "name": "北坡牧歌" } });
        assert!(build_worldbuilding_dialogue_user_prompt("新世界", "自由", Some(&named), &[], "继续").starts_with("世界名：北坡牧歌"));
    }

    #[test]
    fn previous_review_findings_lookup_is_empty_without_a_review() {
        let draft: Value = serde_json::from_str(WORLDBUILDING_EXAMPLE).unwrap();
        // 新会话（库里没有对这份草案的核验）找不到任何问题
        let database = crate::db::open_ephemeral_database().unwrap();
        assert!(previous_review_findings(&database, Some(&draft)).is_empty());
        assert!(previous_review_findings(&database, None).is_empty());
    }

    #[test]
    fn unsupported_or_invalid_authored_actions_fail_instead_of_disappearing() {
        for effect in [
            json!({"type":"SET_FLAG","resource":"arranged","amount":1}),
            json!({"type":"CONSUME_RESOURCE","resource":"undefined","amount":1}),
            json!({"type":"CONSUME_RESOURCE","resource":"体力","amount":0}),
            json!({"type":"CONSUME_ITEM","resource":"茶叶","amount":1}),
            json!({"type":"CONSUME_ITEM","amount":-1}),
        ] {
            let mut draft = property_action_draft();
            draft["actionTemplates"][0]["effects"] = json!([effect]);
            let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
            assert!(extract_transition_rules_from_draft(&draft, &seed)
                .unwrap_err()
                .contains("actionTemplates[0]"));
        }
        let mut draft = property_action_draft();
        draft["actionTemplates"][0]["kind"] = json!("SELF");
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        assert!(extract_transition_rules_from_draft(&draft, &seed)
            .unwrap_err()
            .contains("CONSUME_ITEM"));
        draft["actionTemplates"][0]["kind"] = json!("ITEM");
        draft["actionTemplates"][0]["preconditions"][1]["itemKey"] = json!("未拥有的钥匙");
        assert!(extract_transition_rules_from_draft(&draft, &seed)
            .unwrap_err()
            .contains("itemKey"));
        draft["actionTemplates"] = json!({});
        assert!(extract_transition_rules_from_draft(&draft, &seed).is_err());
    }

    #[test]
    fn attribute_conditions_validate_typed_values_and_canonicalize_legacy_numeric_status() {
        let mut draft = property_action_draft();
        draft["payloadSchema"]["ACTOR"]["attributes"]
            .as_array_mut()
            .unwrap()
            .extend([
                json!({"key":"ready","name":"准备好","type":"boolean"}),
                json!({"key":"mood","name":"心情","type":"enum","values":["平静","紧张"]}),
            ]);
        let seed = prepare_world_seed(&draft, "茶馆", false).unwrap();
        for (condition, valid) in [
            (
                json!({"type":"PLAYER_ATTRIBUTE_IS","attribute":"体力","status":"50"}),
                true,
            ),
            (
                json!({"type":"PLAYER_ATTRIBUTE_IS","attribute":"stamina","value":101}),
                false,
            ),
            (
                json!({"type":"PLAYER_ATTRIBUTE_IS","attribute":"ready","status":"true"}),
                true,
            ),
            (
                json!({"type":"PLAYER_ATTRIBUTE_IS","attribute":"ready","status":"yes"}),
                false,
            ),
            (
                json!({"type":"PLAYER_ATTRIBUTE_IS","attribute":"mood","status":"快乐"}),
                false,
            ),
        ] {
            draft["actionTemplates"][0]["preconditions"] = json!([condition]);
            let result = extract_transition_rules_from_draft(&draft, &seed);
            assert_eq!(result.is_ok(), valid, "{result:?}");
            if let Ok(rules) = result {
                if rules.action_templates[0].preconditions[0]
                    .attribute
                    .as_deref()
                    == Some("stamina")
                {
                    assert_eq!(
                        rules.action_templates[0].preconditions[0]
                            .value
                            .as_ref()
                            .unwrap()
                            .as_f64(),
                        Some(50.0)
                    );
                }
            }
        }
    }

    #[test]
    fn world_generation_ignores_unavailable_binding_but_keeps_saved_selection() {
        let connection = crate::db::model_test_database();
        connection.execute_batch(
            "INSERT INTO ModelConfig (id,name,apiUrl,callMethod) VALUES (1,'bound','https://bound.invalid','anthropic-messages');
             INSERT INTO SkillTemplate (id,key,name,scope,selectedModelId) VALUES (1,'world_generation_dialogue','World','GLOBAL',1);
             INSERT INTO SkillVersion (templateId,version,userPrompt,isPublished) VALUES (1,1,'hello',1);"
        ).unwrap();
        assert_eq!(
            load_world_generation_skill(&connection)
                .unwrap()
                .unwrap()
                .model
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DEFAULT")
        );
        connection
            .execute("UPDATE ModelConfig SET networkMode='DIRECT' WHERE id=1", [])
            .unwrap();
        assert_eq!(
            load_world_generation_skill(&connection)
                .unwrap()
                .unwrap()
                .model
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DIRECT")
        );
        assert_eq!(
            load_world_generation_skill(&connection)
                .unwrap()
                .unwrap()
                .model
                .unwrap()
                .protocol
                .as_deref(),
            Some("anthropic-messages")
        );
        for update in [
            "isActive = 0",
            "isActive = 1, modelType = 'EMBEDDING'",
            "modelType = 'CHAT', apiUrl = ''",
        ] {
            connection
                .execute(&format!("UPDATE ModelConfig SET {update} WHERE id = 1"), [])
                .unwrap();
            assert!(load_world_generation_skill(&connection)
                .unwrap()
                .unwrap()
                .model
                .is_none());
            assert_eq!(
                connection
                    .query_row(
                        "SELECT selectedModelId FROM SkillTemplate WHERE id = 1",
                        [],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                1
            );
        }
    }

    pub(super) fn authored_world() -> Value {
        json!({
            "meta": {"genre": "悬疑"},
            "world": {
                "name": "桂雨镇", "summary": "雨夜茶馆的失踪案", "background": "旅人来到山间小镇。",
                "timeScale": "按小时推进", "geography": [{"name": "桂雨茶馆"}],
                "factions": [{"name": "茶馆街坊"}], "worldSecrets": []
            },
            "playableActor": {"name": "林舟", "role": "旅人", "biography": "寻找失踪的故友。", "stats": {"体力": 80}},
            "payloadSchema":{"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100}]},"ITEM":{"attributes":[]}},
            "supportingActors": [
                {"name": "老陈", "role": "茶馆老板", "biography": "谨慎的老街坊。", "agenda": "保护茶馆", "initialLocation":"桂雨茶馆", "knownFacts":["故友在药铺留下了包裹"]},
                {"name": "小雨", "role": "学徒", "biography": "熟悉镇上的道路。", "agenda": "寻找家人", "initialLocation":"药铺"}
            ],
            "locations":[{"name":"桂雨茶馆","connections":["药铺"]},{"name":"药铺","connections":["桂雨茶馆"]}],
            "initialQuest":{"name":"与老板交谈","description":"询问故友去向",
                "objectives":[{"id":"clue","kind":"TALK","targetName":"老陈","description":"听到药铺线索","requiredReplyText":"药铺"}],
                "nextQuest":{"name":"前往药铺","description":"沿街前往药铺",
                    "objectives":[{"id":"travel","kind":"TRAVEL","targetName":"药铺","description":"到达药铺"}],
                    "nextQuest":{"name":"观察药铺","description":"查看故友的痕迹",
                        "chapter":{"question":"故友留下了什么可供追查的材料？","resolution":"包裹附着的纸签记有一个收件地点，尚不能证明是谁填写。","nextHook":"询问纸签上的收件地点。"},
                        "objectives":[{"id":"inspect","kind":"INSPECT","targetName":"药铺","description":"观察药铺",
                            "authoredFinding":{"id":"parcel-label","title":"包裹纸签","content":"包裹纸签写着：北巷第三户，周三代收。"}}]}}},
            "initialState": {"location": "桂雨茶馆", "task": "与老板交谈", "taskContext": "先询问故友去向。"}
        })
    }

    #[test]
    fn missing_player_identity_defaults_to_human_without_changing_authored_human_fields() {
        let fallback = normalize_playable_actor_profile(json!({}), ["普通书店店员"]);
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            assert_eq!(fallback[key], "人类");
        }
        let authored = json!({
            "species":"人类", "currentForm":"青年店员", "bodyForm":"人形",
            "desiredForm":"自在的人", "tags":["安静", "熟客"]
        });
        assert_eq!(
            normalize_playable_actor_profile(authored.clone(), ["一位普通人"]),
            authored
        );
    }

    #[test]
    fn creation_preserves_explicit_cat_identity_without_transformation_phrases() {
        let mut draft = authored_world();
        draft["playableActor"]["role"] = json!("书店里的猫");
        draft["playableActor"]["biography"] = json!("我是书店里的猫，在书架间巡视。");
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            draft["playableActor"][key] = json!("猫");
        }
        draft["playableActor"]["tags"] = json!(["非人", "动物", "书店住客"]);
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        for key in ["species", "currentForm", "bodyForm", "desiredForm", "tags"] {
            assert_eq!(
                prepared.playable_actor.profile[key],
                draft["playableActor"][key]
            );
        }
    }

    #[test]
    fn explicit_ghost_species_fills_only_missing_identity_fields() {
        let profile = normalize_playable_actor_profile(
            json!({"species":"幽灵", "tags":["守灯者"], "currentForm":"", "bodyForm":null}),
            ["已死多年，徘徊在旧灯塔里。"],
        );
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            assert_eq!(profile[key], "幽灵");
        }
        assert_eq!(profile["tags"], json!(["守灯者", "非人"]));
    }

    #[test]
    fn transformation_wish_does_not_replace_explicit_current_identity_or_tags() {
        let mut draft = authored_world();
        for key in ["species", "currentForm", "bodyForm"] {
            draft["playableActor"][key] = json!("人类");
        }
        draft["playableActor"]["motivation"] = json!("我想成为一只猫。");
        draft["playableActor"]["tags"] = json!(["学徒"]);
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        for key in ["species", "currentForm", "bodyForm"] {
            assert_eq!(prepared.playable_actor.profile[key], "人类");
        }
        assert_eq!(prepared.playable_actor.profile["desiredForm"], "猫");
        assert_eq!(prepared.playable_actor.profile["tags"], json!(["学徒"]));

        draft["playableActor"]["desiredForm"] = json!("保持人类");
        let explicit = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        assert_eq!(explicit.playable_actor.profile["desiredForm"], "保持人类");
    }

    #[test]
    fn own_transformation_request_fills_missing_fields_without_template_identity() {
        let mut draft = authored_world();
        draft["playableActor"]["biography"] = json!("我想成为一只猫，在茶馆探索。");
        let mut defaults = template();
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            defaults["playableActor"][key] = json!("人类");
        }
        let turn = finalize_worldbuilding_dialogue_response(&response(draft), defaults, None);
        assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
        assert!(turn.world_draft["playableActor"].get("species").is_none());
        let prepared = prepare_template_worldbook(Some(turn.world_draft.to_string())).unwrap();
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            assert_eq!(prepared.playable_actor.profile[key], "猫");
        }
    }

    #[test]
    fn another_characters_wish_or_world_secret_cannot_change_player_identity() {
        let mut draft = authored_world();
        draft["supportingActors"][0]["agenda"] = json!("梦想成为幽灵，逃离责任。");
        draft["world"]["worldSecrets"] = json!(["镇长想成为一只猫，这是镇长自己的愿望。"]);
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        for key in ["species", "currentForm", "bodyForm", "desiredForm"] {
            assert_eq!(prepared.playable_actor.profile[key], "人类");
        }
        assert!(prepared.playable_actor.profile.get("selfConcept").is_none());
    }

    fn template() -> Value {
        build_worldbook_draft_template("新世界", "自由", "创建悬疑小镇")
    }

    fn response(draft: Value) -> String {
        json!({"assistantReply": "世界已整理好。", "readyToCreate": true, "missingFields": [], "worldDraft": draft}).to_string()
    }

    #[test]
    fn a_review_retry_checks_completeness_locally_before_calling_the_model() {
        let incomplete = reviewable_draft_turn(json!({"playableActor":{"name":"小禾"}}));
        assert!(!incomplete.ready_to_create && incomplete.authoring_review_id.is_none());
        assert!(incomplete.missing_fields.iter().any(|field| field == "世界名称"));
        assert!(incomplete.assistant_reply.contains("暂时不能检查"));
        let complete = reviewable_draft_turn(authored_world());
        assert!(complete.ready_to_create, "{:?}", complete.missing_fields);
        assert_eq!(complete.world_draft, authored_world(), "the draft is reviewed exactly as it is");
        assert!(complete.authoring_review_id.is_none(), "readiness is not approval");
    }

    #[test]
    fn a_partial_draft_that_ends_with_a_question_waits_for_the_player() {
        let question = "你想让这个孩子是独自放羊，还是家里还有个大人一起？";
        let partial = json!({"playableActor":{"name":"小禾","role":"放羊的孩子"}});
        let content = json!({"assistantReply": question, "readyToCreate": false, "missingFields": [], "worldDraft": partial}).to_string();
        let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(&content, template(), None);
        assert!(failure.is_none());
        assert_eq!(turn.assistant_reply, question, "the question stays last, with no missing-field list appended");
        assert!(turn.missing_fields.is_empty() && !turn.ready_to_create);
        assert_eq!(turn.world_draft["playableActor"]["name"], "小禾", "the partial draft is kept");
        // 不是提问时照常列出缺口
        let statement = json!({"assistantReply": "先这样定下来。", "readyToCreate": false, "worldDraft": partial}).to_string();
        let (turn, _) = finalize_worldbuilding_dialogue_with_audit(&statement, template(), None);
        assert!(turn.missing_fields.iter().any(|field| field == "世界名称"));
    }

    #[test]
    fn complete_two_quest_draft_does_not_inherit_a_default_third_quest_or_inventory() {
        // Real generated-world failure: an authored two-task greenhouse chain
        // inherited the template's third "调查风险地带" task after validation.
        let mut draft = authored_world();
        let discovery = draft["initialQuest"]["nextQuest"]["nextQuest"].clone();
        let second = &mut draft["initialQuest"]["nextQuest"];
        second.as_object_mut().unwrap().remove("nextQuest");
        second["chapter"] = discovery["chapter"].clone();
        second["objectives"]
            .as_array_mut()
            .unwrap()
            .push(discovery["objectives"][0].clone());
        let mut defaults = template();
        defaults["playableActor"]["initialResources"] =
            json!([{ "name":"未授权的模板物品","quantity":1}]);
        let turn =
            finalize_worldbuilding_dialogue_response(&response(draft.clone()), defaults, None);
        assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
        assert_eq!(turn.world_draft, draft);
        assert!(turn.world_draft["initialQuest"]["nextQuest"]
            .get("nextQuest")
            .is_none());
        assert!(turn.world_draft["playableActor"]
            .get("initialResources")
            .is_none());
        validate_worldbuilding_runtime(&turn.world_draft).unwrap();
    }

    #[test]
    fn newly_coauthored_draft_requires_a_result_without_rejecting_legacy_import() {
        let mut draft = authored_world();
        let discovery = &mut draft["initialQuest"]["nextQuest"]["nextQuest"];
        discovery.as_object_mut().unwrap().remove("chapter");
        discovery["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("authoredFinding");
        let turn =
            finalize_worldbuilding_dialogue_response(&response(draft.clone()), template(), None);
        assert!(!turn.ready_to_create);
        assert!(turn
            .missing_fields
            .iter()
            .any(|message| message.contains("具体发现和阶段结局")));
        assert_eq!(
            turn.world_draft, draft,
            "readiness must not invent a result"
        );
        let imported = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        let mut database = crate::db::open_ephemeral_database().unwrap();
        create_worldbook_in_connection(&mut database, imported, "悬疑").unwrap();
    }

    #[test]
    fn dialogue_readiness_and_real_creation_reject_the_same_unplayable_actions() {
        for insufficient_budget in [false, true] {
            let mut draft = authored_world();
            let mut rules = default_transition_rules();
            if insufficient_budget {
                draft["playableActor"]["stats"] = json!({"stamina":3});
                for action in &mut rules.action_templates {
                    if matches!(action.intent.as_str(), "travel" | "inspect_location") {
                        action.effects = serde_json::from_value(
                            json!([{"type":"CONSUME_RESOURCE","resource":"stamina","amount":2}]),
                        )
                        .unwrap();
                    }
                }
            } else {
                rules
                    .action_templates
                    .retain(|action| action.intent != "talk");
            }
            draft["actionTemplates"] = serde_json::to_value(&rules.action_templates).unwrap();
            let original = draft.clone();
            let turn = finalize_worldbuilding_dialogue_response(
                &response(draft.clone()),
                template(),
                None,
            );
            assert!(!turn.ready_to_create);
            assert!(!turn.missing_fields.is_empty());
            assert_eq!(
                turn.world_draft, original,
                "invalid authoring must be returned for correction, not rewritten"
            );
            let mut actual = crate::db::open_ephemeral_database().unwrap();
            let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
            let error = create_worldbook_in_connection(&mut actual, prepared, "悬疑").unwrap_err();
            assert!(error.contains("任务"), "must reach the actual task/action preflight, not fail during database initialization: {error}");
            assert!(
                turn.missing_fields.contains(&error),
                "readiness must report the real create error: {error}"
            );
            let worlds: i64 = actual
                .query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row.get(0))
                .unwrap();
            let items: i64 = actual
                .query_row("SELECT COUNT(*) FROM SimulationEntity", [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(
                (worlds, items),
                (0, 0),
                "failed runtime validation rolls back the complete create transaction"
            );
        }
    }

    #[test]
    fn readiness_preserves_authored_attributes_inventory_and_effects_without_persistence() {
        let mut draft = authored_world();
        draft["payloadSchema"]["ITEM"] = json!({"attributes":[{"key":"quality","name":"纸张品质","type":"enum","values":["粗糙","细密"]}]});
        draft["playableActor"]["initialResources"] =
            json!([{ "key":"paper","name":"便笺","quantity":2,"attributes":{"quality":"细密"}}]);
        let mut actions =
            serde_json::to_value(default_transition_rules().action_templates).unwrap();
        actions.as_array_mut().unwrap().push(json!({"id":"use_{itemKey}_once","name":"使用随身物品","intent":"use_item","kind":"ITEM",
            "labelTemplate":"使用{itemName}","preconditions":[],"effects":[{"type":"CONSUME_ITEM","amount":1}]}));
        draft["actionTemplates"] = actions;
        let original = draft.clone();
        let untouched = crate::db::open_ephemeral_database().unwrap();
        let turn = finalize_worldbuilding_dialogue_response(&response(draft), template(), None);
        assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
        for key in ["payloadSchema", "actionTemplates"] {
            assert_eq!(turn.world_draft[key], original[key]);
        }
        assert_eq!(
            turn.world_draft["playableActor"]["initialResources"],
            original["playableActor"]["initialResources"]
        );
        assert_eq!(
            untouched
                .query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        let mut actual = crate::db::open_ephemeral_database().unwrap();
        let prepared = prepare_template_worldbook(Some(turn.world_draft.to_string())).unwrap();
        let version_id = create_worldbook_in_connection(&mut actual, prepared, "悬疑").unwrap();
        let saved: Value = serde_json::from_str(
            &actual
                .query_row(
                    "SELECT transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",
                    [version_id],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            saved["actionTemplates"].as_array().unwrap().last().unwrap()["effects"][0]["type"],
            "CONSUME_ITEM"
        );
        let item:Value=serde_json::from_str(&actual.query_row("SELECT payload FROM SimulationEntity WHERE entityType='ITEM' AND entityKey='paper'",[],|row|row.get::<_,String>(0)).unwrap()).unwrap();
        assert_eq!(item["attributes"], json!({"quality":"细密"}));
        assert_eq!(item["quantity"], 2);
        assert_eq!(
            actual
                .query_row("SELECT COUNT(*) FROM ModelConfig", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0,
            "no model binding is needed for readiness or seeding"
        );
    }

    #[test]
    fn model_world_and_cast_survive_template_defaults_and_creation_preparation() {
        let turn =
            finalize_worldbuilding_dialogue_response(&response(authored_world()), template(), None);
        assert!(turn.ready_to_create);
        assert!(turn.missing_fields.is_empty());
        assert_eq!(turn.world_draft["world"]["name"], "桂雨镇");
        assert_eq!(turn.world_draft["playableActor"]["name"], "林舟");
        assert_eq!(turn.world_draft["world"]["worldSecrets"], json!([]));
        assert_eq!(turn.world_draft["initialState"]["location"], "桂雨茶馆");
        assert!(
            turn.world_draft.get("payloadSchema").is_some(),
            "authored property definitions remain available"
        );
        let prepared = prepare_template_worldbook(Some(turn.world_draft.to_string())).unwrap();
        assert_eq!(prepared.world_name, "桂雨镇");
        assert_eq!(prepared.playable_actor.name, "林舟");
        assert_eq!(
            prepared
                .supporting_actors
                .iter()
                .map(|actor| actor.name.as_str())
                .collect::<Vec<_>>(),
            ["老陈", "小雨"]
        );
        assert_eq!(prepared.initial_state.current_scene, "桂雨茶馆");
        assert_eq!(prepared.world_seed.actor_locations["小雨"], "药铺");
        assert_eq!(prepared.world_seed.quests.len(), 3);
        assert!(
            prepared.world_seed.items.is_empty(),
            "optional template defaults must not invent inventory"
        );
    }

    #[test]
    fn latest_patch_overrides_old_draft_but_keeps_unmentioned_authored_facts() {
        let current = authored_world();
        let mut working = template();
        merge_json_value(&mut working, &current);
        let turn = finalize_worldbuilding_dialogue_response(
            &response(json!({"world": {"name": "雨灯镇"}, "playableActor": {"name": "林川"}})),
            working,
            Some(&current),
        );
        assert!(turn.ready_to_create);
        assert_eq!(turn.world_draft["world"]["name"], "雨灯镇");
        assert_eq!(turn.world_draft["playableActor"]["name"], "林川");
        assert_eq!(
            turn.world_draft["playableActor"]["biography"],
            current["playableActor"]["biography"]
        );
        assert_eq!(
            turn.world_draft["supportingActors"],
            current["supportingActors"]
        );
    }

    #[test]
    fn plain_text_never_creates_a_template_world() {
        let turn = finalize_worldbuilding_dialogue_response(
            "桂雨镇欢迎你，老陈正在茶馆等候。",
            template(),
            None,
        );
        assert!(!turn.ready_to_create);
        assert!(!turn.missing_fields.is_empty());
        assert_eq!(turn.world_draft, json!({}));
        assert!(!turn.assistant_reply.contains("老陈"));
        assert!(turn.assistant_reply.contains("草案格式不完整"));
    }

    #[test]
    fn a_clarifying_question_without_draft_is_a_normal_turn() {
        let current = authored_world();
        let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(
            r#"{"assistantReply":"好，那就来一个有点神秘的小镇故事。\n\n你希望主角是个什么身份的人？"}"#,
            template(),
            Some(&current),
        );
        assert!(failure.is_none());
        assert!(!turn.ready_to_create);
        assert!(turn.missing_fields.is_empty());
        assert!(!turn.assistant_reply.contains("还没有形成可创建的世界草案"));
        assert_eq!(turn.world_draft, current);
        // 不是问句、或声称可创建却没有草案：仍按未形成草案处理
        for raw in [r#"{"assistantReply":"我先想想。"}"#, r#"{"assistantReply":"可以创建了吗？","readyToCreate":true}"#] {
            let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(raw, template(), Some(&current));
            assert!(matches!(failure, Some(WorldbuildingCallFailure::Output)), "{raw}");
            assert_eq!(turn.missing_fields, vec!["可创建的世界草案".to_string()]);
        }
    }

    #[test]
    fn drops_only_extra_closers_after_a_complete_object() {
        assert_eq!(drop_extra_json_tail("{\"a\":{\"b\":[1]}}}"), Some(("{\"a\":{\"b\":[1]}}".into(), 1)));
        assert_eq!(drop_extra_json_tail(" {\"a\":\"}\"} ] } \n").map(|(_, n)| n), Some(2));
        // 已经有效、多出其它内容、多得太多、对象本身不完整或不是对象：一律不动
        assert!(drop_extra_json_tail("{\"a\":1}").is_none());
        assert!(drop_extra_json_tail("{\"a\":1} trailing").is_none());
        assert!(drop_extra_json_tail("{\"a\":1}}}}}").is_none());
        assert!(drop_extra_json_tail("{\"a\":[1}}").is_none());
        assert!(drop_extra_json_tail("[1]]").is_none());
        // 草案多一个 `}` 时照常进入校验，不再整轮作废
        let raw = format!("{}}}", json!({"assistantReply":"我先想想。"}));
        let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(&raw, template(), None);
        assert!(!matches!(failure, Some(WorldbuildingCallFailure::Json)));
        assert!(!turn.assistant_reply.contains("格式不完整"));
    }

    #[test]
    fn closes_only_a_missing_json_tail() {
        assert_eq!(close_unbalanced_json_tail(r#"{"a":{"b":[1,2]}"#), Some((r#"{"a":{"b":[1,2]}}"#.into(), 1)));
        assert_eq!(close_unbalanced_json_tail(r#" {"a":[{"b":"}]"} "#).map(|(_, n)| n), Some(2));
        // 字符串未闭合、括号错配、已闭合却仍无效、缺得太多或不是对象：一律不补
        assert!(close_unbalanced_json_tail(r#"{"a":"unterminated"#).is_none());
        assert!(close_unbalanced_json_tail(r#"{"a":[1,2}"#).is_none());
        assert!(close_unbalanced_json_tail(r#"{"a":1} trailing"#).is_none());
        assert!(close_unbalanced_json_tail(r#"{"a":{"b":{"c":{"d":1"#).is_none());
        assert!(close_unbalanced_json_tail(r#"["a""#).is_none());
        assert!(close_unbalanced_json_tail(r#"{"a":1,}"#).is_none());
    }

    #[test]
    fn hoists_keys_that_a_misplaced_brace_pushed_one_level_down() {
        // 真实 611 的形状：第二章 answer 后少一个 `}`，结尾补全后键落进下一层
        let mut draft = json!({
            "world": {},
            "initialQuest": {
                "name": "一", "objectives": [],
                "chapter": { "question": "q", "resolution": "r", "nextHook": "h" },
                "nextQuest": {
                    "name": "二", "objectives": [],
                    "chapter": { "question": "q", "resolution": "r", "nextHook": "h", "answer": {}, "nextQuest": null }
                },
                "initialState": { "location": "营地" }
            }
        });
        assert_eq!(hoist_misplaced_draft_keys(&mut draft), 2);
        assert_eq!(draft["initialState"], json!({ "location": "营地" }));
        assert!(draft["initialQuest"].get("initialState").is_none());
        let second = &draft["initialQuest"]["nextQuest"];
        assert!(second["chapter"].get("nextQuest").is_none());
        assert_eq!(second["nextQuest"], Value::Null);
        // 上一层已有同名键时不覆盖，只丢掉下一层这份旧副本
        let mut kept = json!({
            "initialState": { "location": "甲" },
            "initialQuest": { "initialState": { "location": "乙" }, "nextQuest": null,
                "chapter": { "question": "q", "nextQuest": { "name": "旧" } } }
        });
        assert_eq!(hoist_misplaced_draft_keys(&mut kept), 2);
        assert_eq!(kept["initialState"]["location"], "甲");
        assert_eq!(kept["initialQuest"], json!({ "nextQuest": null, "chapter": { "question": "q" } }));
    }

    #[test]
    fn a_closed_tail_still_goes_through_full_draft_validation_without_leaking() {
        let current = authored_world();
        // 真实调用 533 的形态：内容完整，只缺最后一个 }
        let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(
            r#"{"assistantReply":"欢迎","worldDraft":{"worldSecrets":["PRIVATE_UNREVEALED_SENTINEL"]}"#,
            template(),
            Some(&current),
        );
        // 补全后不再是 JSON 失败，但不完整草案仍被判为无效输出、不可创建
        assert!(matches!(failure, Some(WorldbuildingCallFailure::Output)));
        assert!(!turn.ready_to_create);
        assert!(!turn.assistant_reply.contains("PRIVATE_UNREVEALED_SENTINEL"));
    }

    #[test]
    fn malformed_world_json_never_exposes_unpublished_content() {
        let current = authored_world();
        // 字符串未闭合，不属于可补全的缺尾，仍按无效 JSON 处理
        let (turn, failure) = finalize_worldbuilding_dialogue_with_audit(
            r#"{"assistantReply":"欢迎","worldDraft":{"worldSecrets":["PRIVATE_UNREVEALED_SENTINEL"#,
            template(),
            Some(&current),
        );
        assert!(matches!(failure, Some(WorldbuildingCallFailure::Json)));
        assert!(!turn.ready_to_create);
        assert_eq!(turn.world_draft, current);
        assert!(!turn.assistant_reply.contains("PRIVATE_UNREVEALED_SENTINEL"));
        assert!(!turn.assistant_reply.contains("worldDraft"));
        assert!(turn.assistant_reply.contains("不会自动重试"));
    }

    #[test]
    fn unstructured_followup_keeps_old_draft_without_approving_it_as_updated() {
        let current = authored_world();
        let turn = finalize_worldbuilding_dialogue_response(
            "我已把茶馆老板换成小雨。",
            template(),
            Some(&current),
        );
        assert!(!turn.ready_to_create);
        assert_eq!(turn.world_draft, current);
    }

    #[test]
    fn absent_empty_or_invalid_world_draft_never_uses_the_complete_template() {
        let current = authored_world();
        let mut invalid = vec![json!({"assistantReply": "可以创建了", "readyToCreate": true})];
        for draft in [
            Value::Null,
            json!("桂雨镇"),
            json!([]),
            json!({}),
            json!({"unexpected": true}),
        ] {
            invalid.push(
                json!({"assistantReply": "可以创建了", "readyToCreate": true, "worldDraft": draft}),
            );
        }
        for payload in invalid {
            for previous in [None, Some(&current)] {
                let turn = finalize_worldbuilding_dialogue_response(
                    &payload.to_string(),
                    template(),
                    previous,
                );
                assert!(
                    !turn.ready_to_create,
                    "invalid payload was accepted: {payload}"
                );
                assert_eq!(
                    turn.world_draft,
                    previous.cloned().unwrap_or_else(|| json!({}))
                );
            }
        }
    }

    #[test]
    fn partial_first_turn_cannot_be_completed_by_placeholder_fields() {
        let patch = json!({"world": {"name": "桂雨镇"}, "playableActor": {"name": "林舟"}});
        let turn =
            finalize_worldbuilding_dialogue_response(&response(patch.clone()), template(), None);
        assert!(!turn.ready_to_create);
        assert_eq!(turn.world_draft, patch);
        assert!(turn
            .missing_fields
            .contains(&"配角身份与独立议程".to_string()));
        assert!(turn.missing_fields.contains(&"开场地点".to_string()));
        // A later partial response must still not inherit synthetic completion from the first.
        let next = finalize_worldbuilding_dialogue_response(
            &response(json!({"world": {"summary": "雨夜悬案"}})),
            template(),
            Some(&turn.world_draft),
        );
        assert!(!next.ready_to_create);
        assert!(next.world_draft.get("supportingActors").is_none());
    }

    #[test]
    fn explicit_array_or_null_clear_is_not_refilled_from_an_old_draft() {
        let current = authored_world();
        for patch in [
            json!({"supportingActors": []}),
            json!({"world": {"background": null}}),
        ] {
            let turn = finalize_worldbuilding_dialogue_response(
                &response(patch.clone()),
                template(),
                Some(&current),
            );
            assert!(!turn.ready_to_create);
            if patch.get("supportingActors").is_some() {
                assert_eq!(turn.world_draft["supportingActors"], json!([]));
            } else {
                assert!(turn.world_draft["world"]["background"].is_null());
            }
        }
    }

    #[test]
    fn malformed_character_entry_cannot_be_promoted_to_create_ready() {
        let mut draft = authored_world();
        draft["supportingActors"] = json!([{"name": "老陈"}]);
        let turn = finalize_worldbuilding_dialogue_response(&response(draft), template(), None);
        assert!(!turn.ready_to_create);
        assert!(turn
            .missing_fields
            .contains(&"配角身份与独立议程".to_string()));
    }

    #[test]
    fn incomplete_playable_graph_or_missing_task_chain_cannot_be_completed_by_template() {
        for field in ["locations", "initialQuest"] {
            let mut draft = authored_world();
            draft.as_object_mut().unwrap().remove(field);
            let turn = finalize_worldbuilding_dialogue_response(&response(draft), template(), None);
            assert!(!turn.ready_to_create);
            assert!(turn.world_draft.get(field).is_none());
        }
        let mut draft = authored_world();
        draft["supportingActors"][1]
            .as_object_mut()
            .unwrap()
            .remove("initialLocation");
        let turn = finalize_worldbuilding_dialogue_response(&response(draft), template(), None);
        assert!(!turn.ready_to_create);
        assert!(turn
            .missing_fields
            .iter()
            .any(|field| field.contains("初始位置")));
    }
}
