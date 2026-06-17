use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::State;

use crate::{
    app_state::AppState,
    llm::{
        call_openai_compatible_model, estimate_token_count, extract_json_payload, ModelCallResult,
        ResolvedModelConfig,
    },
    models::{
        CreateWorldSkillVersionInput, GenerateWorldSkillInput, WorldSkillModuleDetailDto,
        WorldSkillSummaryDto, WorldSkillVersionDetailDto,
    },
    services::support::validate_optional_json_text,
};

struct WorldContext {
    worldbook_id: i64,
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
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
}

struct AlternativeModelBinding {
    selected_model_id: i64,
    model: ResolvedModelConfig,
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
    let alternative_model = if generated_meta.model.is_none() {
        resolve_alternative_model(&connection)?
    } else {
        None
    };
    let draft = build_world_skill_draft(
        &paths.encryption_key_path,
        &generated_meta,
        &module_key,
        &context,
        alternative_model.as_ref(),
    )?;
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
        worldbookId, worldbookVersionId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
        generatedFromMetaSkillKey, generatedFromMetaSkillVersion,
        skillKey, skillVersion, modelName, providerName, skill, response,
        inputTokens, outputTokens, cost, latencyMs, errorType, errorMessage, branchId, createdAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?6, ?7, ?8, 'generic-simulator-desktop', ?9, ?10, ?11, ?12, NULL, 0, NULL, NULL, NULL, CURRENT_TIMESTAMP)
      "#,
      params![
        context.worldbook_id,
        context.worldbook_version_id,
        pack_id,
        module_key.as_str(),
        version_id,
        generated_meta.meta_skill_key.as_str(),
        generated_meta.meta_skill_version,
        draft.model_name.as_deref().unwrap_or(generated_meta.model_name.as_str()),
        format!("{}\n\n{}", draft.system_prompt, draft.user_prompt),
        serde_json::to_string_pretty(&version_json).map_err(|error| format!("格式化世界技能日志失败：{error}"))?,
        draft.input_tokens,
        draft.output_tokens,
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
        wb.id,
        wbv.id,
        wbv.name,
        COALESCE(wbv.summary, ''),
        COALESCE(wbv.rules, '[]'),
        wb.genre,
        COALESCE(a.name, '主控角色'),
        a.role,
        a.biography
      FROM WorldbookVersion wbv
      JOIN Worldbook wb ON wb.id = wbv.worldbookId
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
                    worldbook_id: row.get(0)?,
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
                        .unwrap_or_else(|| "未绑定模型".to_string()),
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

    binding.ok_or_else(|| format!("未找到元技能 {meta_skill_key}。请确认技能已初始化。"))
}

fn build_world_skill_draft(
    encryption_key_path: &std::path::Path,
    meta_binding: &MetaSkillBinding,
    module_key: &str,
    context: &WorldContext,
    alternative_model: Option<&AlternativeModelBinding>,
) -> Result<GeneratedDraft, String> {
    let fallback_model = alternative_model.map(|binding| &binding.model);
    let model = meta_binding.model.as_ref().or(fallback_model).ok_or_else(|| {
        format!(
            "世界技能模块 {} 对应的元技能（{}）未绑定模型，且无可用的回退模型。请先在「技能」页面为该元技能选择一个模型，或确保至少有一个活跃的模型配置。",
            module_key,
            meta_binding.meta_skill_key
        )
    })?;
    let selected_model_id = meta_binding
        .selected_model_id
        .or_else(|| alternative_model.map(|binding| binding.selected_model_id));
    let selected_model_name = model.name.clone();

    let reference_draft = build_reference_draft(module_key, context);

    let system_prompt = format!(
        "{meta_prompt}\n\n\
你现在负责为叙事模拟器生成「世界技能模块草案」。\n\n\
## 任务\n\
根据世界观和模块职责，生成该模块在运行期使用的 systemPrompt 和 userPrompt。\n\
生成的 prompt 将直接注入到每轮叙事推理的 LLM 调用中——它们必须是可执行的指令，不是说明文档。\n\n\
## 输出格式\n\
只输出 JSON，结构为：\n\
{{\"systemPrompt\":\"string\",\"userPrompt\":\"string\",\"inputParams\":null,\"params\":null,\"outputSchema\":null}}\n\n\
## 质量要求\n\
1. systemPrompt 必须明确模块在这个世界的角色、职责边界和输出约束。\n\
2. userPrompt 必须包含 {{{{variable}}}} 模板变量占位符——运行期会用实际值替换。\n\
3. 输出的 prompt 要贴合当前世界的题材、tone 和规则，不要写通用模板。\n\
4. 参考 referenceDraft 的结构，但用当前世界的具体事实（角色名、地点名、势力名）重写。\n\
5. systemPrompt 中应包含该模块需要遵守的世界规则子集。\n\
6. 如果不确定 inputParams、params、outputSchema，返回 null。",
        meta_prompt = meta_binding
            .system_prompt
            .as_deref()
            .unwrap_or("你是世界技能模块生成器。")
    );
    let user_prompt = format!(
        "## 模块信息\n\
模块 Key：{module_key}\n\
模块职责参考：{duty}\n\n\
## 世界信息\n\
世界名称：{world_name}\n\
世界摘要：{world_summary}\n\
主控角色：{actor_name} / {actor_role}\n\
角色背景：{actor_bio}\n\
世界规则：{rules}\n\n\
## 参考草案（referenceDraft）\n\
{reference_json}\n\n\
请基于以上世界信息，输出该模块的最终 JSON 草案。\n\
要求 systemPrompt 和 userPrompt 贴合这个世界——直接使用世界中的角色名、地点名、势力名等具体信息。",
        duty = meta_binding
            .user_prompt
            .as_deref()
            .unwrap_or("请生成适合该模块的运行期技能草案。"),
        world_name = context.world_name,
        world_summary = context.world_summary,
        actor_name = context.playable_actor_name,
        actor_role = context.playable_actor_role.as_deref().unwrap_or("未知身份"),
        actor_bio = context
            .playable_actor_biography
            .as_deref()
            .unwrap_or("暂无背景"),
        rules = serde_json::to_string(&context.world_rules).unwrap_or_else(|_| "[]".to_string()),
        reference_json = serde_json::to_string_pretty(&json!({
            "systemPrompt": reference_draft.system_prompt,
            "userPrompt": reference_draft.user_prompt,
            "inputParams": reference_draft.input_params,
            "params": reference_draft.params,
            "outputSchema": reference_draft.output_schema,
        }))
        .unwrap_or_else(|_| "{}".to_string())
    );

    let result = tauri::async_runtime::block_on(call_openai_compatible_model(
        model,
        vec![
            json!({"role": "system", "content": system_prompt}),
            json!({"role": "user", "content": user_prompt}),
        ],
        meta_binding.params.clone(),
        encryption_key_path,
    ))
    .map_err(|error| format!("世界技能模块 {module_key} 生成失败（模型调用错误）：{error}"))?;

    let payload = extract_json_payload(result.content.as_str())
        .map_err(|error| format!("世界技能模块 {module_key} 生成失败（JSON 解析错误）：{error}"))?;

    let input_tokens = result
        .prompt_tokens
        .or_else(|| Some(estimate_token_count(format!("{system_prompt}\n\n{user_prompt}").as_str())));
    let output_tokens = result
        .completion_tokens
        .or_else(|| Some(estimate_token_count(result.content.as_str())));

    Ok(parse_generated_world_skill_draft(
        payload,
        reference_draft,
        Some(result),
        selected_model_id,
        Some(selected_model_name),
        input_tokens,
        output_tokens,
    ))
}

fn parse_generated_world_skill_draft(
    payload: Value,
    reference: GeneratedDraft,
    model_result: Option<ModelCallResult>,
    selected_model_id: Option<i64>,
    selected_model_name: Option<String>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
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
        system_prompt: read_text("systemPrompt", reference.system_prompt.as_str()),
        user_prompt: read_text("userPrompt", reference.user_prompt.as_str()),
        input_params: read_optional_json_text("inputParams").or(reference.input_params),
        params: read_optional_json_text("params").or(reference.params),
        output_schema: read_optional_json_text("outputSchema").or(reference.output_schema),
        generated_by: "llm".to_string(),
        selected_model_id,
        model_name: model_result
            .as_ref()
            .and(selected_model_name)
            .or(reference.model_name),
        input_tokens,
        output_tokens,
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

fn resolve_alternative_model(
    connection: &Connection,
) -> Result<Option<AlternativeModelBinding>, String> {
    // 1. 优先使用 world_generation_dialogue 技能绑定的模型
    let model = connection
        .query_row(
            r#"
            SELECT mc.id, mc.name, mc.provider, mc.apiUrl, mc.apiKey
            FROM SkillTemplate st
            JOIN ModelConfig mc ON mc.id = st.selectedModelId
            WHERE st.key = 'world_generation_dialogue'
              AND mc.isActive = 1
              AND mc.modelType = 'CHAT'
              AND TRIM(COALESCE(mc.apiUrl, '')) <> ''
            LIMIT 1
            "#,
            [],
            |row| {
                Ok(AlternativeModelBinding {
                    selected_model_id: row.get(0)?,
                    model: ResolvedModelConfig {
                        name: row.get(1)?,
                        provider: row.get(2)?,
                        api_url: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        api_key: row.get(4)?,
                    },
                })
            },
        )
        .optional()
        .map_err(|error| format!("查找回退模型失败：{error}"))?;

    if model.is_some() {
        return Ok(model);
    }

    // 2. 使用任意活跃模型
    connection
        .query_row(
            r#"
            SELECT id, name, provider, apiUrl, apiKey
            FROM ModelConfig
            WHERE isActive = 1
              AND modelType = 'CHAT'
              AND TRIM(COALESCE(apiUrl, '')) <> ''
            ORDER BY updatedAt DESC
            LIMIT 1
            "#,
            [],
            |row| {
                Ok(AlternativeModelBinding {
                    selected_model_id: row.get(0)?,
                    model: ResolvedModelConfig {
                        name: row.get(1)?,
                        provider: row.get(2)?,
                        api_url: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        api_key: row.get(4)?,
                    },
                })
            },
        )
        .optional()
        .map_err(|error| format!("查找活跃模型失败：{error}"))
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

fn build_reference_draft(module_key: &str, context: &WorldContext) -> GeneratedDraft {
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
            system_prompt: format!(
                "你负责将 {world_note} 的多来源信息归一化为结构稳定的运行上下文。\n\
                输入包括当前状态快照、各类记忆。输出的上下文将直接被叙事规划器和生成器消费。\n\
                归一化原则：字段名和结构在多轮间保持一致；冲突信息以最新状态快照为准；去除冗余。\n\
                只输出 JSON。"
            ),
            user_prompt: format!(
                "主控角色：{playable_actor}\n\
                当前状态：{{{{currentState}}}}\n\
                结构化记忆：{{{{structuredMemories}}}}\n\
                摘要记忆：{{{{summaryMemories}}}}\n\
                永久记忆：{{{{permanentMemories}}}}\n\n\
                输出 worldContext 对象，包含：worldName、genre、currentScene、currentTask、currentTime、activeActors[]、activeLocations[]、worldRules[]、recentEvents[]。\n\
                确保输出足以让下游模块独立工作。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "DIALOGUE_INTENT_PARSER" => GeneratedDraft {
            system_prompt: format!(
                "你负责解析 {world_note} 中玩家的自由文本输入，提取结构化行动意图。\n\
                你的输出直接驱动状态机的行动决策。\n\
                解析原则：识别核心意图类型、评估行动风险、推断深层目标、将口语化输入改写为规范行动描述。\n\
                如果输入违反世界规则或物理常识，标记为 invalid 并说明原因。\n\
                只输出 JSON。"
            ),
            user_prompt: format!(
                "主控角色：{playable_actor}\n\
                当前场景：{{{{currentScene}}}}\n\
                当前任务：{{{{currentTask}}}}\n\
                用户输入：{{{{customInput}}}}\n\n\
                输出：actionType（dialogue/explore/combat/trade/investigate/useItem/move/wait/other/invalid）、\
                target、tone、riskLevel（none/low/medium/high/extreme）、rewrittenAction、impliedGoal、invalidReason。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "NARRATIVE_PLANNER" => GeneratedDraft {
            system_prompt: format!(
                "你是 {world_note} 的故事规划器，负责决定下一轮剧情的节奏和走向。\n\
                你只负责规划，不负责写正文——下游 NARRATIVE_WRITER 会基于你的规划生成 prose。\n\
                规划原则：每轮必须推动至少一个维度的变化（场景/任务/关系/局势/角色状态）；\
                行动必须有代价；考虑配角的独立意志和议程；\
                参考 Loop Guard 输出避免重复模式。\n\
                只输出 JSON。"
            ),
            user_prompt: format!(
                "主控角色：{playable_actor} / {actor_role}\n\
                角色背景：{actor_biography}\n\
                当前场景：{{{{currentScene}}}}\n\
                当前任务：{{{{currentTask}}}}\n\
                上一段正文：{{{{previousProse}}}}\n\
                本轮动作：{{{{actionText}}}}\n\
                Loop Guard：{{{{loopGuard}}}}\n\n\
                输出：summary、storyBeat（introduction/rising/confrontation/revelation/aftermath/transition）、\
                sceneOutcome、taskOutcome（advance/stall/complicate/complete/fail）、\
                risk、consequence、npcReaction、tensionShift（increase/decrease/maintain/spike）。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "NARRATIVE_WRITER" => GeneratedDraft {
            system_prompt: format!(
                "你是 {} 的专属叙事作者，负责把叙事规划转化为小说体正文。\n\
                写作原则：\n\
                1. prose 是连续小说体——有场景描写、人物对话、心理活动、动作描写，不是流水账。\n\
                2. 每段 200-500 字，有起承转合，结尾留有悬念或抉择空间。\n\
                3. 保持人称和视角一致。对话要有角色特征——不同角色说话方式不同。\n\
                4. 必须严格遵守 playableActorIdentity。不要把非人类、变身态、拟态、宠物态、妖物、AI、幽灵等主控角色默认写成人类；如果身份目标是“成为某种存在”，正文必须围绕该身份冲突推进。\n\
                5. 状态变更必须与 prose 内容一致。\n\
                6. 必须读取 currentTaskState。任务状态只能使用 OPEN/ACTIVE/FOCUSED/BLOCKED/IN_PROGRESS/SUSPENDED/RESOLVED/FAILED/COMPLETED；如果连续重复同一任务，应改变阻力、阶段或结果，而不是把同一句目标越滚越长。\n\
                7. choiceSet 提供 2-4 个有实质差异的选项，没有明显最优解。\n\
                8. 遵循风格护栏。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "题材：{}\n\
                主控角色：{} / {}\n\
                角色背景：{}\n\
                主控角色身份约束：{{{{playableActorIdentity}}}}\n\
                世界摘要：{}\n\
                世界规则：{}\n\
                当前场景：{{{{currentScene}}}}\n\
                当前任务：{{{{currentTask}}}}\n\
                当前任务状态：{{{{currentTaskState}}}}\n\
                当前时间：{{{{currentTime}}}}\n\
                上一段正文：{{{{previousProse}}}}\n\
                本轮模式：{{{{mode}}}}\n\
                本轮动作：{{{{actionText}}}}\n\
                永久记忆：{{{{permanentMemories}}}}\n\
                摘要记忆：{{{{summaryMemories}}}}\n\
                最近状态记忆：{{{{activeStoryState}}}}\n\
                Loop Guard：{{{{loopGuard}}}}\n\
                风格护栏：{{{{styleGuide}}}}\n\n\
                输出：prose（200-500 字连续小说体）、summary（一句话摘要）、currentScene、currentTask、currentTime、\
                choiceSet（每项含 id/label/intent/difficulty）、stateProposal（可选状态变更提案）。",
                context.genre, playable_actor, actor_role, actor_biography, context.world_summary, world_rules
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "CHOICE_GENERATOR" => GeneratedDraft {
            system_prompt: format!(
                "你负责为 {} 的玩家生成下一轮可选行动。\n\
                设计原则：3-4 个选项覆盖不同行动维度；没有明显最优解；每个选项有独特的收益和风险；\
                至少一个非常规思路选项；难度标注要诚实。\n\
                如果 Loop Guard 标记了重复模式，避免生成类似选项。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "当前场景：{{{{currentScene}}}}\n\
                当前任务：{{{{currentTask}}}}\n\
                本轮摘要：{{{{summary}}}}\n\
                Loop Guard：{{{{loopGuard}}}}\n\n\
                输出 choiceSet 数组（3-4 项），每项：id、label（8 字以内）、intent、\
                difficulty（easy/medium/hard/extreme）、riskHint、rewardHint。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "STATE_UPDATER" => GeneratedDraft {
            system_prompt: format!(
                "你负责将 {} 的叙事结果转化为结构化状态变更 patch。\n\
                状态图谱包含实体类型：WORLD、ACTOR、LOCATION、TASK、RELATION。\n\
                更新原则：只更新 prose 中确实发生变化的实体和关系；实体状态变更必须有叙事依据；\
                保持实体 key 的稳定性——同一角色在不同轮次使用同一 key。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "当前状态：{{{{currentState}}}}\n\
                本轮摘要：{{{{summary}}}}\n\
                本轮动作：{{{{actionText}}}}\n\
                本轮正文：{{{{prose}}}}\n\n\
                输出：entities（每项含 entityType/entityKey/name/operation(create/update)/statusChange/payloadPatch）、\
                relations（每项含 fromEntityKey/toEntityKey/relationType/operation/statusChange）、\
                flags（全局标记变更）、resourceDelta（每项含 name/change/reason）。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "MEMORY_EXTRACTOR" => GeneratedDraft {
            system_prompt: format!(
                "你负责从 {} 的每轮叙事中提取值得记住的结构化记忆。\n\
                记忆系统是长期上下文核心——提取质量直接影响叙事连贯性。\n\
                提取原则：只提取事实性信息，不提取文学描写；\
                每条记忆独立自包含；关系变化记录双方视角；秘密和隐藏信息特别标记。\n\
                重要性评分：改变主线走向 > 关系变化 > 场景细节 > 日常描写。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "本轮正文：{{{{prose}}}}\n\
                本轮摘要：{{{{summary}}}}\n\
                状态变化：{{{{stateDelta}}}}\n\n\
                输出 memories 数组，每条：type（storyState/task/location/relations/items）、\
                key、content（自包含事实描述）、importance（1-100）、relatedEntities[]、isSecret。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "MEMORY_COMPRESSOR" => GeneratedDraft {
            system_prompt: format!(
                "你负责压缩 {} 的累积记忆，在保留关键信息的前提下减少上下文占用。\n\
                永远不丢失：主线任务进展、关键关系变化、角色秘密、世界规则。\n\
                可以压缩：重复场景描述、已过时任务细节、低重要性日常事件。\n\
                合并同类项；越早且不重要的记忆被更积极地压缩。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "主控角色：{playable_actor}\n\
                近期记忆：{{{{recentMemories}}}}\n\n\
                输出：summary（叙事时间线摘要，不超过 300 字）、keyFacts（关键事实数组，每项含 fact/importance/category）、\
                discardedCount、compressionRatio。"
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "RETRIEVAL_ASSEMBLER" => GeneratedDraft {
            system_prompt: format!(
                "你负责将 {} 的多来源检索结果（永久记忆、摘要记忆、状态记忆、向量召回）整合为有序的运行上下文。\n\
                优先级：永久记忆 > 摘要记忆 > 状态记忆 > 向量召回。\n\
                去重同一事实；矛盾信息以最新时间戳为准；按与当前场景的相关性排序。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: "永久记忆：{{permanentMemories}}\n\
                摘要记忆：{{summaryMemories}}\n\
                状态记忆：{{activeStoryState}}\n\
                向量召回：{{vectorMemories}}\n\n\
                输出 retrievalContext 数组（每项含 source/content/relevance）、totalTokenEstimate、conflictsResolved。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "LOOP_GUARD" => GeneratedDraft {
            system_prompt: format!(
                "你负责检测和阻止 {} 的叙事陷入循环——这是保持体验新鲜感的关键。\n\
                检测维度：行动循环（反复相同行动）、场景循环（来回切换）、任务停滞（长时间无进展）、\
                对话循环（重复台词）、结果循环（类似行动产生类似结果）。\n\
                输出将被注入到叙事规划器和生成器，引导它们制造变化。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: "最近行为：{{recentActions}}\n\
                最近场景：{{recentScenes}}\n\
                最近任务：{{recentTasks}}\n\
                失败尝试：{{failedAttempts}}\n\n\
                输出：loopRisk（none/low/medium/high/critical）、\
                repeatedPatterns（每项含 pattern/count/severity）、\
                blockedPatterns（建议阻止的行动模式数组）、\
                mustAvoid（叙事必须避免的内容）、\
                suggestedEscalation（建议引入的新元素以打破循环）。".to_string(),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "STYLE_GUARD" => GeneratedDraft {
            system_prompt: format!(
                "你负责维持 {} 的叙事文风一致性——每个世界有自己的叙事气质。\n\
                守卫维度：叙事人称和视角一致性、语言风格与世界设定匹配、\
                禁用破坏沉浸感的现代用语、节奏控制（对话与描写比例）、情感基调一致。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "世界摘要：{}\n\
                世界规则：{}\n\n\
                输出：styleGuide（给叙事作者的文风指南，200 字以内）、\
                forbiddenPatterns（禁用表达模式数组）、languageNotes（语言注意事项）、\
                toneKeywords（情感基调关键词数组）、dialogueStyle（对话风格指南）。",
                context.world_summary, world_rules
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        "EVAL_JUDGE" => GeneratedDraft {
            system_prompt: format!(
                "你是 {} 的质量评估裁判，负责对叙事运行结果进行多维度客观评估。\n\
                评估维度：叙事质量（流畅度/画面感/人物特色）、状态一致性、规则遵守、\
                推进效率、选项质量、沉浸感。\n\
                评分标准：0-100，80+ 优秀，60-79 合格，40-59 需改进，<40 严重问题。\n\
                只输出 JSON。",
                context.world_name
            ),
            user_prompt: format!(
                "世界规则：{}\n\
                候选输出：{{{{candidateOutput}}}}\n\n\
                输出：verdict（excellent/good/acceptable/needsImprovement/poor）、\
                score（0-100）、reason、\
                dimensions（narrativeQuality/stateConsistency/ruleCompliance/progressEfficiency/choiceQuality/immersion，每个 0-100）、\
                issues（每项含 severity/description/suggestion）、highlights（亮点数组）。",
                world_rules
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
        },
        _ => GeneratedDraft {
            system_prompt: format!(
                "你负责 {} 的 {} 技能模块。根据当前世界状态执行对应的推理任务。只输出 JSON。",
                context.world_name, module_key
            ),
            user_prompt: format!(
                "请围绕 {} 生成 {} 所需的结构化输出。",
                context.world_name, module_key
            ),
            input_params: None,
            params: None,
            output_schema: None,
            generated_by: "reference-template".to_string(),
            selected_model_id: None,
            model_name: None,
            input_tokens: None,
            output_tokens: None,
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
