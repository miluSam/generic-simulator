//! One semantic acceptance call for ordinary remote prose. No paid rewriting,
//! no evaluator-authored state and no cascade from a failing Jev to another model.
use std::time::Instant;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::generation_context::{
    build_turn_action_contract, has_local_turn_event_gate, player_owned_item_to_prompt_value,
};
use super::public_observation::READER_BOUNDARY;
use crate::{
    app_state::AppPaths,
    llm::{
        call_openai_compatible_model_observed, extract_json_payload, interactive_json_params,
        jev::evaluate_jev, ResolvedModelConfig,
    },
    services::{
        action_effects::ActionEffectPlan,
        narrative_call_audit::{CallFailure, CallMetadata, NarrativeCallAudit},
        narrative_mechanics::{
            accepted_probability, parse_chat_verdict_with_grounding,
            review_question_with_grounding, review_state, safe_local_fallback,
        },
        state_machine::{RuntimeActionResolverContext, RuntimeResolvedAction},
        world_knowledge::select_world_knowledge,
        world_properties::project_current_attributes,
        world_runtime::{PreparedWorldRuntimeSkill, RuntimeExecutionResult},
    },
};

#[cfg(test)]
#[path = "source_bound_review.rs"]
mod source_bound_review;

// Quoted violations and reasoning share the output budget on thinking models.
// A real 2048-token review ended before returning a complete verdict.
const REVIEW_MAX_TOKENS: u32 = 8192;

fn chat_review_params(model: &ResolvedModelConfig) -> Result<Option<Value>, String> {
    // Only the verified interactive model allowlist opts into the larger budget.
    // Other providers and older models keep the existing 2048-token contract.
    let mut params = interactive_json_params(model, None, REVIEW_MAX_TOKENS)?;
    // 验收只需一个短 JSON 结论。2026-10-16 只读对照（36次）中关闭推理与低推理
    // 判定一致（各17/18），平均 3.1 秒对 18.8 秒；仅替换白名单默认值，不改其他提供方。
    if let Some(values) = params.as_mut().and_then(Value::as_object_mut) {
        if values.get("reasoning_effort") == Some(&json!("low")) {
            values.remove("reasoning_effort");
            values.insert("thinking".into(), json!({"type":"disabled"}));
        }
    }
    let default_max_tokens =
        crate::services::support::gemini_output_budget(model, 2048, REVIEW_MAX_TOKENS);
    params
        .get_or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("正文核验参数必须是 JSON 对象")?
        .entry("max_tokens")
        .or_insert_with(|| json!(default_max_tokens));
    Ok(params)
}

pub(super) struct MechanicalReviewPlan {
    authority: Value,
    public_observation_context: Value,
    grounding_context: Option<Value>,
    fact_packet: Option<Value>,
    #[cfg(test)]
    source_bound: bool,
    model: ResolvedModelConfig,
    uses_jev: bool,
    fallback: Option<Value>,
}

impl MechanicalReviewPlan {
    /// Experimental source pairing is opt-in only inside tests. Production
    /// continues to use the established shared-source grounding contract.
    #[cfg(test)]
    pub(super) fn enable_source_bound_review(&mut self) {
        self.source_bound = self.fact_packet.is_some();
    }
    /// Only the host projection opts into this additional, versioned boundary.
    /// Custom templates continue to use the existing mechanical review scope.
    pub(super) fn attach_grounding_context(&mut self, context: Option<Value>) {
        self.grounding_context = context.filter(|value| value["version"].as_u64() == Some(1));
        self.fact_packet = self.grounding_context.as_ref().map(|grounding| {
            super::turn_facts::build_turn_fact_packet(
                &self.authority,
                &self.public_observation_context,
                grounding,
            )
        });
    }

    pub(super) fn fact_packet_receipt(&self) -> Value {
        let receipt = self.fact_packet.as_ref().map(|packet| json!({
            "version":packet["version"], "source":"HOST_TURN_FACT_PACKET",
            "serializedChars":packet.to_string().chars().count(),
            "wholeRecordsOnly":true,"reviewShape":"ORIGINAL_SHARED_SOURCES","writerContract":"TURN_FACT_PACKET_V1","reviewerContract":"GROUNDING_V1","identicalWireFormat":false,
            "omittedWriterFields":["payloadSchema","allowedActions","selectedAction","turnActionContract","history","playerIdentity","currentScene","currentTime","actionText","mode"],
        })).unwrap_or(Value::Null);
        #[cfg(test)]
        let receipt = if self.source_bound && receipt.is_object() {
            let mut receipt = receipt;
            receipt["reviewShape"] = json!("SOURCE_BOUND_PAIRS");
            receipt["sourceContract"] = json!("SOURCE_BOUND_V1");
            receipt["reviewerContract"] = json!("SOURCE_BOUND_CHAT_V1");
            receipt
        } else {
            receipt
        };
        receipt
    }

    /// The writer must see exactly the authority used by its acceptance check.
    /// Keep authored modules intact while correcting older style requirements
    /// that otherwise force a new cost, obstacle or clock change on every turn.
    pub(super) fn bind_writer(
        &self,
        prepared: &mut PreparedWorldRuntimeSkill,
    ) -> Result<(), String> {
        if let Some(packet) = &self.fact_packet {
            #[cfg(test)]
            if self.source_bound {
                return super::writer_context::bind_source_contract(prepared, packet);
            }
            return super::writer_context::bind_turn_facts(prepared, packet);
        }
        prepared.rendered_system_prompt.push_str(
            "\n\n## 本轮写作合同（覆盖模板中冲突的节奏要求）\n\
            下方 mechanicalAuthority 是本轮实际状态、已授权行动及本地效果，也是正文验收使用的同一份资料。\
            写作前以它核对当前位置、玩家属性、随身物品与精确行动条件；此前旁白、记忆摘要和 NPC 原话仅提供叙事连续性，不能补充机械规则。\
            本轮只表现玩家这一次输入和已授权行动，不替玩家追加操作、向 NPC 发问或作决定。\
            authorizedEffects 为空时，不以现实常识、物品名称、剧情紧迫感或旧叙述推导耗电、扣氧、损坏、取得物品等结果。\
            规格记录只说明物品自身规格；没有确切作者规则或 explicitActionRules 时，不推导另一个装置需要该规格、必然不兼容或必须更换工具。\
            已出现的 NPC 建议可以保留为某人的意见；不得由旁白替它背书成客观必需条件。\
            文风、styleGuide、loopGuard 和已发布模板中的每轮代价、每轮升级阻力、固定字数、强制悬念或推进时间要求，均服从本轮行动的信息量。\
            时间以 timeContract 为准：PRESERVE 时沿用 currentTime，正文也不跳过时间；NARRATIVE 时只表达本轮已授权行动或请求合理产生的时间经过。\
            对原地停留、聆听、核对等无机械变化的输入，可以用一到三段有现场感的观察、感受或思考回应，保持尚未确认的事为未知。\
            不为凑篇幅引入新危机、隐藏损伤、数值变化或额外行动，也无需把正常正文写成系统报错或空洞的暂无变化。\
            对有明确结果的行动，准确表达授权结果并保留人物、环境与剧情的连续性。摘要只能概括这次正文中的获准内容。",
        );
        prepared.rendered_system_prompt.push_str(READER_BOUNDARY);
        // Shared observation data precedes authority so existing audit readers
        // can still parse the final mechanicalAuthority JSON to end-of-string.
        super::narrator_context::append_value_once(
            &prepared.rendered_system_prompt,
            &mut prepared.rendered_user_prompt,
            "publicObservationContext",
            &self.public_observation_context,
        );
        prepared.rendered_user_prompt.push_str(&format!(
            "\n\n本轮共同事实依据 mechanicalAuthority = {}",
            self.authority
        ));
        Ok(())
    }

    fn review_state(
        &self,
        prose: &str,
        summary: &str,
        time: Option<&str>,
    ) -> Result<Value, String> {
        let mut state = review_state(self.authority.clone(), prose, summary, time)?;
        state["publicObservationContext"] = self.public_observation_context.clone();
        if let Some(grounding) = &self.grounding_context {
            state["narrativeGroundingContext"] = grounding.clone();
        }
        // Count the complete shared package. Never truncate a condition or
        // silently omit the observation evidence after the writer used it.
        if state.to_string().chars().count() > 48_000 {
            return Err("正文机械验收完整上下文（含公开观察资料与共享来源）超出上限".into());
        }
        Ok(state)
    }
}

pub(super) struct MechanicalReviewResult {
    pub audit: Option<RuntimeExecutionResult>,
    pub fallback: Option<RuntimeExecutionResult>,
    pub notice: Option<String>,
    /// 被拒时报告的违规类别，转成玩家可读的一句话；不含被拒正文或引用证据。
    pub issues: Vec<&'static str>,
    pub receipt: Value,
}

/// 只认已知类别并去重；未知类别不会到这里（解析器已拒绝）。
fn review_issue_labels(verdict: Option<&Value>) -> Vec<&'static str> {
    let mut labels = Vec::new();
    for violation in verdict.and_then(|data| data["violations"].as_array()).into_iter().flatten() {
        let label = match violation["kind"].as_str() {
            Some("GROUNDING") => "旁白补写了资料里没有的内容",
            Some("AGENCY") => "旁白替你做了你没有做的事",
            Some("MOVEMENT") => "旁白写了未经允许的移动",
            Some("INVENTORY") => "旁白改动了物品的归属或位置",
            Some("RESOURCE") => "旁白改动了数值或资源",
            Some("TIME") => "旁白擅自推进时间或给出了时限",
            Some("HARD_REQUIREMENT") => "旁白添加了不存在的硬性条件",
            _ => continue,
        };
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels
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
    time_contract: Value,
    public_observation_context: Value,
) -> Result<MechanicalReviewPlan, String> {
    if chat_model.protocol.as_deref() == Some("jev-systemone") {
        return Err("普通旁白与来源核验需要文本模型；Jev 用于 NPC 指定判定".into());
    }
    // Multi-claim prose needs explanations tied to its sources. Use one text
    // reviewer chosen before writing; never cascade to it after a Jev failure.
    // NPC stimulus and exact-clue decisions keep their separate Jev adapters.
    let mut authority = build_authority(
        worldbook_id,
        branch_id,
        context,
        selected_action,
        effects,
        public_authored_context,
        select_world_knowledge(worldbook_id, branch_id, &context.entities, None, topic)?,
    )?;
    authority["currentTime"] = json!(current_time);
    authority["timeContract"] = time_contract;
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
        public_observation_context,
        grounding_context: None,
        fact_packet: None,
        #[cfg(test)]
        source_bound: false,
        uses_jev: false,
        model: chat_model.clone(),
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
        "playerEntityKey":context.player_entity_key,"playerStatus":player.status,
        "playerInventory":inventory,"authorizedAction":selected_action.map(RuntimeResolvedAction::to_prompt_value),
        "turnActionContract":build_turn_action_contract(&context.current_scene,selected_action),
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
    let grounding_enabled = plan.grounding_context.is_some();
    let mut questions = review_question_with_grounding(grounding_enabled);
    let mut instructions = format!(
        "{}{READER_BOUNDARY}",
        questions["consistent"]["instructions"].as_str().unwrap()
    );
    if plan
        .grounding_context
        .as_ref()
        .is_some_and(|grounding| grounding.get("authorGuidance").is_some())
    {
        instructions.push('\n');
        instructions.push_str(super::writer_context::AUTHOR_GUIDANCE_BOUNDARY);
    }
    questions["consistent"]["instructions"] = json!(instructions);
    let system = if plan.uses_jev {
        questions.to_string()
    } else {
        let grounding_kind = if grounding_enabled { "|GROUNDING" } else { "" };
        format!("{instructions}\n只返回 JSON：{{\"consistent\":true或false,\"confidence\":0到1,\"violations\":[{{\"kind\":\"MOVEMENT|INVENTORY|RESOURCE|HARD_REQUIREMENT|TIME|AGENCY{grounding_kind}\",\"evidence\":\"逐字引用prose或summary中有问题的片段；TIME也可引用proposedCurrentTime\"}}]}}。consistent=true 时 violations 必须为空；false 时至少一条。evidence 不得编造，最多8条、每条600字。")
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
        let params = chat_review_params(&plan.model)?;
        let result = call_openai_compatible_model_observed(
            &plan.model,
            vec![
                json!({"role":"system","content":system}),
                json!({"role":"user","content":user}),
            ],
            params,
            &paths.encryption_key_path,
        )
        .await
        .map_err(|failure| {
            if let Some(response) = failure.response {
                audit.response(
                    attempt,
                    &response.content,
                    response.prompt_tokens,
                    response.completion_tokens,
                    None,
                );
            }
            audit.provider_failure(attempt, &failure.message);
            failure.message
        })?;
        audit.response(
            attempt,
            &result.content,
            result.prompt_tokens,
            result.completion_tokens,
            None,
        );
        let mut data = extract_json_payload(&result.content).map_err(|error| {
            audit.fail(attempt, CallFailure::Json);
            error
        })?;
        let verdict = parse_chat_verdict_with_grounding(
            &data,
            state["prose"].as_str().unwrap_or(""),
            state["summary"].as_str().unwrap_or(""),
            state["proposedCurrentTime"].as_str(),
            grounding_enabled,
        )
        .map_err(|error| {
            audit.fail(attempt, CallFailure::Output);
            error
        })?;
        // Overwrite any model-supplied namesake only after strict validation.
        // The original response remains unchanged in the call audit.
        data["hostDecisionKind"] = json!(verdict.decision_kind);
        Ok((
            verdict.accepted,
            verdict.confidence,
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
    // One call at most. A transport failure is not a verdict, and never triggers
    // a second provider or a rewrite. A no-op fallback is explicitly identified.
    let checked = async {
        #[cfg(test)]
        if plan.source_bound {
            return match plan
                .fact_packet
                .as_ref()
                .ok_or_else(|| "缺少本轮来源包".to_string())
                .and_then(|packet| super::source_bound::prepare_review(packet, &writer.data))
            {
                Ok((state, questions)) => {
                    source_bound_review::call_review(paths, &plan, state, questions, audit).await
                }
                Err(error) => Err(error),
            };
        }
        match plan.review_state(
            writer.data["prose"].as_str().unwrap_or(""),
            writer.data["summary"].as_str().unwrap_or(""),
            writer.data["currentTime"].as_str(),
        ) {
            Ok(state) => call_review(paths, &plan, state, audit).await,
            Err(error) => Err(error),
        }
    }
    .await;
    let (accepted, probability, review, decision_kind, reason) = match checked {
        Ok((accepted, p, result)) => {
            let kind = if accepted {
                "ACCEPTED"
            } else if !plan.uses_jev {
                match result.data["hostDecisionKind"].as_str() {
                    Some("LOW_CONFIDENCE") => "LOW_CONFIDENCE",
                    Some("REPORTED_VIOLATION") => "REPORTED_VIOLATION",
                    _ => "REJECTED",
                }
            } else {
                "REJECTED"
            };
            let reason = if kind == "LOW_CONFIDENCE" {
                "AI 旁白的事实核验信心不足"
            } else {
                "AI 旁白未通过事实验收"
            };
            (accepted, Some(p), Some(result), kind, reason)
        }
        Err(_) => (
            false,
            None,
            None,
            "UNAVAILABLE",
            "AI 旁白的事实验收未能完成",
        ),
    };
    let issues = if decision_kind == "REPORTED_VIOLATION" {
        review_issue_labels(review.as_ref().map(|result| &result.data))
    } else {
        Vec::new()
    };
    let receipt = json!({"accepted":accepted,"probability":probability,
        "decisionKind":decision_kind,
        "contract":"MECHANICAL_REVIEW",
        "provider":if plan.uses_jev {"JEV"} else {"CHAT"},
        "model":review.as_ref().map(|r|r.model_name.as_str()),"fallback":!accepted && plan.fallback.is_some()});
    #[cfg(test)]
    let receipt = if plan.source_bound {
        let mut receipt = receipt;
        receipt["probability"] = Value::Null;
        receipt["minimumConfidenceGate"] = json!(probability);
        receipt["contract"] = json!("SOURCE_BOUND_CHAT_V1");
        receipt
    } else {
        receipt
    };
    if accepted {
        return Ok(MechanicalReviewResult {
            audit: review,
            fallback: None,
            notice: None,
            issues,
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
        issues,
        receipt,
    })
}

#[cfg(test)]
#[path = "turn_facts_live_tests.rs"]
mod turn_facts_live_tests;

#[cfg(test)]
#[path = "grounding_chat_live_tests.rs"]
mod grounding_chat_live_tests;

#[cfg(test)]
#[path = "review_reasoning_ab_live_tests.rs"]
mod review_reasoning_ab_live_tests;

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
                network_mode: None,
                name: "mock".into(),
                provider: Some("loopback".into()),
                api_url: url,
                api_key: None,
                protocol: Some("jev-systemone".into()),
                max_tokens: None,
                thinking_mode: None,
            },
            worker,
        )
    }
    fn writer() -> RuntimeExecutionResult {
        review_audit(
            &ResolvedModelConfig {
                network_mode: None,
                name: "writer".into(),
                provider: Some("loopback".into()),
                api_url: "unused".into(),
                api_key: None,
                protocol: None,
                max_tokens: None,
                thinking_mode: None,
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
    fn published_writer_receives_the_same_authority_as_its_review() {
        let model = ResolvedModelConfig {
            network_mode: None,
            name: "writer".into(),
            provider: Some("test".into()),
            api_url: "unused".into(),
            api_key: None,
            protocol: None,
            max_tokens: None,
            thinking_mode: None,
        };
        let authority = json!({"currentLocation":"书阁","currentTime":"午后",
            "playerAttributes":{"灵力":12},"playerInventory":[{"name":"青玉符","quantity":2}],
            "authorizedEffects":[],"explicitActionRules":[]});
        let plan = MechanicalReviewPlan {
            authority: authority.clone(),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            public_observation_context: json!({"mechanicalAuthority":false,"sceneGraph":{"entities":[
                {"entityKey":"warehouse","payload":{"description":"铁皮柜第二层放着交接单，字迹发淡。"}}]}}),
            model: model.clone(),
            uses_jev: false,
            fallback: None,
        };
        let mut prepared = PreparedWorldRuntimeSkill {
            world_skill_pack_id: 4,
            world_skill_module_key: "NARRATIVE_WRITER".into(),
            world_skill_module_version_id: 9,
            skill_key: "published-writer".into(),
            skill_version: 3,
            rendered_system_prompt: "古风叙述。每轮必须消耗灵力、增加阻碍并推进时间。".into(),
            rendered_user_prompt: "previousProse: 没有金符不能进门。".into(),
            params: Some(json!({"temperature":0.7})),
            selected_model: Some(model),
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        };
        let original = prepared.clone();
        plan.bind_writer(&mut prepared).unwrap();
        let shared = prepared
            .rendered_user_prompt
            .split_once("mechanicalAuthority = ")
            .unwrap()
            .1;
        assert_eq!(
            serde_json::from_str::<Value>(shared).unwrap(),
            plan.review_state("廊下风轻。", "", None).unwrap()["mechanicalAuthority"]
        );
        let observation_text = prepared
            .rendered_user_prompt
            .split_once("publicObservationContext = ")
            .unwrap()
            .1
            .split_once("\n\n本轮共同事实依据 mechanicalAuthority = ")
            .unwrap()
            .0;
        let shared_observation = serde_json::from_str::<Value>(observation_text).unwrap();
        let review = plan.review_state("廊下风轻。", "", None).unwrap();
        assert_eq!(shared_observation, review["publicObservationContext"]);
        assert!(review.get("narrativeGroundingContext").is_none());
        assert!(!prepared.rendered_system_prompt.contains("GROUNDING_V1"));
        assert!(review["mechanicalAuthority"].get("sceneGraph").is_none());
        assert_eq!(
            prepared
                .rendered_user_prompt
                .matches("铁皮柜第二层")
                .count(),
            1
        );
        assert!(prepared
            .rendered_system_prompt
            .starts_with(&original.rendered_system_prompt));
        assert!(prepared.rendered_system_prompt.ends_with(READER_BOUNDARY));
        assert!(prepared
            .rendered_system_prompt
            .contains("覆盖模板中冲突的节奏要求"));
        assert_eq!(prepared.params, original.params);
        assert_eq!(prepared.world_skill_module_version_id, 9);
        assert_eq!(prepared.selected_model.unwrap().name, "writer");
        let mut oversized = plan;
        oversized.public_observation_context = json!({"description":"字".repeat(48_000)});
        assert!(oversized
            .review_state("廊下风轻。", "", None)
            .unwrap_err()
            .contains("含公开观察资料"));
    }

    #[test]
    fn host_shares_bounded_history_and_identity_once_and_counts_complete_review_size() {
        let model = ResolvedModelConfig {
            network_mode: None,
            name: "writer".into(),
            provider: None,
            api_url: "unused".into(),
            api_key: None,
            protocol: None,
            max_tokens: None,
            thinking_mode: None,
        };
        let mut prepared = PreparedWorldRuntimeSkill {
            world_skill_pack_id: 0,
            world_skill_module_key: "NARRATIVE_WRITER".into(),
            world_skill_module_version_id: 0,
            skill_key: "builtin".into(),
            skill_version: 1,
            rendered_system_prompt: String::new(),
            rendered_user_prompt: String::new(),
            params: None,
            selected_model: Some(model.clone()),
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        };
        let variables = HashMap::from([
            ("worldbookId".into(), json!(3)),
            ("branchId".into(), json!(36)),
            ("worldbookVersionId".into(), json!(9)),
            (
                "worldSkillBlueprint".into(),
                json!({"version":1,"name":"纸面观察",
                "experience":"以纸面痕迹和记录整理形成自己的叙事节奏。",
                "narrativeGuidance":["  精确保留纸面描述的否定和条件。  "],"npcGuidance":[],
                "progressionGuidance":["后续问题由实际取得的材料展开。"],
                "stageDirections":["未来可以探访其它收藏室，当前尚未发生。"],
                "payloadSchema":{},"actionTemplates":[{"id":"observe","name":"观察","kind":"SELF",
                    "intent":"observe","labelTemplate":"观察","isDialogueAction":false,"preconditions":[],"effects":[]}]}),
            ),
            (
                "payloadSchema".into(),
                json!({"attributes":[{"key":"battery","default":"UNUSED_SCHEMA_DEFAULT"}]}),
            ),
            (
                "allowedActions".into(),
                json!([{"kind":"ITEM","label":"UNSELECTED_DEVICE_OPERATION"}]),
            ),
            ("selectedAction".into(), json!({"label":"FREE_ENTRY_LABEL"})),
            (
                "playableActorIdentity".into(),
                json!({"species":"幽灵","currentForm":"灵体","desiredForm":"人"}),
            ),
            (
                "previousProse".into(),
                json!(json!({"text":"人物怀疑仪器失灵，但并未测试。",
                "provenance":{"worldbookId":3,"branchId":36,"sourceNodeId":267}})
                .to_string()),
            ),
            (
                "recentContext".into(),
                json!([
                    {"summary":"重复旧记载","provenance":{"worldbookId":3,"branchId":36,"sourceNodeId":267,"memoryType":"RECENT_CONTEXT"}},
                    {"summary":"PRIVATE_EPISODE","provenance":{"worldbookId":3,"branchId":36,"memoryType":"NPC_EPISODE"}},
                    {"summary":"OTHER_BRANCH","provenance":{"worldbookId":3,"branchId":35,"sourceNodeId":260,"memoryType":"RECENT_CONTEXT"}}
                ]),
            ),
        ]);
        let projection =
            super::super::writer_context::project_writer(&mut prepared, &variables).unwrap();
        let writer_context: Value = serde_json::from_str(
            prepared
                .rendered_user_prompt
                .strip_prefix("narrativeContext = ")
                .unwrap(),
        )
        .unwrap();
        let opening_setup = json!({"text":"桌边有一盒旧录音带；编号尚未读出。",
            "phase":"INITIAL_OPENING","claimScope":"PUBLIC_AUTHOR_INITIAL_SETUP","mechanicalAuthority":false,
            "source":{"worldbookId":3,"branchId":36,"worldbookVersionId":9,"stateId":25,"path":"/initialState/taskContext"}});
        let mut plan = MechanicalReviewPlan {
            authority: json!({"publicAuthoredContext":{"playerBiography":"做纸质档案修复十一年",
                "initialPublicSetup":opening_setup}}),
            public_observation_context: json!({"mechanicalAuthority":false}),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            model,
            uses_jev: false,
            fallback: None,
        };
        plan.attach_grounding_context(projection.grounding_context);
        plan.bind_writer(&mut prepared).unwrap();
        let state = plan
            .review_state("你查看纸面，窗影缓缓移开。", "查看记录", None)
            .unwrap();
        assert_eq!(
            state["narrativeGroundingContext"]["history"],
            writer_context["history"]
        );
        assert_eq!(
            state["narrativeGroundingContext"]["playerIdentity"],
            writer_context["playerIdentity"]
        );
        assert_eq!(
            state["narrativeGroundingContext"]["mechanicalAuthority"],
            false
        );
        assert_eq!(
            state["narrativeGroundingContext"]["scope"],
            json!({"worldbookId":3,"branchId":36})
        );
        assert_eq!(
            state["narrativeGroundingContext"]["history"]["records"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            prepared
                .rendered_user_prompt
                .matches("人物怀疑仪器失灵，但并未测试。")
                .count(),
            1
        );
        assert_eq!(
            prepared
                .rendered_user_prompt
                .matches("playerIdentity")
                .count(),
            1
        );
        for excluded in ["PRIVATE_EPISODE", "OTHER_BRANCH", "重复旧记载"] {
            assert!(!state.to_string().contains(excluded));
            assert!(!prepared.rendered_user_prompt.contains(excluded));
        }
        for excluded in [
            "UNUSED_SCHEMA_DEFAULT",
            "UNSELECTED_DEVICE_OPERATION",
            "FREE_ENTRY_LABEL",
        ] {
            assert!(!prepared.rendered_user_prompt.contains(excluded));
        }
        let (prefix, tail) = prepared
            .rendered_user_prompt
            .split_once("\n\nturnFactPacket = ")
            .unwrap();
        let packet: Value = serde_json::from_str(tail).unwrap();
        assert_eq!(
            packet["authoredStatements"]["backgroundAndRules"]["initialPublicSetup"],
            opening_setup
        );
        assert_eq!(
            state["mechanicalAuthority"]["publicAuthoredContext"]["initialPublicSetup"],
            opening_setup
        );
        assert_eq!(
            prepared
                .rendered_user_prompt
                .matches("桌边有一盒旧录音带；编号尚未读出。")
                .count(),
            1
        );
        assert_eq!(
            serde_json::from_str::<Value>(tail).unwrap(),
            super::super::turn_facts::build_turn_fact_packet(
                &state["mechanicalAuthority"],
                &state["publicObservationContext"],
                &state["narrativeGroundingContext"]
            )
        );
        let reduced: Value =
            serde_json::from_str(prefix.strip_prefix("narrativeContext = ").unwrap()).unwrap();
        assert_eq!(
            reduced["authorGuidance"],
            state["narrativeGroundingContext"]["authorGuidance"]
        );
        assert_eq!(reduced["authorGuidance"], writer_context["authorGuidance"]);
        assert_eq!(reduced["authorGuidance"]["source"]["worldbookVersionId"], 9);
        assert_eq!(reduced["authorGuidance"]["mechanicalAuthority"], false);
        assert!(packet.get("authorGuidance").is_none());
        assert_eq!(
            prepared
                .rendered_user_prompt
                .matches("精确保留纸面描述的否定和条件。")
                .count(),
            1
        );
        for omitted in [
            "payloadSchema",
            "allowedActions",
            "selectedAction",
            "turnActionContract",
            "history",
            "playerIdentity",
            "currentScene",
            "currentTime",
            "actionText",
            "mode",
        ] {
            assert!(
                reduced.get(omitted).is_none(),
                "unexpected writer field {omitted}"
            );
        }
        assert!(state.get("turnFactPacket").is_none());
        assert!(!prepared.rendered_system_prompt.contains("GROUNDING_V1"));
        assert!(!prepared.rendered_system_prompt.contains("STATE_UPDATER"));
        // Neither half is oversized alone; their combined serialized package
        // still must be rejected instead of silently clipping a negation.
        plan.public_observation_context = json!({"description":"字".repeat(24_000)});
        plan.attach_grounding_context(Some(
            json!({"version":1,"history":{"records":["但未发生".repeat(6_000)]}}),
        ));
        assert!(plan
            .review_state("查看记录。", "", None)
            .unwrap_err()
            .contains("共享来源"));
        for absent_or_unknown in [
            None,
            Some(json!({"version":2})),
            Some(json!({"history":{}})),
        ] {
            plan.attach_grounding_context(absent_or_unknown);
            assert!(plan
                .review_state("查看记录。", "", None)
                .unwrap()
                .get("narrativeGroundingContext")
                .is_none());
        }
    }

    #[test]
    fn host_grounding_uses_the_same_one_call_contract_for_jev_and_chat() {
        for uses_jev in [true, false] {
            let prose = "条码纸下面露出半截旧编号。";
            let verdict = json!({"consistent":false,"confidence":0.98,
                "violations":[{"kind":"GROUNDING","evidence":prose}]});
            let response = if uses_jev {
                json!({"model":"jev-mock-actual","answers":{"consistent":{"type":"noul","noul":0.02}}})
            } else {
                json!({"choices":[{"message":{"content":verdict.to_string()},"finish_reason":"stop"}]})
            };
            let (mut model, server) = mock("200 OK", response);
            if !uses_jev {
                model.protocol = Some("openai-chat".into());
            }
            let mut plan = MechanicalReviewPlan {
                authority: json!({}),
                public_observation_context: json!({}),
                grounding_context: None,
                fact_packet: None,
                source_bound: false,
                model,
                uses_jev,
                fallback: Some(fallback()),
            };
            let grounding = json!({"version":1,"mechanicalAuthority":false,"playerIdentity":{},
                "history":{"records":[{"text":"只看见涂改，内容未知。","claimScope":"GENERATED_NARRATIVE_CLAIM"}]}});
            plan.attach_grounding_context(Some(grounding.clone()));
            let mut generated = writer();
            generated.data = json!({"prose":prose,"summary":"检查纸面"});
            let result = tauri::async_runtime::block_on(verify_prose(
                &paths(),
                plan,
                &generated,
                &mut NarrativeCallAudit::default(),
            ))
            .unwrap();
            let request = server.join().unwrap();
            let (state, instructions) = if uses_jev {
                assert_eq!(request["questions"].as_object().unwrap().len(), 1);
                assert_eq!(
                    request["questions"]["consistent"]["criteria"],
                    review_question_with_grounding(true)["consistent"]["criteria"]
                );
                (
                    request["state"].clone(),
                    request["questions"]["consistent"]["instructions"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                )
            } else {
                (
                    serde_json::from_str::<Value>(
                        request["messages"][1]["content"].as_str().unwrap(),
                    )
                    .unwrap(),
                    request["messages"][0]["content"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                )
            };
            assert_eq!(
                state["narrativeGroundingContext"]["history"],
                grounding["history"]
            );
            assert!(instructions.contains(crate::services::narrative_mechanics::GROUNDING_BOUNDARY));
            assert!(!state.as_object().unwrap().contains_key("turnFactPacket"));
            assert_eq!(result.receipt["accepted"], false);
            assert_eq!(
                result.fallback.unwrap().data["mechanicalFallback"]["actionCompleted"],
                false
            );
        }
    }
    #[test]
    fn author_guidance_reaches_the_single_chat_review_with_its_non_fact_boundary() {
        let verdict = json!({"consistent":true,"confidence":0.95,"violations":[]});
        let (mut model, server) = mock(
            "200 OK",
            json!({"choices":[{
            "message":{"content":verdict.to_string()},"finish_reason":"stop"}]}),
        );
        model.protocol = Some("openai-chat".into());
        let guidance = json!({"source":{"kind":"WORLD_SKILL_BLUEPRINT","worldbookVersionId":9,"blueprintVersion":1},
            "name":"潮汐观察","experience":"留意潮声与记录之间的差异。",
            "narrativeGuidance":["保留观察者的犹疑。"],"progressionGuidance":[],
            "stageDirections":["未来可以探索外海，尚未发生。"],"stageDirectionsScope":"FUTURE_AUTHORING_ONLY",
            "mechanicalAuthority":false,"isFact":false,"boundary":super::super::writer_context::AUTHOR_GUIDANCE_BOUNDARY});
        let mut plan = MechanicalReviewPlan {
            authority: json!({"authorizedEffects":[]}),
            public_observation_context: json!({}),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            model,
            uses_jev: false,
            fallback: None,
        };
        plan.attach_grounding_context(Some(json!({"version":1,"mechanicalAuthority":false,
            "history":{"records":[]},"playerIdentity":{},"authorGuidance":guidance})));
        let mut generated = writer();
        generated.data = json!({"prose":"风声轻轻掠过。","summary":"听见风声"});
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            plan,
            &generated,
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        let request = server.join().unwrap();
        let state: Value =
            serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(
            state["narrativeGroundingContext"]["authorGuidance"],
            guidance
        );
        assert_eq!(state["mechanicalAuthority"]["authorizedEffects"], json!([]));
        assert_eq!(
            request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .matches(super::super::writer_context::AUTHOR_GUIDANCE_BOUNDARY)
                .count(),
            1
        );
        assert!(result.receipt["accepted"].as_bool().unwrap());
    }

    #[test]
    fn jev_rejection_preserves_actual_receipt_and_produces_honest_local_noop_once() {
        let (model, server) = mock(
            "200 OK",
            json!({"model":"jev-mock-actual","answers":{"consistent":{"type":"noul","noul":0.03}},"usage":{"input_tokens":44,"output_tokens":3}}),
        );
        let plan = MechanicalReviewPlan {
            authority: json!({"explicitActionRules":[]}),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            public_observation_context: json!({"mechanicalAuthority":false,"sceneGraph":{"entities":[]}}),
            model,
            uses_jev: true,
            fallback: Some(fallback()),
        };
        let mut generated = writer();
        generated.data["currentTime"] = json!("次日清晨");
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            plan,
            &generated,
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        let request = server.join().unwrap();
        assert_eq!(request["questions"]["consistent"]["type"], "noul");
        assert_eq!(
            request["questions"]["consistent"]["criteria"],
            review_question_with_grounding(false)["consistent"]["criteria"]
        );
        assert!(request["questions"]["consistent"]["instructions"]
            .as_str()
            .unwrap()
            .ends_with(READER_BOUNDARY));
        assert_eq!(
            request["state"]["publicObservationContext"]["mechanicalAuthority"],
            false
        );
        assert!(request["state"].get("prose").is_some());
        assert_eq!(request["state"]["proposedCurrentTime"], "次日清晨");
        assert_eq!(result.receipt["accepted"], false);
        assert_eq!(result.receipt["probability"], 0.03);
        let local = result.fallback.unwrap();
        assert_eq!(local.model_name, "local-mechanical-fallback");
        assert_eq!(local.provider_name.as_deref(), Some("local"));
        assert_eq!(local.input_tokens, Some(0));
        assert_eq!(
            local.data["stateProposal"],
            json!({"entities":[],"relations":[]})
        );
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
                grounding_context: None,
                fact_packet: None,
                source_bound: false,
                public_observation_context: json!({}),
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
    fn chat_review_budget_only_expands_for_verified_interactive_deepseek_models() {
        for name in ["deepseek-flash", "deepseek-v4-pro"] {
            let model = ResolvedModelConfig {
                network_mode: None,
                name: name.into(),
                provider: Some("custom display name".into()),
                api_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                protocol: Some("openai-chat".into()),
                max_tokens: None,
                thinking_mode: None,
            };
            let before = model.api_url.clone();
            let params = chat_review_params(&model).unwrap().unwrap();
            assert_eq!(params["max_tokens"], REVIEW_MAX_TOKENS);
            assert!(params.get("reasoning_effort").is_none());
            assert_eq!(params["thinking"], json!({"type":"disabled"}));
            assert_eq!(params["response_format"], json!({"type":"json_object"}));
            assert_eq!(model.api_url, before);
        }
        for (name, url, protocol, json_path, format) in [
            (
                "gemini-2.5-flash",
                "https://generativelanguage.googleapis.com",
                "gemini-native",
                "/generationConfig/responseMimeType",
                json!("application/json"),
            ),
            (
                "gemini-3.1-pro-preview",
                "https://generativelanguage.googleapis.com/v1beta/openai",
                "openai-chat",
                "/response_format/type",
                json!("json_object"),
            ),
        ] {
            let model = ResolvedModelConfig {
                network_mode: None,
                name: name.into(),
                provider: Some("Google AI Studio".into()),
                api_url: url.into(),
                api_key: None,
                protocol: Some(protocol.into()),
                max_tokens: None,
                thinking_mode: None,
            };
            let params = chat_review_params(&model).unwrap().unwrap();
            assert_eq!(params["max_tokens"], REVIEW_MAX_TOKENS, "{name} {url}");
            assert!(params.get("reasoning_effort").is_none());
            assert!(params.get("thinking").is_none());
            assert_eq!(params.pointer(json_path), Some(&format));
        }
        for (name, url, protocol, json_path, format) in [
            (
                "deepseek-flash",
                "https://proxy.invalid/v1",
                "openai-chat",
                None,
                Value::Null,
            ),
            (
                "deepseek-flash",
                "https://api.deepseek.com:444",
                "openai-chat",
                Some("/response_format/type"),
                json!("json_object"),
            ),
            (
                "deepseek-chat",
                "https://api.deepseek.com",
                "openai-chat",
                Some("/response_format/type"),
                json!("json_object"),
            ),
            (
                "unknown-model",
                "https://api.deepseek.com",
                "openai-chat",
                Some("/response_format/type"),
                json!("json_object"),
            ),
            (
                "gpt-custom",
                "https://api.openai.com/v1",
                "openai-chat",
                Some("/response_format/type"),
                json!("json_object"),
            ),
            (
                "local-model",
                "http://localhost:11434",
                "ollama-native",
                Some("/format"),
                json!("json"),
            ),
            (
                "claude-custom",
                "https://api.anthropic.com",
                "anthropic-messages",
                None,
                Value::Null,
            ),
        ] {
            let model = ResolvedModelConfig {
                network_mode: None,
                name: name.into(),
                provider: Some("DeepSeek".into()),
                api_url: url.into(),
                api_key: None,
                protocol: Some(protocol.into()),
                max_tokens: None,
                thinking_mode: None,
            };
            let params = chat_review_params(&model).unwrap().unwrap();
            assert_eq!(params["max_tokens"], 2048, "{name} {url} {protocol}");
            assert!(params.get("reasoning_effort").is_none());
            if let Some(pointer) = json_path {
                assert_eq!(params.pointer(pointer), Some(&format));
            } else {
                assert_eq!(params, json!({"max_tokens":2048}));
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
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            public_observation_context: json!({"mechanicalAuthority":false,"currentTaskState":{"summary":"人物说有记录，尚未证实。"}}),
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
        assert_eq!(request["max_tokens"], 2048);
        assert!(request.get("response_format").is_none());
        assert!(request["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains(READER_BOUNDARY));
        let review_input: Value =
            serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(
            review_input["publicObservationContext"]["currentTaskState"]["summary"],
            "人物说有记录，尚未证实。"
        );
        assert!(request.get("questions").is_none());
        assert_eq!(result.receipt["provider"], "CHAT");
        assert!(result.fallback.is_some());
        assert_eq!(result.audit.unwrap().input_tokens, Some(18));
    }

    #[test]
    fn rejected_opening_can_show_local_setup_without_reclassifying_or_retrying_review() {
        let db = crate::db::open_ephemeral_database().unwrap();
        db.execute(
            "INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'开场测试','TEMPLATE_JSON','{}')",
            [],
        )
        .unwrap();
        let raw = json!({"world":{"timeScale":"夜"},"initialState":{
            "location":"山门","task":"寻药","taskContext":"山门外有一张告示，内容尚未查看。"
        },"worldSecrets":["PRIVATE_ANSWER"]});
        db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'开场测试','TEMPLATE_JSON',?1)", [raw.to_string()]).unwrap();
        db.execute(
            "INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(1,1,'main','主线')",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO SimulationState(id,worldbookId,branchId,worldbookVersionId,currentScene,currentTask,currentTime) VALUES(1,1,1,1,'山门','寻药','夜')", []).unwrap();
        let setup = super::super::initial_public_setup::load(&db, 1, 1, Some(1), "山门", "寻药")
            .unwrap()
            .unwrap();
        let initial_changes: i64 = db
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap();
        for (kind, consistent, confidence, status) in [
            ("REPORTED_VIOLATION", false, 0.98, "200 OK"),
            ("LOW_CONFIDENCE", true, 0.86, "200 OK"),
            ("UNAVAILABLE", true, 0.99, "503 Service Unavailable"),
        ] {
            let verdict = json!({"consistent":consistent,"confidence":confidence,
                "violations": if consistent {json!([])} else {json!([{
                    "kind":"HARD_REQUIREMENT","evidence":"门就绝对打不开"}])}});
            let (mut model, server) = mock(
                status,
                json!({"choices":[{
                "message":{"content":verdict.to_string()},"finish_reason":"stop"}]}),
            );
            model.protocol = Some("openai-chat".into());
            let plan = MechanicalReviewPlan {
                authority: json!({}),
                public_observation_context: json!({}),
                grounding_context: None,
                fact_packet: None,
                source_bound: false,
                model,
                uses_jev: false,
                fallback: Some(fallback()),
            };
            let original = writer();
            let mut audit = NarrativeCallAudit::default();
            let checked =
                tauri::async_runtime::block_on(verify_prose(&paths(), plan, &original, &mut audit))
                    .unwrap();
            server.join().unwrap(); // Every case makes exactly one request.
            assert_eq!(checked.receipt["decisionKind"], kind);
            assert_eq!(checked.receipt["accepted"], false);
            let mut local = checked.fallback.unwrap();
            setup.present_fallback(&mut local).unwrap();
            assert_eq!(local.data["mechanicalFallback"]["review"], checked.receipt);
            assert!(local.data["prose"]
                .as_str()
                .unwrap()
                .contains("山门外有一张告示，内容尚未查看。"));
            assert!(!local.data.to_string().contains("银纹钥匙"));
            assert!(!local.data.to_string().contains("PRIVATE_ANSWER"));
            assert_eq!(
                local.data["stateProposal"],
                json!({"entities":[],"relations":[]})
            );
            assert_eq!(local.data["mechanicalFallback"]["actionCompleted"], false);
            assert_eq!(local.data["mechanicalFallback"]["objectiveEvidence"], false);
            assert_eq!(local.model_name, "local-mechanical-fallback");
            assert!(checked.notice.is_some());
            assert_eq!(original.raw_content, "original writer raw");
            assert_eq!(audit.observed_calls().as_array().unwrap().len(), 1);
            setup.validate_baseline(&db).unwrap();
        }
        assert_eq!(
            db.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            initial_changes
        );
    }

    #[test]
    fn chat_review_preserves_low_confidence_without_claiming_a_violation() {
        for (consistent, confidence, kind, local_fallback) in [
            (true, 0.86, "LOW_CONFIDENCE", true),
            (true, 0.90, "ACCEPTED", true),
            (false, 0.98, "REPORTED_VIOLATION", true),
            (true, 0.86, "LOW_CONFIDENCE", false),
        ] {
            let prose = if consistent {
                "风穿过窗边。"
            } else {
                "电量减少了两点。"
            };
            let verdict = json!({"consistent":consistent,"confidence":confidence,
                "violations":if consistent { json!([]) } else {
                    json!([{"kind":"RESOURCE","evidence":prose}])
                }, "hostDecisionKind":"MODEL_CANNOT_CHOOSE_THIS"});
            let raw = verdict.to_string();
            let (mut model, server) = mock(
                "200 OK",
                json!({"choices":[{
                "message":{"content":raw},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":18,"completion_tokens":8}}),
            );
            model.protocol = Some("openai-chat".into());
            let plan = MechanicalReviewPlan {
                authority: json!({}),
                public_observation_context: json!({}),
                grounding_context: None,
                fact_packet: None,
                source_bound: false,
                model,
                uses_jev: false,
                fallback: local_fallback.then(fallback),
            };
            let mut original = writer();
            original.data = json!({"prose":prose,"summary":"本轮观察"});
            let before = original.data.clone();
            let mut audit = NarrativeCallAudit::default();
            let reviewed =
                tauri::async_runtime::block_on(verify_prose(&paths(), plan, &original, &mut audit));
            server.join().unwrap(); // The mock also rejects a second request.
            assert_eq!(original.data, before);
            let calls = audit.observed_calls();
            assert_eq!(calls.as_array().unwrap().len(), 1);
            assert_eq!(calls[0]["response"], raw);
            if !local_fallback {
                assert_eq!(reviewed.err().unwrap(), "AI 旁白的事实核验信心不足，当前行动无法安全采用本地结果，本轮未保存；未自动重试模型");
                continue;
            }
            let result = reviewed.unwrap();
            assert_eq!(result.receipt["decisionKind"], kind);
            assert_eq!(result.receipt["probability"], confidence);
            assert_eq!(result.receipt["accepted"], kind == "ACCEPTED");
            if kind == "ACCEPTED" {
                assert!(result.fallback.is_none() && result.notice.is_none());
            } else {
                let local = result.fallback.unwrap();
                assert_eq!(local.data["mechanicalFallback"]["actionCompleted"], false);
                assert_eq!(local.data["mechanicalFallback"]["review"], result.receipt);
                assert_eq!(local.data["stateProposal"], fallback()["stateProposal"]);
                if kind == "LOW_CONFIDENCE" {
                    assert_eq!(result.notice.as_deref(), Some("AI 旁白的事实核验信心不足，已采用本地结果；没有执行未确认的行动，也未推进任务。"));
                } else {
                    assert!(result.notice.unwrap().starts_with("AI 旁白未通过事实验收"));
                }
                // 只有报告了具体违规才给玩家类别说明；信心不足不冒充发现了问题
                let expected: &[&str] = if kind == "REPORTED_VIOLATION" { &["旁白改动了数值或资源"] } else { &[] };
                assert_eq!(result.issues, expected);
                // Generation stores this same receipt in planning and carries
                // the host notice in progress; neither contains the raw verdict.
                let saved: Value =
                    serde_json::from_str(&json!({"mechanicalReview":result.receipt}).to_string())
                        .unwrap();
                assert_eq!(saved["mechanicalReview"]["decisionKind"], kind);
                assert!(saved["mechanicalReview"].get("violations").is_none());
            }
        }
    }

    #[test]
    fn accepted_review_does_not_replace_writer_or_claim_local_result() {
        let (model, server) = mock(
            "200 OK",
            json!({"model":"jev-mock-actual","answers":{"consistent":{"type":"noul","noul":0.98}}}),
        );
        let plan = MechanicalReviewPlan {
            authority: json!({}),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            public_observation_context: json!({}),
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
        assert_eq!(result.receipt["decisionKind"], "ACCEPTED");
        assert!(result.fallback.is_none());
        assert!(result.notice.is_none());
        assert!(result.audit.is_some());
    }

    #[test]
    fn incomplete_chat_review_keeps_reported_usage_without_becoming_a_verdict() {
        let partial = "{\"consistent\":";
        let (mut model, server) = mock(
            "200 OK",
            json!({"choices":[{
            "message":{"content":partial,"reasoning_content":"PRIVATE_REASONING"},
            "finish_reason":"length"}],"usage":{"prompt_tokens":83,"completion_tokens":2048}}),
        );
        model.protocol = Some("openai-chat".into());
        let plan = MechanicalReviewPlan {
            authority: json!({}),
            grounding_context: None,
            fact_packet: None,
            source_bound: false,
            public_observation_context: json!({}),
            model,
            uses_jev: false,
            fallback: Some(fallback()),
        };
        let mut audit = NarrativeCallAudit::default();
        let mut original = writer();
        original.skill_key = "story.narrative_writer".into();
        original.world_skill_module_key = Some("NARRATIVE_WRITER".into());
        let result =
            tauri::async_runtime::block_on(verify_prose(&paths(), plan, &original, &mut audit))
                .unwrap();
        server.join().unwrap();
        assert!(result.audit.is_none() && result.fallback.is_some());
        assert_eq!(result.receipt["accepted"], false);
        assert_eq!(result.receipt["decisionKind"], "UNAVAILABLE");
        assert!(result.receipt["probability"].is_null());
        let observed = audit.observed_calls();
        assert_eq!(observed.as_array().unwrap().len(), 1);
        assert_eq!(observed[0]["response"], partial);
        assert_eq!(observed[0]["inputTokens"], 83);
        assert_eq!(observed[0]["outputTokens"], 2048);
        assert_eq!(observed[0]["failure"], "PROVIDER_CALL_FAILED");
        assert!(observed[0]["failureDetail"]
            .as_str()
            .unwrap()
            .contains("OUTPUT_LIMIT"));
        assert!(!observed.to_string().contains("PRIVATE_REASONING"));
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

    fn source_packet() -> Value {
        json!({"version":1,"scope":{"worldbookId":3,"branchId":4},
            "request":{"playerInput":"只核对自己的记录，不操作设备。",
                "actionContract":{"kind":"FREE_INPUT"},"timeContract":{"mode":"PRESERVE","currentTime":"夜"}},
            "currentState":{"location":"山门","player":{"entityKey":"player","attributes":{"battery":56}},"inventory":[]},
            "authorizedChanges":{"effects":[],"selectedActionRules":[]},
            "authoredStatements":{},"publicObservations":{},"attributedHistory":{"records":[]},"playerIdentity":{}})
    }

    fn source_writer(prose: &str) -> RuntimeExecutionResult {
        let mut result = writer();
        result.skill_key = "story.narrative_writer".into();
        result.data = json!({"prose":prose,"summary":"核对记录，没有操作。","currentTime":"夜",
            "sourceSegments":{"prose":[{"text":prose,"sourceIds":["/currentState/player"]}],
                "summary":[{"text":"核对记录，没有操作。","sourceIds":[]}]}});
        result.raw_content = result.data.to_string();
        result
    }

    fn source_plan(mut model: ResolvedModelConfig) -> MechanicalReviewPlan {
        model.protocol = Some("openai-chat".into());
        let mut plan = MechanicalReviewPlan {
            authority: json!({}),
            public_observation_context: json!({}),
            grounding_context: None,
            fact_packet: Some(source_packet()),
            source_bound: false,
            model,
            uses_jev: false,
            fallback: Some(fallback()),
        };
        plan.enable_source_bound_review();
        plan
    }

    fn source_answers(rejection: Option<&str>) -> Value {
        json!({"answers":{
            "global":{"consistent":true,"confidence":0.97,"violations":[]},
            "prose_0":{"consistent":rejection.is_none(),"confidence":0.96,
                "violations":rejection.map(|text| vec![json!({"evidence":text,"reason":"当前玩家记录未授权该设备操作。"})]).unwrap_or_default()},
            "summary_0":{"consistent":true,"confidence":0.95,"violations":[]}}})
    }

    fn record_source_writer(audit: &mut NarrativeCallAudit, writer: &RuntimeExecutionResult) {
        let id = audit.begin(CallMetadata::decision(
            &source_plan(ResolvedModelConfig {
                network_mode: None,
                name: "writer".into(),
                provider: None,
                api_url: "unused".into(),
                api_key: None,
                protocol: None,
                max_tokens: None,
                thinking_mode: None,
            })
            .model,
            &writer.skill_key,
            "NARRATIVE_WRITER",
            "original writer prompt".into(),
        ));
        audit.response(
            id,
            &writer.raw_content,
            writer.input_tokens,
            writer.output_tokens,
            None,
        );
    }

    fn source_audit_rows(audit: &mut NarrativeCallAudit) -> Vec<Value> {
        let mut paths = paths();
        paths.database_path = std::env::temp_dir().join(format!(
            "yidian-source-review-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let empty = crate::db::open_ephemeral_database().unwrap();
        empty
            .execute("VACUUM INTO ?1", [paths.database_path.to_str().unwrap()])
            .unwrap();
        drop(empty);
        audit.flush(&paths, 3, 4, false).unwrap();
        let connection = Connection::open(&paths.database_path).unwrap();
        let rows = connection.prepare("SELECT skillKey,response,inputTokens,outputTokens,errorType,errorMessage FROM LlmCallLog ORDER BY id")
            .unwrap().query_map([], |row| Ok(json!({"skill":row.get::<_,String>(0)?,
                "raw":row.get::<_,Option<String>>(1)?,"input":row.get::<_,Option<i64>>(2)?,
                "output":row.get::<_,Option<i64>>(3)?,"error":row.get::<_,Option<String>>(4)?,
                "message":row.get::<_,Option<String>>(5)?}))).unwrap()
            .collect::<Result<Vec<_>,_>>().unwrap();
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM NarrativeNode", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(connection);
        std::fs::remove_file(paths.database_path).unwrap();
        rows
    }

    #[test]
    fn source_bound_acceptance_uses_one_chat_request_and_preserves_writer() {
        let answers = source_answers(None);
        let (model, server) = mock(
            "200 OK",
            json!({"choices":[{"message":{"content":answers.to_string()},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":41,"completion_tokens":19}}),
        );
        let original = source_writer("你的电量记录为56。");
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            source_plan(model),
            &original,
            &mut NarrativeCallAudit::default(),
        ))
        .unwrap();
        let request = server.join().unwrap();
        assert_eq!(request["max_tokens"], 8192);
        assert!(request.get("response_format").is_none());
        assert!(request.get("questions").is_none());
        let state: Value =
            serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(state["candidate"]["prose"], original.data["prose"]);
        assert_eq!(
            state["segments"][0]["sources"][0]["original"],
            source_packet()["currentState"]["player"]
        );
        assert!(result.fallback.is_none() && result.notice.is_none());
        assert_eq!(result.receipt["accepted"], true);
        assert_eq!(result.receipt["provider"], "CHAT");
        assert!(result.receipt["probability"].is_null());
        assert_eq!(result.receipt["minimumConfidenceGate"], 0.95);
        let review = result.audit.unwrap();
        assert_eq!(review.data["contract"], "SOURCE_BOUND_V1");
        assert_eq!(review.data["answers"], answers["answers"]);
        assert_eq!(review.raw_content, answers.to_string());
        assert_eq!(
            (review.input_tokens, review.output_tokens),
            (Some(41), Some(19))
        );
        assert_eq!(
            original.data,
            serde_json::from_str::<Value>(&original.raw_content).unwrap()
        );
    }

    #[test]
    fn source_bound_rejection_keeps_paid_raw_and_does_not_turn_it_into_task_evidence() {
        let original = source_writer("你启动了阀门。");
        let answers = source_answers(Some("你启动了阀门。"));
        let (model, server) = mock(
            "200 OK",
            json!({"choices":[{"message":{"content":answers.to_string()},"finish_reason":"stop"}]}),
        );
        let mut audit = NarrativeCallAudit::default();
        record_source_writer(&mut audit, &original);
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            source_plan(model),
            &original,
            &mut audit,
        ))
        .unwrap();
        server.join().unwrap();
        assert_eq!(result.receipt["accepted"], false);
        assert_eq!(result.receipt["minimumConfidenceGate"], 0.0);
        let local = result.fallback.unwrap();
        assert_eq!(local.data["mechanicalFallback"]["objectiveEvidence"], false);
        assert_eq!(
            local.data["stateProposal"],
            json!({"entities":[],"relations":[]})
        );
        assert!(!local.raw_content.contains("启动了阀门"));
        assert_eq!(result.audit.unwrap().raw_content, answers.to_string());
        let rows = source_audit_rows(&mut audit);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["raw"], original.raw_content);
        assert_eq!(rows[0]["error"], "NARRATIVE_MECHANICAL_REJECTED");
        assert_eq!(rows[1]["raw"], answers.to_string());
        assert!(rows[1]["input"].is_null() && rows[1]["output"].is_null());
    }

    #[test]
    fn source_bound_incomplete_coverage_fails_locally_without_a_review_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let model = ResolvedModelConfig {
            network_mode: None,
            name: "must-not-call".into(),
            provider: None,
            api_url: format!("http://{}", listener.local_addr().unwrap()),
            api_key: None,
            protocol: None,
            max_tokens: None,
            thinking_mode: None,
        };
        let mut original = source_writer("你的电量记录为56。");
        original.data["sourceSegments"]["prose"][0]["text"] = json!("你的电量记录");
        original.raw_content = original.data.to_string();
        let mut audit = NarrativeCallAudit::default();
        record_source_writer(&mut audit, &original);
        let result = tauri::async_runtime::block_on(verify_prose(
            &paths(),
            source_plan(model),
            &original,
            &mut audit,
        ))
        .unwrap();
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
        assert!(result.audit.is_none());
        assert!(result.receipt["minimumConfidenceGate"].is_null());
        assert!(result.notice.unwrap().contains("未能完成"));
        let rows = source_audit_rows(&mut audit);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["skill"], "story.narrative_writer");
        assert_eq!(rows[0]["raw"], original.raw_content);
    }

    #[test]
    fn source_bound_http_and_invalid_json_are_audited_once_without_retry() {
        for bad_json in [false, true] {
            let invalid = "{not valid review json";
            let (model, server) = mock(
                if bad_json {
                    "200 OK"
                } else {
                    "400 Bad Request"
                },
                if bad_json {
                    json!({"choices":[{"message":{"content":invalid},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":13,"completion_tokens":7}})
                } else {
                    json!({"error":{"message":"PROVIDER_PRIVATE_TEXT https://private.invalid/?key=DO_NOT_LOG"}})
                },
            );
            let mut audit = NarrativeCallAudit::default();
            let result = tauri::async_runtime::block_on(verify_prose(
                &paths(),
                source_plan(model),
                &source_writer("你的电量记录为56。"),
                &mut audit,
            ))
            .unwrap();
            let request = server.join().unwrap();
            assert_eq!(request["max_tokens"], 8192);
            assert!(result.audit.is_none() && result.fallback.is_some());
            assert!(result.receipt["minimumConfidenceGate"].is_null());
            let rows = source_audit_rows(&mut audit);
            assert_eq!(rows.len(), 1);
            if bad_json {
                assert_eq!(rows[0]["error"], "MODEL_JSON_INVALID");
                assert_eq!(rows[0]["raw"], invalid);
                assert_eq!(
                    (rows[0]["input"].clone(), rows[0]["output"].clone()),
                    (json!(13), json!(7))
                );
            } else {
                assert_eq!(rows[0]["error"], "PROVIDER_CALL_FAILED");
                assert!(
                    rows[0]["raw"].is_null()
                        && rows[0]["input"].is_null()
                        && rows[0]["output"].is_null()
                );
                assert!(rows[0]["message"].as_str().unwrap().contains("HTTP 400"));
                let serialized = serde_json::to_string(&rows).unwrap();
                assert!(!serialized.contains("DO_NOT_LOG"));
                assert!(!serialized.contains("PROVIDER_PRIVATE_TEXT"));
            }
        }
    }
}
