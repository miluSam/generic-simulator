//! One semantic acceptance call for ordinary remote prose. No paid rewriting,
//! no evaluator-authored state and no cascade from a failing Jev to another model.
use std::time::Instant;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::generation_context::{has_local_turn_event_gate, player_owned_item_to_prompt_value};
use crate::{
    app_state::AppPaths,
    llm::{
        call_openai_compatible_model, extract_json_payload, jev::evaluate_jev, ResolvedModelConfig,
    },
    services::{
        action_effects::ActionEffectPlan,
        narrative_call_audit::{CallFailure, CallMetadata, NarrativeCallAudit},
        narrative_mechanics::{
            accepted_chat_verdict, accepted_probability, review_question, review_state,
            safe_local_fallback, REVIEW_INSTRUCTIONS,
        },
        state_machine::{RuntimeActionResolverContext, RuntimeResolvedAction},
        world_knowledge::select_world_knowledge,
        world_properties::project_current_attributes,
        world_runtime::RuntimeExecutionResult,
    },
};

pub(super) struct MechanicalReviewPlan {
    authority: Value,
    model: ResolvedModelConfig,
    uses_jev: bool,
    fallback: Option<Value>,
}

pub(super) struct MechanicalReviewResult {
    pub audit: Option<RuntimeExecutionResult>,
    pub fallback: Option<RuntimeExecutionResult>,
    pub notice: Option<String>,
    pub receipt: Value,
}

pub(super) fn prepare_review_plan(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    effects: &ActionEffectPlan,
    chat_model: &ResolvedModelConfig,
    public_authored_context: Value,
    topic: &str,
    current_time: &str,
) -> Result<MechanicalReviewPlan, String> {
    let decision = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod FROM ModelConfig WHERE modelType='DECISION' AND isActive=1 AND callMethod='jev-systemone' AND TRIM(COALESCE(apiUrl,''))<>'' ORDER BY id DESC LIMIT 1",
        [], |row| Ok(ResolvedModelConfig {name:row.get(0)?,provider:row.get(1)?,api_url:row.get(2)?,api_key:row.get(3)?,protocol:row.get(4)?}),
    ).optional().map_err(|_| "读取正文验收模型失败")?;
    let authority = build_authority(
        worldbook_id,
        branch_id,
        context,
        selected_action,
        effects,
        public_authored_context,
        select_world_knowledge(worldbook_id, branch_id, &context.entities, None, topic)?,
    )?;
    let scene = crate::commands::state_machine::interaction::build_scene_interactions(
        connection,
        worldbook_id,
        Some(branch_id),
    )?;
    let fallback = safe_local_fallback(
        selected_action,
        effects,
        &context.current_scene,
        &context.current_task,
        current_time,
        has_local_turn_event_gate(&scene),
    );
    Ok(MechanicalReviewPlan {
        authority,
        uses_jev: decision.is_some(),
        model: decision.unwrap_or_else(|| chat_model.clone()),
        fallback,
    })
}

fn build_authority(
    worldbook_id: i64,
    branch_id: i64,
    context: &RuntimeActionResolverContext,
    selected_action: Option<&RuntimeResolvedAction>,
    effects: &ActionEffectPlan,
    public_authored_context: Value,
    public_knowledge: Value,
) -> Result<Value, String> {
    let player = context
        .entities
        .iter()
        .find(|entity| {
            entity.worldbook_id == worldbook_id
                && entity.branch_id == branch_id
                && entity.entity_type == "ACTOR"
                && entity.entity_key == context.player_entity_key
        })
        .ok_or("正文验收缺少当前玩家")?;
    let attributes = context
        .property_schemas
        .get("ACTOR")
        .map(|schema| project_current_attributes(schema, &player.payload))
        .unwrap_or_else(|| json!({}));
    let inventory = context
        .entities
        .iter()
        .filter_map(|item| {
            player_owned_item_to_prompt_value(
                worldbook_id,
                branch_id,
                &context.player_entity_key,
                item,
                &context.entities,
                &context.relations,
                context.property_schemas.get("ITEM"),
            )
        })
        .collect::<Vec<_>>();
    // Rules are public mechanics, not raw graph/profile payloads. Old narrative,
    // NPC_SAID, private memories and task answers deliberately have no authority.
    let rules = context
        .transition_rules
        .action_templates
        .iter()
        .filter(|template| {
            selected_action.is_some_and(|action| {
                let kind = match template.kind {
                    crate::models::ActionTemplateKind::ActionSelf => "SELF",
                    crate::models::ActionTemplateKind::Interact => "INTERACT",
                    crate::models::ActionTemplateKind::Location => "LOCATION",
                    crate::models::ActionTemplateKind::Item => "ITEM",
                };
                let target = action
                    .target_actor_key
                    .as_deref()
                    .or(action.target_location_key.as_deref())
                    .or(action.target_item_key.as_deref())
                    .or(action.target_task_key.as_deref())
                    .unwrap_or("");
                kind == action.kind
                    && template
                        .id
                        .replace("{targetKey}", target)
                        .replace("{itemKey}", target)
                        == action.id
            })
        })
        .map(|template| {
            json!({
                "id":template.id,"name":template.name,"kind":template.kind,"intent":template.intent,
                "preconditions":template.preconditions,"effects":template.effects,
            })
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"currentLocation":context.current_scene,"playerAttributes":attributes,
        "playerInventory":inventory,"authorizedAction":selected_action.map(RuntimeResolvedAction::to_prompt_value),
        "authorizedEffects":effects.prompt_facts,"explicitActionRules":rules,
        "publicAuthoredContext":public_authored_context,"publicWorldKnowledge":public_knowledge,
        "authorityBoundary":"未列出的移动、取得、消耗、属性变化不能由旁白自行发生；属性不完整时保持未知。人物建议不等于硬规则。"}),
    )
}

fn review_audit(
    model: &ResolvedModelConfig,
    data: Value,
    raw: String,
    system: String,
    user: String,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    latency_ms: i64,
    actual_model: String,
) -> RuntimeExecutionResult {
    RuntimeExecutionResult {
        data,
        raw_content: raw,
        rendered_system_prompt: system,
        rendered_user_prompt: user,
        skill_key: "narrative.mechanical_review".into(),
        skill_version: 1,
        model_name: actual_model,
        provider_name: model.provider.clone(),
        input_tokens,
        output_tokens,
        latency_ms,
        error_type: None,
        error_message: None,
        world_skill_pack_id: None,
        world_skill_module_key: Some("NARRATIVE_MECHANICAL_REVIEW".into()),
        world_skill_module_version_id: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    }
}

async fn call_review(
    paths: &AppPaths,
    plan: &MechanicalReviewPlan,
    state: Value,
    audit: &mut NarrativeCallAudit,
) -> Result<(bool, f64, RuntimeExecutionResult), String> {
    let started = Instant::now();
    let questions = review_question();
    let system = if plan.uses_jev {
        questions.to_string()
    } else {
        format!("{REVIEW_INSTRUCTIONS}\n只返回 JSON：{{\"consistent\":true或false,\"confidence\":0到1,\"violations\":[{{\"kind\":\"MOVEMENT|INVENTORY|RESOURCE|HARD_REQUIREMENT\",\"evidence\":\"逐字引用prose或summary中有问题的片段\"}}]}}。consistent=true 时 violations 必须为空；false 时至少一条。evidence 不得编造，最多8条、每条600字。")
    };
    let user = state.to_string();
    let attempt = audit.begin(CallMetadata::decision(
        &plan.model,
        "narrative.mechanical_review",
        "NARRATIVE_MECHANICAL_REVIEW",
        format!("{system}\n\n{user}"),
    ));
    if plan.uses_jev {
        let result = evaluate_jev(paths, &plan.model, state, questions)
            .await
            .map_err(|error| {
                audit.provider_failure(attempt, &error);
                error
            })?;
        let raw = json!({"model":result.model,"answers":result.answers}).to_string();
        audit.response(
            attempt,
            &raw,
            result.input_tokens,
            result.output_tokens,
            Some(&result.model),
        );
        let verdict = (|| {
            if result.answers["consistent"]["type"] != "noul" || result.model.trim().is_empty() {
                return Err("正文机械验收响应类型无效".into());
            }
            accepted_probability(&result.answers["consistent"]["noul"])
        })()
        .map_err(|error| {
            audit.fail(attempt, CallFailure::Output);
            error
        })?;
        Ok((
            verdict.0,
            verdict.1,
            review_audit(
                &plan.model,
                json!({"consistent":verdict.0,"probability":verdict.1}),
                raw,
                system,
                user,
                result.input_tokens,
                result.output_tokens,
                result.latency_ms,
                result.model,
            ),
        ))
    } else {
        let result = call_openai_compatible_model(
            &plan.model,
            vec![
                json!({"role":"system","content":system}),
                json!({"role":"user","content":user}),
            ],
            Some(json!({"max_tokens":2048,"response_format":{"type":"json_object"}})),
            &paths.encryption_key_path,
        )
        .await
        .map_err(|error| {
            audit.provider_failure(attempt, &error);
            error
        })?;
        audit.response(
            attempt,
            &result.content,
            result.prompt_tokens,
            result.completion_tokens,
            None,
        );
        let data = extract_json_payload(&result.content).map_err(|error| {
            audit.fail(attempt, CallFailure::Json);
            error
        })?;
        let verdict = accepted_chat_verdict(
            &data,
            state["prose"].as_str().unwrap_or(""),
            state["summary"].as_str().unwrap_or(""),
        )
        .map_err(|error| {
            audit.fail(attempt, CallFailure::Output);
            error
        })?;
        Ok((
            verdict.0,
            verdict.1,
            review_audit(
                &plan.model,
                data,
                result.content,
                system,
                user,
                result.prompt_tokens,
                result.completion_tokens,
                started.elapsed().as_millis() as i64,
                plan.model.name.clone(),
            ),
        ))
    }
}

pub(super) async fn verify_prose(
    paths: &AppPaths,
    plan: MechanicalReviewPlan,
    writer: &RuntimeExecutionResult,
    audit: &mut NarrativeCallAudit,
) -> Result<MechanicalReviewResult, String> {
    let state = review_state(
        plan.authority.clone(),
        writer.data["prose"].as_str().unwrap_or(""),
        writer.data["summary"].as_str().unwrap_or(""),
    );
    // One call at most. A transport failure is not a verdict, and never triggers
    // a second provider or a rewrite. A no-op fallback is explicitly identified.
    let checked = match state {
        Ok(state) => call_review(paths, &plan, state, audit).await,
        Err(error) => Err(error),
    };
    let (accepted, probability, review, reason) = match checked {
        Ok((accepted, p, result)) => (accepted, Some(p), Some(result), "AI 旁白未通过事实验收"),
        Err(_) => (false, None, None, "AI 旁白的事实验收未能完成"),
    };
    let receipt = json!({"accepted":accepted,"probability":probability,"provider":if plan.uses_jev {"JEV"} else {"CHAT"},
        "model":review.as_ref().map(|r|r.model_name.as_str()),"fallback":!accepted && plan.fallback.is_some()});
    if accepted {
        return Ok(MechanicalReviewResult {
            audit: review,
            fallback: None,
            notice: None,
            receipt,
        });
    }
    audit.reject_latest_mechanical_output(&writer.skill_key);
    let Some(mut data) = plan.fallback else {
        return Err(format!(
            "{reason}，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型"
        ));
    };
    data["mechanicalFallback"]["review"] = receipt.clone();
    let fallback = RuntimeExecutionResult {
        raw_content: data.to_string(),
        data,
        rendered_system_prompt: "本地保守回退：不执行未经确认的行动，不产生目标完成证据。".into(),
        rendered_user_prompt: json!({"reason":reason,"review":receipt}).to_string(),
        skill_key: "story.mechanical_fallback".into(),
        skill_version: 1,
        model_name: "local-mechanical-fallback".into(),
        provider_name: Some("local".into()),
        input_tokens: Some(0),
        output_tokens: Some(0),
        latency_ms: 0,
        error_type: None,
        error_message: None,
        world_skill_pack_id: None,
        world_skill_module_key: Some("LOCAL_MECHANICAL_REVIEW_FALLBACK".into()),
        world_skill_module_version_id: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    };
    Ok(MechanicalReviewResult {
        audit: review,
        fallback: Some(fallback),
        notice: Some(format!(
            "{reason}，已采用本地结果；没有执行未确认的行动，也未推进任务。"
        )),
        receipt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InteractiveEntitySummaryDto;
    use std::collections::HashMap;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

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
    fn mock(status: &str, body: Value) -> (ResolvedModelConfig, thread::JoinHandle<Value>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_string();
        let worker = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("mechanical mock accept: {e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let mut bytes = Vec::new();
            let request = loop {
                let mut buffer = [0; 2048];
                match socket.read(&mut buffer) {
                    Ok(0) => panic!("mechanical mock incomplete request"),
                    Ok(n) => bytes.extend_from_slice(&buffer[..n]),
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::Interrupted
                        ) && Instant::now() < deadline =>
                    {
                        continue
                    }
                    Err(e) => panic!("mechanical mock read: {e}"),
                }
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]);
                    let count = headers
                        .lines()
                        .find_map(|line| {
                            line.split_once(':')
                                .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if bytes.len() >= end + 4 + count {
                        break serde_json::from_slice::<Value>(&bytes[end + 4..end + 4 + count])
                            .unwrap();
                    }
                }
            };
            let body = body.to_string();
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            // A second connection would be an unapproved cascade/retry.
            thread::sleep(Duration::from_millis(50));
            assert!(listener.accept().is_err());
            request
        });
        (
            ResolvedModelConfig {
                name: "mock".into(),
                provider: Some("loopback".into()),
                api_url: url,
                api_key: None,
                protocol: Some("jev-systemone".into()),
            },
            worker,
        )
    }
    fn writer() -> RuntimeExecutionResult {
        review_audit(
            &ResolvedModelConfig {
                name: "writer".into(),
                provider: Some("loopback".into()),
                api_url: "unused".into(),
                api_key: None,
                protocol: None,
            },
            json!({"prose":"没有银纹钥匙，门就绝对打不开。","summary":"必须取得银纹钥匙"}),
            "original writer raw".into(),
            "writer system".into(),
            "writer user".into(),
            Some(12),
            Some(9),
            10,
            "writer".into(),
        )
    }
    fn fallback() -> Value {
        safe_local_fallback(
            None,
            &ActionEffectPlan::default(),
            "山门",
            "寻药",
            "夜",
            false,
        )
        .unwrap()
    }
    #[test]
    fn jev_rejection_preserves_actual_receipt_and_produces_honest_local_noop_once() {
        let (model, server) = mock(
            "200 OK",
            json!({"model":"jev-mock-actual","answers":{"consistent":{"type":"noul","noul":0.03}},"usage":{"input_tokens":44,"output_tokens":3}}),
        );
        let plan = MechanicalReviewPlan {
            authority: json!({"explicitActionRules":[]}),
            model,
            uses_jev: true,
            fallback: Some(fallback()),
        };
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            plan,
            &writer(),
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        let request = server.join().unwrap();
        assert_eq!(request["questions"], review_question());
        assert!(request["state"].get("prose").is_some());
        assert_eq!(result.receipt["accepted"], false);
        assert_eq!(result.receipt["probability"], 0.03);
        let local = result.fallback.unwrap();
        assert_eq!(local.model_name, "local-mechanical-fallback");
        assert_eq!(local.provider_name.as_deref(), Some("local"));
        assert_eq!(local.input_tokens, Some(0));
        assert!(local.data["stateProposal"].is_null());
        assert_eq!(local.data["mechanicalFallback"]["objectiveEvidence"], false);
        assert!(!local.raw_content.contains("银纹钥匙"));
        assert_eq!(result.audit.unwrap().model_name, "jev-mock-actual");
        assert!(result.notice.unwrap().contains("AI 旁白未通过事实验收"));
    }
    #[test]
    fn failed_jev_does_not_call_chat_or_create_task_evidence_and_unsafe_action_errors() {
        for allow_fallback in [true, false] {
            let (model, server) = mock(
                "503 Service Unavailable",
                json!({"secret":"PROVIDER_BODY_MUST_NOT_ESCAPE"}),
            );
            let plan = MechanicalReviewPlan {
                authority: json!({}),
                model,
                uses_jev: true,
                fallback: allow_fallback.then(fallback),
            };
            let result = tauri::async_runtime::block_on(verify_prose(
                &paths(),
                plan,
                &writer(),
                &mut NarrativeCallAudit::default(),
            ));
            server.join().unwrap();
            if allow_fallback {
                let r = result.unwrap();
                assert!(r.audit.is_none());
                assert!(r.receipt["probability"].is_null());
                assert!(r.notice.unwrap().contains("未能完成"));
            } else {
                let error = result.err().unwrap();
                assert!(error.contains("本轮未保存"));
                assert!(!error.contains("PROVIDER_BODY"));
            }
        }
    }
    #[test]
    fn unconfigured_jev_uses_one_chat_review_with_grounded_evidence() {
        let verdict = json!({"consistent":false,"confidence":0.98,"violations":[{"kind":"HARD_REQUIREMENT","evidence":"门就绝对打不开"}]});
        let (mut model, server) = mock(
            "200 OK",
            json!({"choices":[{"message":{"content":verdict.to_string()},"finish_reason":"stop"}],"usage":{"prompt_tokens":18,"completion_tokens":8}}),
        );
        model.protocol = Some("openai-chat".into());
        let plan = MechanicalReviewPlan {
            authority: json!({}),
            model,
            uses_jev: false,
            fallback: Some(fallback()),
        };
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            plan,
            &writer(),
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        let request = server.join().unwrap();
        assert!(request.get("messages").is_some());
        assert!(request.get("questions").is_none());
        assert_eq!(result.receipt["provider"], "CHAT");
        assert!(result.fallback.is_some());
        assert_eq!(result.audit.unwrap().input_tokens, Some(18));
    }

    #[test]
    fn accepted_review_does_not_replace_writer_or_claim_local_result() {
        let (model, server) = mock(
            "200 OK",
            json!({"model":"jev-mock-actual","answers":{"consistent":{"type":"noul","noul":0.98}}}),
        );
        let plan = MechanicalReviewPlan {
            authority: json!({}),
            model,
            uses_jev: true,
            fallback: Some(fallback()),
        };
        let mut original = writer();
        original.data = json!({"prose":"风穿过廊下，窗影落在墙面上。","summary":"廊下安静。"});
        let before = original.data.clone();
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            plan,
            &original,
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        server.join().unwrap();
        assert_eq!(original.data, before);
        assert_eq!(result.receipt["accepted"], true);
        assert!(result.fallback.is_none());
        assert!(result.notice.is_none());
        assert!(result.audit.is_some());
    }
    #[test]
    fn reviewer_authority_excludes_npc_secrets_memories_and_old_rules_from_prose() {
        let entity =
            |id: i64, entity_type: &str, key: &str, payload: Value| InteractiveEntitySummaryDto {
                id,
                worldbook_id: 1,
                branch_id: 2,
                entity_type: entity_type.into(),
                entity_key: key.into(),
                name: key.into(),
                summary: None,
                status: "ACTIVE".into(),
                payload,
                last_state_kind: None,
                last_state_label: None,
                updated_at: None,
            };
        let context=RuntimeActionResolverContext{property_schemas:HashMap::new(),entities:vec![
            entity(1,"ACTOR","player",json!({"profile":{"secret":"PLAYER_SECRET"},"npcState":{"anger":90}})),
            entity(2,"ACTOR","HIDDEN_NPC_NAME",json!({"isHidden":true,"knownFacts":["NPC_SECRET"],"profile":{"inventory":["PRIVATE_ITEM"]}})),
            entity(3,"TASK","FUTURE_TASK_NAME",json!({"progression":{"objectiveEvidence":{"a":{"evidence":{"text":"OLD_NPC_RULE"}}}}})),
        ],relations:vec![],player_entity_key:"player".into(),current_scene:"药铺".into(),current_task:"task".into(),known_regions:vec![],
        transition_rules:serde_json::from_value(json!({"actionTemplates":[
            {"id":"talk-{targetKey}","name":"交谈","intent":"talk","kind":"INTERACT","targetEntityType":"ACTOR","labelTemplate":"与{targetName}交谈"},
            {"id":"task-{targetKey}","name":"查看任务","intent":"inspect_task","kind":"INTERACT","targetEntityType":"TASK","labelTemplate":"查看{targetName}"}
        ]})).unwrap()};
        let authority = build_authority(
            1,
            2,
            &context,
            None,
            &ActionEffectPlan::default(),
            json!({"playerBiography":"领药需要店主签字"}),
            json!({}),
        )
        .unwrap();
        let text = authority.to_string();
        for secret in [
            "PLAYER_SECRET",
            "NPC_SECRET",
            "PRIVATE_ITEM",
            "OLD_NPC_RULE",
            "anger",
            "HIDDEN_NPC_NAME",
            "FUTURE_TASK_NAME",
        ] {
            assert!(!text.contains(secret));
        }
        assert!(text.contains("领药需要店主签字"));
        assert!(build_authority(
            2,
            2,
            &context,
            None,
            &ActionEffectPlan::default(),
            json!({}),
            json!({})
        )
        .is_err());
    }
}
