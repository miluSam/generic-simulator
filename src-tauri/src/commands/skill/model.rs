use std::{path::Path, time::Instant};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;
use tauri::State;

use crate::{
    app_state::{AppPaths, AppState},
    llm::{
        call_openai_compatible_model, encrypt_if_present, has_secret, model_protocol,
        normalize_network_mode, normalize_optional_string, normalize_thinking_mode,
        validate_model_max_tokens, ModelProtocol, ResolvedModelConfig,
    },
    models::{ModelConnectionTestResultDto, ModelSummaryDto, SaveModelInput},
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
        ) AS worldSkillRefCount,
        m.isDefaultChat,
        m.networkMode,
        m.maxTokens,
        m.thinkingMode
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
                network_mode: row.get(17)?,
                max_tokens: row.get::<_, Option<i64>>(18)?.and_then(|v| u32::try_from(v).ok()),
                thinking_mode: row.get::<_, Option<String>>(19)?.unwrap_or_else(|| "DEFAULT".into()),
                model_version: row.get(6)?,
                region: row.get(7)?,
                model_type: row.get(8)?,
                is_active: row.get::<_, i64>(9)? != 0,
                is_default_chat: row.get::<_, i64>(16)? != 0,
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
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    save_model_record(&mut connection, input, &paths.encryption_key_path)
}

#[cfg(test)]
pub(crate) fn save_model_record_for_test(
    database: &mut Connection,
    input: SaveModelInput,
    encryption_key_path: &Path,
) -> Result<ModelSummaryDto, String> {
    save_model_record(database, input, encryption_key_path)
}

fn save_model_record(
    database: &mut Connection,
    input: SaveModelInput,
    encryption_key_path: &Path,
) -> Result<ModelSummaryDto, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("模型名称不能为空".to_string());
    }

    let model_type = input.model_type.trim().to_uppercase();
    if !matches!(model_type.as_str(), "CHAT" | "EMBEDDING" | "DECISION") {
        return Err("模型类型无效".to_string());
    }
    let mut call_method = normalize_optional_string(input.call_method.clone());
    normalize_network_mode(input.network_mode.as_deref())?;
    let max_tokens = validate_model_max_tokens(input.max_tokens)?;
    if let Some(mode) = input.thinking_mode.as_deref() {
        normalize_thinking_mode(Some(mode))?;
    }
    validate_model_protocol(&model_type, call_method.as_deref())?;
    if model_type == "DECISION" {
        call_method = Some("jev-systemone".into());
    }

    let api_url = normalize_optional_string(input.api_url.clone());
    if let Some(url) = api_url.as_deref() {
        validate_model_url(&model_type, url)?;
    }
    if model_type == "DECISION" && input.is_active && api_url.is_none() {
        return Err("启用 Jev 判定模型前请先填写 API 地址".into());
    }
    let transaction = database
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启模型保存事务失败：{error}"))?;
    let connection = &transaction;
    if let Some(id) = input.id {
        if is_default_chat(connection, id)?
            && (model_type != "CHAT" || !input.is_active || api_url.is_none())
        {
            return Err(
                "请先将其他可用文本模型设为默认，再停用或更改当前默认模型的用途/地址".to_string(),
            );
        }
    }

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
        SELECT apiKey, accessKeyId, secretAccessKey, networkMode, thinkingMode
        FROM ModelConfig
        WHERE id = ?1
        "#,
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?.unwrap_or_else(|| "DEFAULT".into()),
                    ))
                },
            )
            .optional()
            .map_err(|error| format!("读取现有模型失败：{error}"))?
    } else {
        None
    };

    let api_key = encrypt_if_present(input.api_key, encryption_key_path)?
        .or_else(|| existing.as_ref().and_then(|value| value.0.clone()));
    let network_mode = input
        .network_mode
        .or_else(|| existing.as_ref().map(|value| value.3.clone()))
        .unwrap_or_else(|| "DEFAULT".into());
    normalize_network_mode(Some(&network_mode))?;
    let thinking_mode = normalize_thinking_mode(
        input
            .thinking_mode
            .as_deref()
            .or_else(|| existing.as_ref().map(|value| value.4.as_str())),
    )?
    .to_string();
    let access_key_id = encrypt_if_present(input.access_key_id, encryption_key_path)?
        .or_else(|| existing.as_ref().and_then(|value| value.1.clone()));
    let secret_access_key = encrypt_if_present(input.secret_access_key, encryption_key_path)?
        .or_else(|| existing.as_ref().and_then(|value| value.2.clone()));

    let provider = normalize_optional_string(input.provider);
    let auth_type = normalize_optional_string(input.auth_type);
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
          networkMode = ?14,
          maxTokens = ?15,
          thinkingMode = ?16,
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
                    if input.is_active { 1 } else { 0 },
                    network_mode,
                    max_tokens.map(i64::from),
                    thinking_mode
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
          callMethod, modelVersion, region, modelType, isActive, networkMode, maxTokens, thinkingMode, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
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
          if input.is_active { 1 } else { 0 },
          network_mode,
          max_tokens.map(i64::from),
          thinking_mode
        ],
      )
      .map_err(|error| format!("创建模型失败：{error}"))?;
        connection.last_insert_rowid()
    };

    if model_type == "CHAT" && input.is_active && api_url.is_some() {
        connection.execute(
            "UPDATE ModelConfig SET isDefaultChat = 1 WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM ModelConfig WHERE isDefaultChat = 1)",
            [model_id],
        ).map_err(|error| format!("设置首个默认文本模型失败：{error}"))?;
    }
    if model_type == "DECISION" && input.is_active {
        disable_other_decision_models(connection, model_id)?;
    }
    let summary = get_model_summary(connection, model_id)?;
    transaction
        .commit()
        .map_err(|error| format!("提交模型保存失败：{error}"))?;
    Ok(summary)
}

#[tauri::command]
pub fn toggle_model(state: State<'_, AppState>, model_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    toggle_model_record(&mut connection, model_id)
}

fn toggle_model_record(database: &mut Connection, model_id: i64) -> Result<(), String> {
    let transaction = database
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启模型状态事务失败：{error}"))?;
    let connection = &transaction;
    ensure_not_default_chat(connection, model_id)?;

    let current = connection
        .query_row(
            r#"SELECT isActive, modelType, callMethod, apiUrl FROM ModelConfig WHERE id = ?1"#,
            [model_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取模型状态失败：{error}"))?;

    let current = current.ok_or_else(|| "模型不存在".to_string())?;
    if current.0 == 0 {
        validate_model_protocol(&current.1, current.2.as_deref())?;
        if current.1 == "DECISION" {
            let url = current
                .3
                .as_deref()
                .filter(|url| !url.trim().is_empty())
                .ok_or("启用 Jev 判定模型前请先填写 API 地址")?;
            validate_model_url(&current.1, url)?;
            disable_other_decision_models(connection, model_id)?;
        }
    }

    connection
        .execute(
            r#"UPDATE ModelConfig SET isActive = ?2, updatedAt = CURRENT_TIMESTAMP WHERE id = ?1"#,
            params![model_id, if current.0 == 0 { 1 } else { 0 }],
        )
        .map_err(|error| format!("切换模型状态失败：{error}"))?;

    transaction
        .commit()
        .map_err(|error| format!("提交模型状态失败：{error}"))
}

#[tauri::command]
pub fn delete_model(state: State<'_, AppState>, model_id: i64) -> Result<(), String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    delete_model_record(&mut connection, model_id)
}

fn delete_model_record(database: &mut Connection, model_id: i64) -> Result<(), String> {
    let transaction = database
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启模型删除事务失败：{error}"))?;
    let connection = &transaction;
    ensure_not_default_chat(connection, model_id)?;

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

    transaction
        .commit()
        .map_err(|error| format!("提交模型删除失败：{error}"))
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
        ) AS worldSkillRefCount,
        m.isDefaultChat,
        m.networkMode,
        m.maxTokens,
        m.thinkingMode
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
                    network_mode: row.get(17)?,
                    max_tokens: row.get::<_, Option<i64>>(18)?.and_then(|v| u32::try_from(v).ok()),
                    thinking_mode: row.get::<_, Option<String>>(19)?.unwrap_or_else(|| "DEFAULT".into()),
                    model_version: row.get(6)?,
                    region: row.get(7)?,
                    model_type: row.get(8)?,
                    is_active: row.get::<_, i64>(9)? != 0,
                    is_default_chat: row.get::<_, i64>(16)? != 0,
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

fn validate_chat_url(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| "API 地址无效，请填写完整的 http:// 或 https:// 地址".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("API 地址必须使用 http:// 或 https://".to_string());
    }
    Ok(())
}

fn validate_model_url(model_type: &str, url: &str) -> Result<(), String> {
    if model_type == "DECISION" {
        crate::llm::jev::endpoint(url).map(|_| ())
    } else {
        validate_chat_url(url)
    }
}

fn is_jev_protocol(protocol: Option<&str>) -> bool {
    protocol.is_some_and(|value| value.trim().eq_ignore_ascii_case("jev-systemone"))
}

fn validate_model_protocol(model_type: &str, protocol: Option<&str>) -> Result<(), String> {
    if (model_type == "DECISION") != is_jev_protocol(protocol) {
        return Err("Jev System One 仅用于 DECISION 判定模型；文本和向量模型不能使用此协议".into());
    }
    Ok(())
}

fn disable_other_decision_models(connection: &Connection, model_id: i64) -> Result<(), String> {
    // Caller holds an IMMEDIATE transaction; saving and re-enabling follow
    // the same one-active-decision rule without touching the default CHAT.
    connection.execute("UPDATE ModelConfig SET isActive = 0, updatedAt = CURRENT_TIMESTAMP WHERE modelType = 'DECISION' AND isActive = 1 AND id != ?1",[model_id])
        .map_err(|error| format!("切换当前判定模型失败：{error}"))?;
    Ok(())
}

fn is_default_chat(connection: &Connection, model_id: i64) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT isDefaultChat FROM ModelConfig WHERE id = ?1",
            [model_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map(|value| value == Some(1))
        .map_err(|error| format!("读取默认模型失败：{error}"))
}

fn ensure_not_default_chat(connection: &Connection, model_id: i64) -> Result<(), String> {
    if is_default_chat(connection, model_id)? {
        return Err("请先将其他可用文本模型设为默认，再停用或删除当前默认模型".to_string());
    }
    Ok(())
}

#[tauri::command]
pub fn set_default_chat_model(
    state: State<'_, AppState>,
    model_id: i64,
) -> Result<ModelSummaryDto, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path)
        .map_err(|error| format!("打开数据库失败：{error}"))?;
    set_default_chat_model_record(&mut connection, model_id)
}

fn set_default_chat_model_record(
    database: &mut Connection,
    model_id: i64,
) -> Result<ModelSummaryDto, String> {
    let transaction = database
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| format!("开启默认模型事务失败：{error}"))?;
    let summary = get_model_summary(&transaction, model_id)?;
    if summary.model_type != "CHAT" || !summary.is_active {
        return Err("默认文本模型必须是已启用的 CHAT 模型".to_string());
    }
    let url = summary
        .api_url
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .ok_or("请先填写默认文本模型的 API 地址")?;
    validate_chat_url(url)?;
    transaction
        .execute(
            "UPDATE ModelConfig SET isDefaultChat = 0 WHERE isDefaultChat = 1",
            [],
        )
        .map_err(|error| format!("清除旧默认模型失败：{error}"))?;
    transaction
        .execute(
            "UPDATE ModelConfig SET isDefaultChat = 1 WHERE id = ?1",
            [model_id],
        )
        .map_err(|error| format!("设置默认文本模型失败：{error}"))?;
    let summary = get_model_summary(&transaction, model_id)?;
    transaction
        .commit()
        .map_err(|error| format!("提交默认文本模型失败：{error}"))?;
    Ok(summary)
}

#[tauri::command]
pub async fn test_model_connection(
    state: State<'_, AppState>,
    model_id: i64,
) -> Result<ModelConnectionTestResultDto, String> {
    let paths = state.current_paths()?;
    let model = {
        let connection = Connection::open(&paths.database_path)
            .map_err(|error| format!("打开数据库失败：{error}"))?;
        load_probe_model(&connection, model_id)?
    };
    if is_jev_protocol(model.protocol.as_deref()) {
        probe_decision_model_connection(model_id, model, &paths).await
    } else {
        probe_model_connection(model_id, model, &paths.encryption_key_path).await
    }
}

fn load_probe_model(connection: &Connection, model_id: i64) -> Result<ResolvedModelConfig, String> {
    let model = connection
        .query_row(
            "SELECT name, provider, apiUrl, apiKey, modelType, callMethod, networkMode, maxTokens, thinkingMode FROM ModelConfig WHERE id = ?1",
            [model_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<i64>>(7)?.and_then(|v| u32::try_from(v).ok()),
                    row.get::<_, Option<String>>(8)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取待测试模型失败：{error}"))?
        .ok_or("模型不存在，请先保存配置")?;
    if !matches!(model.4.as_str(), "CHAT" | "DECISION") {
        return Err("当前连接测试只支持文本生成或 Jev 判定模型".to_string());
    }
    validate_model_protocol(&model.4, model.5.as_deref())?;
    let api_url = model
        .2
        .filter(|url| !url.trim().is_empty())
        .ok_or("请先填写 API 地址")?;
    validate_model_url(&model.4, &api_url)?;
    Ok(ResolvedModelConfig {
        name: model.0,
        provider: model.1,
        api_url,
        api_key: model.3,
        protocol: model.5,
        network_mode: model.6,
        max_tokens: model.7,
        thinking_mode: model.8,
    })
}

async fn probe_decision_model_connection(
    model_id: i64,
    model: ResolvedModelConfig,
    paths: &AppPaths,
) -> Result<ModelConnectionTestResultDto, String> {
    let result = crate::llm::jev::evaluate_jev(paths,&model,json!({"text":"hello"}),json!({
        "choice":{"type":"choice","instructions":"Select greeting language","criteria":{"en":"English","zh":"Chinese"}},
        "score":{"type":"score","instructions":"How long is text?","criteria":["One word","Many words"]},
        "noul":{"type":"noul","instructions":"Is text a greeting?"}
    })).await.map_err(|error| connection_test_error(&error))?;
    // The adapter validates every typed answer and its probability contract.
    // A probe checks protocol support, never a particular semantic verdict.
    Ok(ModelConnectionTestResultDto {
        model_id,
        model_name: model.name,
        latency_ms: result.latency_ms,
        message: "连接成功，Jev 已返回有效的 Choice、Score 和 Noul 判定。".into(),
    })
}

async fn probe_model_connection(
    model_id: i64,
    model: ResolvedModelConfig,
    encryption_key_path: &Path,
) -> Result<ModelConnectionTestResultDto, String> {
    let started = Instant::now();
    call_openai_compatible_model(
        &model,
        vec![json!({"role": "user", "content": "Connection test. Reply only with OK."})],
        Some(connection_probe_params(&model)),
        encryption_key_path,
    )
    .await
    .map_err(|error| connection_test_error(&error))?;
    Ok(ModelConnectionTestResultDto {
        model_id,
        model_name: model.name,
        latency_ms: started.elapsed().as_millis() as i64,
        message: "连接成功，模型已返回有效正文。".to_string(),
    })
}

fn connection_probe_params(model: &ResolvedModelConfig) -> serde_json::Value {
    match model_protocol(model) {
        ModelProtocol::AnthropicMessages | ModelProtocol::GeminiNative => {
            return json!({"max_tokens":2048})
        }
        ModelProtocol::OllamaNative => return json!({"max_tokens":128,"think":false}),
        ModelProtocol::OpenAiChat => {}
    }
    let host = reqwest::Url::parse(&model.api_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    if host.as_deref() == Some("api.openai.com") {
        // OpenAI reasoning models reject max_tokens; leave sampling/reasoning
        // at the model's supported defaults and allow room for thinking.
        return json!({"max_completion_tokens":2048});
    }
    if host.as_deref() == Some("generativelanguage.googleapis.com") {
        // Gemini 2.5/3 models via Google AI Studio's OpenAI-compatible endpoint
        // default to thinking; avoid tiny budgets and forced temperature=0.
        return json!({"max_tokens":2048});
    }
    let mut params = json!({"temperature": 0, "max_tokens": 128});
    // DeepSeek defaults to thinking mode. Disable it only for this small
    // connectivity probe, leaving all normal generation settings untouched.
    if host.as_deref() == Some("api.deepseek.com") {
        params["thinking"] = json!({"type": "disabled"});
    }
    params
}

fn connection_test_error(error: &str) -> String {
    // Provider bodies may echo API keys. Return categories, never the body,
    // credential, generated reply, or a URL containing query credentials.
    if error == "无法连接到模型服务，请检查 API 地址与网络" {
        return "连接失败，请检查 API 地址、代理服务或高级设置中的网络连接方式。".into();
    }
    if let Some(status) = error
        .strip_prefix("模型调用失败：")
        .or_else(|| error.strip_prefix("Jev 判定服务返回 HTTP "))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|status| status.parse::<u16>().ok())
    {
        return match status {
            400 if error == crate::llm::GEMINI_HTTP_400_AUTH_ERROR => {
                "认证失败，请检查 API Key 及模型访问权限。".to_string()
            }
            401 | 403 => "认证失败，请检查 API Key 及模型访问权限。".to_string(),
            404 => "服务地址或模型 ID 不存在，请检查 API 地址与模型名称。".to_string(),
            429 => "服务限流或额度不足，请稍后重试并检查账户额度。".to_string(),
            _ => format!("模型服务返回 HTTP {status}，请检查服务状态和接入配置。"),
        };
    }
    if error.contains("超时") {
        "模型连接测试超时，请检查网络或稍后重试。".to_string()
    } else if error.contains("空正文") {
        "服务已响应，但模型没有返回正文，请检查模型的推理模式及接入配置。".to_string()
    } else if error.contains("解密") || error.contains("密文") {
        "无法解密已保存的密钥，请重新填写 API Key。".to_string()
    } else if error.starts_with("Jev ") {
        "Jev 服务响应未通过判定协议校验，请检查模型 ID、服务版本及 API 地址。".to_string()
    } else if error.contains("解析模型响应") || error == "Gemini 返回无效 JSON" {
        "服务响应不是兼容的聊天 JSON，请检查 API 地址。".to_string()
    } else {
        "无法完成模型连接测试，请检查 API 地址、模型名称、API Key 和网络。".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::world_runtime::{load_default_chat_model, prepare_world_runtime_skill};
    use std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    fn input(name: &str) -> SaveModelInput {
        SaveModelInput {
            id: None,
            name: name.to_string(),
            provider: None,
            api_url: Some("https://model.invalid/v1".to_string()),
            api_key: None,
            access_key_id: None,
            secret_access_key: None,
            auth_type: None,
            call_method: None,
            network_mode: None,
            max_tokens: None,
            thinking_mode: None,
            model_version: None,
            region: None,
            model_type: "CHAT".to_string(),
            is_active: true,
        }
    }

    fn save(connection: &mut Connection, input: SaveModelInput) -> ModelSummaryDto {
        save_model_record(connection, input, Path::new("unused-test-key")).unwrap()
    }

    fn decision(name: &str) -> SaveModelInput {
        let mut model = input(name);
        model.model_type = "DECISION".into();
        model.call_method = Some("jev-systemone".into());
        model
    }

    #[test]
    fn network_mode_round_trips_and_legacy_edit_preserves_mode_and_secrets() {
        let mut connection = crate::db::model_test_database();
        let created = save(&mut connection, input("network"));
        assert_eq!(created.network_mode, "DEFAULT");
        // Opaque existing ciphertext must not be decrypted or replaced by a network edit.
        connection.execute("UPDATE ModelConfig SET apiKey='existing-api-ciphertext', accessKeyId='existing-access-ciphertext', secretAccessKey='existing-secret-ciphertext' WHERE id=?1", [created.id]).unwrap();
        let mut direct = input("network");
        direct.id = Some(created.id);
        direct.network_mode = Some("DIRECT".into());
        assert_eq!(save(&mut connection, direct).network_mode, "DIRECT");

        let mut legacy = input("network-edited");
        legacy.id = Some(created.id);
        legacy.api_key = Some("  ".into());
        legacy.access_key_id = Some("".into());
        legacy.secret_access_key = Some("\n".into());
        assert_eq!(save(&mut connection, legacy).network_mode, "DIRECT");
        let secrets: (String, String, String) = connection
            .query_row(
                "SELECT apiKey,accessKeyId,secretAccessKey FROM ModelConfig WHERE id=?1",
                [created.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            secrets,
            (
                "existing-api-ciphertext".into(),
                "existing-access-ciphertext".into(),
                "existing-secret-ciphertext".into()
            )
        );
        assert_eq!(
            load_probe_model(&connection, created.id)
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DIRECT")
        );
        assert_eq!(
            load_default_chat_model(&connection)
                .unwrap()
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DIRECT")
        );

        let mut reset = input("network-edited");
        reset.id = Some(created.id);
        reset.network_mode = Some("DEFAULT".into());
        assert_eq!(save(&mut connection, reset).network_mode, "DEFAULT");
        let mut jev = decision("decision-direct");
        jev.network_mode = Some("DIRECT".into());
        let jev = save(&mut connection, jev);
        assert_eq!(
            load_probe_model(&connection, jev.id)
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DIRECT")
        );
        assert_eq!(
            get_model_summary(&connection, created.id)
                .unwrap()
                .network_mode,
            "DEFAULT"
        );
    }

    #[test]
    fn invalid_network_mode_cannot_create_or_mutate_models() {
        let mut connection = crate::db::model_test_database();
        let mut valid = input("existing");
        valid.network_mode = Some("DIRECT".into());
        let saved = save(&mut connection, valid);
        let before = serde_json::to_value(&saved).unwrap();
        for invalid in [
            "",
            "direct",
            "SYSTEM",
            "DIRECT ",
            "DEFAULT;https://private.invalid",
        ] {
            for id in [None, Some(saved.id)] {
                let mut value = input(if id.is_some() { "changed" } else { "new" });
                value.id = id;
                value.network_mode = Some(invalid.into());
                let error = save_model_record(&mut connection, value, Path::new("unused-test-key"))
                    .unwrap_err();
                assert!(!error.contains(invalid) || invalid.is_empty());
                assert_eq!(
                    serde_json::to_value(get_model_summary(&connection, saved.id).unwrap())
                        .unwrap(),
                    before
                );
                assert_eq!(
                    connection
                        .query_row("SELECT COUNT(*) FROM ModelConfig", [], |row| row
                            .get::<_, i64>(0))
                        .unwrap(),
                    1
                );
            }
        }
    }

    #[test]
    fn saving_and_enabling_decisions_switches_only_the_active_decision_model() {
        let mut connection = crate::db::model_test_database();
        let chat = save(&mut connection, input("chat"));
        let first = save(&mut connection, decision("decision-first"));
        assert!(!first.is_default_chat);
        let second = save(&mut connection, decision("decision-second"));
        assert!(!get_model_summary(&connection, first.id).unwrap().is_active);
        assert!(get_model_summary(&connection, second.id).unwrap().is_active);
        toggle_model_record(&mut connection, first.id).unwrap();
        assert!(get_model_summary(&connection, first.id).unwrap().is_active);
        assert!(!get_model_summary(&connection, second.id).unwrap().is_active);
        let mut edit = decision("decision-second");
        edit.id = Some(second.id);
        save(&mut connection, edit);
        assert!(!get_model_summary(&connection, first.id).unwrap().is_active);
        assert!(get_model_summary(&connection, second.id).unwrap().is_active);
        let active: i64 = connection
            .query_row(
                "SELECT count(*) FROM ModelConfig WHERE modelType='DECISION' AND isActive=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(active, 1);
        assert_eq!(
            load_default_chat_model(&connection).unwrap().unwrap().name,
            "chat"
        );
        assert!(
            get_model_summary(&connection, chat.id)
                .unwrap()
                .is_default_chat
        );
        assert!(set_default_chat_model_record(&mut connection, second.id).is_err());
        assert!(
            load_probe_model(&connection, first.id).is_ok(),
            "inactive decisions can be tested without enabling"
        );
        assert!(!get_model_summary(&connection, first.id).unwrap().is_active);
    }

    #[test]
    fn decision_protocol_and_url_validation_cannot_disable_a_working_model() {
        let mut connection = crate::db::model_test_database();
        let active = save(&mut connection, decision("working"));
        for kind in ["CHAT", "EMBEDDING"] {
            let mut invalid = decision("invalid");
            invalid.model_type = kind.into();
            assert!(save_model_record(&mut connection, invalid, Path::new("unused")).is_err());
        }
        for protocol in [None, Some("auto"), Some("openai-chat")] {
            let mut invalid = decision("invalid");
            invalid.call_method = protocol.map(str::to_string);
            assert!(save_model_record(&mut connection, invalid, Path::new("unused")).is_err());
        }
        let mut no_url = decision("no-url");
        no_url.api_url = None;
        assert!(save_model_record(&mut connection, no_url.clone(), Path::new("unused")).is_err());
        no_url.is_active = false;
        let no_url = save(&mut connection, no_url);
        assert!(toggle_model_record(&mut connection, no_url.id).is_err());
        let mut nonexistent = decision("missing");
        nonexistent.id = Some(9999);
        assert!(save_model_record(&mut connection, nonexistent, Path::new("unused")).is_err());
        assert!(get_model_summary(&connection, active.id).unwrap().is_active);
        // Also reject old/manual mismatched rows before a probe can dispatch.
        connection
            .execute(
                "UPDATE ModelConfig SET modelType='CHAT' WHERE id=?1",
                [active.id],
            )
            .unwrap();
        assert!(load_probe_model(&connection, active.id).is_err());
    }

    #[test]
    fn invalid_jev_query_is_rejected_before_replacing_the_current_decision() {
        let mut connection = crate::db::model_test_database();
        let chat = save(&mut connection, input("default-chat"));
        let active = save(&mut connection, decision("working-decision"));
        let invalid_url = "https://api.typesafe.ai?api-version=x";

        let mut invalid = decision("invalid-new-decision");
        invalid.api_url = Some(invalid_url.into());
        assert!(save_model_record(&mut connection, invalid, Path::new("unused")).is_err());
        let mut invalid_edit = decision("working-decision");
        invalid_edit.id = Some(active.id);
        invalid_edit.api_url = Some(invalid_url.into());
        assert!(save_model_record(&mut connection, invalid_edit, Path::new("unused")).is_err());

        // Legacy or manually edited rows must pass the same validation when
        // enabled or probed, before any other decision model is disabled.
        let mut inactive = decision("legacy-invalid-decision");
        inactive.is_active = false;
        let inactive = save(&mut connection, inactive);
        connection
            .execute(
                "UPDATE ModelConfig SET apiUrl=?2 WHERE id=?1",
                params![inactive.id, invalid_url],
            )
            .unwrap();
        assert!(toggle_model_record(&mut connection, inactive.id).is_err());
        assert!(load_probe_model(&connection, inactive.id).is_err());

        let current = get_model_summary(&connection, active.id).unwrap();
        assert!(current.is_active);
        assert_eq!(current.api_url, active.api_url);
        assert!(
            !get_model_summary(&connection, inactive.id)
                .unwrap()
                .is_active
        );
        let default_chat = get_model_summary(&connection, chat.id).unwrap();
        assert!(default_chat.is_active && default_chat.is_default_chat);
        assert_eq!(
            load_default_chat_model(&connection).unwrap().unwrap().name,
            "default-chat"
        );
        let count: i64 = connection
            .query_row("SELECT count(*) FROM ModelConfig", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 3, "invalid creation must leave no model record");
    }

    #[test]
    fn first_eligible_model_is_default_and_edits_do_not_change_it() {
        let mut connection = crate::db::model_test_database();
        let mut inactive = input("inactive");
        inactive.is_active = false;
        assert!(!save(&mut connection, inactive).is_default_chat);
        let mut no_url = input("no-url");
        no_url.api_url = None;
        assert!(!save(&mut connection, no_url).is_default_chat);
        let first = save(&mut connection, input("first"));
        let second = save(&mut connection, input("second"));
        assert!(first.is_default_chat);
        assert!(!second.is_default_chat);
        let mut edited = input("second-edited");
        edited.id = Some(second.id);
        assert!(!save(&mut connection, edited).is_default_chat);
        connection
            .execute(
                "UPDATE ModelConfig SET updatedAt = '2099-01-01' WHERE id = ?1",
                [second.id],
            )
            .unwrap();
        assert_eq!(
            load_default_chat_model(&connection).unwrap().unwrap().name,
            "first"
        );
    }

    #[test]
    fn default_switch_validates_target_and_guards_all_mutation_paths() {
        let mut connection = crate::db::model_test_database();
        let first = save(&mut connection, input("first"));
        let mut disabled = input("disabled");
        disabled.is_active = false;
        let disabled = save(&mut connection, disabled);
        let mut embedding = input("embedding");
        embedding.model_type = "EMBEDDING".to_string();
        let embedding = save(&mut connection, embedding);
        let mut no_url = input("no-url");
        no_url.api_url = None;
        let no_url = save(&mut connection, no_url);
        for id in [disabled.id, embedding.id, no_url.id, 9999] {
            assert!(set_default_chat_model_record(&mut connection, id).is_err());
            assert!(is_default_chat(&connection, first.id).unwrap());
        }
        assert!(toggle_model_record(&mut connection, first.id).is_err());
        assert!(delete_model_record(&mut connection, first.id).is_err());
        for kind in ["disable", "embedding", "no-url"] {
            let mut edit = input("first");
            edit.id = Some(first.id);
            match kind {
                "disable" => edit.is_active = false,
                "embedding" => edit.model_type = "EMBEDDING".to_string(),
                _ => edit.api_url = None,
            }
            assert!(
                save_model_record(&mut connection, edit, Path::new("unused-test-key")).is_err()
            );
            assert!(get_model_summary(&connection, first.id).unwrap().is_active);
        }
        let second = save(&mut connection, input("second"));
        assert!(
            set_default_chat_model_record(&mut connection, second.id)
                .unwrap()
                .is_default_chat
        );
        assert!(!is_default_chat(&connection, first.id).unwrap());
        toggle_model_record(&mut connection, first.id).unwrap();
        delete_model_record(&mut connection, first.id).unwrap();
        assert_eq!(
            load_default_chat_model(&connection).unwrap().unwrap().name,
            "second"
        );
    }

    #[test]
    fn switching_default_preserves_explicit_skill_and_world_module_bindings() {
        let mut connection = crate::db::model_test_database();
        let mut first_input = input("first");
        first_input.call_method = Some("anthropic-messages".into());
        first_input.network_mode = Some("DIRECT".into());
        let first = save(&mut connection, first_input);
        let mut second_input = input("second");
        second_input.call_method = Some("gemini-native".into());
        let second = save(&mut connection, second_input);
        connection.execute("INSERT INTO SkillTemplate (key,name,scope,selectedModelId) VALUES ('custom','Custom','GLOBAL',?1)", [first.id]).unwrap();
        connection.execute_batch(
            "INSERT INTO WorldSkillPack (id,worldbookVersionId,status) VALUES (1,10,'PUBLISHED');
             INSERT INTO WorldSkillModule (id,packId,moduleKey) VALUES (1,1,'BOUND'),(2,1,'INHERITED');
             INSERT INTO WorldSkillModuleVersion (moduleId,version,userPrompt,isPublished) VALUES (1,1,'test',1),(2,1,'test',1);"
        ).unwrap();
        connection
            .execute(
                "UPDATE WorldSkillModuleVersion SET selectedModelId = ?1 WHERE moduleId = 1",
                [first.id],
            )
            .unwrap();
        set_default_chat_model_record(&mut connection, second.id).unwrap();
        let bound = prepare_world_runtime_skill(&connection, 10, "BOUND", &HashMap::new())
            .unwrap()
            .unwrap();
        let inherited = prepare_world_runtime_skill(&connection, 10, "INHERITED", &HashMap::new())
            .unwrap()
            .unwrap();
        let bound = bound.selected_model.unwrap();
        assert_eq!(bound.name, "first");
        assert_eq!(bound.protocol.as_deref(), Some("anthropic-messages"));
        assert_eq!(bound.network_mode.as_deref(), Some("DIRECT"));
        let inherited = inherited.selected_model.unwrap();
        assert_eq!(inherited.name, "second");
        assert_eq!(inherited.protocol.as_deref(), Some("gemini-native"));
        assert_eq!(inherited.network_mode.as_deref(), Some("DEFAULT"));
        assert_eq!(
            load_probe_model(&connection, first.id)
                .unwrap()
                .network_mode
                .as_deref(),
            Some("DIRECT")
        );
        assert_eq!(
            load_probe_model(&connection, first.id)
                .unwrap()
                .protocol
                .as_deref(),
            Some("anthropic-messages")
        );
        assert_eq!(
            get_model_summary(&connection, first.id)
                .unwrap()
                .skill_ref_count,
            1
        );
        assert_eq!(
            get_model_summary(&connection, first.id)
                .unwrap()
                .world_skill_ref_count,
            1
        );
        assert!(delete_model_record(&mut connection, first.id).is_err());
    }

    #[test]
    fn probes_validate_saved_chat_models_without_enabling_them() {
        let mut connection = crate::db::model_test_database();
        let mut disabled = input("disabled");
        disabled.is_active = false;
        let disabled = save(&mut connection, disabled);
        assert_eq!(
            load_probe_model(&connection, disabled.id).unwrap().name,
            "disabled"
        );
        assert!(
            !get_model_summary(&connection, disabled.id)
                .unwrap()
                .is_active
        );
        let mut embedding = input("embedding");
        embedding.model_type = "EMBEDDING".to_string();
        let embedding = save(&mut connection, embedding);
        assert!(load_probe_model(&connection, embedding.id).is_err());
        assert!(load_probe_model(&connection, 9999).is_err());
        assert!(validate_chat_url("api.deepseek.com").is_err());
        assert!(validate_chat_url("file:///tmp/test").is_err());
        assert!(validate_chat_url("http://127.0.0.1:1234/v1").is_ok());
    }

    #[test]
    fn deepseek_probe_disables_thinking_only_for_official_endpoint() {
        let mut model = ResolvedModelConfig {
            protocol: None,
            network_mode: None,
            name: "deepseek-flash".to_string(),
            provider: None,
            api_url: "https://api.deepseek.com/v1".to_string(),
            api_key: None,
            max_tokens: None,
            thinking_mode: None,
        };
        let params = connection_probe_params(&model);
        assert_eq!(params["thinking"]["type"], "disabled");
        assert_eq!(params["max_tokens"], 128);
        model.api_url = "https://api.deepseek.com.proxy.invalid/v1".to_string();
        assert!(connection_probe_params(&model).get("thinking").is_none());
        model.api_url = "https://api.openai.com/v1".to_string();
        assert_eq!(
            connection_probe_params(&model),
            json!({"max_completion_tokens":2048})
        );
        for protocol in ["anthropic-messages", "gemini-native"] {
            model.protocol = Some(protocol.into());
            assert_eq!(connection_probe_params(&model), json!({"max_tokens":2048}));
        }
        model.protocol = Some("ollama-native".into());
        assert_eq!(
            connection_probe_params(&model),
            json!({"max_tokens":128,"think":false})
        );
        // Google AI Studio OpenAI-compatible endpoint must also reserve room for thinking.
        model.protocol = Some("auto".into());
        model.api_url = "https://generativelanguage.googleapis.com/v1beta/openai".into();
        assert_eq!(connection_probe_params(&model), json!({"max_tokens":2048}));
        model.protocol = Some("openai-chat".into());
        assert_eq!(connection_probe_params(&model), json!({"max_tokens":2048}));
        model.protocol = Some("auto".into());
        model.api_url = "https://generativelanguage.googleapis.com".into();
        assert_eq!(connection_probe_params(&model), json!({"max_tokens":2048}));
    }

    fn read_local_request_chunk(
        stream: &mut std::net::TcpStream,
        buffer: &mut [u8],
        deadline: Instant,
    ) -> usize {
        loop {
            match stream.read(buffer) {
                Ok(read) => return read,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => {
                    panic!("local mock request read failed or exceeded its deadline: {error}")
                }
            }
        }
    }

    // This exercises the real HTTP/JSON adapter against a local in-process
    // server; it never uses saved settings, credentials, or a paid endpoint.
    fn mock_server(
        status: &str,
        body: serde_json::Value,
    ) -> (String, thread::JoinHandle<serde_json::Value>) {
        mock_server_at(status, body, "/v1/chat/completions")
    }

    fn mock_server_at(
        status: &str,
        body: serde_json::Value,
        expected_path: &str,
    ) -> (String, thread::JoinHandle<serde_json::Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let status = status.to_string();
        let expected_path = expected_path.to_string();
        let server = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("local probe did not connect: {error}"),
                }
            };
            // Windows can inherit nonblocking mode from the listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let read_deadline = Instant::now() + Duration::from_secs(10);
            let mut request = Vec::new();
            let (header_end, body_length) = loop {
                let mut chunk = [0u8; 2048];
                let read = read_local_request_chunk(&mut stream, &mut chunk, read_deadline);
                assert!(read > 0);
                request.extend_from_slice(&chunk[..read]);
                if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                    let headers = String::from_utf8(request[..end].to_vec()).unwrap();
                    assert!(headers.starts_with(&format!("POST {expected_path} ")));
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while request.len() < header_end + body_length {
                let mut chunk = [0u8; 2048];
                let read = read_local_request_chunk(&mut stream, &mut chunk, read_deadline);
                assert!(read > 0);
                request.extend_from_slice(&chunk[..read]);
            }
            let body = body.to_string();
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            serde_json::from_slice(&request[header_end..header_end + body_length]).unwrap()
        });
        (format!("http://{address}/v1"), server)
    }

    #[test]
    fn decision_probe_exercises_all_three_types_and_hides_provider_content() {
        let paths = AppPaths {
            app_data_dir: "unused".into(),
            database_path: "unused".into(),
            vector_dir: "unused".into(),
            vector_model_dir: "unused".into(),
            log_dir: "unused".into(),
            settings_path: "unused".into(),
            clean_uninstall_script_path: "unused".into(),
            encryption_key_path: "unused".into(),
            legacy_database_path: None,
        };
        let valid = json!({"model":"jev-test","answers":{
            "choice":{"type":"choice","choice":"en","confidence":0.8,"probabilities":{"en":0.9,"zh":0.1}},
            "score":{"type":"score","score":0.2,"confidence":0.7,"legend":{"0":"One word","1":"Many words"},"probabilities":{"0":0.8,"1":0.2}},
            "noul":{"type":"noul","noul":0.9}
        }});
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (status, body, success) in [
            ("200 OK", valid, true),
            ("200 OK", json!({"provider":"fake-private-response"}), false),
            (
                "401 Unauthorized",
                json!({"error":"fake-secret-must-not-leak"}),
                false,
            ),
        ] {
            let (api_url, server) = mock_server_at(status, body, "/v1/systemone");
            let result = runtime.block_on(probe_decision_model_connection(
                55,
                ResolvedModelConfig {
                    name: "jev-test".into(),
                    provider: None,
                    api_url,
                    api_key: None,
                    protocol: Some("jev-systemone".into()),
                    network_mode: None,
                    max_tokens: None,
                    thinking_mode: None,
                },
                &paths,
            ));
            let request = server.join().unwrap();
            assert_eq!(request["state"], json!({"text":"hello"}));
            assert_eq!(request["questions"].as_object().unwrap().len(), 3);
            assert_eq!(request["questions"]["choice"]["type"], "choice");
            assert_eq!(request["questions"]["score"]["type"], "score");
            assert_eq!(request["questions"]["noul"]["type"], "noul");
            if success {
                let result = result.unwrap();
                assert_eq!(result.model_id, 55);
                assert!(result.message.contains("Choice、Score 和 Noul"));
            } else {
                let error = result.unwrap_err();
                assert!(!error.contains("fake-"));
                assert!(error.contains("认证失败") || error.contains("协议校验"));
            }
        }
    }

    #[test]
    fn connection_probe_uses_short_request_and_hides_provider_body() {
        assert_eq!(
            connection_test_error("无法连接到模型服务，请检查 API 地址与网络"),
            "连接失败，请检查 API 地址、代理服务或高级设置中的网络连接方式。"
        );
        let untrusted = connection_test_error(
            "无法连接到模型服务，请检查 API 地址与网络 https://private.invalid/?key=fake-secret",
        );
        assert!(!untrusted.contains("private.invalid") && !untrusted.contains("fake-secret"));
        assert!(
            !untrusted.contains("高级设置"),
            "only the exact host connection error gets this diagnosis"
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (status, body, expected_error) in [
            (
                "200 OK",
                json!({"choices":[{"message":{"content":"provider-private-reply"}}]}),
                false,
            ),
            (
                "401 Unauthorized",
                json!({"error":{"message":"fake-secret-must-not-leak"}}),
                true,
            ),
            (
                "200 OK",
                json!({"choices":[{"message":{"content":null}}]}),
                true,
            ),
        ] {
            let (api_url, server) = mock_server(status, body);
            let result = runtime.block_on(probe_model_connection(
                12,
                ResolvedModelConfig {
                    protocol: None,
                    network_mode: None,
                    name: "mock-chat".to_string(),
                    provider: None,
                    api_url,
                    api_key: None,
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ));
            let request = server.join().unwrap();
            assert_eq!(request["model"], "mock-chat");
            assert_eq!(request["max_tokens"], 128);
            assert_eq!(request["messages"].as_array().unwrap().len(), 1);
            if expected_error {
                let error = result.unwrap_err();
                assert!(!error.contains("fake-secret"));
                assert!(!error.contains("provider-private-reply"));
                assert!(error.contains("认证失败") || error.contains("没有返回正文"));
            } else {
                let result = result.unwrap();
                assert_eq!(result.model_id, 12);
                assert!(!result.message.contains("provider-private-reply"));
            }
        }
    }

    #[test]
    fn gemini_connection_probe_handles_thinking_parts_and_400_api_key_invalid() {
        assert_eq!(
            connection_test_error(crate::llm::GEMINI_HTTP_400_AUTH_ERROR),
            "认证失败，请检查 API Key 及模型访问权限。"
        );
        assert_eq!(
            connection_test_error("Gemini 思考耗尽输出上限，返回空正文"),
            "服务已响应，但模型没有返回正文，请检查模型的推理模式及接入配置。"
        );
        assert_eq!(
            connection_test_error("Gemini 仅返回思考内容，返回空正文"),
            "服务已响应，但模型没有返回正文，请检查模型的推理模式及接入配置。"
        );
        assert_eq!(
            connection_test_error("Gemini 返回无效 JSON"),
            "服务响应不是兼容的聊天 JSON，请检查 API 地址。"
        );

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        // 1) Gemini native probe succeeds when thinking parts accompany visible "OK".
        let (api_url, server) = mock_server_at(
            "200 OK",
            json!({
                "candidates": [{
                    "content": {
                        "parts": [
                            {"text": "internal thought", "thought": true},
                            {"text": "OK"}
                        ]
                    },
                    "finishReason": "STOP"
                }],
                "usageMetadata": {
                    "promptTokenCount": 12,
                    "candidatesTokenCount": 1,
                    "thoughtsTokenCount": 42
                }
            }),
            "/v1beta/models/gemini-2.5-pro:generateContent",
        );
        let base_url = api_url.trim_end_matches("/v1").to_string();
        let ok = runtime
            .block_on(probe_model_connection(
                91,
                ResolvedModelConfig {
                    protocol: Some("gemini-native".into()),
                    network_mode: None,
                    name: "gemini-2.5-pro".into(),
                    provider: Some("gemini".into()),
                    api_url: base_url,
                    api_key: Some("AIzaTEST_KEY".into()),
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ))
            .unwrap();
        let req = server.join().unwrap();
        assert_eq!(req["generationConfig"]["maxOutputTokens"], 2048);
        assert_eq!(ok.model_id, 91);

        // 2) Gemini native HTTP 400 API_KEY_INVALID maps to auth error without leaking key.
        let (api_url, server) = mock_server_at(
            "400 Bad Request",
            json!({
                "error": {
                    "code": 400,
                    "message": "API key not valid. Please pass a valid API key. AIzaSECRET_LEAK",
                    "status": "INVALID_ARGUMENT",
                    "details": [{"reason": "API_KEY_INVALID"}]
                }
            }),
            "/v1beta/models/gemini-3.1-pro-preview:generateContent",
        );
        let base_url = api_url.trim_end_matches("/v1").to_string();
        let err = runtime
            .block_on(probe_model_connection(
                92,
                ResolvedModelConfig {
                    protocol: Some("gemini-native".into()),
                    network_mode: None,
                    name: "gemini-3.1-pro-preview".into(),
                    provider: Some("gemini".into()),
                    api_url: base_url,
                    api_key: Some("AIzaSECRET_LEAK".into()),
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ))
            .unwrap_err();
        let _ = server.join().unwrap();
        assert_eq!(err, "认证失败，请检查 API Key 及模型访问权限。");
        assert!(!err.contains("AIzaSECRET_LEAK"));

        // 3) Gemini native HTTP 400 non-key error stays HTTP 400 category.
        let (api_url, server) = mock_server_at(
            "400 Bad Request",
            json!({
                "error": {
                    "code": 400,
                    "message": "Invalid argument AIzaSECRET_LEAK",
                    "status": "INVALID_ARGUMENT"
                }
            }),
            "/v1beta/models/gemini-2.5-flash:generateContent",
        );
        let base_url = api_url.trim_end_matches("/v1").to_string();
        let err = runtime
            .block_on(probe_model_connection(
                93,
                ResolvedModelConfig {
                    protocol: Some("gemini-native".into()),
                    network_mode: None,
                    name: "gemini-2.5-flash".into(),
                    provider: Some("gemini".into()),
                    api_url: base_url,
                    api_key: None,
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ))
            .unwrap_err();
        let _ = server.join().unwrap();
        assert_eq!(err, "模型服务返回 HTTP 400，请检查服务状态和接入配置。");
        assert!(!err.contains("AIzaSECRET_LEAK"));

        // 4) Gemini OpenAI-compatible /v1beta/openai hits /v1beta/openai/chat/completions and maps 400 API_KEY_INVALID.
        let (api_url, server) = mock_server_at(
            "400 Bad Request",
            json!([{
                "error": {
                    "code": 400,
                    "message": "API key not valid. AIzaSECRET_OPENAI",
                    "status": "INVALID_ARGUMENT",
                    "details": [{"reason": "API_KEY_INVALID"}]
                }
            }]),
            "/v1beta/openai/chat/completions",
        );
        let openai_compat_url = format!("{}/v1beta/openai", api_url.trim_end_matches("/v1"));
        let err = runtime
            .block_on(probe_model_connection(
                94,
                ResolvedModelConfig {
                    protocol: Some("auto".into()),
                    network_mode: None,
                    name: "gemini-2.5-flash".into(),
                    provider: Some("gemini".into()),
                    api_url: openai_compat_url,
                    api_key: Some("AIzaSECRET_OPENAI".into()),
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ))
            .unwrap_err();
        let _ = server.join().unwrap();
        assert_eq!(err, "认证失败，请检查 API Key 及模型访问权限。");
        assert!(!err.contains("AIzaSECRET_OPENAI"));

        // 5) gemini-3.8-flash native & OpenAI-compat probe uses 2048 budget, never injects "minimal" or thinkingConfig,
        // and receives full 32768 / 8192 pipeline budgets via services::support::gemini_output_budget.
        let mut flash_38 = ResolvedModelConfig {
            protocol: Some("gemini-native".into()),
            network_mode: None,
            name: "gemini-3.8-flash".into(),
            provider: Some("gemini".into()),
            api_url: "https://generativelanguage.googleapis.com".into(),
            api_key: None,
            max_tokens: None,
            thinking_mode: None,
        };
        assert_eq!(connection_probe_params(&flash_38), json!({"max_tokens": 2048}));
        assert_eq!(
            crate::services::support::gemini_output_budget(&flash_38, 4096, 32768),
            32768
        );
        assert_eq!(
            crate::services::support::gemini_output_budget(&flash_38, 2048, 8192),
            8192
        );
        flash_38.protocol = Some("auto".into());
        flash_38.api_url = "https://generativelanguage.googleapis.com/v1beta/openai".into();
        assert_eq!(connection_probe_params(&flash_38), json!({"max_tokens": 2048}));
        assert_eq!(
            crate::services::support::gemini_output_budget(&flash_38, 4096, 32768),
            32768
        );

        let (api_url, server) = mock_server_at(
            "200 OK",
            json!({
                "candidates": [{
                    "content": {
                        "parts": [
                            {"text": "gemini-3.8-flash internal reasoning", "thought": true},
                            {"text": "OK", "thoughtSignature": "CiQBSIG"}
                        ]
                    },
                    "finishReason": "STOP"
                }],
                "usageMetadata": {
                    "promptTokenCount": 14,
                    "candidatesTokenCount": 1,
                    "thoughtsTokenCount": 36
                }
            }),
            "/v1beta/models/gemini-3.8-flash:generateContent",
        );
        let base_url = api_url.trim_end_matches("/v1").to_string();
        let ok = runtime
            .block_on(probe_model_connection(
                95,
                ResolvedModelConfig {
                    protocol: Some("gemini-native".into()),
                    network_mode: None,
                    name: "gemini-3.8-flash".into(),
                    provider: Some("gemini".into()),
                    api_url: base_url,
                    api_key: Some("AIzaTEST_38_KEY".into()),
                    max_tokens: None,
                    thinking_mode: None,
                },
                Path::new("unused-test-key"),
            ))
            .unwrap();
        let req = server.join().unwrap();
        assert_eq!(req["generationConfig"]["maxOutputTokens"], 2048);
        assert!(req["generationConfig"].get("thinkingConfig").is_none());
        assert!(!req.to_string().contains("minimal"));
        assert_eq!(ok.model_id, 95);
    }

    #[test]
    #[ignore = "explicit paid live probe of test_model_connection on an isolated DB copy"]
    fn live_probe_gemini_3_8_flash_connection_test_20261202() -> Result<(), String> {
        if std::env::var("YIDIAN_GEMINI_LIVE_PROBE").as_deref()
            != Ok("RUN_GEMINI_38_PROBE_20261202")
        {
            return Err("需要设置 YIDIAN_GEMINI_LIVE_PROBE=RUN_GEMINI_38_PROBE_20261202".into());
        }
        let iso_dir = std::path::PathBuf::from(
            std::env::var("YIDIAN_GEMINI_LIVE_DIR")
                .map_err(|_| "缺少 YIDIAN_GEMINI_LIVE_DIR")?,
        );
        let allowed_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../.codex-tmp/gemini-38-live-20261202")
            .canonicalize()
            .map_err(|_| "隔离根目录不存在")?;
        let canonical_dir = iso_dir.canonicalize().map_err(|_| "隔离目录不存在")?;
        if !canonical_dir.starts_with(&allowed_root) {
            return Err("隔离目录必须位于 .codex-tmp/gemini-38-live-20261202 之下".into());
        }
        let db_path = canonical_dir.join("generic-simulator.db");
        let key_path = canonical_dir.join("encryption.key");
        let conn = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|error| format!("只读打开隔离库失败：{error}"))?;
        let model = load_probe_model(&conn, 13)?;
        assert_eq!(model.name, "gemini-3.8-flash");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let native_res = runtime.block_on(probe_model_connection(13, model.clone(), &key_path))?;

        // Also test Google AI Studio OpenAI-compatible endpoint with the same key & model.
        let mut compat_model = model;
        compat_model.api_url = "https://generativelanguage.googleapis.com/v1beta/openai".into();
        compat_model.protocol = Some("auto".into());
        let compat_res = runtime.block_on(probe_model_connection(13, compat_model, &key_path))?;

        let report = json!({
            "nativeConnectionTest": {
                "modelId": native_res.model_id,
                "modelName": native_res.model_name,
                "latencyMs": native_res.latency_ms,
                "message": native_res.message,
            },
            "openaiCompatConnectionTest": {
                "modelId": compat_res.model_id,
                "modelName": compat_res.model_name,
                "latencyMs": compat_res.latency_ms,
                "message": compat_res.message,
            }
        });
        let report_path = canonical_dir.join("connection-probe-report.json");
        std::fs::write(
            &report_path,
            serde_json::to_string_pretty(&report).unwrap(),
        )
        .map_err(|error| format!("写入连接测试报告失败：{error}"))?;
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        Ok(())
    }

    #[test]
    fn max_tokens_and_thinking_mode_round_trip_and_validate() {
        let mut conn = crate::db::open_ephemeral_database().unwrap();
        let mut bad_tokens = input("qwen4-bad-max");
        bad_tokens.max_tokens = Some(100);
        assert!(save_model_record(&mut conn, bad_tokens, Path::new("unused")).is_err());

        let mut bad_think = input("qwen4-bad-think");
        bad_think.thinking_mode = Some("TURBO".into());
        assert!(save_model_record(&mut conn, bad_think, Path::new("unused")).is_err());

        let mut valid = input("qwen4-local");
        valid.max_tokens = Some(16384);
        valid.thinking_mode = Some("low".into());
        let saved = save(&mut conn, valid);
        assert_eq!(saved.max_tokens, Some(16384));
        assert_eq!(saved.thinking_mode, "LOW");

        let loaded = crate::services::world_runtime::load_default_chat_model(&conn)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.max_tokens, Some(16384));
        assert_eq!(loaded.thinking_mode.as_deref(), Some("LOW"));

        // 清空 max_tokens 回自动，同时改 thinking_mode 为 OFF
        let mut updated = input("qwen4-local");
        updated.id = Some(saved.id);
        updated.max_tokens = None;
        updated.thinking_mode = Some("OFF".into());
        let saved2 = save(&mut conn, updated);
        assert_eq!(saved2.max_tokens, None);
        assert_eq!(saved2.thinking_mode, "OFF");
    }
}
