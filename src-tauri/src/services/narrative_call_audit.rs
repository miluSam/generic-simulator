//! Per-turn call receipts, flushed only after the narrative transaction ends.
//! Metadata is an explicit whitelist: never retain a model config, URL or header.
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, OpenFlags};

use super::world_runtime::PreparedWorldRuntimeSkill;
use crate::{app_state::AppPaths, llm::ResolvedModelConfig};

const MAX_AUDIT_TEXT_CHARS: usize = 64_000;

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
    Cas,
    Commit,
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
}

fn bounded(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(MAX_AUDIT_TEXT_CHARS).collect();
    if chars.next().is_some() {
        result.push_str("\n[审计内容已截断]");
    }
    result
}

impl NarrativeCallAudit {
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

    /// Keep only recognized status codes/categories, never the original error
    /// text (which an adapter could accidentally decorate with a URL or body).
    pub(crate) fn provider_failure(&mut self, id: usize, error: &str) {
        self.fail(id, CallFailure::Provider);
        let status = error
            .strip_prefix("模型调用失败：")
            .or_else(|| error.strip_prefix("Jev 判定服务返回 HTTP "))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|number| number.parse::<u16>().ok())
            .filter(|status| (100..600).contains(status));
        let detail = status
            .map(|status| format!("HTTP {status}"))
            .or_else(|| error.contains("超时").then(|| "请求超时".to_string()))
            .or_else(|| error.contains("无法连接").then(|| "连接失败".to_string()))
            .or_else(|| {
                (error.contains("响应")
                    && (error.contains("JSON")
                        || error.contains("无效")
                        || error.contains("不匹配")))
                .then(|| "响应格式或协议校验失败".to_string())
            });
        if let Some(call) = self.calls.get_mut(id) {
            call.failure_detail = detail;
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
    fn database() -> Connection {
        let c = crate::db::open_ephemeral_database().unwrap();
        c.execute_batch(
            "CREATE TABLE BusinessState(value TEXT); INSERT INTO BusinessState VALUES('unchanged');",
        )
        .unwrap();
        c
    }
    fn metadata() -> CallMetadata {
        let model = ResolvedModelConfig {
            name: "configured-model".into(),
            provider: Some("provider".into()),
            api_url: "https://private.invalid/?key=NEVER_LOG_URL".into(),
            api_key: Some("NEVER_LOG_KEY".into()),
            protocol: None,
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
        audit.provider_failure(failed, "模型调用失败：401 NEVER_LOG_PROVIDER_BODY");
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

    fn local_response(
        status: &str,
        content_type: &str,
        body: String,
    ) -> (String, thread::JoinHandle<()>) {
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
        });
        (format!("http://{address}/v1"), worker)
    }

    fn paths() -> AppPaths {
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
    fn prepared(url: String) -> PreparedWorldRuntimeSkill {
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
                name: "mock".into(),
                provider: Some("local-mock".into()),
                api_url: url,
                api_key: None,
                protocol: Some("openai-chat".into()),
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
        for streaming in [false, true] {
            let body = if streaming {
                format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({"choices":[{"delta":{"content":"不是JSON"},"finish_reason":null}]}),
                    json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
                )
            } else {
                json!({"choices":[{"message":{"content":"不是JSON"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":3}}).to_string()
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
            let result = runtime.block_on(async {
                if streaming {
                    execute_prepared_world_runtime_skill_streaming_audited(
                        &paths(),
                        prepared(url),
                        |_| {},
                        &mut audit,
                    )
                    .await
                } else {
                    execute_prepared_world_runtime_skill_audited(
                        &paths(),
                        prepared(url),
                        &mut audit,
                    )
                    .await
                }
            });
            worker.join().unwrap();
            assert!(result.unwrap_err().contains("无效 JSON"));
            let mut c = database();
            assert_eq!(audit.flush_to_connection(&mut c, 1, 2, false).unwrap(), 1);
            let row = c
                .query_row(
                    "SELECT response,inputTokens,outputTokens,errorType FROM LlmCallLog",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<i64>>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    },
                )
                .unwrap();
            assert_eq!(row.0, "不是JSON");
            assert_eq!(row.3, "MODEL_JSON_INVALID");
            assert_eq!(
                (row.1, row.2),
                if streaming {
                    (None, None)
                } else {
                    (Some(12), Some(3))
                }
            );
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
