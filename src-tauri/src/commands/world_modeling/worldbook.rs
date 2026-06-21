use std::collections::HashMap;
use std::time::Instant;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};

use crate::{
    app_state::AppState,
    commands::state_machine::graph::sync_world_state_entities,
    commands::state_machine::schema::{default_entity_types_with_payload, default_transition_rules},
    llm::{
        call_openai_compatible_model, estimate_token_count, extract_json_payload, render_template,
        stream_openai_compatible_model, ResolvedModelConfig,
    },
    models::{
        CreateWorldbookInput, GenerateWorldbuildingDialogueTurnInput, StreamProgressDto,
        StreamWorldbookGenerationInput, StreamWorldbuildingDialogueTurnInput, TransitionRules,
        WorldbookVersionSummaryDto, WorldbuildingDialogueMessageDto, WorldbuildingDialogueTurnDto,
    },
    services::world_runtime::load_default_chat_model,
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
    let payload = prepare_worldbook_payload(input, &genre)?;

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
        genre.as_str(),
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

    sync_world_state_entities(
        &transaction,
        worldbook_id,
        branch_id,
        playable_actor_id,
        payload.world_name.as_str(),
        payload.summary.as_str(),
        payload.playable_actor.name.as_str(),
        payload.playable_actor.role.as_str(),
        payload.playable_actor.biography.as_str(),
        payload.initial_state.current_scene.as_str(),
        payload.initial_state.current_task.as_str(),
    )?;

    // ── Phase 4: 从 rawDefinition 提取 actionTemplates 和 payloadSchema 写入 WorldStateSchema ──
    let transition_rules = extract_transition_rules_from_draft(&payload.raw_definition);
    let entity_types = default_entity_types_with_payload(&payload.raw_definition);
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

    transaction
        .commit()
        .map_err(|error| format!("提交世界观创建事务失败：{error}"))?;

    get_worldbook_version_summary(&connection, worldbook_version_id)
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
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let brief = build_worldbuilding_brief(&input.history, input.user_message.as_str());
    let world_defaults = (derive_world_name_from_brief(brief.as_str()), "自由".to_string());
    let mut working_draft = build_worldbook_draft_template(
        world_defaults.0.as_str(),
        world_defaults.1.as_str(),
        brief.as_str(),
    );
    let current_draft = parse_optional_json_object(input.current_draft_json.as_deref());
    if let Some(existing_draft) = current_draft.as_ref() {
        merge_json_value(&mut working_draft, existing_draft);
    }

    let missing_fields = collect_missing_world_fields(&working_draft);
    let default_reply = if missing_fields.is_empty() {
        "我已经把这个世界收束成可创建状态了。你可以直接创建世界；如果还想微调，我也可以继续改主角、地点、冲突或开场任务。".to_string()
    } else {
        format!(
            "我已经整理出一版世界草案。现在最关键还缺：{}。你只要先补这一点，我就能继续把世界收束得更稳。",
            missing_fields.join("、")
        )
    };

    let skill = load_world_generation_skill(&connection)?;
    let mut raw_response = None;
    let mut model_result = None;

    // 解析模型：优先使用技能绑定的模型，否则回退到默认对话模型
    let resolved_model = skill
        .as_ref()
        .and_then(|s| s.model.clone())
        .or_else(|| load_default_chat_model(&connection).ok().flatten());

    let dialogue_result = if let Some(model) = resolved_model.as_ref() {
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

        let started_at = Instant::now();
        let result = call_openai_compatible_model(
            model,
            messages,
            skill.as_ref().and_then(|s| s.params.clone()),
            &paths.encryption_key_path,
        )
        .await?;
        let latency_ms = started_at.elapsed().as_millis() as i64;
        raw_response = Some(result.content.clone());
        model_result = Some((result.clone(), latency_ms, model.clone()));

        match extract_json_payload(result.content.as_str()) {
            Ok(payload) => parse_worldbuilding_dialogue_response(
                payload,
                working_draft.clone(),
                default_reply.clone(),
            ),
            Err(_) => WorldbuildingDialogueTurnDto {
                assistant_reply: default_reply.clone(),
                ready_to_create: missing_fields.is_empty(),
                missing_fields: missing_fields.clone(),
                world_draft: working_draft.clone(),
            },
        }
    } else {
        return Err(
            "未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".to_string(),
        );
    };

    if let Some((result, latency_ms, model)) = model_result {
        let response_json = serde_json::to_string_pretty(&dialogue_result)
            .map_err(|error| format!("格式化世界共创结果失败：{error}"))?;
        connection
            .execute(
                r#"
          INSERT INTO LlmCallLog (
            worldbookId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
            skillKey, skillVersion, modelName, providerName, skill, response,
            inputTokens, outputTokens, latencyMs, errorType, errorMessage,
            generatedFromMetaSkillKey, generatedFromMetaSkillVersion, branchId, createdAt
          )
          VALUES (?1, NULL, NULL, NULL, NULL, 'world_generation_dialogue', 1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP)
          "#,
                params![
                    rusqlite::types::Null,
                    model.name.as_str(),
                    model.provider.as_deref(),
                    build_worldbuilding_log_prompt(
                        world_defaults.0.as_str(),
                        world_defaults.1.as_str(),
                        &input.history,
                        input.user_message.as_str(),
                    ),
                    raw_response.unwrap_or(response_json),
                    result.prompt_tokens,
                    result.completion_tokens,
                    latency_ms,
                ],
            )
            .map_err(|error| format!("写入世界共创日志失败：{error}"))?;
    }

    Ok(dialogue_result)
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
            let connection = Connection::open(&paths.database_path)
                .map_err(|error| format!("打开数据库失败：{error}"))?;

            let world_defaults = ("新世界".to_string(), "自由".to_string());

            let brief = build_worldbuilding_brief(&input.history, input.user_message.as_str());
            let mut working_draft =
                build_worldbook_draft_template(world_defaults.0.as_str(), world_defaults.1.as_str(), brief.as_str());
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

            let params = skill.as_ref().and_then(|s| s.params.clone());
            let rendered_prompt_for_log = messages
                .iter()
                .filter_map(|message| message.get("content").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n");
            let rid = request_id.clone();
            let streamed = stream_openai_compatible_model(
                &model,
                messages,
                params,
                &paths.encryption_key_path,
                |chunk| {
                    emit(StreamProgressDto {
                        request_id: rid.clone(),
                        stage: "chunk".to_string(),
                        chunk: Some(chunk),
                        content: None,
                        error: None,
                    });
                },
            )
            .await?;

            // 解析完整响应
            let stream_missing_fields = collect_missing_world_fields(&working_draft);
            let default_reply = if stream_missing_fields.is_empty() {
                "我已经把这个世界收束成可创建状态了。".to_string()
            } else {
                format!("还缺：{}。", stream_missing_fields.join("、"))
            };

            let dialogue_result = match extract_json_payload(streamed.as_str()) {
                Ok(payload) => parse_worldbuilding_dialogue_response(
                    payload,
                    working_draft,
                    default_reply,
                ),
                Err(_) => {
                    // 模型没有返回结构化 JSON，把原始文本当成 assistantReply
                    let collected_missing = collect_missing_world_fields(&working_draft);
                    WorldbuildingDialogueTurnDto {
                        assistant_reply: streamed.clone(),
                        ready_to_create: collected_missing.is_empty(),
                        missing_fields: collected_missing,
                        world_draft: working_draft,
                    }
                }
            };

            let result_json = serde_json::to_string(&dialogue_result)
                .map_err(|error| format!("格式化世界共创结果失败：{error}"))?;
            let input_tokens = estimate_token_count(rendered_prompt_for_log.as_str());
            let output_tokens = estimate_token_count(streamed.as_str());

            // 写日志
            let _ = connection.execute(
                r#"
                INSERT INTO LlmCallLog (
                    worldbookId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
                    skillKey, skillVersion, modelName, providerName, skill, response,
                    inputTokens, outputTokens, latencyMs, errorType, errorMessage,
                    generatedFromMetaSkillKey, generatedFromMetaSkillVersion, branchId, createdAt
                )
                VALUES (?1, NULL, NULL, NULL, NULL, 'world_generation_dialogue', 1, ?2, ?3, 'stream', ?4, ?5, ?6, NULL, NULL, NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP)
                "#,
                params![
                    rusqlite::types::Null,
                    model.name.as_str(),
                    model.provider.as_deref(),
                    &result_json,
                    input_tokens,
                    output_tokens,
                ],
            );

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

    let parsed_text = parsed.to_string();
    let playable_actor_profile = normalize_playable_actor_profile(
        value_at(&parsed, &["playableActor"])
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default())),
        [
            playable_actor_role.as_str(),
            playable_actor_biography.as_str(),
            parsed_text.as_str(),
        ],
    );

    Ok(PreparedWorldbookPayload {
        world_name,
        source_type: "TEMPLATE_JSON".to_string(),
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
        profile_object.insert("selfConcept".to_string(), Value::String(combined_text.clone()));
    }
    if let Some(form) = inferred_form {
        insert_string_if_missing(&mut profile_object, "desiredForm", form.as_str());
        insert_string_if_missing(&mut profile_object, "currentForm", form.as_str());
        insert_string_if_missing(&mut profile_object, "bodyForm", form.as_str());
        if is_non_human_form(form.as_str()) {
            insert_string_if_missing(&mut profile_object, "species", form.as_str());
            let tags = profile_object
                .entry("tags".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            append_unique_tag(tags, "非人");
            if matches!(form.as_str(), "狗" | "猫" | "龙" | "鸟" | "狐狸") {
                append_unique_tag(tags, "动物");
            }
            if form == "AI" {
                append_unique_tag(tags, "AI");
            }
        }
    } else {
        normalize_default_human_identity(&mut profile_object);
    }

    Value::Object(profile_object)
}

fn normalize_default_human_identity(profile_object: &mut serde_json::Map<String, Value>) {
    let suspicious_non_human = ["猫", "狗", "龙", "AI", "幽灵", "妖", "狐狸"];
    for key in ["species", "bodyForm", "currentForm", "desiredForm"] {
        let should_reset = profile_object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .map(|value| suspicious_non_human.iter().any(|item| value.eq_ignore_ascii_case(item)))
            .unwrap_or(true);
        if should_reset {
            profile_object.insert(key.to_string(), Value::String("人类".to_string()));
        }
    }
    let tags = profile_object
        .entry("tags".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    remove_tags(tags, &["非人", "动物", "AI"]);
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

fn remove_tags(tags: &mut Value, removed: &[&str]) {
    let Some(items) = tags.as_array_mut() else {
        return;
    };
    items.retain(|item| {
        item.as_str()
            .map(|text| !removed.iter().any(|tag| text.eq_ignore_ascii_case(tag)))
            .unwrap_or(true)
    });
}

fn infer_desired_form_from_text(text: &str) -> Option<String> {
    let normalized = text.to_lowercase();
    let candidates: [(&str, &[&str]); 7] = [
        ("狗", &["成为一只狗", "成为狗", "当狗", "做狗", "变成狗"]),
        ("猫", &["成为一只猫", "成为猫", "当猫", "做猫", "变成猫"]),
        ("龙", &["成为龙", "变成龙"]),
        ("AI", &["成为ai", "成为 ai", "变成ai", "变成 ai", "成为人工智能"]),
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

fn is_non_human_form(form: &str) -> bool {
    !matches!(form, "人" | "人类" | "human" | "普通人类")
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
        return clamp_world_name(trimmed);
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
        || normalized.chars().count() > 12
        || normalized.starts_with("我想")
        || normalized.starts_with("我想体验")
        || normalized.starts_with("我想要")
        || normalized.starts_with("体验")
        || normalized.contains("别的随机")
        || normalized.contains("主角叫")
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
        .filter(|ch| !matches!(ch, ':' | '：' | ',' | '，' | ';' | '；' | '\n' | '\r' | '\t'))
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
        mc.apiKey
      FROM SkillTemplate st
      JOIN SkillVersion sv
        ON sv.templateId = st.id AND sv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
      WHERE st.key = 'world_generation_dialogue'
      ORDER BY sv.version DESC
      LIMIT 1
      "#,
            [],
            |row| {
                let params_text: Option<String> = row.get(2)?;
                let model_name: Option<String> = row.get(3)?;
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
        "templateVersion": "2.0.0",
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
          "secrets": ["知道一个关键秘密"],
          "relationshipHints": ["与主控角色存在明确利益冲突"],
          "initialResources": [],
          "tags": ["强势", "有隐藏动机"]
        }
      ],
      "initialState": {
        "location": "主场景",
        "task": "先确认第一轮最值得推进的冲突",
        "taskContext": "故事开端需要明确最紧迫的目标。",
        "initialItems": [{ "name": "基础装备", "quantity": 1, "description": "角色随身物品", "category": "道具" }],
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
你应该主动提出有张力的设定提案（冲突、秘密、势力纠葛），用创意激发用户灵感。\n\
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
4. worldDraft 必须始终返回尽可能完整的世界草案，至少包含：meta、world、playableActor、supportingActors、initialState。\n\
5. 每轮都要维护完整 worldDraft——只增不减，不要丢失已有信息，新信息与已有事实不得矛盾。\n\
6. 你可以（也应该）合理补全细节——geography、factions、rules、keyEvents、worldSecrets 不能为空数组；用创意填充而非留空。\n\
7. initialState 必须包含：location、task、taskContext、resources、flags。\n\
8. world.name 必须是一个有辨识度的世界名称（如「灵虚大陆」「阿尔法城」「深渊裂隙」），绝对不能用「新世界」「未命名世界」等占位名。world 必须包含：name、summary、tone、background、timeScale、coreConflict。\n\
   coreConflict 需要包含：description、history、stakes、keyFactions[]。\n\
9. playableActor 必须包含：name、role、biography、motivation、stats、species、bodyForm、currentForm、desiredForm、selfConcept、tags、initialStatus。stats 是一个对象，包含该世界体系下的关键属性（如修仙世界：{{修为: \"炼气九层\", 灵根: \"风雷双灵根\", 体力: 100}}；都市世界：{{体力: 100, 金钱: 500, 声望: 0}}）。如果用户表达“想成为狗/猫/龙/AI/幽灵/非人类”等身份愿望，必须把它写入 species/currentForm/desiredForm/selfConcept，而不是只写进 biography。initialResources 是角色随身物品数组 [{{name, quantity, description}}]。\n\
10. supportingActors 至少 1 个，每个必须有 name、role、biography、agenda。\n\
\n\
## 完成度判定\n\
11. readyToCreate = true 的条件：世界有核心冲突、主角有明确动机、至少 1 个配角有独立议程、初始场景和任务已定义、geography 和 factions 均非空。\n\
12. missingFields 只列当前最关键的缺口（最多 3 个）；如果已足够就返回空数组。\n\
\n\
## 系统目标\n\
worldDraft 将被系统用于：初始化状态图谱（WORLD/ACTOR/LOCATION/TASK/RELATION 实体）-> 生成 12 个世界技能模块 -> 驱动叙事引擎运行。\n\
因此结构必须严谨，字段必须稳定。\n\
\n\
参考世界生成任务：{task}",
        base = base_system_prompt.unwrap_or("你是叙事模拟器的世界共创助手。"),
        task = base_user_prompt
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

fn parse_worldbuilding_dialogue_response(
    payload: Value,
    working_draft: Value,
    default_reply: String,
) -> WorldbuildingDialogueTurnDto {
    let mut world_draft = payload
        .get("worldDraft")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| working_draft.clone());
    merge_json_value(&mut world_draft, &working_draft);

    let missing_fields = collect_missing_world_fields(&world_draft);
    let ready_to_create = payload
        .get("readyToCreate")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && missing_fields.is_empty();
    let assistant_reply = payload
        .get("assistantReply")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(default_reply.as_str())
        .to_string();
    let model_missing_fields = payload
        .get("missingFields")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    WorldbuildingDialogueTurnDto {
        assistant_reply,
        ready_to_create,
        missing_fields: if ready_to_create || missing_fields.is_empty() {
            Vec::new()
        } else if model_missing_fields.is_empty() {
            missing_fields
        } else {
            model_missing_fields
        },
        world_draft,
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

    checks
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
        .collect()
}

fn value_at_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = value;
    for key in path.split('.') {
        current = current.get(key)?;
    }
    Some(current)
}

fn merge_json_value(target: &mut Value, source: &Value) {
    if target.is_null() {
        *target = source.clone();
        return;
    }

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
        (Value::Array(target_items), Value::Array(source_items)) => {
            if !source_items.is_empty() {
                *target_items = source_items.clone();
            }
        }
        (target_val, source_val) => {
            if !source_val.is_null() {
                *target_val = source_val.clone();
            }
        }
    }
}

fn build_worldbuilding_log_prompt(
    world_name: &str,
    genre: &str,
    history: &[WorldbuildingDialogueMessageDto],
    user_message: &str,
) -> String {
    let history_text = history
        .iter()
        .map(|message| format!("{}: {}", message.role, message.content))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "世界名：{world_name}\n题材：{genre}\n历史对话：\n{history_text}\n\n本轮用户输入：{}",
        user_message.trim()
    )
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
fn extract_transition_rules_from_draft(raw_definition: &Value) -> TransitionRules {
    let templates_value = raw_definition.get("actionTemplates");
    if let Some(arr) = templates_value.and_then(Value::as_array) {
        let templates: Vec<crate::models::ActionTemplate> = arr
            .iter()
            .filter_map(|item| serde_json::from_value(item.clone()).ok())
            .collect();
        if !templates.is_empty() {
            return TransitionRules {
                action_templates: templates,
            };
        }
    }
    default_transition_rules()
}
