//! One source-bound CHAT review; never a retry or cascade from another provider.

use std::time::Instant;

use serde_json::{json, Value};

use crate::{
    app_state::AppPaths,
    llm::{call_openai_compatible_model, extract_json_payload, interactive_json_params},
    services::{
        narrative_call_audit::{CallFailure, CallMetadata, NarrativeCallAudit},
        world_runtime::RuntimeExecutionResult,
    },
};

use super::{
    super::source_bound::{accepted_chat_answers, chat_system},
    review_audit, MechanicalReviewPlan,
};

const MAX_REVIEW_REQUEST_BYTES: usize = 120_000;
// Provider adapters may add protocol fields or reframe messages. The bound
// below counts the real CHAT message strings (including JSON escaping), then
// leaves room for those fixed fields without truncating any source or question.
const ADAPTER_ENVELOPE_RESERVE_BYTES: usize = 1_024;

fn checked_review_messages(
    model_name: &str,
    system: &str,
    user: &str,
    params: &Option<Value>,
) -> Result<Vec<Value>, String> {
    let messages = vec![
        json!({"role":"system","content":system}),
        json!({"role":"user","content":user}),
    ];
    let mut envelope = match params {
        None => serde_json::Map::new(),
        Some(Value::Object(params)) => params.clone(),
        Some(_) => return Err("来源核验参数必须是对象".into()),
    };
    envelope.insert("model".into(), json!(model_name));
    envelope.insert("messages".into(), json!(messages));
    envelope.insert("stream".into(), json!(false));
    let bytes = serde_json::to_vec(&Value::Object(envelope))
        .map_err(|_| "来源核验完整 CHAT 请求无法序列化")?
        .len();
    if bytes > MAX_REVIEW_REQUEST_BYTES - ADAPTER_ENVELOPE_RESERVE_BYTES {
        return Err(
            "来源核验完整 CHAT 请求超出120000字节预算，未调用模型、未截断来源或问题".into(),
        );
    }
    Ok(messages)
}

pub(super) async fn call_review(
    paths: &AppPaths,
    plan: &MechanicalReviewPlan,
    state: Value,
    questions: Value,
    audit: &mut NarrativeCallAudit,
) -> Result<(bool, f64, RuntimeExecutionResult), String> {
    let started = Instant::now();
    let system = chat_system(&questions);
    let user = state.to_string();
    let params = interactive_json_params(&plan.model, Some(json!({"max_tokens":8192})), 8192)?;
    let messages = checked_review_messages(&plan.model.name, &system, &user, &params)?;
    let attempt = audit.begin(CallMetadata::decision(
        &plan.model,
        "narrative.mechanical_review",
        "NARRATIVE_MECHANICAL_REVIEW",
        format!("{system}\n\n{user}"),
    ));
    let result =
        call_openai_compatible_model(&plan.model, messages, params, &paths.encryption_key_path)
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
    let (accepted, minimum_confidence_gate) = accepted_chat_answers(&data, &state, &questions)
        .map_err(|error| {
            audit.fail(attempt, CallFailure::Output);
            error
        })?;
    let receipt = json!({
        "contract":"SOURCE_BOUND_V1",
        "accepted":accepted,
        "minimumConfidenceGate":minimum_confidence_gate,
        "answers":data["answers"],
    });
    Ok((
        accepted,
        minimum_confidence_gate,
        review_audit(
            &plan.model,
            receipt,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_budget_counts_escaped_message_strings_not_only_source_json() {
        let state = json!({"original":"\n\"".repeat(25_000)});
        let user = state.to_string();
        assert!(user.len() < MAX_REVIEW_REQUEST_BYTES);
        let result = checked_review_messages("text-model", "检查完整来源。", &user, &None);
        assert!(result.is_err());
        assert_eq!(state["original"], "\n\"".repeat(25_000));
        assert_eq!(user, state.to_string());
    }

    #[test]
    fn review_budget_includes_system_model_params_and_exact_byte_boundary() {
        let system = "每个问题及完整来源均须保留。";
        let params = Some(json!({"max_tokens":8192,"response_format":{"type":"json_object"}}));
        let empty = json!({"model":"text-model","stream":false,"max_tokens":8192,
            "response_format":{"type":"json_object"},"messages":[
                {"role":"system","content":system},{"role":"user","content":""}]});
        let available = MAX_REVIEW_REQUEST_BYTES
            - ADAPTER_ENVELOPE_RESERVE_BYTES
            - serde_json::to_vec(&empty).unwrap().len();
        let user = "x".repeat(available);
        let messages = checked_review_messages("text-model", system, &user, &params).unwrap();
        let mut envelope = empty;
        envelope["messages"] = json!(messages);
        assert_eq!(
            serde_json::to_vec(&envelope).unwrap().len() + ADAPTER_ENVELOPE_RESERVE_BYTES,
            MAX_REVIEW_REQUEST_BYTES
        );
        assert_eq!(messages[0]["content"], system);
        assert_eq!(messages[1]["content"], user);
        assert!(
            checked_review_messages("text-model", system, &(user.clone() + "x"), &params).is_err()
        );
        assert!(checked_review_messages("longer-model-name", system, &user, &params).is_err());
        assert!(checked_review_messages(
            "text-model",
            &(system.to_owned() + "额外问题"),
            &user,
            &params
        )
        .is_err());
        let larger_params = Some(
            json!({"max_tokens":8192,"response_format":{"type":"json_object"},"thinking":{"type":"enabled"}}),
        );
        assert!(checked_review_messages("text-model", system, &user, &larger_params).is_err());
    }
}
