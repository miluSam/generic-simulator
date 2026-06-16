use std::{collections::HashMap, time::Instant};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    app_state::AppPaths,
    llm::{
        call_openai_compatible_model_cached, extract_json_payload, render_template,
        ResolvedModelConfig,
    },
};

#[derive(Clone, Debug)]
pub struct PreparedWorldRuntimeSkill {
    pub world_skill_pack_id: i64,
    pub world_skill_module_key: String,
    pub world_skill_module_version_id: i64,
    pub skill_key: String,
    pub skill_version: i64,
    pub rendered_system_prompt: String,
    pub rendered_user_prompt: String,
    pub params: Option<Value>,
    pub selected_model: Option<ResolvedModelConfig>,
    pub generated_from_meta_skill_key: Option<String>,
    pub generated_from_meta_skill_version: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct RuntimeExecutionResult {
    pub data: Value,
    pub raw_content: String,
    pub rendered_system_prompt: String,
    pub rendered_user_prompt: String,
    pub skill_key: String,
    pub skill_version: i64,
    pub model_name: String,
    pub provider_name: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub latency_ms: i64,
    pub error_type: Option<String>,
    pub error_message: Option<String>,
    pub world_skill_pack_id: Option<i64>,
    pub world_skill_module_key: Option<String>,
    pub world_skill_module_version_id: Option<i64>,
    pub generated_from_meta_skill_key: Option<String>,
    pub generated_from_meta_skill_version: Option<i64>,
    pub used_fallback: bool,
}

impl PreparedWorldRuntimeSkill {
    pub fn build_messages(&self) -> Vec<Value> {
        let mut messages = Vec::new();
        if !self.rendered_system_prompt.trim().is_empty() {
            messages.push(json!({
              "role": "system",
              "content": self.rendered_system_prompt,
            }));
        }
        messages.push(json!({
          "role": "user",
          "content": self.rendered_user_prompt,
        }));
        messages
    }
}

pub fn prepare_world_runtime_skill(
    connection: &Connection,
    worldbook_version_id: i64,
    module_key: &str,
    variables: &HashMap<String, Value>,
) -> Result<Option<PreparedWorldRuntimeSkill>, String> {
    let module_key = module_key.trim().to_uppercase();
    let row = connection
        .query_row(
            r#"
      SELECT
        wsm.packId,
        wsm.moduleKey,
        wsmv.id,
        wsmv.version,
        wsmv.systemPrompt,
        wsmv.userPrompt,
        wsmv.params,
        wsmv.generatedFromMetaSkillKey,
        wsmv.generatedFromMetaSkillVersion,
        mc.name,
        mc.provider,
        mc.apiUrl,
        mc.apiKey,
        mc.isActive
      FROM WorldSkillModule wsm
      JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
      JOIN WorldSkillModuleVersion wsmv
        ON wsmv.moduleId = wsm.id AND wsmv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = wsmv.selectedModelId
      WHERE wsp.worldbookVersionId = ?1
        AND wsp.status = 'PUBLISHED'
        AND wsm.moduleKey = ?2
      ORDER BY wsm.updatedAt DESC, wsm.id DESC, wsmv.version DESC
      LIMIT 1
      "#,
            params![worldbook_version_id, module_key.as_str()],
            |row| {
                let system_prompt = row.get::<_, Option<String>>(4)?.unwrap_or_default();
                let user_prompt = row.get::<_, String>(5)?;
                let params_text: Option<String> = row.get(6)?;
                let generated_from_meta_skill_key: Option<String> = row.get(7)?;
                let generated_from_meta_skill_version: Option<i64> = row.get(8)?;
                let model_name: Option<String> = row.get(9)?;
                let model_provider: Option<String> = row.get(10)?;
                let model_api_url: Option<String> = row.get(11)?;
                let model_api_key: Option<String> = row.get(12)?;
                let model_is_active = row.get::<_, Option<i64>>(13)?.unwrap_or(0) != 0;

                let selected_model = match (
                    model_name,
                    model_api_url.filter(|url| !url.trim().is_empty()),
                    model_is_active,
                ) {
                    (Some(name), Some(api_url), true) => Some(ResolvedModelConfig {
                        name,
                        provider: model_provider,
                        api_url,
                        api_key: model_api_key,
                    }),
                    _ => None,
                };

                Ok(PreparedWorldRuntimeSkill {
                    world_skill_pack_id: row.get(0)?,
                    world_skill_module_key: row.get(1)?,
                    world_skill_module_version_id: row.get(2)?,
                    skill_key: generated_from_meta_skill_key
                        .clone()
                        .unwrap_or_else(|| format!("world.module.{}", module_key.to_lowercase())),
                    skill_version: generated_from_meta_skill_version
                        .unwrap_or(row.get::<_, i64>(3)?),
                    rendered_system_prompt: render_template(system_prompt.as_str(), variables),
                    rendered_user_prompt: render_template(user_prompt.as_str(), variables),
                    params: params_text
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<Value>(text).ok()),
                    selected_model,
                    generated_from_meta_skill_key,
                    generated_from_meta_skill_version,
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取世界运行技能失败：{error}"))?;

    Ok(row)
}

pub async fn execute_prepared_world_runtime_skill(
    paths: &AppPaths,
    prepared: Option<PreparedWorldRuntimeSkill>,
    fallback_data: Value,
    fallback_skill_key: &str,
) -> Result<RuntimeExecutionResult, String> {
    let started_at = Instant::now();
    let fallback_raw =
        serde_json::to_string_pretty(&fallback_data).unwrap_or_else(|_| "{}".to_string());

    let Some(prepared) = prepared else {
        return Ok(RuntimeExecutionResult {
            data: fallback_data,
            raw_content: fallback_raw,
            rendered_system_prompt: String::new(),
            rendered_user_prompt: String::new(),
            skill_key: fallback_skill_key.to_string(),
            skill_version: 1,
            model_name: "deterministic-fallback".to_string(),
            provider_name: Some("generic-simulator-desktop".to_string()),
            input_tokens: None,
            output_tokens: None,
            latency_ms: started_at.elapsed().as_millis() as i64,
            error_type: None,
            error_message: None,
            world_skill_pack_id: None,
            world_skill_module_key: None,
            world_skill_module_version_id: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
            used_fallback: true,
        });
    };

    let Some(model) = prepared.selected_model.clone() else {
        return Ok(RuntimeExecutionResult {
            data: fallback_data,
            raw_content: fallback_raw,
            rendered_system_prompt: prepared.rendered_system_prompt,
            rendered_user_prompt: prepared.rendered_user_prompt,
            skill_key: prepared.skill_key,
            skill_version: prepared.skill_version,
            model_name: "deterministic-fallback".to_string(),
            provider_name: Some("generic-simulator-desktop".to_string()),
            input_tokens: None,
            output_tokens: None,
            latency_ms: started_at.elapsed().as_millis() as i64,
            error_type: Some("MODEL_UNAVAILABLE".to_string()),
            error_message: Some("世界运行技能未绑定可用模型，已回退到本地 fallback".to_string()),
            world_skill_pack_id: Some(prepared.world_skill_pack_id),
            world_skill_module_key: Some(prepared.world_skill_module_key),
            world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
            generated_from_meta_skill_key: prepared.generated_from_meta_skill_key,
            generated_from_meta_skill_version: prepared.generated_from_meta_skill_version,
            used_fallback: true,
        });
    };

    let messages = prepared.build_messages();
    match call_openai_compatible_model_cached(
        &model,
        messages,
        prepared.params.clone(),
        &paths.encryption_key_path,
        &paths.database_path,
        Some(prepared.skill_key.as_str()),
    )
    .await
    {
        Ok(result) => match extract_json_payload(result.content.as_str()) {
            Ok(data) => Ok(RuntimeExecutionResult {
                data,
                raw_content: result.content,
                rendered_system_prompt: prepared.rendered_system_prompt,
                rendered_user_prompt: prepared.rendered_user_prompt,
                skill_key: prepared.skill_key,
                skill_version: prepared.skill_version,
                model_name: model.name,
                provider_name: model.provider,
                input_tokens: result.prompt_tokens,
                output_tokens: result.completion_tokens,
                latency_ms: started_at.elapsed().as_millis() as i64,
                error_type: None,
                error_message: None,
                world_skill_pack_id: Some(prepared.world_skill_pack_id),
                world_skill_module_key: Some(prepared.world_skill_module_key),
                world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
                generated_from_meta_skill_key: prepared.generated_from_meta_skill_key,
                generated_from_meta_skill_version: prepared.generated_from_meta_skill_version,
                used_fallback: false,
            }),
            Err(error) => Ok(RuntimeExecutionResult {
                data: fallback_data,
                raw_content: result.content,
                rendered_system_prompt: prepared.rendered_system_prompt,
                rendered_user_prompt: prepared.rendered_user_prompt,
                skill_key: prepared.skill_key,
                skill_version: prepared.skill_version,
                model_name: model.name,
                provider_name: model.provider,
                input_tokens: result.prompt_tokens,
                output_tokens: result.completion_tokens,
                latency_ms: started_at.elapsed().as_millis() as i64,
                error_type: Some("INVALID_JSON".to_string()),
                error_message: Some(error),
                world_skill_pack_id: Some(prepared.world_skill_pack_id),
                world_skill_module_key: Some(prepared.world_skill_module_key),
                world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
                generated_from_meta_skill_key: prepared.generated_from_meta_skill_key,
                generated_from_meta_skill_version: prepared.generated_from_meta_skill_version,
                used_fallback: true,
            }),
        },
        Err(error) => Ok(RuntimeExecutionResult {
            data: fallback_data,
            raw_content: fallback_raw,
            rendered_system_prompt: prepared.rendered_system_prompt,
            rendered_user_prompt: prepared.rendered_user_prompt,
            skill_key: prepared.skill_key,
            skill_version: prepared.skill_version,
            model_name: model.name,
            provider_name: model.provider,
            input_tokens: None,
            output_tokens: None,
            latency_ms: started_at.elapsed().as_millis() as i64,
            error_type: Some("MODEL_CALL_FAILED".to_string()),
            error_message: Some(error),
            world_skill_pack_id: Some(prepared.world_skill_pack_id),
            world_skill_module_key: Some(prepared.world_skill_module_key),
            world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
            generated_from_meta_skill_key: prepared.generated_from_meta_skill_key,
            generated_from_meta_skill_version: prepared.generated_from_meta_skill_version,
            used_fallback: true,
        }),
    }
}
