//! Per-turn call receipts, flushed only after the narrative transaction ends.
//! Metadata is an explicit whitelist: never retain a model config, URL or header.
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OpenFlags};

use super::world_runtime::PreparedWorldRuntimeSkill;
use crate::{app_state::AppPaths, llm::ResolvedModelConfig};

const MAX_AUDIT_TEXT_CHARS: usize = 64_000;

#[cfg(test)]
#[path = "narrative_call_audit_provider_tests.rs"]
mod provider_tests;

#[derive(Clone)]
pub(crate) struct CallMetadata {
    pub model_name: String,
    pub provider_name: Option<String>,
    pub skill_key: String,
    pub skill_version: i64,
    pub prompt: String,
    pub world_skill_pack_id: Option<i64>,
    pub world_skill_module_key: Option<String>,
    pub world_skill_module_version_id: Option<i64>,
    pub generated_from_meta_skill_key: Option<String>,
    pub generated_from_meta_skill_version: Option<i64>,
}

impl CallMetadata {
    pub(crate) fn prepared(
        prepared: &PreparedWorldRuntimeSkill,
        model: &ResolvedModelConfig,
    ) -> Self {
        Self {
            model_name: model.name.clone(),
            provider_name: model.provider.clone(),
            skill_key: prepared.skill_key.clone(),
            skill_version: prepared.skill_version,
            prompt: format!(
                "{}\n\n{}",
                prepared.rendered_system_prompt, prepared.rendered_user_prompt
            ),
            world_skill_pack_id: Some(prepared.world_skill_pack_id),
            world_skill_module_key: Some(prepared.world_skill_module_key.clone()),
            world_skill_module_version_id: Some(prepared.world_skill_module_version_id),
            generated_from_meta_skill_key: prepared.generated_from_meta_skill_key.clone(),
            generated_from_meta_skill_version: prepared.generated_from_meta_skill_version,
        }
    }

    pub(crate) fn decision(
        model: &ResolvedModelConfig,
        skill_key: &str,
        module_key: &str,
        prompt: String,
    ) -> Self {
        Self {
            model_name: model.name.clone(),
            provider_name: model.provider.clone(),
            skill_key: skill_key.into(),
            skill_version: 1,
            prompt,
            world_skill_pack_id: None,
            world_skill_module_key: Some(module_key.into()),
            world_skill_module_version_id: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallFailure {
    Provider,
    Json,
    Output,
    Mechanical,
}

#[derive(Clone, Copy, Default)]
pub(crate) enum TurnAuditStage {
    #[default]
    Preparation,
    Output,
    Patch,
    ContinuationStructure(ContinuationStructureIssue),
    Cas,
    Commit,
}

#[derive(Clone, Copy)]
pub(crate) enum ContinuationStructureIssue {
    Invalid,
    RepeatsEarnedInformation,
}

impl ContinuationStructureIssue {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Invalid => "CHAPTER_STRUCTURE_INVALID",
            Self::RepeatsEarnedInformation => "CHAPTER_REPEATS_EARNED_INFORMATION",
        }
    }
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Invalid => "[CHAPTER_STRUCTURE_INVALID] 目标、完成条件或章节解答未通过本地玩法检查；尚未进入作者审核，剧情未提交。",
            Self::RepeatsEarnedInformation => "[CHAPTER_REPEATS_EARNED_INFORMATION] 预案将已经取得的人物完整信息再次设为目标；尚未进入作者审核，剧情未提交。",
        }
    }
}

struct CallReceipt {
    metadata: CallMetadata,
    started: Instant,
    response: Option<String>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    latency_ms: i64,
    failure: Option<CallFailure>,
    failure_detail: Option<String>,
}

#[derive(Default)]
pub(crate) struct NarrativeCallAudit {
    calls: Vec<CallReceipt>,
    pub worldbook_version_id: Option<i64>,
    stage: TurnAuditStage,
    /// 后台预备下一章：未通过检查的预案不是玩家要的，单独记类型，不进入「修订这份预案」
    pub preparation: bool,
}

/// 后台预备的下一章未通过玩法检查或作者核验时使用；修订面板只读玩家自己开启的被拒预案。
pub(crate) const PREPARATION_REJECTED: &str = "CONTINUATION_PREPARATION_REJECTED";

fn bounded(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(MAX_AUDIT_TEXT_CHARS).collect();
    if chars.next().is_some() {
        result.push_str("\n[审计内容已截断]");
    }
    result
}

/// Match complete errors emitted by our adapters, not provider text or loose
/// keywords. Keep the broad errorType for existing consumers; the stable code
/// in errorMessage distinguishes known host failures without retaining secrets.
pub(crate) fn safe_provider_failure_detail(error: &str) -> Option<String> {
    let http_status = error
        .strip_prefix("模型调用失败：")
        .and_then(|rest| rest.split_once(' '))
        .and_then(|(word, detail)| {
            let code = word
                .parse::<u16>()
                .ok()
                .filter(|code| (100..600).contains(code))?;
            let valid_detail = match code {
                // Google AI Studio returns HTTP 400 API_KEY_INVALID on bad API keys;
                // the adapter maps it to the same safe auth prompt without body echo.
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
            (word == code.to_string() && valid_detail).then_some(code)
        })
        .or_else(|| {
            let word = error.strip_prefix("Jev 判定服务返回 HTTP ")?;
            let code = word
                .parse::<u16>()
                .ok()
                .filter(|code| (100..600).contains(code))?;
            (word == code.to_string()).then_some(code)
        });
    if let Some(status) = http_status {
        return Some(format!("[HTTP_STATUS] HTTP {status}"));
    }
    // Durations are host-formatted integers, not a substring-based timeout guess.
    let timeout_seconds = error
        .strip_prefix("模型请求超时（")
        .and_then(|rest| rest.strip_suffix("秒），请稍后重试或检查模型响应速度"))
        .or_else(|| {
            error
                .strip_prefix("Jev 判定请求超时（最长等待 ")
                .and_then(|rest| rest.strip_suffix(" 秒），请稍后重试或检查网络。"))
        });
    if timeout_seconds.is_some_and(|seconds| {
        seconds
            .parse::<u64>()
            .ok()
            .is_some_and(|value| value > 0 && value.to_string() == seconds)
    }) {
        return Some("[REQUEST_TIMEOUT] 请求超时".into());
    }
    let (code, detail) = match error {
        "无法连接到模型服务，请检查 API 地址与网络" => {
            ("CONNECTION_FAILED", "连接失败")
        }
        "模型 HTTP 请求或响应读取失败，请检查协议与服务状态" => {
            ("HTTP_TRANSPORT_FAILED", "HTTP 请求或响应读取失败")
        }
        "模型流式响应未正常完成（finish_reason=length），本轮结果无效"
        | "模型正文未正常完成（finish_reason=length），本轮结果无效"
        | "Claude 输出达到长度限制，本轮结果无效，请提高输出上限"
        | "Gemini 输出达到长度上限，本轮结果无效"
        | "Gemini 思考耗尽输出上限，返回空正文"
        | "Ollama 输出达到长度上限，本轮结果无效" => {
            ("OUTPUT_LIMIT", "输出达到长度上限")
        }
        "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效" => {
            (
                "COMPLETION_INCOMPLETE",
                "正文未正常完成；现有错误未区分长度限制、工具调用或内容过滤",
            )
        }
        "模型流式响应未正常完成（finish_reason=content_filter），本轮结果无效"
        | "模型正文未正常完成（finish_reason=content_filter），本轮结果无效" => {
            ("CONTENT_FILTERED", "正文被内容过滤终止")
        }
        "模型流式响应未正常完成（finish_reason=tool_calls），本轮结果无效"
        | "模型正文未正常完成（finish_reason=tool_calls），本轮结果无效"
        | "Ollama 返回工具调用，文字轮次无法完成" => {
            ("TOOL_CALL_RETURNED", "服务返回工具调用，文字回答未完成")
        }
        "模型流式响应未正常完成（finish_reason=unknown），本轮结果无效"
        | "模型正文未正常完成（finish_reason=unknown），本轮结果无效"
        | "Claude 未正常完成文字回答，本轮结果无效"
        | "Gemini 输出未正常完成，本轮结果无效"
        | "Ollama 输出未正常完成，本轮结果无效" => (
            "COMPLETION_INCOMPLETE",
            "服务未正常完成文字回答，具体结束原因未确定",
        ),
        "Claude 拒绝了本次请求，本轮结果无效" | "Gemini 拒绝生成此请求，本轮结果无效" => {
            ("REQUEST_REFUSED", "服务拒绝生成本次请求")
        }
        "模型返回空正文，未收到有效的 message.content"
        | "模型返回空正文，未收到有效的 delta.content"
        | "Claude 返回空正文"
        | "Gemini 返回空正文"
        | "Gemini 仅返回思考内容，返回空正文"
        | "Ollama 返回空正文" => ("EMPTY_CONTENT", "模型返回空正文"),
        "模型流式响应意外结束，未收到结束标记，本轮结果无效"
        | "Claude 流式响应意外结束，本轮结果无效"
        | "Gemini 流意外结束，未收到正常结束标记"
        | "Ollama 流意外结束，未收到 done 标记" => {
            ("STREAM_INCOMPLETE", "流式响应意外结束，未收到结束标记")
        }
        "解析模型流式事件失败：服务返回无效 JSON"
        | "Claude 流式事件 JSON 无效"
        | "Gemini 流包含无效 JSON 事件"
        | "Ollama 流包含无效 JSON 事件" => ("STREAM_JSON_INVALID", "流式事件不是有效 JSON"),
        "模型流式响应包含无效 UTF-8 字节"
        | "Claude 流式响应包含无效 UTF-8 字节"
        | "Gemini 流包含无效 UTF-8"
        | "Ollama 流包含无效 UTF-8" => ("STREAM_UTF8_INVALID", "流式响应包含无效 UTF-8 字节"),
        "模型流式调用失败：服务端返回错误事件，本轮结果无效"
        | "Claude 流式服务返回错误，本轮结果无效"
        | "Gemini 流返回错误事件，本轮结果无效" => {
            ("STREAM_ERROR_EVENT", "服务端返回流式错误事件")
        }
        "Claude 服务返回错误，本轮结果无效"
        | "Gemini 服务端返回错误，本轮结果无效"
        | "Ollama 服务端返回错误，本轮结果无效" => {
            ("PROVIDER_ERROR_RESPONSE", "服务端返回错误响应")
        }
        "解析模型响应失败：服务未返回兼容的 JSON"
        | "解析模型响应失败：Claude 未返回兼容的 JSON"
        | "Gemini 返回无效 JSON"
        | "Ollama 返回无效 JSON"
        | "Jev 响应不是有效 JSON" => ("RESPONSE_JSON_INVALID", "服务响应不是有效 JSON"),
        "Gemini 响应缺少正常结束标记，本轮结果无效"
        | "Ollama 响应缺少 done 标记"
        | "Ollama 响应未正常完成，本轮结果无效" => {
            ("COMPLETION_MARKER_MISSING", "响应缺少有效的正常结束标记")
        }
        "Gemini 结束后仍返回正文，本轮结果无效" | "Ollama 结束后仍返回事件，本轮结果无效" => {
            ("EVENT_AFTER_COMPLETION", "正常结束后仍返回内容或事件")
        }
        "Gemini 返回非文字内容，本轮结果无效" | "Ollama 返回非文字正文" => {
            ("NON_TEXT_CONTENT", "文字调用返回非文字内容")
        }
        "Jev 响应超过本地大小限制" => ("RESPONSE_SIZE_LIMIT", "响应超过本地大小限制"),
        _ => return None,
    };
    Some(format!("[{code}] {detail}"))
}

impl NarrativeCallAudit {
    /// Offline/live test runners may inspect the same bounded, whitelisted
    /// receipt buffer without opening a business database or model config.
    #[cfg(test)]
    pub(crate) fn observed_calls(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.calls
                .iter()
                .map(|call| {
                    serde_json::json!({
                        "modelName":call.metadata.model_name,
                        "providerName":call.metadata.provider_name,
                        "skillKey":call.metadata.skill_key,
                        "worldSkillModuleKey":call.metadata.world_skill_module_key,
                        "prompt":call.metadata.prompt,
                        "response":call.response,
                        "inputTokens":call.input_tokens,
                        "outputTokens":call.output_tokens,
                        "latencyMs":call.latency_ms,
                        "failure":match call.failure {
                            Some(CallFailure::Provider)=>Some("PROVIDER_CALL_FAILED"),
                            Some(CallFailure::Json)=>Some("MODEL_JSON_INVALID"),
                            Some(CallFailure::Output)=>Some("MODEL_OUTPUT_INVALID"),
                            Some(CallFailure::Mechanical)=>Some("NARRATIVE_MECHANICAL_REJECTED"),
                            None=>None,
                        },
                        "failureDetail":call.failure_detail,
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn stage(&mut self, stage: TurnAuditStage) {
        self.stage = stage;
    }

    pub(crate) fn begin(&mut self, mut metadata: CallMetadata) -> usize {
        metadata.prompt = bounded(&metadata.prompt);
        let id = self.calls.len();
        self.calls.push(CallReceipt {
            metadata,
            started: Instant::now(),
            response: None,
            input_tokens: None,
            output_tokens: None,
            latency_ms: 0,
            failure: None,
            failure_detail: None,
        });
        id
    }

    pub(crate) fn response(
        &mut self,
        id: usize,
        response: &str,
        input_tokens: Option<i64>,
        output_tokens: Option<i64>,
        actual_model: Option<&str>,
    ) {
        if let Some(call) = self.calls.get_mut(id) {
            call.response = Some(bounded(response));
            call.input_tokens = input_tokens.filter(|value| *value >= 0);
            call.output_tokens = output_tokens.filter(|value| *value >= 0);
            call.latency_ms = call.started.elapsed().as_millis() as i64;
            if let Some(model) = actual_model.filter(|name| !name.trim().is_empty()) {
                call.metadata.model_name = model.to_string();
            }
        }
    }

    pub(crate) fn fail(&mut self, id: usize, failure: CallFailure) {
        if let Some(call) = self.calls.get_mut(id) {
            call.failure = Some(failure);
            call.latency_ms = call.started.elapsed().as_millis() as i64;
        }
    }

    /// The writer call succeeded, but its prose was rejected. Keep that paid
    /// response once even when the turn commits a separately identified local
    /// fallback; never label it as a provider/network failure.
    pub(crate) fn reject_latest_mechanical_output(&mut self, skill_key: &str) {
        if let Some(call) = self
            .calls
            .iter_mut()
            .rev()
            .find(|call| call.metadata.skill_key == skill_key && call.response.is_some())
        {
            call.failure = Some(CallFailure::Mechanical);
        }
    }

    /// 续章预案未通过本地玩法检查：原先只记一句总括，玩家点「修订这份预案」时作者也只拿到这句，
    /// 只能猜（真实茶馆世界 771）。把本地校验的具体原因（宿主自己的文字）附在续章调用上，修订时交给作者。
    pub(crate) fn reject_continuation_structure(&mut self, issue: ContinuationStructureIssue, detail: &str) {
        self.stage(TurnAuditStage::ContinuationStructure(issue));
        if let Some(call) = self.calls.iter_mut().rev()
            .find(|call| call.metadata.skill_key == "story.continuation" && call.response.is_some())
        {
            call.failure_detail = Some(detail.chars().take(400).collect());
        }
    }

    /// Keep only recognized status codes/categories, never the original error
    /// text (which an adapter could accidentally decorate with a URL or body).
    pub(crate) fn provider_failure(&mut self, id: usize, error: &str) {
        self.fail(id, CallFailure::Provider);
        if let Some(call) = self.calls.get_mut(id) {
            call.failure_detail = safe_provider_failure_detail(error);
        }
    }

    /// `turn_succeeded` means the business transaction committed. Its existing
    /// successful logs stay authoritative; only failed fallback calls are added.
    pub(crate) fn flush(
        &mut self,
        paths: &AppPaths,
        worldbook_id: i64,
        branch_id: i64,
        turn_succeeded: bool,
    ) -> Result<usize, String> {
        if !self
            .calls
            .iter()
            .any(|call| !turn_succeeded || call.failure.is_some())
        {
            self.calls.clear();
            return Ok(0);
        }
        let mut connection =
            Connection::open_with_flags(&paths.database_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|_| "打开失败调用审计数据库失败".to_string())?;
        connection
            .busy_timeout(Duration::from_secs(3))
            .map_err(|_| "设置失败调用审计等待失败".to_string())?;
        self.flush_to_connection(&mut connection, worldbook_id, branch_id, turn_succeeded)
    }

    fn flush_to_connection(
        &mut self,
        connection: &mut Connection,
        worldbook_id: i64,
        branch_id: i64,
        turn_succeeded: bool,
    ) -> Result<usize, String> {
        // The caller has already dropped/committed the business transaction.
        // This transaction writes only LlmCallLog, never a node or world state.
        let transaction = connection
            .transaction()
            .map_err(|_| "开启失败调用审计事务失败".to_string())?;
        let mut count = 0;
        // An earlier failed optional provider may already have recovered. Only
        // a final failed call explains a transport/JSON abort of this turn.
        let aborted_by = self.calls.last().and_then(|call| call.failure);
        for call in &self.calls {
            if turn_succeeded && call.failure.is_none() {
                continue;
            }
            let (error_type, message) = match call.failure {
                Some(CallFailure::Provider) => (
                    "PROVIDER_CALL_FAILED",
                    "提供方调用未成功；正文和用量仅记录实际可得值，未自动重试。",
                ),
                Some(CallFailure::Json) => (
                    "MODEL_JSON_INVALID",
                    "提供方已返回正文，但无法解析为本阶段要求的 JSON。",
                ),
                Some(CallFailure::Output) => (
                    "MODEL_OUTPUT_INVALID",
                    "提供方已返回结果，但未通过本阶段输出校验。",
                ),
                Some(CallFailure::Mechanical) => (
                    "NARRATIVE_MECHANICAL_REJECTED",
                    "提供方已返回正文，但机械事实验收未通过或未能完成；原文未作为剧情保存，未自动付费重写。",
                ),
                None => match self.stage {
                    TurnAuditStage::Patch => (
                        "NARRATIVE_PATCH_REJECTED",
                        "本次模型调用已返回；本轮状态提案未通过校验，剧情事务未提交。",
                    ),
                    TurnAuditStage::Cas => (
                        "NARRATIVE_CAS_REJECTED",
                        "本次模型调用已返回；生成期间上下文已变化，剧情事务未提交。",
                    ),
                    TurnAuditStage::Commit => (
                        "NARRATIVE_COMMIT_FAILED",
                        "本次模型调用已返回；剧情写入或提交失败，未保存本轮进度。",
                    ),
                    _ if aborted_by == Some(CallFailure::Json) => (
                        "NARRATIVE_JSON_REJECTED",
                        "本次模型调用已返回；本轮另一阶段返回无效 JSON，剧情未提交。",
                    ),
                    _ if aborted_by == Some(CallFailure::Provider) => (
                        "NARRATIVE_PROVIDER_ABORTED",
                        "本次模型调用已返回；本轮后续提供方调用失败，剧情未提交。",
                    ),
                    TurnAuditStage::Output => (
                        "NARRATIVE_OUTPUT_REJECTED",
                        "本次模型调用已返回；本轮输出未通过结构或剧情合同校验，剧情未提交。",
                    ),
                    TurnAuditStage::ContinuationStructure(_) if self.preparation => (
                        PREPARATION_REJECTED,
                        "后台预备的下一章未通过本地玩法检查；没有显示给玩家，玩家开启时会重新生成。",
                    ),
                    TurnAuditStage::ContinuationStructure(issue) => (
                        "CONTINUATION_STRUCTURE_REJECTED",
                        issue.message(),
                    ),
                    _ => (
                        "NARRATIVE_PREPARATION_FAILED",
                        "本次模型调用已返回；本轮后续准备失败，剧情未提交。",
                    ),
                },
            };
            let message = call
                .failure_detail
                .as_ref()
                .map(|detail| format!("{message}（{detail}）"))
                .unwrap_or_else(|| message.to_string());
            let metadata = &call.metadata;
            transaction.execute(r#"INSERT INTO LlmCallLog (
                worldbookId, worldbookVersionId, branchId, worldSkillPackId, worldSkillModuleKey, worldSkillModuleVersionId,
                skillKey, skillVersion, modelName, providerName, skill, response, inputTokens, outputTokens, latencyMs,
                errorType, errorMessage, generatedFromMetaSkillKey, generatedFromMetaSkillVersion, createdAt
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,CURRENT_TIMESTAMP)"#,
                params![worldbook_id,self.worldbook_version_id,branch_id,metadata.world_skill_pack_id,
                    metadata.world_skill_module_key,metadata.world_skill_module_version_id,metadata.skill_key,metadata.skill_version,
                    metadata.model_name,metadata.provider_name,metadata.prompt,call.response,call.input_tokens,call.output_tokens,
                    call.latency_ms,error_type,message,metadata.generated_from_meta_skill_key,metadata.generated_from_meta_skill_version])
                .map_err(|_| "写入失败调用审计失败".to_string())?;
            count += 1;
        }
        transaction
            .commit()
            .map_err(|_| "提交失败调用审计失败".to_string())?;
        self.calls.clear();
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::world_runtime::{
        execute_prepared_world_runtime_skill_audited,
        execute_prepared_world_runtime_skill_streaming_audited,
    };
    use serde_json::json;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    pub(super) fn database() -> Connection {
        let c = crate::db::open_ephemeral_database().unwrap();
        c.execute_batch(
            "CREATE TABLE BusinessState(value TEXT); INSERT INTO BusinessState VALUES('unchanged');",
        )
        .unwrap();
        c
    }
    pub(super) fn metadata() -> CallMetadata {
        let model = ResolvedModelConfig {
            network_mode: None,
            name: "configured-model".into(),
            provider: Some("provider".into()),
            api_url: "https://private.invalid/?key=NEVER_LOG_URL".into(),
            api_key: Some("NEVER_LOG_KEY".into()),
            protocol: None,
            max_tokens: None,
            thinking_mode: None,
        };
        CallMetadata::decision(&model, "npc.clue.jev", "NPC_CLUE", "safe prompt".into())
    }
    #[test]
    fn rejected_turn_audits_after_rollback_without_business_changes_or_invented_usage() {
        let mut c = database();
        let mut audit = NarrativeCallAudit::default();
        let call = audit.begin(metadata());
        audit.response(call, "paid response", None, None, Some("actual-model"));
        {
            let tx = c.transaction().unwrap();
            tx.execute("UPDATE BusinessState SET value='uncommitted'", [])
                .unwrap();
        }
        audit.stage(TurnAuditStage::Cas);
        assert_eq!(audit.flush_to_connection(&mut c, 7, 9, false).unwrap(), 1);
        assert_eq!(
            c.query_row("SELECT value FROM BusinessState", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "unchanged"
        );
        let row = c
            .query_row(
                "SELECT modelName,response,errorType,inputTokens,outputTokens,cost FROM LlmCallLog",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, Option<f64>>(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "actual-model".into(),
                "paid response".into(),
                "NARRATIVE_CAS_REJECTED".into(),
                None,
                None,
                None
            )
        );
        assert_eq!(audit.flush_to_connection(&mut c, 7, 9, false).unwrap(), 0);
    }
    #[test]
    fn successful_turn_only_adds_failed_fallback_call_without_config_or_success_duplicates() {
        let mut c = database();
        let mut audit = NarrativeCallAudit::default();
        let failed = audit.begin(metadata());
        audit.provider_failure(
            failed,
            "模型调用失败：401 认证失败或无模型访问权限，请检查 API Key",
        );
        let succeeded = audit.begin(metadata());
        audit.response(
            succeeded,
            "saved by business transaction",
            Some(12),
            Some(3),
            None,
        );
        assert_eq!(audit.flush_to_connection(&mut c, 1, 2, true).unwrap(), 1);
        let row=c.query_row("SELECT skill,COALESCE(response,''),errorType,errorMessage,inputTokens FROM LlmCallLog",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<i64>>(4)?))).unwrap();
        assert_eq!(row.0, "safe prompt");
        assert_eq!(row.1, "");
        assert_eq!(row.2, "PROVIDER_CALL_FAILED");
        assert!(row.3.contains("HTTP 401"));
        assert_eq!(row.4, None);
        assert!(!format!("{row:?}").contains("NEVER_LOG"));
    }
    #[test]
    fn json_failure_preserves_actual_response_tokens_and_unicode_budget() {
        let mut c = database();
        let mut audit = NarrativeCallAudit::default();
        let id = audit.begin(metadata());
        audit.response(
            id,
            &"中".repeat(MAX_AUDIT_TEXT_CHARS + 1),
            Some(21),
            Some(8),
            None,
        );
        audit.fail(id, CallFailure::Json);
        audit.flush_to_connection(&mut c, 1, 2, false).unwrap();
        let row = c
            .query_row(
                "SELECT response,inputTokens,outputTokens,errorType FROM LlmCallLog",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .unwrap();
        assert!(row.0.starts_with(&"中".repeat(MAX_AUDIT_TEXT_CHARS)));
        assert!(row.0.ends_with("[审计内容已截断]"));
        assert_eq!((row.1, row.2, row.3), (21, 8, "MODEL_JSON_INVALID".into()));
    }

    pub(super) fn local_response(
        status: &str,
        content_type: &str,
        body: String,
    ) -> (String, thread::JoinHandle<serde_json::Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        let content_type = content_type.to_string();
        let worker = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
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
                    Err(error) => panic!("local audit mock accept failed: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let mut received = Vec::new();
            loop {
                let mut chunk = [0u8; 2048];
                match socket.read(&mut chunk) {
                    Ok(0) => panic!("local audit mock request ended early"),
                    Ok(count) => received.extend_from_slice(&chunk[..count]),
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        continue
                    }
                    Err(error) => panic!("local audit mock read failed: {error}"),
                }
                if let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&received[..end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.split_once(':')
                                .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                                .map(|(_, value)| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if received.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            let end = received
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
                .unwrap();
            json!({
                "requestLine": String::from_utf8_lossy(&received[..end]).lines().next().unwrap(),
                "body": serde_json::from_slice::<serde_json::Value>(&received[end + 4..]).unwrap(),
            })
        });
        (format!("http://{address}/v1"), worker)
    }

    pub(super) fn paths() -> AppPaths {
        AppPaths {
            app_data_dir: "unused".into(),
            database_path: "unused".into(),
            vector_dir: "unused".into(),
            vector_model_dir: "unused".into(),
            log_dir: "unused".into(),
            settings_path: "unused".into(),
            clean_uninstall_script_path: "unused".into(),
            encryption_key_path: "unused".into(),
            legacy_database_path: None,
        }
    }
    pub(super) fn prepared(url: String) -> PreparedWorldRuntimeSkill {
        PreparedWorldRuntimeSkill {
            world_skill_pack_id: 1,
            world_skill_module_key: "NPC_STIMULUS".into(),
            world_skill_module_version_id: 2,
            skill_key: "npc.stimulus".into(),
            skill_version: 1,
            rendered_system_prompt: "safe system".into(),
            rendered_user_prompt: "safe user".into(),
            params: None,
            selected_model: Some(ResolvedModelConfig {
                network_mode: None,
                name: "mock".into(),
                provider: Some("local-mock".into()),
                api_url: url,
                api_key: None,
                protocol: Some("openai-chat".into()),
                max_tokens: None,
                thinking_mode: None,
            }),
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        }
    }
    #[test]
    fn real_runtime_json_failure_is_audited_for_both_transports() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (module_key, skill_key, version) in [
            ("NPC_STIMULUS", "npc.stimulus", 2),
            ("NARRATIVE_WRITER", "meta.module.narrative_writer", 2),
            ("NARRATIVE_WRITER", "narrative.builtin_default", 0),
        ] {
            for invalid_text in [
                "不是JSON：这段原始输出只能留在审计中",
                r#"{"prose":"他说"未转义的引号"。","summary":"不能将坏JSON当作正文"}"#,
            ] {
                for streaming in [false, true] {
                    let body = if streaming {
                        format!(
                            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                            json!({"choices":[{"delta":{"content":invalid_text},"finish_reason":null}]}),
                            json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":3}})
                        )
                    } else {
                        json!({"choices":[{"message":{"content":invalid_text},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":3}}).to_string()
                    };
                    let (url, worker) = local_response(
                        "200 OK",
                        if streaming {
                            "text/event-stream"
                        } else {
                            "application/json"
                        },
                        body,
                    );
                    let mut audit = NarrativeCallAudit::default();
                    let mut skill = prepared(url);
                    skill.world_skill_module_key = module_key.into();
                    skill.skill_key = skill_key.into();
                    skill.world_skill_module_version_id = version;
                    let result = runtime.block_on(async {
                        if streaming {
                            execute_prepared_world_runtime_skill_streaming_audited(
                                &paths(),
                                skill,
                                |_| {},
                                &mut audit,
                            )
                            .await
                        } else {
                            execute_prepared_world_runtime_skill_audited(
                                &paths(),
                                skill,
                                &mut audit,
                            )
                            .await
                        }
                    });
                    let request = worker.join().unwrap();
                    assert_eq!(request["body"]["stream"], streaming);
                    assert_eq!(request["body"]["messages"][0]["content"], "safe system");
                    assert!(
                        request["body"].get("response_format").is_none(),
                        "unknown compatible endpoint is not forced into JSON mode"
                    );
                    let error = result.unwrap_err();
                    assert_eq!(
                        error,
                        "世界技能返回无效 JSON，本轮内容未保存；可在运行观测中查看原始响应"
                    );
                    assert!(!error.contains(invalid_text));
                    let mut c = database();
                    assert_eq!(audit.flush_to_connection(&mut c, 1, 2, false).unwrap(), 1);
                    let row = c
                .query_row(
                    "SELECT response,inputTokens,outputTokens,errorType,worldSkillModuleKey,skillKey,worldSkillModuleVersionId FROM LlmCallLog",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<i64>>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, i64>(6)?,
                        ))
                    },
                )
                .unwrap();
                    assert_eq!(row.0, invalid_text);
                    assert_eq!(row.3, "MODEL_JSON_INVALID");
                    assert_eq!(
                        (row.4.as_str(), row.5.as_str(), row.6),
                        (module_key, skill_key, version)
                    );
                    assert_eq!(
                        (row.1, row.2),
                        if streaming {
                            (None, None)
                        } else {
                            (Some(12), Some(3))
                        }
                    );
                    assert_eq!(audit.flush_to_connection(&mut c, 1, 2, false).unwrap(), 0);
                    assert_eq!(
                        c.query_row("SELECT value FROM BusinessState", [], |row| row
                            .get::<_, String>(0))
                            .unwrap(),
                        "unchanged"
                    );
                }
            }
        }
    }

    #[test]
    fn real_runtime_ollama_json_default_is_sent_by_both_transports() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        const CONTRACT: &str =
            "仅输出一个合法 JSON 对象；正确转义字符串，不输出 Markdown 代码块或额外文字。";
        for streaming in [false, true] {
            for (params, existing_json, automatic_format) in [
                (json!({"max_tokens":512}), false, true),
                (json!({"max_tokens":512}), true, true),
                (
                    json!({"response_format":{"type":"text"},"max_tokens":512}),
                    false,
                    false,
                ),
                (
                    json!({"response_format":null,"max_tokens":512}),
                    false,
                    false,
                ),
            ] {
                let payload = json!({"prose":"在原地核对已有工具。","summary":"核对工具","stateProposal":{"entities":[],"relations":[]}});
                let wire = json!({"message":{"content":payload.to_string()},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":3});
                let (url, worker) = local_response(
                    "200 OK",
                    if streaming {
                        "application/x-ndjson"
                    } else {
                        "application/json"
                    },
                    format!("{wire}\n"),
                );
                let mut skill = prepared(url.trim_end_matches("/v1").to_string());
                skill.world_skill_module_key = "NARRATIVE_WRITER".into();
                skill.skill_key = "narrative.builtin_default".into();
                skill.selected_model.as_mut().unwrap().protocol = Some("ollama-native".into());
                skill.params = Some(params.clone());
                if existing_json {
                    skill.rendered_user_prompt = "输出 json 对象，保留原本要求".into();
                }
                let original = skill.clone();
                let mut audit = NarrativeCallAudit::default();
                let result = runtime
                    .block_on(async {
                        if streaming {
                            execute_prepared_world_runtime_skill_streaming_audited(
                                &paths(),
                                skill.clone(),
                                |_| {},
                                &mut audit,
                            )
                            .await
                        } else {
                            execute_prepared_world_runtime_skill_audited(
                                &paths(),
                                skill.clone(),
                                &mut audit,
                            )
                            .await
                        }
                    })
                    .unwrap();
                let request = worker.join().unwrap();
                assert_eq!(request["requestLine"], "POST /api/chat HTTP/1.1");
                assert_eq!(request["body"]["stream"], streaming);
                assert_eq!(request["body"]["options"]["num_predict"], 512);
                if !automatic_format {
                    assert!(request["body"].get("format").is_none());
                } else {
                    assert_eq!(request["body"]["format"], "json");
                }
                let expected_system = if automatic_format && !existing_json {
                    format!("{}\n{CONTRACT}", original.rendered_system_prompt)
                } else {
                    original.rendered_system_prompt.clone()
                };
                assert_eq!(request["body"]["messages"][0]["content"], expected_system);
                assert_eq!(
                    request["body"]["messages"][1]["content"],
                    original.rendered_user_prompt
                );
                assert_eq!(result.rendered_system_prompt, expected_system);
                assert_eq!(result.rendered_user_prompt, original.rendered_user_prompt);
                assert_eq!(audit.calls.len(), 1);
                assert_eq!(
                    audit.calls[0].metadata.prompt,
                    format!("{}\n\n{}", expected_system, original.rendered_user_prompt)
                );
                // Applying a request-only default never rewrites the prepared
                // template/parameter copy supplied by the caller.
                assert_eq!(skill.params, Some(params));
                assert_eq!(
                    skill.rendered_system_prompt,
                    original.rendered_system_prompt
                );
                assert_eq!(skill.rendered_user_prompt, original.rendered_user_prompt);
                assert_eq!(result.data, payload);
                assert_eq!(result.raw_content, payload.to_string());
                if !streaming {
                    assert_eq!(
                        (result.input_tokens, result.output_tokens),
                        (Some(12), Some(3))
                    );
                }
                let mut c = database();
                assert_eq!(
                    audit.flush_to_connection(&mut c, 1, 2, true).unwrap(),
                    0,
                    "successful call is not duplicated as a failed-turn audit"
                );
            }
        }
    }
    #[test]
    fn real_runtime_provider_failure_audits_metadata_without_sensitive_body_or_retry() {
        let (url, worker) = local_response(
            "401 Unauthorized",
            "application/json",
            "{\"error\":\"NEVER_LOG_PROVIDER_BODY\"}".into(),
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut audit = NarrativeCallAudit::default();
        assert!(runtime
            .block_on(execute_prepared_world_runtime_skill_audited(
                &paths(),
                prepared(url),
                &mut audit
            ))
            .is_err());
        worker.join().unwrap();
        let mut c = database();
        assert_eq!(audit.flush_to_connection(&mut c, 1, 2, false).unwrap(), 1);
        let row=c.query_row("SELECT skill,COALESCE(response,''),errorType,errorMessage,inputTokens,outputTokens FROM LlmCallLog",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<i64>>(5)?))).unwrap();
        assert_eq!(row.2, "PROVIDER_CALL_FAILED");
        assert_eq!((row.4, row.5), (None, None));
        assert!(row.3.contains("HTTP 401"));
        assert!(!format!("{row:?}").contains("NEVER_LOG"));
    }

    #[test]
    fn successful_fallback_does_not_mislabel_a_later_patch_or_output_rejection() {
        for (stage, expected) in [
            (TurnAuditStage::Patch, "NARRATIVE_PATCH_REJECTED"),
            (TurnAuditStage::Output, "NARRATIVE_OUTPUT_REJECTED"),
            (
                TurnAuditStage::ContinuationStructure(ContinuationStructureIssue::Invalid),
                "CONTINUATION_STRUCTURE_REJECTED",
            ),
            (
                TurnAuditStage::ContinuationStructure(
                    ContinuationStructureIssue::RepeatsEarnedInformation,
                ),
                "CONTINUATION_STRUCTURE_REJECTED",
            ),
            (TurnAuditStage::Commit, "NARRATIVE_COMMIT_FAILED"),
        ] {
            let mut audit = NarrativeCallAudit::default();
            let first = audit.begin(metadata());
            audit.fail(first, CallFailure::Provider);
            let second = audit.begin(metadata());
            audit.response(second, "successful fallback", Some(1), Some(2), None);
            audit.stage(stage);
            let mut c = database();
            audit.flush_to_connection(&mut c, 1, 2, false).unwrap();
            assert_eq!(
                c.query_row(
                    "SELECT errorType FROM LlmCallLog ORDER BY id DESC LIMIT 1",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn local_mechanical_fallback_keeps_rejected_writer_once_without_duplicate_review() {
        let mut audit = NarrativeCallAudit::default();
        let mut writer = metadata();
        writer.skill_key = "world.writer".into();
        let first = audit.begin(writer);
        audit.response(
            first,
            "paid unsupported rule",
            Some(40),
            Some(20),
            Some("actual-writer"),
        );
        let mut review = metadata();
        review.skill_key = "narrative.mechanical_review".into();
        let second = audit.begin(review);
        audit.response(
            second,
            "valid rejection",
            Some(15),
            Some(1),
            Some("actual-jev"),
        );
        audit.reject_latest_mechanical_output("world.writer");
        let mut c = database();
        assert_eq!(audit.flush_to_connection(&mut c, 1, 2, true).unwrap(), 1);
        let row = c
            .query_row(
                "SELECT modelName,response,errorType,inputTokens,outputTokens FROM LlmCallLog",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "actual-writer".into(),
                "paid unsupported rule".into(),
                "NARRATIVE_MECHANICAL_REJECTED".into(),
                40,
                20
            )
        );
        assert_eq!(audit.flush_to_connection(&mut c, 1, 2, true).unwrap(), 0);
        assert_eq!(
            c.query_row("SELECT value FROM BusinessState", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "unchanged"
        );
    }
}
