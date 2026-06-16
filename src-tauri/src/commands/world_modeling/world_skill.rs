use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    llm::{
        call_openai_compatible_model, extract_json_payload, ModelCallResult, ResolvedModelConfig,
    },
    models::{
        CreateWorldSkillVersionInput, GenerateWorldSkillInput, WorldSkillModuleDetailDto,
        WorldSkillSummaryDto, WorldSkillVersionDetailDto,
    },
    services::support::validate_optional_json_text,
};

struct WorldContext {
    project_id: i64,
    worldbook_version_id: i64,
    world_name: String,
    world_summary: String,
    world_rules: Value,
    genre: String,
    playable_actor_name: String,
    playable_actor_role: Option<String>,
    playable_actor_biography: Option<String>,
}

struct GeneratedDraft {
    system_prompt: String,
    user_prompt: String,
    input_params: Option<String>,
    params: Option<String>,
    output_schema: Option<String>,
    generated_by: String,
    selected_model_id: Option<i64>,
    model_name: Option<String>,
}

const WORLD_SKILL_MODULE_KEYS: [&str; 12] = [
    "WORLD_CONTEXT_NORMALIZER",
    "DIALOGUE_INTENT_PARSER",
    "NARRATIVE_PLANNER",
    "NARRATIVE_WRITER",
    "CHOICE_GENERATOR",
    "STATE_UPDATER",
    "MEMORY_EXTRACTOR",
    "MEMORY_COMPRESSOR",
    "RETRIEVAL_ASSEMBLER",
    "LOOP_GUARD",
    "STYLE_GUARD",
    "EVAL_JUDGE",
];

#[tauri::command]
pub fn list_world_skill_modules(
    state: State<'_, AppState>,
) -> Result<Vec<WorldSkillSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        wsm.id,
        wsm.packId,
        wsp.worldbookVersionId,
        wsm.moduleKey,
        wsm.status,
        wsp.status,
        wsm.activeVersion,
        mc.name,
        wsmv.generatedFromMetaSkillKey,
        wb.name,
        wbv.name,
        wbv.version,
        wsm.updatedAt
      FROM WorldSkillModule wsm
      JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
      LEFT JOIN WorldbookVersion wbv ON wbv.id = wsp.worldbookVersionId
      LEFT JOIN Worldbook wb ON wb.id = wbv.worldbookId
      LEFT JOIN WorldSkillModuleVersion wsmv
        ON wsmv.moduleId = wsm.id AND wsmv.version = wsm.activeVersion
      LEFT JOIN ModelConfig mc ON mc.id = wsmv.selectedModelId
      ORDER BY wsm.updatedAt DESC, wsm.id DESC
      "#,
        )
        .map_err(|error| format!("准备世界技能查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(WorldSkillSummaryDto {
                id: row.get(0)?,
                pack_id: row.get(1)?,
                worldbook_version_id: row.get(2)?,
                module_key: row.get(3)?,
                module_status: row.get(4)?,
                pack_status: row.get(5)?,
                active_version: row.get(6)?,
                selected_model_name: row.get(7)?,
                generated_from_meta_skill_key: row.get(8)?,
                worldbook_name: row.get(9)?,
                worldbook_version_name: row.get(10)?,
                worldbook_version_number: row.get(11)?,
                updated_at: row.get(12)?,
            })
        })
        .map_err(|error| format!("执行世界技能查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取世界技能列表失败：{error}"))
}

#[tauri::command]
pub fn get_world_skill_module_detail(
    state: State<'_, AppState>,
    module_id: i64,
) -> Result<WorldSkillModuleDetailDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    load_world_skill_module_detail(&connection, module_id)
}

#[tauri::command]
pub fn generate_world_skill_module(
    state: State<'_, AppState>,
    input: GenerateWorldSkillInput,
) -> Result<WorldSkillModuleDetailDto, String> {
    let module_key = input.module_key.trim().to_uppercase();
    if !WORLD_SKILL_MODULE_KEYS.contains(&module_key.as_str()) {
        return Err("世界技能模块 Key 无效".to_string());
    }

    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let context = load_world_context(&connection, input.worldbook_version_id)?;
    let pack_id = ensure_world_skill_pack(&connection, input.worldbook_version_id)?;
    let existing_module = connection
        .query_row(
            r#"
      SELECT id, status
      FROM WorldSkillModule
      WHERE packId = ?1 AND moduleKey = ?2
      LIMIT 1
      "#,
            params![pack_id, module_key.as_str()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|error| format!("读取现有世界技能模块失败：{error}"))?;

    if let Some((module_id, status)) = existing_module.as_ref() {
        if status == "PUBLISHED" && !input.force {
            return load_world_skill_module_detail(&connection, *module_id);
        }
    }

    let generated_meta = load_meta_skill_binding(&connection, &module_key)?;
    let draft = build_world_skill_draft(&paths.encryption_key_path, &generated_meta, &module_key, &context)?;
    let version_json = json!({
      "systemPrompt": draft.system_prompt,
      "userPrompt": draft.user_prompt,
      "inputParams": draft.input_params.as_ref().and_then(|text| serde_json::from_str::<Value>(text).ok()),
      "params": draft.params.as_ref().and_then(|text| serde_json::from_str::<Value>(text).ok()),
      "outputSchema": draft.output_schema.as_ref().and_then(|text| serde_json::from_str::<Value>(text).ok()),
      "generatedBy": draft.generated_by,
    });

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启世界技能生成事务失败：{error}"))?;

    let module_id = if let Some((id, _)) = existing_module {
        id
    } else {
        transaction
      .execute(
        r#"
        INSERT INTO WorldSkillModule (packId, moduleKey, status, activeVersion, createdAt, updatedAt)
        VALUES (?1, ?2, 'DRAFT', NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
        "#,
        params![pack_id, module_key.as_str()],
      )
      .map_err(|error| format!("创建世界技能模块失败：{error}"))?;
        transaction.last_insert_rowid()
    };

    let next_version = transaction
    .query_row(
      r#"SELECT COALESCE(MAX(version), 0) + 1 FROM WorldSkillModuleVersion WHERE moduleId = ?1"#,
      [module_id],
      |row| row.get::<_, i64>(0),
    )
    .map_err(|error| format!("计算世界技能版本号失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO WorldSkillModuleVersion (
        moduleId, version, systemPrompt, userPrompt, inputParams, params, outputSchema,
        selectedModelId, generatedFromMetaSkillKey, generatedFromMetaSkillVersion,
        generationError, isPublished, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        module_id,
        next_version,
        draft.system_prompt.as_str(),
        draft.user_prompt.as_str(),
        draft.input_params.as_deref(),
        draft.params.as_deref(),
        draft.output_schema.as_deref(),
        draft.selected_model_id.or(generated_meta.selected_model_id),
        generated_meta.meta_skill_key.as_str(),
        generated_meta.meta_skill_version,
      ],
    )
    .map_err(|error| format!("写入世界技能版本失败：{error}"))?;
    let version_id = transaction.last_insert_rowid();

    transaction
    .execute(
      r#"UPDATE WorldSkillModuleVersion SET isPublished = 0 WHERE moduleId = ?1 AND id <> ?2"#,
      params![module_id, version_id],
    )
    .map_err(|error| format!("重置世界技能发布状态失败：{error}"))?;

    transaction
        .execute(
            r#"
      UPDATE WorldSkillModule
      SET status = 'PUBLISHED', activeVersion = ?2, updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![module_id, next_version],
        )
        .map_err(|error| format!("更新世界技能模块状态失败：{error}"))?;

    transaction
    .execute(
      r#"UPDATE WorldSkillPack SET status = 'PUBLISHED', updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      [pack_id],
    )
    .map_err(|error| format!("更新世界技能包状态失败：{error}"))?;

    transaction
    .execute(
      r#"
      INSERT INTO LlmCallLog (
        projectId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
        generatedFromMetaSkillKey, generatedFromMetaSkillVersion,
        skillKey, skillVersion, modelName, providerName, skill, response,
        inputTokens, outputTokens, cost, latencyMs, errorType, errorMessage, branchId, createdAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?6, ?7, ?8, 'generic-simulator-desktop', ?9, ?10, NULL, NULL, NULL, 0, NULL, NULL, NULL, CURRENT_TIMESTAMP)
      "#,
      params![
        context.project_id,
        context.worldbook_version_id,
        pack_id,
        module_key.as_str(),
        version_id,
        generated_meta.meta_skill_key.as_str(),
        generated_meta.meta_skill_version,
        draft.model_name.as_deref().unwrap_or(generated_meta.model_name.as_str()),
        format!("{}\n\n{}", draft.system_prompt, draft.user_prompt),
        serde_json::to_string_pretty(&version_json).map_err(|error| format!("格式化世界技能日志失败：{error}"))?,
      ],
    )
    .map_err(|error| format!("写入世界技能生成日志失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交世界技能生成事务失败：{error}"))?;

    load_world_skill_module_detail(&connection, module_id)
}

#[tauri::command]
pub fn create_world_skill_version(
    state: State<'_, AppState>,
    input: CreateWorldSkillVersionInput,
) -> Result<WorldSkillModuleDetailDto, String> {
    let user_prompt = input.user_prompt.trim().to_string();
    if user_prompt.is_empty() {
        return Err("用户提示词不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let module_exists = connection
        .query_row(
            r#"SELECT 1 FROM WorldSkillModule WHERE id = ?1 LIMIT 1"#,
            [input.module_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| format!("检查世界技能模块失败：{error}"))?;

    if module_exists.is_none() {
        return Err("世界技能模块不存在".to_string());
    }

    let next_version = connection
    .query_row(
      r#"SELECT COALESCE(MAX(version), 0) + 1 FROM WorldSkillModuleVersion WHERE moduleId = ?1"#,
      [input.module_id],
      |row| row.get::<_, i64>(0),
    )
    .map_err(|error| format!("计算世界技能版本号失败：{error}"))?;

    let system_prompt = normalize_optional_string(input.system_prompt);
    let input_params = validate_optional_json_text(input.input_params, "输入参数 JSON")?;
    let params_json = validate_optional_json_text(input.params, "模型参数 JSON")?;
    let output_schema = validate_optional_json_text(input.output_schema, "输出结构 JSON")?;

    connection
    .execute(
      r#"
      INSERT INTO WorldSkillModuleVersion (
        moduleId, version, systemPrompt, userPrompt, inputParams, params, outputSchema,
        selectedModelId, generatedFromMetaSkillKey, generatedFromMetaSkillVersion,
        generationError, isPublished, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, NULL, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        input.module_id,
        next_version,
        system_prompt,
        user_prompt,
        input_params,
        params_json,
        output_schema,
        input.selected_model_id,
      ],
    )
    .map_err(|error| format!("创建世界技能版本失败：{error}"))?;

    connection
    .execute(
      r#"UPDATE WorldSkillModule SET status = 'DRAFT', updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      [input.module_id],
    )
    .map_err(|error| format!("更新世界技能模块状态失败：{error}"))?;

    load_world_skill_module_detail(&connection, input.module_id)
}

#[tauri::command]
pub fn publish_world_skill_version(
    state: State<'_, AppState>,
    module_id: i64,
    version_id: i64,
) -> Result<WorldSkillModuleDetailDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let version_number = connection
        .query_row(
            r#"SELECT version FROM WorldSkillModuleVersion WHERE id = ?1 AND moduleId = ?2"#,
            params![version_id, module_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界技能版本失败：{error}"))?
        .ok_or_else(|| "世界技能版本不存在".to_string())?;

    let pack_id = connection
        .query_row(
            r#"SELECT packId FROM WorldSkillModule WHERE id = ?1 LIMIT 1"#,
            [module_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界技能模块失败：{error}"))?
        .ok_or_else(|| "世界技能模块不存在".to_string())?;

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启世界技能发布事务失败：{error}"))?;

    transaction
        .execute(
            r#"UPDATE WorldSkillModuleVersion SET isPublished = 0 WHERE moduleId = ?1"#,
            [module_id],
        )
        .map_err(|error| format!("重置世界技能版本发布状态失败：{error}"))?;

    transaction
        .execute(
            r#"UPDATE WorldSkillModuleVersion SET isPublished = 1 WHERE id = ?1"#,
            [version_id],
        )
        .map_err(|error| format!("发布世界技能版本失败：{error}"))?;

    transaction
        .execute(
            r#"
      UPDATE WorldSkillModule
      SET status = 'PUBLISHED', activeVersion = ?2, updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![module_id, version_number],
        )
        .map_err(|error| format!("更新世界技能模块活动版本失败：{error}"))?;

    transaction
    .execute(
      r#"UPDATE WorldSkillPack SET status = 'PUBLISHED', updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      [pack_id],
    )
    .map_err(|error| format!("更新世界技能包状态失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交世界技能发布事务失败：{error}"))?;

    load_world_skill_module_detail(&connection, module_id)
}

fn load_world_context(
    connection: &Connection,
    worldbook_version_id: i64,
) -> Result<WorldContext, String> {
    connection
        .query_row(
            r#"
      SELECT
        sp.id,
        wbv.id,
        wbv.name,
        COALESCE(wbv.summary, ''),
        COALESCE(wbv.rules, '[]'),
        sp.genre,
        COALESCE(a.name, '主控角色'),
        a.role,
        a.biography
      FROM WorldbookVersion wbv
      JOIN Worldbook wb ON wb.id = wbv.worldbookId
      JOIN SimulationProject sp ON sp.id = wb.projectId
      LEFT JOIN Actor a ON a.worldbookId = wb.id AND a.isPlayable = 1
      WHERE wbv.id = ?1
      ORDER BY a.updatedAt DESC, a.id DESC
      LIMIT 1
      "#,
            [worldbook_version_id],
            |row| {
                let rules_text: String = row.get(4)?;
                let world_rules = serde_json::from_str::<Value>(&rules_text)
                    .unwrap_or_else(|_| Value::Array(Vec::new()));
                Ok(WorldContext {
                    project_id: row.get(0)?,
                    worldbook_version_id: row.get(1)?,
                    world_name: row.get(2)?,
                    world_summary: row.get(3)?,
                    world_rules,
                    genre: row.get(5)?,
                    playable_actor_name: row.get(6)?,
                    playable_actor_role: row.get(7)?,
                    playable_actor_biography: row.get(8)?,
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取世界版本上下文失败：{error}"))?
        .ok_or_else(|| "世界版本不存在".to_string())
}

fn ensure_world_skill_pack(
    connection: &Connection,
    worldbook_version_id: i64,
) -> Result<i64, String> {
    if let Some(pack_id) = connection
        .query_row(
            r#"
      SELECT id
      FROM WorldSkillPack
      WHERE worldbookVersionId = ?1
      ORDER BY updatedAt DESC, id DESC
      LIMIT 1
      "#,
            [worldbook_version_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取世界技能包失败：{error}"))?
    {
        return Ok(pack_id);
    }

    let blueprint_version = connection
    .query_row(
      r#"SELECT activeVersion FROM SkillTemplate WHERE key = 'meta.world_skill_blueprint' LIMIT 1"#,
      [],
      |row| row.get::<_, Option<i64>>(0),
    )
    .optional()
    .map_err(|error| format!("读取世界技能蓝图版本失败：{error}"))?
    .flatten();

    connection
    .execute(
      r#"
      INSERT INTO WorldSkillPack (
        worldbookVersionId, status, generatedFromBlueprintKey, generatedFromBlueprintVersion, createdAt, updatedAt
      )
      VALUES (?1, 'DRAFT', 'meta.world_skill_blueprint', ?2, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![worldbook_version_id, blueprint_version],
    )
    .map_err(|error| format!("创建世界技能包失败：{error}"))?;

    Ok(connection.last_insert_rowid())
}

fn load_meta_skill_binding(
    connection: &Connection,
    module_key: &str,
) -> Result<MetaSkillBinding, String> {
    let meta_skill_key = module_meta_key(module_key);
    let binding = connection
        .query_row(
            r#"
      SELECT
        st.activeVersion,
        st.selectedModelId,
        mc.name,
        mc.provider,
        mc.apiUrl,
        mc.apiKey,
        sv.systemPrompt,
        sv.userPrompt,
        sv.params
      FROM SkillTemplate st
      LEFT JOIN SkillVersion sv ON sv.templateId = st.id AND sv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
      WHERE st.key = ?1
      ORDER BY sv.version DESC
      LIMIT 1
      "#,
            [meta_skill_key],
            |row| {
                let params_text: Option<String> = row.get(8)?;
                let model_name: Option<String> = row.get(2)?;
                Ok(MetaSkillBinding {
                    meta_skill_key: meta_skill_key.to_string(),
                    meta_skill_version: row.get::<_, Option<i64>>(0)?,
                    selected_model_id: row.get::<_, Option<i64>>(1)?,
                    model_name: model_name
                        .clone()
                        .unwrap_or_else(|| "desktop-fallback".to_string()),
                    system_prompt: row.get(6)?,
                    user_prompt: row.get(7)?,
                    params: params_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    model: model_name.map(|name| ResolvedModelConfig {
                        name,
                        provider: row.get::<_, Option<String>>(3).ok().flatten(),
                        api_url: row
                            .get::<_, Option<String>>(4)
                            .ok()
                            .flatten()
                            .unwrap_or_default(),
                        api_key: row.get::<_, Option<String>>(5).ok().flatten(),
                    }),
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取平台元技能绑定失败：{error}"))?;

    Ok(binding.unwrap_or_else(|| MetaSkillBinding {
        meta_skill_key: meta_skill_key.to_string(),
        meta_skill_version: None,
        selected_model_id: None,
        model_name: "desktop-fallback".to_string(),
        system_prompt: None,
        user_prompt: None,
        params: None,
        model: None,
    }))
}

fn build_world_skill_draft(
    encryption_key_path: &std::path::Path,
    meta_binding: &MetaSkillBinding,
    module_key: &str,
    context: &WorldContext,
) -> Result<GeneratedDraft, String> {
    let fallback = build_world_skill_fallback_draft(module_key, context);
    let Some(model) = meta_binding.model.as_ref() else {
        return Ok(fallback);
    };

    let system_prompt = format!(
        "{}\n\n你现在负责为桌面模拟器生成“世界技能模块草案”。你必须只输出 JSON，不要输出任何额外说明。\n输出结构固定为：{{\"systemPrompt\":\"string\",\"userPrompt\":\"string\",\"inputParams\":null,\"params\":null,\"outputSchema\":null}}\n要求：\n1. systemPrompt 与 userPrompt 必须直接服务于运行期，不是解释文案。\n2. 允许参考 fallbackDraft，但必须根据当前世界事实重写得更贴合。\n3. 如果不确定 inputParams、params、outputSchema，就返回 null。",
        meta_binding
            .system_prompt
            .as_deref()
            .unwrap_or("你是世界技能模块生成器。")
    );
    let user_prompt = format!(
        "模块 Key：{module_key}\n模块职责参考：{}\n\n世界名称：{}\n世界摘要：{}\n主控角色：{} / {}\n角色背景：{}\n世界规则：{}\n\nfallbackDraft：{}\n\n请输出这个模块的最终 JSON 草案。",
        meta_binding
            .user_prompt
            .as_deref()
            .unwrap_or("请生成适合该模块的运行期技能草案。"),
        context.world_name,
        context.world_summary,
        context.playable_actor_name,
        context.playable_actor_role.as_deref().unwrap_or("未知身份"),
        context.playable_actor_biography.as_deref().unwrap_or("暂无背景"),
        serde_json::to_string(&context.world_rules).unwrap_or_else(|_| "[]".to_string()),
        serde_json::to_string_pretty(&json!({
            "systemPrompt": fallback.system_prompt,
            "userPrompt": fallback.user_prompt,
            "inputParams": fallback.input_params,
            "params": fallback.params,
            "outputSchema": fallback.output_schema,
        }))
        .unwrap_or_else(|_| "{}".to_string())
    );

    let result = match tauri::async_runtime::block_on(call_openai_compatible_model(
        model,
        vec![
            json!({"role": "system", "content": system_prompt}),
            json!({"role": "user", "content": user_prompt}),
        ],
        meta_binding.params.clone(),
        encryption_key_path,
    )) {
        Ok(result) => result,
        Err(_) => return Ok(fallback),
    };
    let payload = match extract_json_payload(result.content.as_str()) {
        Ok(payload) => payload,
        Err(_) => return Ok(fallback),
    };

    Ok(parse_generated_world_skill_draft(
        payload,
        fallback,
        meta_binding,
        Some(result),
    ))
}

fn parse_generated_world_skill_draft(
    payload: Value,
    fallback: GeneratedDraft,
    meta_binding: &MetaSkillBinding,
    model_result: Option<ModelCallResult>,
) -> GeneratedDraft {
    let read_text = |field: &str, default_value: &str| {
        payload
            .get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or(default_value)
            .to_string()
    };

    let read_optional_json_text = |field: &str| {
        payload.get(field).and_then(|value| {
            if value.is_null() {
                None
            } else if let Some(text) = value.as_str() {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            } else {
                serde_json::to_string_pretty(value).ok()
            }
        })
    };

    GeneratedDraft {
        system_prompt: read_text("systemPrompt", fallback.system_prompt.as_str()),
        user_prompt: read_text("userPrompt", fallback.user_prompt.as_str()),
        input_params: read_optional_json_text("inputParams").or(fallback.input_params),
        params: read_optional_json_text("params").or(fallback.params),
        output_schema: read_optional_json_text("outputSchema").or(fallback.output_schema),
        generated_by: "llm".to_string(),
        selected_model_id: meta_binding.selected_model_id,
        model_name: model_result
            .as_ref()
            .map(|_| meta_binding.model_name.clone())
            .or(fallback.model_name),
    }
}

fn load_world_skill_module_detail(
    connection: &Connection,
    module_id: i64,
) -> Result<WorldSkillModuleDetailDto, String> {
    let module = connection
        .query_row(
            r#"
      SELECT
        wsm.id,
        wsm.packId,
        wsp.worldbookVersionId,
        wsm.moduleKey,
        wsm.status,
        wsp.status,
        wsm.activeVersion,
        wb.name,
        wbv.name,
        wbv.version
      FROM WorldSkillModule wsm
      JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
      LEFT JOIN WorldbookVersion wbv ON wbv.id = wsp.worldbookVersionId
      LEFT JOIN Worldbook wb ON wb.id = wbv.worldbookId
      WHERE wsm.id = ?1
      "#,
            [module_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<i64>>(9)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取世界技能模块详情失败：{error}"))?
        .ok_or_else(|| "世界技能模块不存在".to_string())?;

    let mut version_statement = connection
        .prepare(
            r#"
      SELECT
        wsmv.id,
        wsmv.version,
        wsmv.systemPrompt,
        wsmv.userPrompt,
        wsmv.inputParams,
        wsmv.params,
        wsmv.outputSchema,
        wsmv.selectedModelId,
        mc.name,
        wsmv.generatedFromMetaSkillKey,
        wsmv.generatedFromMetaSkillVersion,
        wsmv.generationError,
        wsmv.isPublished,
        wsmv.updatedAt
      FROM WorldSkillModuleVersion wsmv
      LEFT JOIN ModelConfig mc ON mc.id = wsmv.selectedModelId
      WHERE wsmv.moduleId = ?1
      ORDER BY wsmv.version DESC
      "#,
        )
        .map_err(|error| format!("准备世界技能版本详情查询失败：{error}"))?;

    let version_rows = version_statement
        .query_map([module_id], |row| {
            Ok(WorldSkillVersionDetailDto {
                id: row.get(0)?,
                version: row.get(1)?,
                system_prompt: row.get(2)?,
                user_prompt: row.get(3)?,
                input_params: row.get(4)?,
                params: row.get(5)?,
                output_schema: row.get(6)?,
                selected_model_id: row.get(7)?,
                selected_model_name: row.get(8)?,
                generated_from_meta_skill_key: row.get(9)?,
                generated_from_meta_skill_version: row.get(10)?,
                generation_error: row.get(11)?,
                is_published: row.get::<_, i64>(12)? != 0,
                updated_at: row.get(13)?,
            })
        })
        .map_err(|error| format!("执行世界技能版本详情查询失败：{error}"))?;

    let versions = version_rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取世界技能版本详情失败：{error}"))?;

    Ok(WorldSkillModuleDetailDto {
        id: module.0,
        pack_id: module.1,
        worldbook_version_id: module.2,
        module_key: module.3,
        module_status: module.4,
        pack_status: module.5,
        active_version: module.6,
        worldbook_name: module.7,
        worldbook_version_name: module.8,
        worldbook_version_number: module.9,
        versions,
    })
}

struct MetaSkillBinding {
    meta_skill_key: String,
    meta_skill_version: Option<i64>,
    selected_model_id: Option<i64>,
    model_name: String,
    system_prompt: Option<String>,
    user_prompt: Option<String>,
    params: Option<Value>,
    model: Option<ResolvedModelConfig>,
}

fn module_meta_key(module_key: &str) -> &'static str {
    match module_key {
        "WORLD_CONTEXT_NORMALIZER" => "meta.module.world_context_normalizer",
        "DIALOGUE_INTENT_PARSER" => "meta.module.dialogue_intent_parser",
        "NARRATIVE_PLANNER" => "meta.module.narrative_planner",
        "NARRATIVE_WRITER" => "meta.module.narrative_writer",
        "CHOICE_GENERATOR" => "meta.module.choice_generator",
        "STATE_UPDATER" => "meta.module.state_updater",
        "MEMORY_EXTRACTOR" => "meta.module.memory_extractor",
        "MEMORY_COMPRESSOR" => "meta.module.memory_compressor",
        "RETRIEVAL_ASSEMBLER" => "meta.module.retrieval_assembler",
        "LOOP_GUARD" => "meta.module.loop_guard",
        "STYLE_GUARD" => "meta.module.style_guard",
        "EVAL_JUDGE" => "meta.module.eval_judge",
        _ => "meta.module.unknown",
    }
}

fn build_world_skill_fallback_draft(module_key: &str, context: &WorldContext) -> GeneratedDraft {
    let world_note = format!("{}（{}）", context.world_name, context.genre);
    let playable_actor = context.playable_actor_name.as_str();
    let actor_role = context.playable_actor_role.as_deref().unwrap_or("未知身份");
    let actor_biography = context
        .playable_actor_biography
        .as_deref()
        .unwrap_or("暂无背景");
    let world_rules =
        serde_json::to_string(&context.world_rules).unwrap_or_else(|_| "[]".to_string());

    let draft = match module_key {
        "WORLD_CONTEXT_NORMALIZER" => GeneratedDraft {
            system_prompt: format!("你负责整理 {world_note} 的运行上下文，只输出 JSON。"),
            user_prompt: format!(
                "请整理以下上下文为标准输入 JSON。\n\n主控角色：{playable_actor}\n当前状态：{{{{currentState}}}}\n结构化记忆：{{{{structuredMemories}}}}\n摘要记忆：{{{{summaryMemories}}}}\n永久记忆：{{{{permanentMemories}}}}"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "DIALOGUE_INTENT_PARSER" => GeneratedDraft {
            system_prompt: format!("你负责解析 {world_note} 中用户的自由输入，只输出 JSON。"),
            user_prompt: format!(
                "主控角色：{playable_actor}\n当前任务：{{{{currentTask}}}}\n用户输入：{{{{customInput}}}}\n\n输出 actionType、target、tone、riskLevel、rewrittenAction。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "NARRATIVE_PLANNER" => GeneratedDraft {
            system_prompt: format!("你负责规划 {world_note} 的下一轮剧情，只输出 JSON。"),
            user_prompt: format!(
                "主控角色：{playable_actor} / {actor_role}\n角色背景：{actor_biography}\n当前场景：{{{{currentScene}}}}\n当前任务：{{{{currentTask}}}}\n上一段正文：{{{{previousProse}}}}\n本轮动作：{{{{actionText}}}}\nLoop Guard：{{{{loopGuard}}}}\n\n输出 summary、storyBeat、sceneOutcome、taskOutcome、risk。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "NARRATIVE_WRITER" => GeneratedDraft {
            system_prompt: format!("你是 {} 的专属叙事作者。只输出 JSON，正文必须是连续小说 prose。", context.world_name),
            user_prompt: format!(
                "题材：{}\n主控角色：{} / {}\n角色背景：{}\n世界摘要：{}\n世界规则：{}\n当前场景：{{{{currentScene}}}}\n当前任务：{{{{currentTask}}}}\n当前时间：{{{{currentTime}}}}\n上一段正文：{{{{previousProse}}}}\n本轮模式：{{{{mode}}}}\n本轮动作：{{{{actionText}}}}\n永久记忆：{{{{permanentMemories}}}}\n摘要记忆：{{{{summaryMemories}}}}\n最近状态记忆：{{{{activeStoryState}}}}\nLoop Guard：{{{{loopGuard}}}}\n风格护栏：{{{{styleGuide}}}}\n\n输出字段：prose、summary、currentScene、currentTask、currentTime、choiceSet、stateDelta。",
                context.genre, playable_actor, actor_role, actor_biography, context.world_summary, world_rules
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "CHOICE_GENERATOR" => GeneratedDraft {
            system_prompt: format!("你负责为 {} 生成下一轮选项，只输出 JSON。", context.world_name),
            user_prompt: "当前场景：{{currentScene}}\n当前任务：{{currentTask}}\n本轮摘要：{{summary}}\n\n输出 3 个 choiceSet 项。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "STATE_UPDATER" => GeneratedDraft {
            system_prompt: format!("你负责更新 {} 的通用状态，只输出 JSON。", context.world_name),
            user_prompt: "当前状态：{{currentState}}\n本轮摘要：{{summary}}\n本轮动作：{{actionText}}\n\n输出 stateDelta、resourceDelta、flags。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "MEMORY_EXTRACTOR" => GeneratedDraft {
            system_prompt: format!("你负责为 {} 提取结构化记忆，只输出 JSON。", context.world_name),
            user_prompt: "本轮正文：{{prose}}\n本轮摘要：{{summary}}\n状态变化：{{stateDelta}}\n\n输出 storyState、task、location、relations、items。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "MEMORY_COMPRESSOR" => GeneratedDraft {
            system_prompt: format!("你负责压缩 {} 的近期记忆，只输出 JSON。", context.world_name),
            user_prompt: format!("主控角色：{playable_actor}\n近期记忆：{{{{recentMemories}}}}\n\n输出 summary 与 keyFacts。"),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "RETRIEVAL_ASSEMBLER" => GeneratedDraft {
            system_prompt: format!("你负责拼装 {} 的检索上下文，只输出 JSON。", context.world_name),
            user_prompt: "永久记忆：{{permanentMemories}}\n摘要记忆：{{summaryMemories}}\n状态记忆：{{activeStoryState}}\n向量召回：{{vectorMemories}}\n\n输出 runtimeContext。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "LOOP_GUARD" => GeneratedDraft {
            system_prompt: format!("你负责阻止 {} 的剧情原地循环，只输出 JSON。", context.world_name),
            user_prompt: "最近行为：{{recentActions}}\n最近场景：{{recentScenes}}\n最近任务：{{recentTasks}}\n失败尝试：{{failedAttempts}}\n\n输出 loopGuard、blockedPatterns、mustAvoid。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "STYLE_GUARD" => GeneratedDraft {
            system_prompt: format!("你负责维持 {} 的输出风格，只输出 JSON。", context.world_name),
            user_prompt: format!("世界摘要：{}\n世界规则：{}\n\n输出 styleGuide、forbiddenPatterns、languageNotes。", context.world_summary, world_rules),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        "EVAL_JUDGE" => GeneratedDraft {
            system_prompt: format!("你负责评估 {} 的输出质量，只输出 JSON。", context.world_name),
            user_prompt: format!("世界规则：{}\n候选输出：{{{{candidateOutput}}}}\n\n输出 score、issues、passed。", world_rules),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
        _ => GeneratedDraft {
            system_prompt: format!("你负责 {} 的 {} 技能，只输出 JSON。", context.world_name, module_key),
            user_prompt: format!("请围绕 {} 生成 {} 所需输出。", context.world_name, module_key),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "desktop-fallback".to_string(),
            selected_model_id: None,
            model_name: None,
        },
    };
    draft
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}
