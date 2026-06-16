use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

use crate::{
    app_state::AppState,
    llm::normalize_optional_string,
    models::{
        CreateSkillTemplateInput, CreateSkillVersionInput, SkillSummaryDto, SkillTemplateDetailDto,
        SkillVersionDetailDto, UpdateSkillTemplateInput,
    },
    services::support::validate_optional_json_text,
};

#[tauri::command]
pub fn list_skill_templates(state: State<'_, AppState>) -> Result<Vec<SkillSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        st.id,
        st.key,
        st.name,
        st.scope,
        st.category,
        st.activeVersion,
        (
          SELECT COUNT(*)
          FROM SkillVersion sv
          WHERE sv.templateId = st.id AND sv.isPublished = 1
        ) AS publishedVersionCount,
        mc.name,
        st.updatedAt
      FROM SkillTemplate st
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
      ORDER BY st.updatedAt DESC, st.id DESC
      "#,
        )
        .map_err(|error| format!("准备技能查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(SkillSummaryDto {
                id: row.get(0)?,
                key: row.get(1)?,
                name: row.get(2)?,
                scope: row.get(3)?,
                category: row.get(4)?,
                active_version: row.get(5)?,
                published_version_count: row.get(6)?,
                selected_model_name: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })
        .map_err(|error| format!("执行技能查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取技能列表失败：{error}"))
}

#[tauri::command]
pub fn get_skill_template_detail(
    state: State<'_, AppState>,
    template_id: i64,
) -> Result<SkillTemplateDetailDto, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let template = connection
        .query_row(
            r#"
      SELECT
        st.id,
        st.key,
        st.name,
        st.scope,
        st.description,
        st.category,
        st.activeVersion,
        st.selectedModelId,
        mc.name
      FROM SkillTemplate st
      LEFT JOIN ModelConfig mc ON mc.id = st.selectedModelId
      WHERE st.id = ?1
      "#,
            [template_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取技能模板失败：{error}"))?
        .ok_or_else(|| "技能模板不存在".to_string())?;

    let mut version_statement = connection
        .prepare(
            r#"
      SELECT
        id,
        version,
        systemPrompt,
        userPrompt,
        inputParams,
        params,
        outputSchema,
        enableThinking,
        enableSearch,
        streaming,
        topP,
        isPublished,
        updatedAt
      FROM SkillVersion
      WHERE templateId = ?1
      ORDER BY version DESC
      "#,
        )
        .map_err(|error| format!("准备技能版本查询失败：{error}"))?;

    let version_rows = version_statement
        .query_map([template_id], |row| {
            Ok(SkillVersionDetailDto {
                id: row.get(0)?,
                version: row.get(1)?,
                system_prompt: row.get(2)?,
                user_prompt: row.get(3)?,
                input_params: row.get(4)?,
                params: row.get(5)?,
                output_schema: row.get(6)?,
                enable_thinking: row.get::<_, i64>(7)? != 0,
                enable_search: row.get::<_, i64>(8)? != 0,
                streaming: row.get::<_, i64>(9)? != 0,
                top_p: row.get(10)?,
                is_published: row.get::<_, i64>(11)? != 0,
                updated_at: row.get(12)?,
            })
        })
        .map_err(|error| format!("执行技能版本查询失败：{error}"))?;

    let versions = version_rows
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取技能版本失败：{error}"))?;

    Ok(SkillTemplateDetailDto {
        id: template.0,
        key: template.1,
        name: template.2,
        scope: template.3,
        description: template.4,
        category: template.5,
        active_version: template.6,
        selected_model_id: template.7,
        selected_model_name: template.8,
        versions,
    })
}

#[tauri::command]
pub fn create_skill_template(
    state: State<'_, AppState>,
    input: CreateSkillTemplateInput,
) -> Result<SkillTemplateDetailDto, String> {
    let key = input.key.trim().to_string();
    let name = input.name.trim().to_string();
    let scope = input.scope.trim().to_uppercase();

    if key.is_empty() {
        return Err("技能 Key 不能为空".to_string());
    }
    if name.is_empty() {
        return Err("技能名称不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let duplicate = connection
        .query_row(
            r#"SELECT id FROM SkillTemplate WHERE key = ?1 LIMIT 1"#,
            [key.as_str()],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("检查技能模板重复失败：{error}"))?;

    if duplicate.is_some() {
        return Err("技能 Key 已存在".to_string());
    }

    connection
    .execute(
      r#"
      INSERT INTO SkillTemplate (
        key, name, scope, description, category, activeVersion, selectedModelId, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
      params![
        key,
        name,
        scope,
        normalize_optional_string(input.description),
        normalize_optional_string(input.category),
        input.selected_model_id
      ],
    )
    .map_err(|error| format!("创建技能模板失败：{error}"))?;

    get_skill_template_detail(state, connection.last_insert_rowid())
}

#[tauri::command]
pub fn update_skill_template(
    state: State<'_, AppState>,
    input: UpdateSkillTemplateInput,
) -> Result<SkillTemplateDetailDto, String> {
    let name = input.name.trim().to_string();
    let scope = input.scope.trim().to_uppercase();

    if name.is_empty() {
        return Err("技能名称不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let changed = connection
        .execute(
            r#"
      UPDATE SkillTemplate
      SET
        name = ?2,
        scope = ?3,
        description = ?4,
        category = ?5,
        selectedModelId = ?6,
        updatedAt = CURRENT_TIMESTAMP
      WHERE id = ?1
      "#,
            params![
                input.template_id,
                name,
                scope,
                normalize_optional_string(input.description),
                normalize_optional_string(input.category),
                input.selected_model_id
            ],
        )
        .map_err(|error| format!("更新技能模板失败：{error}"))?;

    if changed == 0 {
        return Err("技能模板不存在".to_string());
    }

    get_skill_template_detail(state, input.template_id)
}

#[tauri::command]
pub fn create_skill_version(
    state: State<'_, AppState>,
    input: CreateSkillVersionInput,
) -> Result<SkillTemplateDetailDto, String> {
    let user_prompt = input.user_prompt.trim().to_string();
    if user_prompt.is_empty() {
        return Err("用户提示词不能为空".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let template_exists = connection
        .query_row(
            r#"SELECT 1 FROM SkillTemplate WHERE id = ?1 LIMIT 1"#,
            [input.template_id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| format!("检查技能模板失败：{error}"))?;

    if template_exists.is_none() {
        return Err("技能模板不存在".to_string());
    }

    let next_version = connection
        .query_row(
            r#"SELECT COALESCE(MAX(version), 0) + 1 FROM SkillVersion WHERE templateId = ?1"#,
            [input.template_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("计算技能版本号失败：{error}"))?;

    let system_prompt = normalize_optional_string(input.system_prompt);
    let input_params = validate_optional_json_text(input.input_params, "输入参数 JSON")?;
    let params_json = validate_optional_json_text(input.params, "模型参数 JSON")?;
    let output_schema = validate_optional_json_text(input.output_schema, "输出结构 JSON")?;

    connection
        .execute(
            r#"
      INSERT INTO SkillVersion (
        templateId, version, systemPrompt, userPrompt, inputParams, params, outputSchema,
        enableThinking, enableSearch, streaming, topP, isPublished, createdAt, updatedAt
      )
      VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
      "#,
            params![
                input.template_id,
                next_version,
                system_prompt,
                user_prompt,
                input_params,
                params_json,
                output_schema,
                if input.enable_thinking { 1 } else { 0 },
                if input.enable_search { 1 } else { 0 },
                if input.streaming { 1 } else { 0 },
                input.top_p
            ],
        )
        .map_err(|error| format!("创建技能版本失败：{error}"))?;

    get_skill_template_detail(state, input.template_id)
}

#[tauri::command]
pub fn publish_skill_version(
    state: State<'_, AppState>,
    template_id: i64,
    version_id: i64,
) -> Result<SkillTemplateDetailDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let version_number = connection
        .query_row(
            r#"SELECT version FROM SkillVersion WHERE id = ?1 AND templateId = ?2"#,
            params![version_id, template_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取技能版本失败：{error}"))?
        .ok_or_else(|| "技能版本不存在".to_string())?;

    let transaction = connection
        .transaction()
        .map_err(|error| format!("开启技能发布事务失败：{error}"))?;

    transaction
        .execute(
            r#"UPDATE SkillVersion SET isPublished = 0 WHERE templateId = ?1"#,
            [template_id],
        )
        .map_err(|error| format!("重置技能发布状态失败：{error}"))?;

    transaction
        .execute(
            r#"UPDATE SkillVersion SET isPublished = 1 WHERE id = ?1"#,
            [version_id],
        )
        .map_err(|error| format!("发布技能版本失败：{error}"))?;

    transaction
    .execute(
      r#"UPDATE SkillTemplate SET activeVersion = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
      params![template_id, version_number],
    )
    .map_err(|error| format!("更新技能活动版本失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交技能发布事务失败：{error}"))?;

    get_skill_template_detail(state, template_id)
}
