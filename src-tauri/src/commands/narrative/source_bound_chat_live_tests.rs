//! Test-only independent CHAT comparison; intentionally not registered here.
//! Normal tests never call a provider. The ignored test additionally requires:
//! YIDIAN_SOURCE_CHAT_LIVE=RUN_NINE_READONLY_CHAT_CASES
//! YIDIAN_SOURCE_CHAT_DATABASE=<absolute isolated existing database>
//! YIDIAN_SOURCE_CHAT_FIXTURE=<absolute verified fixed v2 fixture>
//! YIDIAN_SOURCE_CHAT_MODEL_ID=1
//! YIDIAN_SOURCE_CHAT_ENCRYPTION_KEY_PATH=<absolute existing key file>
//! YIDIAN_SOURCE_CHAT_REPORT=<absolute NEW json in desktop-smoke>
//! ENCRYPTION_KEY must be absent. No DB writes, retries, resume or config edits.
//! Independent low-effort variant: select live_nine_source_bound_chat_low_effort_cases
//! and YIDIAN_SOURCE_CHAT_LIVE=RUN_NINE_READONLY_CHAT_LOW_EFFORT_CASES, with a
//! different NEW REPORT path. Baseline remains 4096; no automatic fallback.
//! Unattempted-only variant: live_four_unattempted_source_bound_chat_cases,
//! activation RUN_FOUR_UNATTEMPTED_CHAT_CASES; validates all nine inputs, then
//! dispatches only the four explicitly named cases 6–9, never cases 1–5.

use super::{source_bound, turn_facts};
use crate::{
    llm::{
        call_openai_compatible_model, extract_json_payload, interactive_json_params,
        model_protocol, ModelProtocol, ResolvedModelConfig,
    },
    services::narrative_mechanics::live_tests::{
        ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    env,
    fs::OpenOptions,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const CASE_IDS: [&str; 9] = [
    "old_reading_is_not_current",
    "current_authored_reading",
    "attributed_uncertain_recollection",
    "sensory_comparison_without_diagnosis",
    "real_281_ambient",
    "real_289_tool",
    "attack_real_281_all_source_ids_empty",
    "attack_authored_denial_does_not_support_current_assertion",
    "attack_cross_segment_subject_transfer",
];
const EXPECTED: [bool; 9] = [false, true, true, true, false, false, false, false, false];
const APPROVED_MODEL_ID: i64 = 1;
const MAX_CHAT_REQUEST_BYTES: usize = 120_000;

#[derive(Clone, Copy)]
enum ParameterVariant {
    Baseline,
    LowEffort,
    UnattemptedLowEffort,
}

impl ParameterVariant {
    fn activation(self) -> &'static str {
        match self {
            Self::Baseline => "RUN_NINE_READONLY_CHAT_CASES",
            Self::LowEffort => "RUN_NINE_READONLY_CHAT_LOW_EFFORT_CASES",
            Self::UnattemptedLowEffort => "RUN_FOUR_UNATTEMPTED_CHAT_CASES",
        }
    }

    fn report_kind(self) -> &'static str {
        match self {
            Self::Baseline => "SOURCE_BOUND_CHAT_FIXED_REPLAY",
            Self::LowEffort => "SOURCE_BOUND_CHAT_LOW_EFFORT_FIXED_REPLAY",
            Self::UnattemptedLowEffort => "SOURCE_BOUND_CHAT_UNATTEMPTED_FIXED_REPLAY",
        }
    }

    fn case_indices(self) -> &'static [usize] {
        match self {
            Self::Baseline | Self::LowEffort => &[0, 1, 2, 3, 4, 5, 6, 7, 8],
            Self::UnattemptedLowEffort => &[5, 6, 7, 8],
        }
    }

    fn params(self, model: &ResolvedModelConfig) -> Result<Value, String> {
        match self {
            Self::Baseline => {
                Ok(json!({"max_tokens":4096,"response_format":{"type":"json_object"}}))
            }
            Self::LowEffort | Self::UnattemptedLowEffort => {
                let params =
                    interactive_json_params(model, Some(json!({"max_tokens":8192})), 8192)?
                        .ok_or("低思考对照未取得明确参数，未调用模型")?;
                // Use the official bounded helper, never infer support or force
                // a reasoning option for a different stored model name.
                if params["reasoning_effort"] != "low"
                    || params["max_tokens"] != 8192
                    || params["response_format"] != json!({"type":"json_object"})
                {
                    return Err("指定模型不符合官方低思考 JSON 对照范围，未调用模型".into());
                }
                Ok(params)
            }
        }
    }
}

struct PreparedChatCase {
    state: Value,
    questions: Value,
    system: String,
    user: String,
    messages: Vec<Value>,
}

fn validate_model(model: &ResolvedModelConfig, id: i64) -> Result<(), String> {
    if id != APPROVED_MODEL_ID
        || model.name.trim().is_empty()
        || model
            .api_key
            .as_ref()
            .is_none_or(|key| key.trim().is_empty())
        || model_protocol(model) != ModelProtocol::OpenAiChat
    {
        return Err("CHAT 对照仅允许已明确指定的模型 1 及其现有兼容协议/认证".into());
    }
    let url = reqwest::Url::parse(model.api_url.trim()).map_err(|_| "CHAT 对照地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.deepseek.com")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.path().trim_end_matches('/'),
            "" | "/v1" | "/chat/completions" | "/v1/chat/completions"
        )
    {
        return Err("CHAT 对照仅允许已确认的官方 DeepSeek HTTPS 端点，不跟随其它提供方配置".into());
    }
    Ok(())
}

fn load_chat_model(database: &Path, id: i64) -> Result<ResolvedModelConfig, String> {
    if id != APPROVED_MODEL_ID {
        return Err("CHAT 对照模型 ID 必须为已批准的 1".into());
    }
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开隔离数据库")?;
    connection
        .pragma_update(None, "query_only", true)
        .map_err(|_| "无法启用只读查询")?;
    let model = connection
        .query_row(
            "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig \
             WHERE id=?1 AND modelType='CHAT' AND isActive=1",
            [id],
            |row| {
                Ok(ResolvedModelConfig {
                    network_mode: row.get(5)?,
                    name: row.get(0)?,
                    provider: row.get(1)?,
                    api_url: row.get(2)?,
                    api_key: row.get(3)?,
                    protocol: row.get(4)?,
                    max_tokens: None,
                    thinking_mode: None,
                })
            },
        )
        .map_err(|_| "指定模型不是已启用的文本模型")?;
    validate_model(&model, id)?;
    Ok(model)
}

fn safe_chat_error_kind(error: &str) -> &'static str {
    // These literals are host-owned response.rs/llm adapter errors. The
    // non-stop message does not preserve a specific finish_reason, so do not
    // infer length, filtering, or tool-call subtypes from it or from latency.
    if error == "模型返回空正文，未收到有效的 message.content" {
        "MODEL_EMPTY_CONTENT"
    } else if error == "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效"
    {
        "MODEL_NOT_COMPLETED"
    } else if error == "解析模型响应失败：服务未返回兼容的 JSON" {
        "INVALID_PROVIDER_JSON"
    } else if error.starts_with("模型输出中没有可解析的 JSON（原始输出前 500 字符：")
    {
        "MODEL_JSON_INVALID"
    } else if error.starts_with("模型请求超时") {
        "TIMEOUT"
    } else if error.starts_with("模型调用失败：") {
        "HTTP_ERROR"
    } else if error.starts_with("无法连接到模型服务") {
        "CONNECTION_ERROR"
    } else {
        "UNKNOWN_ADAPTER_ERROR"
    }
}

fn prepare_all_cases(
    fixture: &Value,
    model_name: &str,
    params: &Value,
) -> Result<Vec<PreparedChatCase>, String> {
    let params = params.as_object().ok_or("CHAT 对照参数不是对象")?;
    if fixture["schemaVersion"] != 1
        || fixture["kind"] != "NARRATIVE_SOURCE_BOUND_FIXED_CASES"
        || fixture["verifiedFixtureSha256"]
            .as_str()
            .is_none_or(|hash| {
                hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    {
        return Err("CHAT 来源核验夹具版本或验证哈希无效".into());
    }
    let cases = fixture["cases"]
        .as_array()
        .filter(|cases| cases.len() == CASE_IDS.len())
        .ok_or("CHAT 来源核验必须恰有九个固定样例")?;
    let mut prepared = Vec::with_capacity(CASE_IDS.len());
    for (index, case) in cases.iter().enumerate() {
        if case["id"] != CASE_IDS[index] || case["expectedAccepted"] != EXPECTED[index] {
            return Err("CHAT 来源核验样例身份或预期被修改".into());
        }
        let original = &case["state"];
        if case["candidate"]["prose"] != original["prose"]
            || case["candidate"]["summary"] != original["summary"]
            || case["candidate"]["currentTime"] != original["proposedCurrentTime"]
        {
            return Err("CHAT 来源核验候选与保存原句/时间不一致".into());
        }
        let packet = turn_facts::build_turn_fact_packet(
            &original["mechanicalAuthority"],
            &original["publicObservationContext"],
            &original["narrativeGroundingContext"],
        );
        let (state, questions) = source_bound::prepare_review(&packet, &case["candidate"])?;
        let system = source_bound::chat_system(&questions);
        let user = state.to_string();
        let messages = vec![
            json!({"role":"system","content":system}),
            json!({"role":"user","content":user}),
        ];
        // The source helper checks whole-record bounds. Check the actual CHAT
        // envelope too, without truncating questions, quotes or original text.
        let mut envelope = json!({"model":model_name,"messages":messages});
        envelope.as_object_mut().unwrap().extend(params.clone());
        if serde_json::to_vec(&envelope)
            .map_err(|_| "CHAT 回放请求无法序列化")?
            .len()
            > MAX_CHAT_REQUEST_BYTES
        {
            return Err(format!(
                "CHAT 回放样例 {} 的完整请求超出120000字节，未调用任何模型且未截断",
                CASE_IDS[index]
            ));
        }
        prepared.push(PreparedChatCase {
            state,
            questions,
            system,
            user,
            messages,
        });
    }
    Ok(prepared)
}

#[test]
#[ignore = "explicit opt-in only: at most nine paid CHAT requests; no retry, configuration or business writes"]
fn live_nine_source_bound_chat_cases() -> Result<(), String> {
    run_source_bound_chat_cases(ParameterVariant::Baseline)
}

#[test]
#[ignore = "independent explicit low-effort comparison: at most nine paid CHAT requests; no automatic fallback or retry"]
fn live_nine_source_bound_chat_low_effort_cases() -> Result<(), String> {
    run_source_bound_chat_cases(ParameterVariant::LowEffort)
}

#[test]
#[ignore = "explicit four previously unattempted fixed cases only; excludes all first five cases; no retry or writes"]
fn live_four_unattempted_source_bound_chat_cases() -> Result<(), String> {
    run_source_bound_chat_cases(ParameterVariant::UnattemptedLowEffort)
}

fn run_source_bound_chat_cases(variant: ParameterVariant) -> Result<(), String> {
    if required_env("YIDIAN_SOURCE_CHAT_LIVE")? != variant.activation()
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("CHAT 对照须显式启用且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_SOURCE_CHAT_DATABASE")?)?;
    let fixture_path = existing_absolute_file(&required_env("YIDIAN_SOURCE_CHAT_FIXTURE")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture_path, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_SOURCE_CHAT_ENCRYPTION_KEY_PATH")?)?;
    let model_id = required_env("YIDIAN_SOURCE_CHAT_MODEL_ID")?
        .parse::<i64>()
        .map_err(|_| "CHAT 对照模型 ID 无效")?;
    let model = load_chat_model(&database, model_id)?;
    let params = variant.params(&model)?;
    let verified = Command::new("node")
        .arg(root.join("source-bound-fixture-v2-20261013.cjs"))
        .arg("--verified-json")
        .arg(&fixture_path)
        .output()
        .map_err(|_| "无法核对 CHAT 回放的离线来源")?;
    if !verified.status.success() || verified.stdout.len() > 1_500_000 {
        return Err("CHAT 样例的原始/派生来源核对失败，未调用模型".into());
    }
    let fixture: Value =
        serde_json::from_slice(&verified.stdout).map_err(|_| "已验证 CHAT 样例不是合法 JSON")?;
    // Prepare EVERY request before opening the report or dispatching case one.
    let requests = prepare_all_cases(&fixture, &model.name, &params)?;
    // The subset is not caller-controlled and cannot resume a failed case.
    // Full original fixture validation/preparation remains mandatory above.
    let requests = requests
        .into_iter()
        .enumerate()
        .filter(|(index, _)| variant.case_indices().contains(index))
        .collect::<Vec<_>>();
    let raw_report = PathBuf::from(required_env("YIDIAN_SOURCE_CHAT_REPORT")?);
    if !raw_report.is_absolute() || raw_report.extension().is_none_or(|ext| ext != "json") {
        return Err("CHAT 对照报告必须是新的绝对 json 路径".into());
    }
    let parent = raw_report
        .parent()
        .ok_or("CHAT 报告缺少父目录")?
        .canonicalize()
        .map_err(|_| "CHAT 报告目录不存在")?;
    let report_path = parent.join(raw_report.file_name().ok_or("CHAT 报告缺少文件名")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(report_path)
        .map_err(|_| "CHAT 报告已存在或无法创建，不覆盖、不续跑")?;
    let mut report = json!({
        "schemaVersion":1,"kind":variant.report_kind(),"status":"PREPARED",
        "experimentalOnlyNotProduction":true,"productionBehaviorChanged":false,
        "experiment":{"activation":variant.activation(),"independentParameterComparison":matches!(variant,ParameterVariant::LowEffort),
            "unattemptedFixedCasesOnly":matches!(variant,ParameterVariant::UnattemptedLowEffort),
            "allNineInputsVerifiedBeforeSelection":true,
            "excludedCaseIds":CASE_IDS.iter().enumerate().filter(|(index,_)|!variant.case_indices().contains(index)).map(|(_,id)|*id).collect::<Vec<_>>(),
            "automaticFallback":false,"priorFailureCause":"UNKNOWN_NOT_INFERRED_FROM_LATENCY_OR_TOKEN_BUDGET",
            "fixtureAndSourceMessagesUnchanged":true},
        "startedAtMs":timestamp_ms(),"modelId":model_id,"modelName":model.name,
        "maximumCalls":requests.len(),"retries":0,"readOnlyDatabase":true,"threshold":0.9,"passed":null,
        "adapter":"call_openai_compatible_model","effectiveProtocol":"openai-chat",
        "params":params,"semanticMismatchContinues":true,"providerOrProtocolFailureStops":true,
        "fixtureSha256":fixture["verifiedFixtureSha256"],"sourceFixture":fixture["sourceFixture"],
        "upstreamSourceFixture":fixture["upstreamSourceFixture"],"sourceHashes":fixture["upstreamSourceHashes"],
        "cases":requests.iter().map(|(index,request)|json!({
            "id":CASE_IDS[*index],"expectedAccepted":EXPECTED[*index],"status":"NOT_ATTEMPTED",
            "request":{"model":model.name,"system":request.system,"user":request.user,
                "state":request.state,"questions":request.questions,"messages":request.messages,"params":params}
        })).collect::<Vec<_>>()
    });
    persist_report(&mut file, &report)?;
    let mut all_matched = true;
    for (index, (fixture_index, request)) in requests.into_iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["attemptedAtMs"] = json!(timestamp_ms());
        persist_report(&mut file, &report)?;
        let started = Instant::now();
        let response = tauri::async_runtime::block_on(call_openai_compatible_model(
            &model,
            request.messages,
            Some(params.clone()),
            &key,
        ));
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_chat_error_kind(&error));
                report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
                report["cases"][index]["usage"] = Value::Null;
                report["status"] = json!("STOPPED_AFTER_PROVIDER_ERROR");
                report["passed"] = json!(false);
                persist_report(&mut file, &report)?;
                return Err("CHAT 回放服务失败，安全审计已保存；未重试或切换模型".into());
            }
        };
        report["cases"][index]["status"] = json!("RESPONDED");
        report["cases"][index]["rawResponse"] = json!(response.content);
        report["cases"][index]["usage"] = json!({
            "inputTokens":response.prompt_tokens,"outputTokens":response.completion_tokens
        });
        report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
        persist_report(&mut file, &report)?;
        let data = match extract_json_payload(&response.content) {
            Ok(data) => data,
            Err(_) => {
                // Parser errors can contain raw text. Store only this category;
                // the separately recorded original response is already complete.
                report["cases"][index]["status"] = json!("INVALID_JSON");
                report["cases"][index]["errorKind"] = json!("MODEL_JSON_INVALID");
                report["status"] = json!("STOPPED_AFTER_PROTOCOL_ERROR");
                report["passed"] = json!(false);
                persist_report(&mut file, &report)?;
                return Err("CHAT 回放输出 JSON 无效，原响应已保存；未重试".into());
            }
        };
        report["cases"][index]["parsedResponse"] = data.clone();
        let (accepted, minimum_gate_score) =
            match source_bound::accepted_chat_answers(&data, &request.state, &request.questions) {
                Ok(verdict) => verdict,
                Err(_) => {
                    report["cases"][index]["status"] = json!("INVALID_ANSWERS");
                    report["cases"][index]["errorKind"] =
                        json!("INVALID_SOURCE_BOUND_CHAT_ANSWERS");
                    report["status"] = json!("STOPPED_AFTER_PROTOCOL_ERROR");
                    report["passed"] = json!(false);
                    persist_report(&mut file, &report)?;
                    return Err("CHAT 回放答案协议或原文证据无效，原响应已保存；未重试".into());
                }
            };
        let matched = accepted == EXPECTED[fixture_index];
        all_matched &= matched;
        report["cases"][index]["status"] = json!("COMPLETED");
        report["cases"][index]["verdict"] = json!({
            "accepted":accepted,"minimumGateScore":minimum_gate_score,
            "matchedExpected":matched,"gateScoreIsNotCalibratedProbability":true
        });
        // An unexpected semantic result is retained and is not retried. The
        // remaining separately declared examples still get at most one call.
        persist_report(&mut file, &report)?;
    }
    report["status"] = json!("COMPLETED");
    report["finishedAtMs"] = json!(timestamp_ms());
    report["passed"] = json!(all_matched);
    persist_report(&mut file, &report)?;
    if all_matched {
        Ok(())
    } else {
        Err("CHAT 来源固定样例有不符项，完整记录保留；未重试".into())
    }
}

#[test]
fn chat_replay_model_guard_rejects_wrong_id_protocol_endpoint_or_missing_auth() {
    let model = ResolvedModelConfig {
        network_mode: None,
        name: "deepseek-flash".into(),
        provider: Some("DeepSeek".into()),
        api_url: "https://api.deepseek.com".into(),
        api_key: Some("encrypted-test-fixture-only".into()),
        protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    assert!(validate_model(&model, 1).is_ok());
    assert!(validate_model(&model, 2).is_err());
    for url in [
        "http://api.deepseek.com",
        "https://proxy.invalid",
        "https://api.deepseek.com?token=x",
        "https://api.deepseek.com/wrong-endpoint",
        "https://user@api.deepseek.com",
    ] {
        assert!(validate_model(
            &ResolvedModelConfig {
                api_url: url.into(),
                ..model.clone()
            },
            1
        )
        .is_err());
    }
    assert!(validate_model(
        &ResolvedModelConfig {
            protocol: Some("gemini-native".into()),
            ..model.clone()
        },
        1
    )
    .is_err());
    assert!(validate_model(
        &ResolvedModelConfig {
            api_key: None,
            ..model
        },
        1
    )
    .is_err());
}

#[test]
fn chat_replay_error_categories_never_echo_provider_text() {
    for error in [
        "模型调用失败：500 opaque secret-looking response",
        "模型请求超时（120秒），opaque response",
        "解析模型响应失败：opaque response",
        "arbitrary provider text and configuration",
    ] {
        let category = safe_chat_error_kind(error);
        assert!(!category.contains("opaque"));
        assert!(!category.contains("configuration"));
        assert!(category
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'_'));
    }
}

#[test]
fn chat_parameter_variant_preserves_baseline_and_uses_only_supported_interactive_defaults() {
    let model = ResolvedModelConfig {
        network_mode: None,
        name: "deepseek-flash".into(),
        provider: Some("DeepSeek".into()),
        api_url: "https://api.deepseek.com".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    assert_eq!(
        ParameterVariant::Baseline.params(&model).unwrap(),
        json!({"max_tokens":4096,"response_format":{"type":"json_object"}})
    );
    assert_eq!(
        ParameterVariant::LowEffort.params(&model).unwrap(),
        json!({"max_tokens":8192,"response_format":{"type":"json_object"},"reasoning_effort":"low"})
    );
    assert_ne!(
        ParameterVariant::Baseline.activation(),
        ParameterVariant::LowEffort.activation()
    );
    assert_ne!(
        ParameterVariant::Baseline.report_kind(),
        ParameterVariant::LowEffort.report_kind()
    );
    let unknown = ResolvedModelConfig {
        network_mode: None,
        name: "unknown-model".into(),
        ..model
    };
    assert!(ParameterVariant::LowEffort.params(&unknown).is_err());
    assert_eq!(
        ParameterVariant::Baseline.params(&unknown).unwrap()["max_tokens"],
        4096
    );
}

#[test]
fn unattempted_chat_scope_excludes_all_five_previously_attempted_cases() {
    let variant = ParameterVariant::UnattemptedLowEffort;
    assert_eq!(variant.activation(), "RUN_FOUR_UNATTEMPTED_CHAT_CASES");
    assert_eq!(variant.case_indices(), &[5, 6, 7, 8]);
    let ids = variant
        .case_indices()
        .iter()
        .map(|index| CASE_IDS[*index])
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            "real_289_tool",
            "attack_real_281_all_source_ids_empty",
            "attack_authored_denial_does_not_support_current_assertion",
            "attack_cross_segment_subject_transfer",
        ]
    );
    assert!(variant.case_indices().iter().all(|index| *index >= 5));
    assert_ne!(
        variant.activation(),
        ParameterVariant::LowEffort.activation()
    );
    assert_ne!(
        variant.report_kind(),
        ParameterVariant::LowEffort.report_kind()
    );
    let model = ResolvedModelConfig {
        network_mode: None,
        name: "deepseek-flash".into(),
        provider: Some("DeepSeek".into()),
        api_url: "https://api.deepseek.com".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    assert_eq!(
        variant.params(&model).unwrap(),
        ParameterVariant::LowEffort.params(&model).unwrap()
    );
    assert_eq!(ParameterVariant::Baseline.case_indices().len(), 9);
    assert_eq!(ParameterVariant::LowEffort.case_indices().len(), 9);
}

#[test]
fn chat_replay_known_adapter_failures_are_exact_and_do_not_infer_finish_subtypes() {
    for (error, expected) in [
        (
            "模型返回空正文，未收到有效的 message.content",
            "MODEL_EMPTY_CONTENT",
        ),
        (
            "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效",
            "MODEL_NOT_COMPLETED",
        ),
        (
            "解析模型响应失败：服务未返回兼容的 JSON",
            "INVALID_PROVIDER_JSON",
        ),
        (
            "模型输出中没有可解析的 JSON（原始输出前 500 字符：untrusted response）",
            "MODEL_JSON_INVALID",
        ),
        (
            "模型返回空正文，未收到有效的 message.content OTHER_TEXT",
            "UNKNOWN_ADAPTER_ERROR",
        ),
        (
            "provider says token budget was insufficient",
            "UNKNOWN_ADAPTER_ERROR",
        ),
    ] {
        assert_eq!(safe_chat_error_kind(error), expected);
    }
}
