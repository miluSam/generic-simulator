use std::{
    collections::{BTreeSet, HashMap},
    time::Instant,
};

use super::narrative_call_audit::{CallFailure, CallMetadata, NarrativeCallAudit};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    app_state::AppPaths,
    llm::{
        apply_anthropic_cache_control, call_openai_compatible_model, detect_prefix_cache_protocol,
        estimate_token_count, extract_json_payload, json_object_params, render_template,
        stream_openai_compatible_model, PrefixCacheProtocol, ResolvedModelConfig,
    },
};

const INVALID_RUNTIME_JSON: &str =
    "世界技能返回无效 JSON，本轮内容未保存；可在运行观测中查看原始响应";
const JSON_OBJECT_OUTPUT_CONTRACT: &str =
    "仅输出一个合法 JSON 对象；正确转义字符串，不输出 Markdown 代码块或额外文字。";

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
}

impl PreparedWorldRuntimeSkill {
    fn prepare_json_request_params(
        &mut self,
        model: &ResolvedModelConfig,
    ) -> Result<Option<Value>, String> {
        let request_params = json_object_params(model, self.params.clone())?;
        // Native JSON mode also needs an explicit prompt instruction. Only a
        // host-added default may add this contract; explicit formats and stored
        // params remain unchanged. Mutate the prepared prompt so request, call
        // audit and returned metadata all describe the exact same messages.
        if request_params != self.params
            && !self
                .rendered_system_prompt
                .to_ascii_lowercase()
                .contains("json")
            && !self
                .rendered_user_prompt
                .to_ascii_lowercase()
                .contains("json")
        {
            if !self.rendered_system_prompt.is_empty()
                && !self.rendered_system_prompt.ends_with('\n')
            {
                self.rendered_system_prompt.push('\n');
            }
            self.rendered_system_prompt
                .push_str(JSON_OBJECT_OUTPUT_CONTRACT);
        }
        Ok(request_params)
    }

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

/// 用于前缀缓存的静态变量集合。
/// 这些变量在同一世界的多轮对话中保持不变，
/// 从而确保 system prompt 渲染结果稳定，最大化 API 前缀缓存命中率。
pub const STATIC_TEMPLATE_VARIABLES: &[&str] = &[
    "worldbookName",
    "genre",
    "worldName",
    "worldSummary",
    "worldTone",
    "worldBackground",
    "playableActorName",
    "playableActorRole",
    "playableActorBiography",
    "actorTags",
    "regions",
    "factions",
    "styleGuide",
];

/// 将 variables 拆分为静态部分和动态部分。
/// 静态部分用于渲染 system prompt（利于前缀缓存），
/// 动态部分放入 user prompt。
pub fn split_static_dynamic_variables(
    variables: &HashMap<String, Value>,
) -> (HashMap<String, Value>, HashMap<String, Value>) {
    let mut static_vars = HashMap::new();
    let mut dynamic_vars = HashMap::new();

    for (key, value) in variables {
        if STATIC_TEMPLATE_VARIABLES.contains(&key.as_str()) {
            static_vars.insert(key.clone(), value.clone());
        } else {
            dynamic_vars.insert(key.clone(), value.clone());
        }
    }

    (static_vars, dynamic_vars)
}

/// 使用分离的静态/动态变量来渲染技能 prompt。
/// system prompt 只用静态变量渲染（保证前缀稳定），
/// user prompt 用所有变量渲染（包含完整上下文）。
pub fn render_skill_with_prefix_cache(
    system_template: &str,
    user_template: &str,
    variables: &HashMap<String, Value>,
) -> (String, String) {
    let (static_vars, _dynamic_vars) = split_static_dynamic_variables(variables);

    // system prompt: 只用静态变量渲染，未匹配的 {{...}} 保留为空
    let rendered_system = render_template(system_template, &static_vars);

    // user prompt: 用全部变量渲染
    let rendered_user = render_template(user_template, variables);

    (rendered_system, rendered_user)
}

pub fn prepare_world_runtime_skill(
    connection: &Connection,
    worldbook_version_id: i64,
    module_key: &str,
    variables: &HashMap<String, Value>,
) -> Result<Option<PreparedWorldRuntimeSkill>, String> {
    let module_key = module_key.trim().to_uppercase();
    let pinned_version = match pinned_runtime_module(connection, worldbook_version_id, &module_key)?
    {
        Some(None) => return Ok(None),
        Some(Some(version)) => Some(version),
        None => None,
    };
    let mut row = connection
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
        mc.isActive,
        mc.callMethod,
        mc.networkMode
      FROM WorldSkillModule wsm
      JOIN WorldSkillPack wsp ON wsp.id = wsm.packId
      JOIN WorldSkillModuleVersion wsmv
        ON wsmv.moduleId = wsm.id AND wsmv.isPublished = 1
      LEFT JOIN ModelConfig mc ON mc.id = wsmv.selectedModelId AND mc.modelType = 'CHAT'
      WHERE wsp.worldbookVersionId = ?1
        AND wsp.status = 'PUBLISHED'
        AND wsm.moduleKey = ?2
        AND (?3 IS NULL OR wsmv.id = ?3)
      ORDER BY wsm.updatedAt DESC, wsm.id DESC, wsmv.version DESC
      LIMIT 1
      "#,
            params![worldbook_version_id, module_key.as_str(), pinned_version],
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
                        protocol: row.get(14)?,
                        network_mode: row.get(15)?,
                    }),
                    _ => None,
                };

                // 前缀缓存优化：system prompt 只用静态变量渲染（保证前缀稳定），
                // user prompt 用全部变量渲染。
                // 这样同一世界多轮对话的 system prompt 保持一致，
                // LLM API 的前缀缓存可以命中。
                let (rendered_system, rendered_user) = render_skill_with_prefix_cache(
                    system_prompt.as_str(),
                    user_prompt.as_str(),
                    variables,
                );

                Ok(PreparedWorldRuntimeSkill {
                    world_skill_pack_id: row.get(0)?,
                    world_skill_module_key: row.get(1)?,
                    world_skill_module_version_id: row.get(2)?,
                    skill_key: generated_from_meta_skill_key
                        .clone()
                        .unwrap_or_else(|| format!("world.module.{}", module_key.to_lowercase())),
                    skill_version: generated_from_meta_skill_version
                        .unwrap_or(row.get::<_, i64>(3)?),
                    rendered_system_prompt: rendered_system,
                    rendered_user_prompt: rendered_user,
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

    if pinned_version.is_some() && row.is_none() {
        return Err("阶段固定的世界技能版本缺失或不属于当前运行版本".into());
    }
    if let Some(prepared) = row.as_mut() {
        if prepared.selected_model.is_none() {
            prepared.selected_model = load_default_chat_model(connection)?;
        }
    }

    Ok(row)
}

/// Legacy versions keep their existing publication lookup. Host-created stage
/// revisions select an exact copied version or an explicit builtin route.
fn pinned_runtime_module(
    connection: &Connection,
    version: i64,
    module_key: &str,
) -> Result<Option<Option<i64>>, String> {
    let owner = connection
        .query_row(
            "SELECT worldbookId,sourceType,rawDefinition FROM WorldbookVersion WHERE id=?1",
            [version],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("读取阶段运行版本失败：{error}"))?;
    let Some((world, source_type, raw)) = owner else {
        return Ok(None);
    };
    if source_type != "RUNTIME_DRAFT" {
        return Ok(None);
    }
    let definition: Value = serde_json::from_str(&raw).map_err(|_| "阶段运行版本原稿无效")?;
    let manifest = &definition["runtimeRevision"];
    if manifest["version"] != 1
        || manifest["worldbookId"] != world
        || manifest["worldbookVersionId"] != version
        || manifest["unlistedModulePolicy"] != "BUILTIN"
    {
        return Err("阶段运行版本映射无效".into());
    }
    let parent = manifest["sourceWorldbookVersionId"]
        .as_i64()
        .filter(|parent| *parent > 0 && *parent != version)
        .ok_or("阶段运行版本来源无效")?;
    let parent_owned = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM WorldbookVersion WHERE id=?1 AND worldbookId=?2)",
            params![parent, world],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| format!("读取阶段运行来源失败：{error}"))?;
    if !parent_owned {
        return Err("阶段运行版本来源不属于当前世界".into());
    }
    let bindings = manifest["modules"]
        .as_array()
        .ok_or("阶段运行模块映射无效")?;
    let mut seen = BTreeSet::new();
    let mut selected = None;
    for binding in bindings {
        let key = binding["moduleKey"]
            .as_str()
            .filter(|key| !key.is_empty() && key.trim().to_uppercase() == *key)
            .ok_or("阶段运行模块名称无效")?;
        if !seen.insert(key) {
            return Err("阶段运行模块映射重复".into());
        }
        let mapped = match binding["mode"].as_str() {
            Some("BUILTIN") => None,
            Some("WORLD_MODULE") => {
                let module_id = binding["moduleId"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .ok_or("阶段运行模块标识无效")?;
                let module_version_id = binding["moduleVersionId"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .ok_or("阶段运行模块版本无效")?;
                let owned = connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM WorldSkillModuleVersion v JOIN WorldSkillModule m ON m.id=v.moduleId JOIN WorldSkillPack p ON p.id=m.packId WHERE v.id=?1 AND m.id=?2 AND m.moduleKey=?3 AND p.worldbookVersionId=?4 AND v.isPublished=1 AND p.status='PUBLISHED')",
                    params![module_version_id,module_id,key,version], |row| row.get::<_,bool>(0),
                ).map_err(|error| format!("读取固定阶段技能失败：{error}"))?;
                if !owned {
                    return Err("阶段固定的世界技能版本缺失或归属不一致".into());
                }
                Some(module_version_id)
            }
            _ => return Err("阶段运行模块模式无效".into()),
        };
        if key == module_key {
            selected = Some(mapped);
        }
    }
    if !super::world_runtime_versions::MODULE_KEYS
        .iter()
        .all(|key| seen.contains(key))
    {
        return Err("阶段运行模块映射不完整".into());
    }
    Ok(Some(selected.flatten()))
}

pub fn load_default_chat_model(
    connection: &Connection,
) -> Result<Option<ResolvedModelConfig>, String> {
    connection
        .query_row(
            r#"
      SELECT name, provider, apiUrl, apiKey, callMethod, networkMode
      FROM ModelConfig
      WHERE isDefaultChat = 1
        AND isActive = 1
        AND modelType = 'CHAT'
        AND TRIM(COALESCE(apiUrl, '')) <> ''
      LIMIT 1
      "#,
            [],
            |row| {
                Ok(ResolvedModelConfig {
                    name: row.get(0)?,
                    provider: row.get(1)?,
                    api_url: row.get(2)?,
                    api_key: row.get(3)?,
                    protocol: row.get(4)?,
                    network_mode: row.get(5)?,
                })
            },
        )
        .optional()
        .map_err(|error| format!("读取默认对话模型失败：{error}"))
}

pub async fn execute_prepared_world_runtime_skill(
    paths: &AppPaths,
    prepared: PreparedWorldRuntimeSkill,
) -> Result<RuntimeExecutionResult, String> {
    execute_prepared_world_runtime_skill_audited(
        paths,
        prepared,
        &mut NarrativeCallAudit::default(),
    )
    .await
}

pub(crate) async fn execute_prepared_world_runtime_skill_audited(
    paths: &AppPaths,
    mut prepared: PreparedWorldRuntimeSkill,
    audit: &mut NarrativeCallAudit,
) -> Result<RuntimeExecutionResult, String> {
    let started_at = Instant::now();

    let Some(model) = prepared.selected_model.clone() else {
        return Err("世界运行技能未绑定可用模型".to_string());
    };

    let request_params = prepared.prepare_json_request_params(&model)?;
    let mut messages = prepared.build_messages();

    // 根据模型提供商应用前缀缓存协议
    let protocol = detect_prefix_cache_protocol(&model);
    if protocol == PrefixCacheProtocol::Anthropic {
        apply_anthropic_cache_control(&mut messages);
    }

    let attempt = audit.begin(CallMetadata::prepared(&prepared, &model));
    match call_openai_compatible_model(&model, messages, request_params, &paths.encryption_key_path)
        .await
    {
        Ok(result) => {
            audit.response(
                attempt,
                &result.content,
                result.prompt_tokens,
                result.completion_tokens,
                None,
            );
            match extract_json_payload(result.content.as_str()) {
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
                }),
                Err(_) => {
                    audit.fail(attempt, CallFailure::Json);
                    // Unaccepted prose belongs in the call audit, never in a
                    // player-facing error or a guessed replacement result.
                    Err(INVALID_RUNTIME_JSON.into())
                }
            }
        }
        Err(error) => {
            audit.provider_failure(attempt, &error);
            Err(format!("世界技能调用失败：{error}"))
        }
    }
}

pub async fn execute_prepared_world_runtime_skill_streaming<F>(
    paths: &AppPaths,
    prepared: PreparedWorldRuntimeSkill,
    on_chunk: F,
) -> Result<RuntimeExecutionResult, String>
where
    F: FnMut(String) + Send,
{
    execute_prepared_world_runtime_skill_streaming_audited(
        paths,
        prepared,
        on_chunk,
        &mut NarrativeCallAudit::default(),
    )
    .await
}

pub(crate) async fn execute_prepared_world_runtime_skill_streaming_audited<F>(
    paths: &AppPaths,
    mut prepared: PreparedWorldRuntimeSkill,
    mut on_chunk: F,
    audit: &mut NarrativeCallAudit,
) -> Result<RuntimeExecutionResult, String>
where
    F: FnMut(String) + Send,
{
    let started_at = Instant::now();

    let Some(model) = prepared.selected_model.clone() else {
        return Err("世界运行技能未绑定可用模型".to_string());
    };

    let request_params = prepared.prepare_json_request_params(&model)?;
    let mut messages = prepared.build_messages();

    let protocol = detect_prefix_cache_protocol(&model);
    if protocol == PrefixCacheProtocol::Anthropic {
        apply_anthropic_cache_control(&mut messages);
    }

    let attempt = audit.begin(CallMetadata::prepared(&prepared, &model));
    let mut partial_response = String::new();
    let mut remaining_chars = 64_000;
    match stream_openai_compatible_model(
        &model,
        messages,
        request_params,
        &paths.encryption_key_path,
        |chunk| {
            let retained: String = chunk.chars().take(remaining_chars).collect();
            remaining_chars -= retained.chars().count();
            partial_response.push_str(&retained);
            on_chunk(chunk);
        },
    )
    .await
    {
        Ok(full_text) => {
            // The existing streaming API returns text only. Failure receipts
            // must not present the successful-log estimates as provider usage.
            audit.response(attempt, &full_text, None, None, None);
            match extract_json_payload(full_text.as_str()) {
                Ok(data) => {
                    let input_tokens = estimate_token_count(
                        format!(
                            "{}\n\n{}",
                            prepared.rendered_system_prompt, prepared.rendered_user_prompt
                        )
                        .as_str(),
                    );
                    let output_tokens = estimate_token_count(full_text.as_str());

                    Ok(RuntimeExecutionResult {
                        data,
                        raw_content: full_text,
                        rendered_system_prompt: prepared.rendered_system_prompt,
                        rendered_user_prompt: prepared.rendered_user_prompt,
                        skill_key: prepared.skill_key,
                        skill_version: prepared.skill_version,
                        model_name: model.name,
                        provider_name: model.provider,
                        input_tokens: Some(input_tokens),
                        output_tokens: Some(output_tokens),
                        latency_ms: started_at.elapsed().as_millis() as i64,
                        error_type: None,
                        error_message: None,
                        world_skill_pack_id: Some(prepared.world_skill_pack_id),
                        world_skill_module_key: Some(prepared.world_skill_module_key),
                        world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
                        generated_from_meta_skill_key: prepared.generated_from_meta_skill_key,
                        generated_from_meta_skill_version: prepared
                            .generated_from_meta_skill_version,
                    })
                }
                Err(_) => {
                    audit.fail(attempt, CallFailure::Json);
                    Err(INVALID_RUNTIME_JSON.into())
                }
            }
        }
        Err(error) => {
            if !partial_response.is_empty() {
                audit.response(attempt, &partial_response, None, None, None);
            }
            audit.provider_failure(attempt, &error);
            Err(format!("世界技能流式调用失败：{error}"))
        }
    }
}
