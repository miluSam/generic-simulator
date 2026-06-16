use rusqlite::{params, Connection, OptionalExtension};
use tauri::State;

use crate::{
    app_state::AppState,
    models::{ModelSummaryDto, SaveModelInput},
    security::{encrypt_if_present, has_secret, normalize_optional_string},
};

#[tauri::command]
pub fn list_models(state: State<'_, AppState>) -> Result<Vec<ModelSummaryDto>, String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let mut statement = connection
        .prepare(
            r#"
      SELECT
        m.id,
        m.name,
        m.provider,
        m.apiUrl,
        m.authType,
        m.callMethod,
        m.modelVersion,
        m.region,
        m.modelType,
        m.isActive,
        m.apiKey,
        m.accessKeyId,
        m.secretAccessKey,
        m.updatedAt,
        (SELECT COUNT(*) FROM SkillTemplate st WHERE st.selectedModelId = m.id) AS skillRefCount,
        (
          SELECT COUNT(*)
          FROM WorldSkillModuleVersion wsmv
          WHERE wsmv.selectedModelId = m.id
        ) AS worldSkillRefCount
      FROM ModelConfig m
      ORDER BY m.updatedAt DESC, m.id DESC
      "#,
        )
        .map_err(|error| format!("准备模型查询失败：{error}"))?;

    let rows = statement
        .query_map([], |row| {
            Ok(ModelSummaryDto {
                id: row.get(0)?,
                name: row.get(1)?,
                provider: row.get(2)?,
                api_url: row.get(3)?,
                auth_type: row.get(4)?,
                call_method: row.get(5)?,
                model_version: row.get(6)?,
                region: row.get(7)?,
                model_type: row.get(8)?,
                is_active: row.get::<_, i64>(9)? != 0,
                has_api_key: has_secret(&row.get::<_, Option<String>>(10)?),
                has_access_key_id: has_secret(&row.get::<_, Option<String>>(11)?),
                has_secret_access_key: has_secret(&row.get::<_, Option<String>>(12)?),
                updated_at: row.get(13)?,
                skill_ref_count: row.get(14)?,
                world_skill_ref_count: row.get(15)?,
            })
        })
        .map_err(|error| format!("执行模型查询失败：{error}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("读取模型列表失败：{error}"))
}

#[tauri::command]
pub fn save_model(
    state: State<'_, AppState>,
    input: SaveModelInput,
) -> Result<ModelSummaryDto, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("模型名称不能为空".to_string());
    }

    let model_type = input.model_type.trim().to_uppercase();
    if !matches!(model_type.as_str(), "CHAT" | "EMBEDDING") {
        return Err("模型类型无效".to_string());
    }

    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let duplicate = connection
        .query_row(
            r#"
      SELECT id
      FROM ModelConfig
      WHERE name = ?1
        AND (?2 IS NULL OR id != ?2)
      LIMIT 1
      "#,
            params![name, input.id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("检查模型重名失败：{error}"))?;

    if duplicate.is_some() {
        return Err("模型名称已存在".to_string());
    }

    let existing = if let Some(id) = input.id {
        connection
            .query_row(
                r#"
        SELECT apiKey, accessKeyId, secretAccessKey
        FROM ModelConfig
        WHERE id = ?1
        "#,
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|error| format!("读取现有模型失败：{error}"))?
    } else {
        None
    };

    let api_key = encrypt_if_present(input.api_key, &paths.encryption_key_path)?
        .or_else(|| existing.as_ref().and_then(|value| value.0.clone()));
    let access_key_id = encrypt_if_present(input.access_key_id, &paths.encryption_key_path)?
        .or_else(|| existing.as_ref().and_then(|value| value.1.clone()));
    let secret_access_key =
        encrypt_if_present(input.secret_access_key, &paths.encryption_key_path)?
            .or_else(|| existing.as_ref().and_then(|value| value.2.clone()));

    let provider = normalize_optional_string(input.provider);
    let api_url = normalize_optional_string(input.api_url);
    let auth_type = normalize_optional_string(input.auth_type);
    let call_method = normalize_optional_string(input.call_method);
    let model_version = normalize_optional_string(input.model_version);
    let region = normalize_optional_string(input.region);

    let model_id = if let Some(id) = input.id {
        let changed = connection
            .execute(
                r#"
        UPDATE ModelConfig
        SET
          name = ?2,
          provider = ?3,
          apiUrl = ?4,
          apiKey = ?5,
          accessKeyId = ?6,
          secretAccessKey = ?7,
          authType = ?8,
          callMethod = ?9,
          modelVersion = ?10,
          region = ?11,
          modelType = ?12,
          isActive = ?13,
          updatedAt = CURRENT_TIMESTAMP
        WHERE id = ?1
        "#,
                params![
                    id,
                    name,
                    provider,
                    api_url,
                    api_key,
                    access_key_id,
                    secret_access_key,
                    auth_type,
                    call_method,
                    model_version,
                    region,
                    model_type,
                    if input.is_active { 1 } else { 0 }
                ],
            )
            .map_err(|error| format!("更新模型失败：{error}"))?;

        if changed == 0 {
            return Err("模型不存在".to_string());
        }

        id
    } else {
        connection
      .execute(
        r#"
        INSERT INTO ModelConfig (
          name, provider, apiUrl, apiKey, accessKeyId, secretAccessKey, authType,
          callMethod, modelVersion, region, modelType, isActive, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
        "#,
        params![
          name,
          provider,
          api_url,
          api_key,
          access_key_id,
          secret_access_key,
          auth_type,
          call_method,
          model_version,
          region,
          model_type,
          if input.is_active { 1 } else { 0 }
        ],
      )
      .map_err(|error| format!("创建模型失败：{error}"))?;
        connection.last_insert_rowid()
    };

    get_model_summary(&connection, model_id)
}

#[tauri::command]
pub fn toggle_model(state: State<'_, AppState>, model_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let current = connection
        .query_row(
            r#"SELECT isActive FROM ModelConfig WHERE id = ?1"#,
            [model_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|error| format!("读取模型状态失败：{error}"))?;

    let current = current.ok_or_else(|| "模型不存在".to_string())?;

    connection
        .execute(
            r#"UPDATE ModelConfig SET isActive = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
            params![model_id, if current == 0 { 1 } else { 0 }],
        )
        .map_err(|error| format!("切换模型状态失败：{error}"))?;

    Ok(())
}

#[tauri::command]
pub fn delete_model(state: State<'_, AppState>, model_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;

    let skill_usage = connection
        .query_row(
            r#"SELECT COUNT(*) FROM SkillTemplate WHERE selectedModelId = ?1"#,
            [model_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("检查平台技能模型引用失败：{error}"))?;

    let world_skill_usage = connection
        .query_row(
            r#"SELECT COUNT(*) FROM WorldSkillModuleVersion WHERE selectedModelId = ?1"#,
            [model_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("检查世界技能模型引用失败：{error}"))?;

    if skill_usage > 0 || world_skill_usage > 0 {
        return Err("该模型仍被技能或世界技能引用，不能删除".to_string());
    }

    let changed = connection
        .execute(r#"DELETE FROM ModelConfig WHERE id = ?1"#, [model_id])
        .map_err(|error| format!("删除模型失败：{error}"))?;

    if changed == 0 {
        return Err("模型不存在".to_string());
    }

    Ok(())
}

fn get_model_summary(connection: &Connection, model_id: i64) -> Result<ModelSummaryDto, String> {
    connection
        .query_row(
            r#"
      SELECT
        m.id,
        m.name,
        m.provider,
        m.apiUrl,
        m.authType,
        m.callMethod,
        m.modelVersion,
        m.region,
        m.modelType,
        m.isActive,
        m.apiKey,
        m.accessKeyId,
        m.secretAccessKey,
        m.updatedAt,
        (SELECT COUNT(*) FROM SkillTemplate st WHERE st.selectedModelId = m.id) AS skillRefCount,
        (
          SELECT COUNT(*)
          FROM WorldSkillModuleVersion wsmv
          WHERE wsmv.selectedModelId = m.id
        ) AS worldSkillRefCount
      FROM ModelConfig m
      WHERE m.id = ?1
      "#,
            [model_id],
            |row| {
                Ok(ModelSummaryDto {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    provider: row.get(2)?,
                    api_url: row.get(3)?,
                    auth_type: row.get(4)?,
                    call_method: row.get(5)?,
                    model_version: row.get(6)?,
                    region: row.get(7)?,
                    model_type: row.get(8)?,
                    is_active: row.get::<_, i64>(9)? != 0,
                    has_api_key: has_secret(&row.get::<_, Option<String>>(10)?),
                    has_access_key_id: has_secret(&row.get::<_, Option<String>>(11)?),
                    has_secret_access_key: has_secret(&row.get::<_, Option<String>>(12)?),
                    updated_at: row.get(13)?,
                    skill_ref_count: row.get(14)?,
                    world_skill_ref_count: row.get(15)?,
                })
            },
        )
        .map_err(|error| format!("读取模型详情失败：{error}"))
}
