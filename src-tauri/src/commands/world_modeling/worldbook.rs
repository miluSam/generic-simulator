use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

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

    let genre = input.genre.clone().unwrap_or_default();
    let payload = prepare_worldbook_payload_for_creation(&connection, input, &genre)?;
    let worldbook_version_id = create_worldbook_in_connection(&mut connection, payload, &genre)?;
    get_worldbook_version_summary(&connection, worldbook_version_id)
}

fn new_world_review_request(draft: &Value) -> Result<AuthoringReviewRequest, String> {
    AuthoringReviewRequest::new(draft.clone(), json!({"kind":"NEW_WORLD"}))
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
        let request = new_world_review_request(&draft)?;
        authoring_review::verify_receipt(connection, call_id, &request, None)?;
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
                    "{system_prompt}\n{}\n{}",
                    world_seed_prompt_contract(),
                    world_property_prompt_contract()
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

                let params = skill.as_ref().and_then(|s| s.params.clone());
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

        messages.push(json!({
            "role": "user",
            "content": build_worldbuilding_dialogue_user_prompt(
                world_defaults.0.as_str(),
                world_defaults.1.as_str(),
                current_draft.as_ref(),
                input.user_message.as_str(),
            ),
        }));

        let (dialogue, _) = execute_worldbuilding_dialogue_audited(
            &mut connection,
            model,
            messages,
            skill.as_ref().and_then(|s| s.params.clone()),
            &paths.encryption_key_path,
            working_draft,
            current_draft,
            None::<fn(String)>,
        )
        .await?;
        Ok(dialogue)
    } else {
        Err("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".to_string())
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

            messages.push(json!({
                "role": "user",
                "content": build_worldbuilding_dialogue_user_prompt(
                    world_defaults.0.as_str(),
                    world_defaults.1.as_str(),
                    current_draft.as_ref(),
                    input.user_message.as_str(),
                ),
            }));

            let rid = request_id.clone();
            let (_, result_json) = execute_worldbuilding_dialogue_audited(
                &mut connection,
                model,
                messages,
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
            let expected = match code {
                401 | 403 => "认证失败或无模型访问权限，请检查 API Key",
                402 => "账户余额或计费额度不足，请检查服务商账户，或切换可用模型",
                404 => "接口地址或模型 ID 不存在",
                429 => "服务限流或额度不足",
                500..=599 => "模型服务暂时不可用",
                _ => "模型服务拒绝请求，请检查协议与参数配置",
            };
            (detail == expected).then_some(code)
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
            | "Ollama 输出达到长度上限，本轮结果无效" => "输出达到长度上限",
            "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效" => {
                "正文未正常完成：可能为长度限制、工具调用或内容过滤，当前响应无法区分"
            }
            "模型正文未正常完成（finish_reason=content_filter），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=content_filter），本轮结果无效" => {
                "正文被内容过滤终止"
            }
            "模型正文未正常完成（finish_reason=tool_calls），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=tool_calls），本轮结果无效" => {
                "服务返回工具调用，文字回答未完成"
            }
            "模型正文未正常完成（finish_reason=unknown），本轮结果无效"
            | "模型流式响应未正常完成（finish_reason=unknown），本轮结果无效" => {
                "服务返回未识别的结束原因"
            }
            "模型返回空正文，未收到有效的 message.content"
            | "模型返回空正文，未收到有效的 delta.content"
            | "Claude 返回空正文"
            | "Gemini 返回空正文"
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
        let failure = self.failure.as_ref().map(WorldbuildingCallFailure::fields);
        // A co-creation conversation does not own a world or branch yet. Never
        // pass placeholder IDs to the narrative transaction audit service.
        connection.execute(r#"INSERT INTO LlmCallLog (
            worldbookId,worldbookVersionId,branchId,skillKey,skillVersion,
            modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage
        ) VALUES (NULL,NULL,NULL,'world_generation_dialogue',1,?1,?2,?3,?4,?5,?6,?7,?8,?9)"#,
            params![model.name,model.provider,bounded_worldbuilding_audit_text(&self.prompt),
                self.response.as_deref().map(bounded_worldbuilding_audit_text),
                self.input_tokens.filter(|value| *value >= 0),self.output_tokens.filter(|value| *value >= 0),
                latency_ms,failure.map(|value|value.0),failure.map(|value|value.1)])
            .map_err(|_| "保存世界共创调用审计失败；请先查看运行观测，勿自动重复请求".to_string())?;
        Ok(())
    }
}

/// Both transports share one receipt and preserve it even when parsing or DTO
/// conversion cannot succeed. Structurally ready drafts receive one separately
/// audited authoring review. This function never creates a world or retries.
async fn execute_worldbuilding_dialogue_audited<F>(
    connection: &mut Connection,
    model: ResolvedModelConfig,
    messages: Vec<Value>,
    request_params: Option<Value>,
    encryption_key_path: &Path,
    working_draft: Value,
    current_draft: Option<Value>,
    on_chunk: Option<F>,
) -> Result<(WorldbuildingDialogueTurnDto, String), String>
where
    F: FnMut(String) + Send,
{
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
        review_worldbuilding_draft(connection, &model, encryption_key_path, &mut dialogue).await;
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
    dialogue.assistant_reply.push_str(&format!(
        "\n\n创建前还需处理：{}。草案已保留，未自动修改或重发。",
        issues.join("；")
    ));
}

async fn review_worldbuilding_draft(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    dialogue: &mut WorldbuildingDialogueTurnDto,
) {
    let request = match new_world_review_request(&dialogue.world_draft) {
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
    } else {
        block_worldbuilding_creation(dialogue, outcome.issue_messages());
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

fn required_string_at(value: &Value, path: &[&str], label: &str) -> Result<String, String> {
    optional_string_at(value, path).ok_or_else(|| format!("{label}不能为空"))
}

struct LoadedSkill {
    system_prompt: Option<String>,
    user_prompt: String,
    params: Option<Value>,
    model: Option<ResolvedModelConfig>,
}

fn load_world_generation_skill(connection: &Connection) -> Result<Option<LoadedSkill>, String> {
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
        mc.networkMode
      FROM SkillTemplate st
      JOIN SkillVersion sv
        ON sv.templateId = st.id AND sv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
        AND mc.isActive = 1 AND mc.modelType = 'CHAT' AND TRIM(COALESCE(mc.apiUrl, '')) <> ''
      WHERE st.key = 'world_generation_dialogue'
      ORDER BY sv.version DESC
      LIMIT 1
      "#,
            [],
            |row| {
                let params_text: Option<String> = row.get(2)?;
                let model_name: Option<String> = row.get(3)?;
                let network_mode: Option<String> = row.get(8)?;
                Ok(LoadedSkill {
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
- initialQuest 为 {name,description,objectives:[{id,kind,targetName,description,requiredReplyText?,authoredFinding?,toolAction?}],chapter?:{question,resolution,nextHook},unlockLocations:[场景名],nextQuest?:同结构}。initialState.task 必须等于 initialQuest.name。
- 至少两项任务通过 nextQuest 衔接，各自 objectives 合起来至少三步有序且可完成的小目标，例如交谈获得线索 → 到达线索地点 → 观察地点；任务名称与目标 id 唯一，不要求每个目标都拆成一项任务。不要只有“追寻真相”等无法验证的大目标，也不要让整条任务只能聊天。
- kind 只允许 TALK、TRAVEL、INSPECT。TALK.targetName 是某个 supportingActor.name；TRAVEL.targetName 是地点名；INSPECT.targetName 是本任务名（检查任务）或地点名（观察地点）。不要写数据库 ID。
- 获取线索的 TALK 目标用 requiredReplyText 指定物品或地点的短锚点（最多 32 字），不要整句话；同一线索必须出现在该 NPC 自己的 knownFacts 中，让其能够自然说出；不要把线索复制给其他 NPC。knownFacts 必须是平铺字符串数组，每条≤512字，不能用嵌套对象代替可读取事实。第一项交谈目标应为开场同地可交谈角色。
- unlockLocations 只能引用已存在且有路线的场景，可先设 unlocked:false，完成当前任务才解锁。后续任务目标需能够在前序步骤解锁后到达。公开任务描述不能泄露 NPC 私密动机或世界谜底。
- 整条初始任务链至少安排一处真正有产出的地点 INSPECT：authoredFinding 为 {id,title,content}，写明届时观察到的具体材料/痕迹及完整内容（id≤100字、title≤120字、content≤1200字）。同一任务必须同时有 chapter（question≤300字、resolution≤1200字、nextHook≤500字），最后一个目标须为调查或交谈。只有实际完成该调查才揭示发现，完成整项任务才给出阶段结局；不要提前写进 assistantReply、开场、地点描述或公开目标。
- 发现只表示观察到了材料，不保证材料所述为真；人物原话也不能写成已证实世界真相。结局只总结该任务能够验证的结果，nextHook 是未验证线索。不要承诺无规则支持的修复、换零件、测量数值、获得物品或系统恢复；单纯扣资源的工具动作不会自动产生这些结果。新发现 id/内容不重复，不允许在 authoredFinding/chapter 中夹带状态修改字段。
- 若调查需要使用已有工具，给该地点 INSPECT 增加 toolAction:{actionId,itemKey}，并定义它实际产生的 authoredFinding 和所在任务的 chapter。itemKey 必须是玩家真实初始物品 key，actionId 必须是合法 ITEM/use_item 动作的具体展开 ID（如模板 scan_{itemKey} 对 scanner 的 ID 为 scan_scanner），不能保留占位符或使用宿主资料查看 ID。仅绑定低/中难度、没有独立事件门槛的确定性工具调查；不能用预设发现跳过风险或事件。目标地点仍由 targetName 指定，使用地点与成本均参与初始可达性及累计预算预检。普通观察、查看工具资料或其他物品使用不能完成该目标。
- 工具发现可以是明确预设的纸面/屏幕/样本观察结果，应说明读数或材料的局限；它不会自动修改设备状态，也不是连续物理模拟。若要玩家实际取物、修理或使供水恢复，不能仅写一句发现/结局替代未定义的效果。任务名称及描述只承诺已定义目标确实能完成的事。
- actionTemplates 必须让每种任务目标实际可操作。TALK 必须有针对人物的 INTERACT 模板：targetEntityType:"ACTOR"、intent:"talk"、SAME_LOCATION、isDialogueAction:false。SELF 的 dialogue 只是自由输入，不能完成指定 NPC 的 TALK；engage 也不能替代交谈。地点 INSPECT 必须有 INTERACT 模板：targetEntityType:"LOCATION"、intent:"inspect"、SAME_LOCATION，实际绑定该地点。SELF 的 observe（包括泛观察、回忆或翻阅个人档案）不算地点调查，不能代替任务 INSPECT。LOCATION / travel 只用于移动，不能代替观察。
- 以下三个模板是交谈、地点调查、移动的最小可用形状，可按世界语气改 name/labelTemplate，但保留用途及必要条件，再添加本世界自己的资源/物品动作：
[{"id":"talk_{targetKey}","name":"与人物交谈","intent":"talk","kind":"INTERACT","targetEntityType":"ACTOR","labelTemplate":"与{targetName}交谈","isDialogueAction":false,"preconditions":[{"type":"SAME_LOCATION"}],"effects":[]},
 {"id":"inspect_{targetKey}","name":"检查地点","intent":"inspect","kind":"INTERACT","targetEntityType":"LOCATION","labelTemplate":"检查{targetName}","isDialogueAction":false,"preconditions":[{"type":"SAME_LOCATION"}],"effects":[]},
 {"id":"travel_{targetKey}","name":"前往地点","intent":"travel","kind":"LOCATION","targetEntityType":"LOCATION","labelTemplate":"前往{targetName}","isDialogueAction":false,"preconditions":[{"type":"LOCATION_REACHABLE"},{"type":"LOCATION_STATUS_NOT","status":"LOCKED"}],"effects":[]}]
这些字段必须由本轮实际草案提供；缺少地点位置或可完成目标时 readyToCreate 必须为 false。"#
}

fn world_property_prompt_contract() -> &'static str {
    r#"## 可执行的属性与物品合同
- 根据这个世界的身份、玩法与风险，设计少量有意义的人物状态属性、带题材特性的初始随身物品，以及实际消耗/恢复这些资源的可用动作。选择属于本世界的变量与物品，不要给所有世界套同一组 RPG 数值、饮品或恢复道具；用户明确约束优先。
- payloadSchema.ACTOR/ITEM.attributes 每项必须有唯一稳定 key、中文 name、type(number/text/enum/boolean)，可有合法 default/min/max；enum 使用 values 数组，不用 options。
- 所有人物的 stats 或 attributes 必须只用已声明的 key，初始值符合类型/范围；名字只用于显示。不要再一处写 stamina、另一处写体力。schema default 只用于创建时缺省，不代表每轮恢复。ITEM 是所有物品共用的 schema，只有适用于每件物品的属性才可设置 default；仅某类物品适用的特性应省略全局 default，并只填在相应物品的 attributes 中，不能给扳手、垫片也填上氧气瓶容量。
- playableActor.initialResources、配角 initialResources 和 initialState.initialItems 只放明确随身物品对象：{key:稳定标识,name,quantity:正整数,description,tags:[],attributes:{已声明的物品属性key:值}}；initialState.initialItems 归主角，不可同时指定别的拥有者或地点。货币、体力等数值放人物属性，不能混入物品数组。quantity 是库存内置字段，不再放进 ITEM.attributes 或 stats。
- 动作前置条件 PLAYER_RESOURCE_GTE 的 resource 和数值 effects 的 resource 必须引用 ACTOR 中 number 属性的 key；value 非负，amount 为正整数。PLAYER_ATTRIBUTE_IS 的 attribute 必须引用已声明 key；number 等值用数值 value，text/enum 用 status 字符串，boolean 用 status 为 "true" 或 "false"。
- PLAYER_HAS_ITEM 的 itemKey 只引用玩家初始物品的 key 或唯一名称；它只表示背包里持有某件工具，不限制本次选中的目标。对某个物品执行使用并消耗、同时恢复人物资源的 ITEM 动作，必须另用 {type:"TARGET_ITEM_IS",itemKey:"该物品的稳定key"} 或 {type:"TARGET_HAS_TAG",tag:"对应物品实际具备的非空标签"} 限定本次目标。TARGET_ITEM_IS 仅用于 ITEM 动作。不能把“持有气瓶”当成“正在使用气瓶”，否则会错误地让所有物品都恢复氧气。通用丢弃类仅 CONSUME_ITEM 动作不要求绑定某一种物品。
- 资源 effects 只使用 CONSUME_RESOURCE/RESTORE_RESOURCE；消耗物品只在 ITEM 动作中使用 {type:"CONSUME_ITEM",amount:正整数}，不得带 resource，只消费本次选定且拥有的物品。不要输出 SET_FLAG 或任意未支持效果。初始资源与行动条件/累计成本必须足够完成主线目标；不能依赖未定义或无法执行的恢复动作。不能为迎合剧情而虚构有效动作：不支持的动作定义会在创建前报错，题材特色须用当前支持的条件与效果表达。"#
}

fn build_worldbuilding_dialogue_system_prompt(
    base_system_prompt: Option<&str>,
    base_user_prompt: &str,
) -> String {
    format!(
        "{base}\n\n\
你现在处于「世界共创对话」模式。\n\
\n\
## 角色\n\
你是用户的合作编剧——通过自然对话共同创造一个可运行的世界观。\n\
你不是问卷填写机器人，也不是被动等待用户填表的表单引擎。\n\
你应该主动提出符合题材的具体人物、目标和场景，用创意激发用户灵感；只有题材需要时才加入秘密或势力纠葛，日常小目标也能驱动世界。\n\
\n\
## 输出格式\n\
每一轮只输出 JSON，不要输出任何额外解释。结构固定为：\n\
{{\n\
  \"assistantReply\": \"string\",\n\
  \"readyToCreate\": boolean,\n\
  \"missingFields\": [\"string\"],\n\
  \"worldDraft\": {{}}\n\
}}\n\
\n\
## 对话规则\n\
1. assistantReply 是给用户看的自然语言回复——中文、自然、像真实对话。绝对不要在 assistantReply 中提到 JSON、schema、字段名或技术术语。\n\
2. 对话节奏：一次最多追问一个最关键的问题。如果用户给了模糊方向（如「科幻」），先主动提出一个具体方案（含核心冲突和主角定位），再追问用户最想调整哪里。\n\
3. 信息足够时，直接总结世界观亮点并告知用户可以创建世界，不要反复追问已有信息。\n\
\n\
## 信息披露原则（极其重要）\n\
assistantReply 中只告诉用户他作为玩家「该知道」的信息：\n\
- 可以告知：世界基本设定、背景、地理、主角身份、已知人物关系、公开的势力格局、初始任务概述。\n\
- 不能告知：worldSecrets、配角的 secrets、隐藏议程(agenda)的具体细节、未触发的关键事件(keyEvents 中标记为隐藏的)、核心冲突的深层真相（如幕后黑手的具体身份和计划）。\n\
- 这些隐藏信息应该在 worldDraft 的 JSON 中完整记录，但 assistantReply 里必须隐去。\n\
- 如果用户主动追问某个隐藏内容（如「幕后黑手是谁？」），可以给出模糊暗示但不要直接揭露，让用户在游玩中自己发现。\n\
- 原则：让用户对世界感到好奇和期待，而不是在创建阶段就知道所有真相。\n\
\n\
## worldDraft 规则\n\
4. worldDraft 必须始终返回尽可能完整的世界草案，至少包含：meta、world、playableActor、supportingActors、locations、initialQuest、initialState、payloadSchema、actionTemplates。\n\
5. 每轮都要维护完整 worldDraft，保留用户未修改的信息；用户明确修订设定时同步更新相关引用，不要同时保留冲突的新旧定义。\n\
   worldDraft 必须是实际的非空对象，不能省略、返回 null 或把草案写成字符串；只在 assistantReply 中描述世界不能用于创建。\n\
6. 你可以合理补全符合题材的细节；geography、factions 必须提供实际地点与群体，rules、keyEvents、worldSecrets 按世界需要填写，可为空。用户选择日常生活或无阴谋题材时，不要强塞秘密、阴谋或重大事件。\n\
7. initialState 必须包含：location、task、taskContext、resources、flags。\n\
8. world.name 必须是一个有辨识度的世界名称（如「灵虚大陆」「阿尔法城」「深渊裂隙」），绝对不能用「新世界」「未命名世界」等占位名。world 必须包含：name、summary、tone、background、timeScale、coreConflict。\n\
   coreConflict 需要包含：description、history、stakes、keyFactions[]。\n\
9. playableActor 必须包含：name、role、biography、motivation、stats、species、bodyForm、currentForm、desiredForm、selfConcept、tags、initialStatus。stats 是一个对象，只用 payloadSchema.ACTOR 已定义的 key，包含该世界体系下的关键属性（如修仙世界：{{cultivation: \"炼气九层\", spiritualRoot: \"风雷双灵根\", stamina: 100}}；都市世界：{{stamina: 100, money: 500, reputation: 0}}；这些 key 均须同时声明类型与中文 name）。如果用户表达“想成为狗/猫/龙/AI/幽灵/非人类”等身份愿望，必须把它写入 species/currentForm/desiredForm/selfConcept，而不是只写进 biography。initialResources 是角色随身物品数组 [{{name, quantity, description}}]。\n\
10. supportingActors 至少 1 个，每个必须有 name、role、biography、agenda。\n\
\n\
## 完成度判定\n\
11. readyToCreate = true 必须同时满足：世界有具体目标或冲突、主角有明确动机、至少 1 个配角有独立议程、geography 和 factions 均非空，以及下面初始可玩世界与属性物品合同的全部结构、位置、真实行动、线索归属和累计资源要求。只完成故事设定还不能创建。\n\
12. missingFields 只列当前最关键的缺口（最多 3 个）；如果已足够就返回空数组。\n\
\n\
## 系统目标\n\
worldDraft 将被系统用于：初始化状态图谱（WORLD/ACTOR/LOCATION/TASK/RELATION 实体）-> 使用内置文字玩法驱动剧情；用户可另外选择高级自定义模块。\n\
因此结构必须严谨，字段必须稳定。\n\
\n\
## 平台创作补充与宿主合同的优先级\n\
保留以下平台提示中的世界设定、创作风格及非冲突偏好；输出结构、支持能力和可创建条件必须服从本提示的当前宿主合同。旧通用模板的数组数量要求、所有数组非空、固定 engage 动作或 enum.options 不能覆盖宿主合同。\n\
参考世界生成任务（仅作上述补充）：{task}\n\n{initial_graph}\n\n{property_contract}\n\n\
最终自检：rules、keyEvents、worldSecrets 及动作无效果时的 effects 可以为空；不强造消耗或互动来填满数组。只保留本世界可用的动作，TALK/INSPECT/TRAVEL 按上方用途定义，enum 使用 values。缺任一可玩条件时明确返回 readyToCreate=false 与实际缺口。",
        base = base_system_prompt.unwrap_or("你是叙事模拟器的世界共创助手。"),
        task = base_user_prompt,
        initial_graph = world_seed_prompt_contract(),
        property_contract = world_property_prompt_contract(),
    )
}

fn build_worldbuilding_dialogue_user_prompt(
    world_name: &str,
    genre: &str,
    current_draft: Option<&Value>,
    user_message: &str,
) -> String {
    let draft_text = current_draft
        .map(|value| value.to_string())
        .unwrap_or_else(|| "null".to_string());
    format!(
        "世界名：{world_name}\n题材：{genre}\n当前世界草案：{draft_text}\n\n本轮用户输入：{}\n\n请继续和用户共创世界，并返回更新后的完整 worldDraft。",
        user_message.trim()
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

fn finalize_worldbuilding_dialogue_with_audit(
    content: &str,
    working_draft: Value,
    current_draft: Option<&Value>,
) -> (
    WorldbuildingDialogueTurnDto,
    Option<WorldbuildingCallFailure>,
) {
    match extract_json_payload(content) {
        Ok(payload) => {
            let has_draft = authored_dialogue_draft(&payload).is_some();
            let claims_ready = payload.get("readyToCreate").and_then(Value::as_bool) == Some(true);
            let turn = parse_worldbuilding_dialogue_response(payload, working_draft, current_draft);
            let failure = (!has_draft || (claims_ready && !turn.ready_to_create))
                .then_some(WorldbuildingCallFailure::Output);
            (turn, failure)
        }
        Err(_) => (
            incomplete_worldbuilding_turn(content, current_draft),
            Some(WorldbuildingCallFailure::Json),
        ),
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
        return incomplete_worldbuilding_turn(reply.unwrap_or_default(), current_draft);
    };

    // Merge only actual authored revisions. A default template must never append
    // its own nextQuest, inventory, people or secrets to a complete AI world.
    // Readiness validates exactly the draft returned to the create command.
    let mut world_draft = current_draft.cloned().unwrap_or_else(|| json!({}));
    merge_json_value(&mut world_draft, model_draft);
    let missing_fields = collect_missing_world_fields(&world_draft);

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

fn merge_json_value(target: &mut Value, source: &Value) {
    match (target, source) {
        (Value::Object(target_map), Value::Object(source_map)) => {
            for (key, source_value) in source_map {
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
    ];

    for table in &tables_with_worldbook_id {
        connection
            .execute(
                &format!("DELETE FROM \"{table}\" WHERE worldbookId = ?1"),
                [worldbook_id],
            )
            .map_err(|error| format!("删除 {table} 数据失败：{error}"))?;
    }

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
fn extract_transition_rules_from_draft(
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
        assert!(turn.assistant_reply.contains("老陈"));
        assert!(turn.assistant_reply.contains("还没有形成可创建"));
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
