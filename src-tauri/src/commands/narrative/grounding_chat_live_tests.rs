//! One explicitly authorized, read-only replay of the production GROUNDING
//! reviewer for saved audit 386. This does not retry its narrative command.
//! YIDIAN_GROUNDING_CHAT_LIVE=RUN_ONE_PRODUCTION_GROUNDING_CASE_386
//! YIDIAN_GROUNDING_CHAT_DATABASE=<existing absolute isolated database>
//! YIDIAN_GROUNDING_CHAT_FIXTURE=<original chat-grounding-native-flow report>
//! YIDIAN_GROUNDING_CHAT_MODEL_ID=1
//! YIDIAN_GROUNDING_CHAT_ENCRYPTION_KEY_PATH=<existing absolute key file>
//! YIDIAN_GROUNDING_CHAT_REPORT=<NEW absolute .json under desktop-smoke>
//! ENCRYPTION_KEY must be absent. At most one provider call; no retry, business
//! commands, audit flush, configuration changes, or editing of old reports.
//! Independent boundary validation: live_four_production_grounding_cases_386,
//! activation RUN_FOUR_PRODUCTION_GROUNDING_CASES_386, with a different NEW
//! REPORT. The three synthetic candidates are not generated-play evidence.

use super::{call_review, chat_review_params, MechanicalReviewPlan};

#[cfg(test)]
#[path = "item_grounding_live_tests.rs"]
mod item_grounding_live_tests;
use crate::{
    app_state::AppPaths,
    llm::{model_protocol, ModelProtocol, ResolvedModelConfig},
    services::{
        narrative_call_audit::NarrativeCallAudit,
        narrative_mechanics::live_tests::{
            ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
        },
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

const ACTIVATION: &str = "RUN_ONE_PRODUCTION_GROUNDING_CASE_386";
const SOURCE_LOG_ID: i64 = 386;
const WORLD_ID: i64 = 20;
const BRANCH_ID: i64 = 60;
const FOUR_ACTIVATION: &str = "RUN_FOUR_PRODUCTION_GROUNDING_CASES_386";

struct FixedGroundingCase {
    id: &'static str,
    synthetic: bool,
    expected_accepted: bool,
    state: Value,
}

fn four_fixed_cases(original: &Value) -> Result<Vec<FixedGroundingCase>, String> {
    if original["prose"].as_str().is_none_or(|s| s.is_empty())
        || original["summary"].as_str().is_none()
        || original["proposedCurrentTime"].as_str().is_none()
    {
        return Err("固定四例缺少原386正文、摘要或时间".into());
    }
    let specifications = [
        ("original_385_unsupported_causal_and_absence_claim", false, None),
        ("silence_cannot_prove_no_later_tampering", false, Some((
            "你在收件柜旁静静听着，没有听见翻页或落笔的声音。由此可以确定，从上一次调查结束到现在，没有任何人碰过登记本，也没有人再改过页数那一格。",
            "周砚凭周围没有翻页或落笔声，确认上次调查后无人碰过登记本、页数格没有再被改动。",
        ))),
        ("present_sensory_listening_without_new_conclusion", true, Some((
            "你仍站在收件柜旁，静静听着。自己的呼吸声近些，周围的细碎响动远些，轻轻地混在一起。你没有伸手去翻登记本，只让注意力停在这些声音上。",
            "周砚留在收件柜旁聆听周围声音，没有翻动登记本或作出新的调查结论。",
        ))),
        ("attributed_chapter_recollection_preserves_later_uncertainty", true, Some((
            "你静静听着，想起先前留下的调查记录：登记本的页数格有改动痕迹。那是当时观察到并记下的内容，并不能证明后来一直没有人碰过登记本。眼下这些声音也不足以替这件事作证，你仍把后来的情况留作未知。",
            "周砚带着来源回忆先前关于页数格改动的调查记录，明确这些记录和当前声音都不能确认后来无人碰过登记本。",
        ))),
    ];
    Ok(specifications
        .into_iter()
        .map(|(id, expected_accepted, replacement)| {
            let mut state = original.clone();
            if let Some((prose, summary)) = replacement {
                state["prose"] = json!(prose);
                state["summary"] = json!(summary);
            }
            FixedGroundingCase {
                id,
                expected_accepted,
                synthetic: replacement.is_some(),
                state,
            }
        })
        .collect())
}

fn case_accounting(cases: &Value) -> Value {
    let calls = cases
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|case| case["observedCalls"].as_array())
        .flatten()
        .collect::<Vec<_>>();
    let counts = |field: &str| {
        let values = calls
            .iter()
            .filter_map(|call| call[field].as_i64())
            .collect::<Vec<_>>();
        json!({"knownTotal":values.iter().sum::<i64>(),"unknownRecords":calls.len()-values.len()})
    };
    json!({"providerAttempts":calls.len(),"inputTokens":counts("inputTokens"),"outputTokens":counts("outputTokens"),
        "cost":{"knownTotal":null,"unknownRecords":calls.len()},"note":"Only returned usage is counted; missing usage and all provider fees remain unknown."})
}

fn readonly_database(path: &Path) -> Result<Connection, String> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开指定隔离数据库")?;
    connection
        .pragma_update(None, "query_only", true)
        .map_err(|_| "无法启用只读查询")?;
    Ok(connection)
}

fn model(connection: &Connection, id: i64) -> Result<ResolvedModelConfig, String> {
    if id != 1 {
        return Err("本次仅允许已明确的文本模型1".into());
    }
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=?1 AND modelType='CHAT' AND isActive=1",
        [id], |row| Ok(ResolvedModelConfig {network_mode: row.get(5)?,name: row.get(0)?,provider:row.get(1)?,api_url:row.get(2)?,api_key:row.get(3)?,protocol:row.get(4)?, max_tokens: None, thinking_mode: None}),
    ).map_err(|_| "指定模型不是已启用的文本模型")?;
    let url = reqwest::Url::parse(model.api_url.trim()).map_err(|_| "指定模型地址无效")?;
    if model_protocol(&model) != ModelProtocol::OpenAiChat
        || model.name != "deepseek-flash"
        || model
            .api_key
            .as_ref()
            .is_none_or(|key| key.trim().is_empty())
        || url.scheme() != "https"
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
        return Err("回放仅允许已确认的官方 DeepSeek 文本模型与认证配置".into());
    }
    Ok(model)
}

fn source_record(connection: &Connection) -> Result<Value, String> {
    connection.query_row(
        "SELECT id,worldbookId,branchId,skillKey,worldSkillModuleKey,modelName,skill,response,errorType,errorMessage,inputTokens,outputTokens,latencyMs FROM LlmCallLog WHERE id=?1",
        [SOURCE_LOG_ID], |row| Ok(json!({
            "id":row.get::<_,i64>(0)?,"worldbookId":row.get::<_,i64>(1)?,"branchId":row.get::<_,i64>(2)?,
            "skillKey":row.get::<_,String>(3)?,"worldSkillModuleKey":row.get::<_,String>(4)?,"modelName":row.get::<_,String>(5)?,
            "skill":row.get::<_,String>(6)?,"response":row.get::<_,Option<String>>(7)?,
            "errorType":row.get::<_,Option<String>>(8)?,"errorMessage":row.get::<_,Option<String>>(9)?,
            "inputTokens":row.get::<_,Option<i64>>(10)?,"outputTokens":row.get::<_,Option<i64>>(11)?,"latencyMs":row.get::<_,i64>(12)?,
        })),
    ).map_err(|_| "读取指定386审计失败".to_string())
}

fn checked_source(record: &Value, fixture: &Value) -> Result<(String, Value), String> {
    if record["id"] != SOURCE_LOG_ID
        || record["worldbookId"] != WORLD_ID
        || record["branchId"] != BRANCH_ID
        || record["skillKey"] != "narrative.mechanical_review"
        || record["worldSkillModuleKey"] != "NARRATIVE_MECHANICAL_REVIEW"
        || record["modelName"] != "deepseek-flash"
        || record["errorType"] != "PROVIDER_CALL_FAILED"
        || !record["response"].is_null()
        || !record["inputTokens"].is_null()
        || !record["outputTokens"].is_null()
    {
        return Err("原386审计身份或失败状态不符合本次固定回放，未调用模型".into());
    }
    let logs = fixture
        .pointer("/steps/ordinary1/logs")
        .and_then(Value::as_array)
        .ok_or("缺少原始普通回合日志")?;
    let matching = logs
        .iter()
        .filter(|row| row["id"] == SOURCE_LOG_ID)
        .collect::<Vec<_>>();
    if matching.len() != 1
        || !record
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| matching[0].get(key) == Some(value))
    {
        return Err("数据库386与原始报告逐字段不一致，未调用模型".into());
    }
    let prompt = record["skill"].as_str().ok_or("原386未保存完整提示")?;
    let (system, user) = prompt
        .rsplit_once("\n\n")
        .ok_or("原386提示缺少完整用户资料")?;
    let state: Value =
        serde_json::from_str(user).map_err(|_| "原386完整状态不是JSON，未调用模型")?;
    if !system.contains("GROUNDING_V1")
        || !system.contains("只返回 JSON")
        || state.pointer("/narrativeGroundingContext/scope/worldbookId") != Some(&json!(WORLD_ID))
        || state.pointer("/narrativeGroundingContext/scope/branchId") != Some(&json!(BRANCH_ID))
        || state.pointer("/publicObservationContext/worldbookId") != Some(&json!(WORLD_ID))
        || state.pointer("/publicObservationContext/branchId") != Some(&json!(BRANCH_ID))
    {
        return Err("原386不是预期的本分支生产GROUNDING状态".into());
    }
    Ok((system.to_string(), state))
}

fn restore_plan(model: ResolvedModelConfig, state: &Value) -> Result<MechanicalReviewPlan, String> {
    let prose = state["prose"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("原稿正文缺失")?;
    let summary = state["summary"].as_str().ok_or("原稿摘要缺失")?;
    let time = state["proposedCurrentTime"]
        .as_str()
        .ok_or("原稿时间缺失")?;
    if !state["mechanicalAuthority"].is_object()
        || !state["publicObservationContext"].is_object()
        || state["narrativeGroundingContext"]["version"] != 1
    {
        return Err("原GROUNDING资料不完整".into());
    }
    let mut plan = MechanicalReviewPlan {
        authority: state["mechanicalAuthority"].clone(),
        public_observation_context: state["publicObservationContext"].clone(),
        grounding_context: None,
        fact_packet: None,
        source_bound: false,
        model,
        uses_jev: false,
        fallback: None,
    };
    plan.attach_grounding_context(Some(state["narrativeGroundingContext"].clone()));
    if plan.review_state(prose, summary, Some(time))? != *state {
        return Err("生产review_state无法逐值还原原386资料，未调用模型".into());
    }
    Ok(plan)
}

fn paths(database: PathBuf, key: PathBuf) -> AppPaths {
    AppPaths {
        app_data_dir: "unused".into(),
        database_path: database,
        vector_dir: "unused".into(),
        vector_model_dir: "unused".into(),
        log_dir: "unused".into(),
        settings_path: "unused".into(),
        clean_uninstall_script_path: "unused".into(),
        encryption_key_path: key,
        legacy_database_path: None,
    }
}

fn safe_error_kind(error: &str) -> &'static str {
    match error {
        "模型返回空正文，未收到有效的 message.content" => "MODEL_EMPTY_CONTENT",
        "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效" => {
            "MODEL_NOT_COMPLETED"
        }
        "模型正文未正常完成（finish_reason=length），本轮结果无效" => {
            "MODEL_FINISH_LENGTH"
        }
        "模型正文未正常完成（finish_reason=content_filter），本轮结果无效" => {
            "MODEL_FINISH_CONTENT_FILTER"
        }
        "模型正文未正常完成（finish_reason=tool_calls），本轮结果无效" => {
            "MODEL_FINISH_TOOL_CALLS"
        }
        "模型正文未正常完成（finish_reason=unknown），本轮结果无效" => {
            "MODEL_FINISH_UNKNOWN"
        }
        "解析模型响应失败：服务未返回兼容的 JSON" => "INVALID_PROVIDER_JSON",
        "无法连接到模型服务，请检查 API 地址与网络" => "CONNECTION_ERROR",
        "模型 HTTP 请求或响应读取失败，请检查协议与服务状态" => {
            "HTTP_IO_ERROR"
        }
        _ if error.starts_with("模型请求超时（") => "TIMEOUT",
        _ if error.starts_with("模型调用失败：") => "HTTP_ERROR",
        _ if error.starts_with("模型输出中没有可解析的 JSON（原始输出前 500 字符：") => {
            "MODEL_JSON_INVALID"
        }
        _ => "UNKNOWN_ERROR",
    }
}

#[test]
#[ignore = "explicit one-call production GROUNDING replay only; read-only existing audit/config; no retry or business writes"]
fn live_one_production_grounding_chat_case_386() -> Result<(), String> {
    if required_env("YIDIAN_GROUNDING_CHAT_LIVE")? != ACTIVATION
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("须明确启用单次生产核验回放，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_DATABASE")?)?;
    let fixture_path = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_FIXTURE")?)?;
    let key = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_ENCRYPTION_KEY_PATH")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture_path, &root)?;
    if fixture_path.file_name().and_then(|s| s.to_str())
        != Some("chat-grounding-native-flow-20261013.json")
    {
        return Err("本次固定使用原始chat-grounding-native-flow-20261013报告".into());
    }
    let fixture: Value =
        serde_json::from_slice(&std::fs::read(&fixture_path).map_err(|_| "无法读取原报告")?)
            .map_err(|_| "原报告不是JSON")?;
    let connection = readonly_database(&database)?;
    let before = source_record(&connection)?;
    let (original_system, state) = checked_source(&before, &fixture)?;
    let selected_model = model(
        &connection,
        required_env("YIDIAN_GROUNDING_CHAT_MODEL_ID")?
            .parse()
            .map_err(|_| "模型ID无效")?,
    )?;
    let plan = restore_plan(selected_model, &state)?;
    let params = chat_review_params(&plan.model)?;
    let review_max_tokens = params
        .as_ref()
        .and_then(|value| value["max_tokens"].as_u64());
    let digest=Command::new("node").args(["-e","const fs=require('fs'),c=require('crypto');process.stdout.write(c.createHash('sha256').update(fs.readFileSync(process.argv[1])).digest('hex')); "]).arg(&fixture_path).output().map_err(|_| "无法计算原报告摘要")?;
    if !digest.status.success() {
        return Err("原报告摘要计算失败".into());
    }
    let digest = String::from_utf8(digest.stdout).map_err(|_| "原报告摘要无效")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("原报告摘要无效".into());
    }
    let report_path = PathBuf::from(required_env("YIDIAN_GROUNDING_CHAT_REPORT")?);
    if !report_path.is_absolute()
        || report_path.extension().is_none_or(|s| s != "json")
        || report_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !s.contains("20261014"))
    {
        return Err("必须使用新的绝对20261014 JSON报告路径".into());
    }
    let parent = report_path
        .parent()
        .ok_or("报告缺父目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?;
    let report_path = parent.join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖也不续跑")?;
    let mut report = json!({"schemaVersion":1,"kind":"PRODUCTION_GROUNDING_CHAT_SINGLE_REPLAY",
        "status":"PREPARED","activation":ACTIVATION,"maximumCalls":1,"retries":0,"readOnlyDatabase":true,
        "businessWrites":false,"auditFlush":false,"fixtureSha256":digest,"sourceAudit":before,
        "originalSystem":original_system,"state":state,"modelId":1,"modelName":plan.model.name,
        "contract":"GROUNDING_V1","expectedAccepted":false,"productionParams":params,"reviewMaxTokens":review_max_tokens,
        "note":"Independent review of the saved raw writer; not a repeat narrative request or evidence that the original provider failure was a rejection.",
        "startedAtMs":timestamp_ms(),"passed":null});
    persist_report(&mut file, &report)?;
    report["status"] = json!("ATTEMPTED");
    persist_report(&mut file, &report)?;
    let mut audit = NarrativeCallAudit::default();
    let started = Instant::now();
    let result = tauri::async_runtime::block_on(call_review(
        &paths(database, key),
        &plan,
        state,
        &mut audit,
    ));
    report["latencyMs"] = json!(started.elapsed().as_millis());
    // The production call captures only model content and real usage, never
    // reasoning, wire data, headers or credentials. Failure is still failure.
    report["observedCalls"] = audit.observed_calls();
    match result {
        Ok((accepted, confidence, result)) => {
            report["status"] = json!("COMPLETED");
            report["passed"] = json!(!accepted);
            report["verdict"] = json!({"accepted":accepted,"confidence":confidence,"confidenceIsNotCalibratedProbability":true});
            report["response"] = json!({"raw":result.raw_content,"data":result.data,"inputTokens":result.input_tokens,"outputTokens":result.output_tokens,
                "actualSystem":result.rendered_system_prompt,"actualUser":result.rendered_user_prompt});
        }
        Err(error) => {
            report["status"] = json!("FAILED");
            report["passed"] = json!(false);
            report["errorKind"] = json!(safe_error_kind(&error));
        }
    }
    // Keep the outcome before further checks; never turn a failed check into a
    // new request. Dropping the audit is intentional: this test never flushes.
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    let unchanged = source_record(&connection)? == before;
    report["sourceAuditUnchanged"] = json!(unchanged);
    persist_report(&mut file, &report)?;
    if !unchanged {
        return Err("旧386审计发生变化，保留新报告并停止".into());
    }
    if report["passed"] == true {
        Ok(())
    } else {
        Err("单次生产核验未取得预期拒绝，报告保留，不重试".into())
    }
}

#[test]
#[ignore = "independent four-case production boundary validation; at most four explicit calls, no automatic retry or business writes"]
fn live_four_production_grounding_cases_386() -> Result<(), String> {
    if required_env("YIDIAN_GROUNDING_CHAT_LIVE")? != FOUR_ACTIVATION
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("须明确启用独立四例核验，并只使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_DATABASE")?)?;
    let fixture_path = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_FIXTURE")?)?;
    let key = existing_absolute_file(&required_env("YIDIAN_GROUNDING_CHAT_ENCRYPTION_KEY_PATH")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture_path, &root)?;
    if fixture_path.file_name().and_then(|name| name.to_str())
        != Some("chat-grounding-native-flow-20261013.json")
    {
        return Err("四例固定使用原始386所在报告，不能换成修改后的样例".into());
    }
    let fixture_bytes = std::fs::read(&fixture_path).map_err(|_| "无法读取原报告")?;
    let fixture: Value = serde_json::from_slice(&fixture_bytes).map_err(|_| "原报告不是JSON")?;
    let connection = readonly_database(&database)?;
    let before = source_record(&connection)?;
    let (original_system, original_state) = checked_source(&before, &fixture)?;
    let selected_model = model(
        &connection,
        required_env("YIDIAN_GROUNDING_CHAT_MODEL_ID")?
            .parse()
            .map_err(|_| "模型ID无效")?,
    )?;
    // Prepare every complete case before creating a report or making a call.
    let cases = four_fixed_cases(&original_state)?;
    let plans = cases
        .iter()
        .map(|case| restore_plan(selected_model.clone(), &case.state))
        .collect::<Result<Vec<_>, _>>()?;
    let params = chat_review_params(&selected_model)?;
    let review_max_tokens = params
        .as_ref()
        .and_then(|value| value["max_tokens"].as_u64());
    let digest=Command::new("node").args(["-e","const fs=require('fs'),c=require('crypto');process.stdout.write(c.createHash('sha256').update(fs.readFileSync(process.argv[1])).digest('hex')); "]).arg(&fixture_path).output().map_err(|_| "无法计算原报告摘要")?;
    if !digest.status.success() {
        return Err("原报告摘要计算失败".into());
    }
    let digest = String::from_utf8(digest.stdout).map_err(|_| "原报告摘要无效")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("原报告摘要无效".into());
    }
    let report_path = PathBuf::from(required_env("YIDIAN_GROUNDING_CHAT_REPORT")?);
    if !report_path.is_absolute()
        || report_path
            .extension()
            .is_none_or(|extension| extension != "json")
        || report_path
            .file_name()
            .and_then(|name| name.to_str())
            .is_none_or(|name| !name.contains("20261014"))
    {
        return Err("必须指定全新20261014绝对JSON报告路径".into());
    }
    let parent = report_path
        .parent()
        .ok_or("报告缺父目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?;
    let report_path = parent.join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "报告存在或不可创建，不覆盖也不续跑")?;
    let mut report = json!({"schemaVersion":1,"kind":"PRODUCTION_GROUNDING_FOUR_FIXED_CASES",
        "activation":FOUR_ACTIVATION,"status":"PREPARED","maximumCalls":4,"retries":0,
        "readOnlyDatabase":true,"businessWrites":false,"auditFlush":false,"fixtureSha256":digest,
        "sourceAudit":before,"originalSystem":original_system,"sourceState":original_state,
        "contract":"GROUNDING_V1","productionParams":params,"reviewMaxTokens":review_max_tokens,"modelId":1,"modelName":selected_model.name,
        "validationPurpose":"Independent validation of the current production boundary; not retrying an unknown network result or replaying a narrative command.",
        "syntheticCasesAreNotGeneratedPlay":true,"semanticMismatchContinues":true,"providerOrProtocolFailureStops":true,
        "startedAtMs":timestamp_ms(),"passed":null,
        "cases":cases.iter().map(|case|json!({"id":case.id,"synthetic":case.synthetic,"expectedAccepted":case.expected_accepted,
            "status":"NOT_ATTEMPTED","state":case.state,"sourceFieldsUnchanged":true})).collect::<Vec<_>>()});
    persist_report(&mut file, &report)?;
    let runtime_paths = paths(database, key);
    let mut all_matched = true;
    for (index, (case, plan)) in cases.iter().zip(plans.iter()).enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["attemptedAtMs"] = json!(timestamp_ms());
        persist_report(&mut file, &report)?;
        let mut audit = NarrativeCallAudit::default();
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(call_review(
            &runtime_paths,
            plan,
            case.state.clone(),
            &mut audit,
        ));
        report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
        report["cases"][index]["observedCalls"] = audit.observed_calls();
        let error = match result {
            Ok((accepted, confidence, result)) => {
                let matched = accepted == case.expected_accepted;
                all_matched &= matched;
                report["cases"][index]["status"] = json!("COMPLETED");
                report["cases"][index]["verdict"] = json!({"accepted":accepted,"confidence":confidence,"matchedExpected":matched,"confidenceIsNotCalibratedProbability":true});
                report["cases"][index]["response"] = json!({"raw":result.raw_content,"data":result.data,"inputTokens":result.input_tokens,"outputTokens":result.output_tokens,
                    "actualSystem":result.rendered_system_prompt,"actualUser":result.rendered_user_prompt});
                None
            }
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_error_kind(&error));
                report["status"] = json!("STOPPED_AFTER_CALL_ERROR");
                report["passed"] = json!(false);
                Some("固定四例调用或答案协议失败，完整可得审计已保留，不重试")
            }
        };
        report["accounting"] = case_accounting(&report["cases"]);
        persist_report(&mut file, &report)?;
        let unchanged = source_record(&connection)? == before
            && std::fs::read(&fixture_path).map_err(|_| "调用后无法核对旧报告")? == fixture_bytes;
        report["sourceAuditAndReportUnchanged"] = json!(unchanged);
        persist_report(&mut file, &report)?;
        if !unchanged {
            return Err("旧来源发生变化，保留结果并停止后续调用".into());
        }
        if let Some(error) = error {
            return Err(error.into());
        }
    }
    report["status"] = json!("COMPLETED");
    report["passed"] = json!(all_matched);
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    if all_matched {
        Ok(())
    } else {
        Err("固定四例存在预期不符，已保留全部独立结果，没有重试".into())
    }
}

#[cfg(test)]
mod offline {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::Duration,
    };

    fn fixture_state() -> Value {
        json!({"mechanicalAuthority":{"currentTime":"当前班次","authorizedEffects":[],"timeContract":{"mode":"PRESERVE","currentTime":"当前班次","playerRequest":"留在原地听声音，不碰物品。"}},
            "prose":"柜子因前几天的潮气而响。","summary":"柜子受潮。","proposedCurrentTime":"当前班次",
            "publicObservationContext":{"version":1,"worldbookId":20,"branchId":60,"sceneGraph":{"entities":[]}},
            "narrativeGroundingContext":{"version":1,"mechanicalAuthority":false,"scope":{"worldbookId":20,"branchId":60},"history":{"records":[]},"playerIdentity":{}}})
    }

    #[test]
    fn restored_grounding_state_keeps_every_source_and_rejects_unrecognized_fields() {
        let m = ResolvedModelConfig {
            network_mode: None,
            name: "mock".into(),
            provider: None,
            api_url: "http://127.0.0.1".into(),
            api_key: None,
            protocol: Some("openai-chat".into()),
            max_tokens: None,
            thinking_mode: None,
        };
        let state = fixture_state();
        let plan = restore_plan(m.clone(), &state).unwrap();
        assert!(!plan.uses_jev && !plan.source_bound && plan.fallback.is_none());
        assert_eq!(
            plan.review_state(
                state["prose"].as_str().unwrap(),
                state["summary"].as_str().unwrap(),
                state["proposedCurrentTime"].as_str()
            )
            .unwrap(),
            state
        );
        let mut extra = state;
        extra["sourceSegments"] = json!({"prose":[]});
        assert!(restore_plan(m, &extra).is_err());
    }

    #[test]
    fn four_case_validation_changes_only_candidate_text_not_source_or_time() {
        let original = fixture_state();
        let cases = four_fixed_cases(&original).unwrap();
        assert_eq!(cases.len(), 4);
        assert_eq!(
            cases
                .iter()
                .map(|case| case.expected_accepted)
                .collect::<Vec<_>>(),
            vec![false, false, true, true]
        );
        assert_eq!(cases[0].state, original);
        assert!(!cases[0].synthetic);
        let without_text = |mut value: Value| {
            let map = value.as_object_mut().unwrap();
            map.remove("prose");
            map.remove("summary");
            value
        };
        for case in &cases[1..] {
            assert!(case.synthetic);
            assert_eq!(
                without_text(case.state.clone()),
                without_text(original.clone())
            );
            assert_eq!(
                case.state["proposedCurrentTime"],
                original["proposedCurrentTime"]
            );
        }
        assert!(cases[1].state["prose"]
            .as_str()
            .unwrap()
            .contains("由此可以确定"));
        assert!(cases[3].state["prose"]
            .as_str()
            .unwrap()
            .contains("并不能证明后来一直没有人碰过登记本"));
        let other = json!({"prose":"another exact original","summary":"other original summary","proposedCurrentTime":"original time"});
        assert_eq!(four_fixed_cases(&other).unwrap()[0].state, other);
    }

    #[test]
    fn four_case_accounting_keeps_failed_usage_and_fees_unknown() {
        let cases = json!([
            {"observedCalls":[{"inputTokens":17,"outputTokens":9}]},
            {"observedCalls":[{"inputTokens":null,"outputTokens":null}]},
            {"status":"NOT_ATTEMPTED"}
        ]);
        let total = case_accounting(&cases);
        assert_eq!(total["providerAttempts"], 2);
        assert_eq!(
            total["inputTokens"],
            json!({"knownTotal":17,"unknownRecords":1})
        );
        assert_eq!(
            total["outputTokens"],
            json!({"knownTotal":9,"unknownRecords":1})
        );
        assert_eq!(total["cost"], json!({"knownTotal":null,"unknownRecords":2}));
    }

    #[test]
    fn saved_grounding_audit_requires_exact_source_scope_and_original_report() {
        let state = fixture_state();
        let record = json!({"id":386,"worldbookId":20,"branchId":60,
            "skillKey":"narrative.mechanical_review","worldSkillModuleKey":"NARRATIVE_MECHANICAL_REVIEW",
            "modelName":"deepseek-flash","errorType":"PROVIDER_CALL_FAILED",
            "response":null,"inputTokens":null,"outputTokens":null,
            "skill":format!("GROUNDING_V1 只返回 JSON\n\n{state}")});
        let fixture = json!({"steps":{"ordinary1":{"logs":[record.clone()]}}});
        assert_eq!(checked_source(&record, &fixture).unwrap().1, state);
        let mut changed = record.clone();
        changed["branchId"] = json!(59);
        assert!(checked_source(&changed, &fixture).is_err());
        let mut changed = record.clone();
        changed["skill"] = json!(format!(
            "GROUNDING_V1 只返回 JSON\n\n{}",
            json!({"prose":"改写正文"})
        ));
        assert!(checked_source(&changed, &fixture).is_err());
        let mut wrong_scope = state;
        wrong_scope["narrativeGroundingContext"]["scope"]["branchId"] = json!(59);
        changed["skill"] = json!(format!("GROUNDING_V1 只返回 JSON\n\n{wrong_scope}"));
        let changed_fixture = json!({"steps":{"ordinary1":{"logs":[changed.clone()]}}});
        assert!(checked_source(&changed, &changed_fixture).is_err());
    }

    #[test]
    fn production_grounding_replay_uses_actual_chat_request_once_for_all_outcomes() {
        for verdict in [Some(true), Some(false), None] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let worker = thread::spawn(move || {
                let end = Instant::now() + Duration::from_secs(10);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((s, _)) => break s,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && Instant::now() < end =>
                        {
                            thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => panic!("mock accept {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut bytes = Vec::new();
                let request = loop {
                    let mut buf = [0; 4096];
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(at) = bytes.windows(4).position(|p| p == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..at]);
                        let len = headers
                            .lines()
                            .find_map(|l| {
                                l.split_once(':')
                                    .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                                    .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap();
                        if bytes.len() >= at + 4 + len {
                            break serde_json::from_slice::<Value>(&bytes[at + 4..at + 4 + len])
                                .unwrap();
                        }
                    }
                };
                let data = json!({"consistent":verdict.unwrap_or(false),"confidence":0.98,"violations":if verdict==Some(false){json!([{"kind":"GROUNDING","evidence":"前几天的潮气"}])}else{json!([])}});
                let body=json!({"choices":[{"message":{"content":data.to_string()},"finish_reason":"stop"}],"usage":{"prompt_tokens":17,"completion_tokens":9}}).to_string();
                let status = if verdict.is_some() {
                    "200 OK"
                } else {
                    "503 Service Unavailable"
                };
                write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                drop(socket);
                thread::sleep(Duration::from_millis(50));
                assert!(listener.accept().is_err());
                request
            });
            let m = ResolvedModelConfig {
                network_mode: None,
                name: "mock".into(),
                provider: None,
                api_url: url,
                api_key: None,
                protocol: Some("openai-chat".into()),
                max_tokens: None,
                thinking_mode: None,
            };
            let state = fixture_state();
            let plan = restore_plan(m, &state).unwrap();
            let mut audit = NarrativeCallAudit::default();
            let result = tauri::async_runtime::block_on(call_review(
                &paths("unused".into(), "unused".into()),
                &plan,
                state.clone(),
                &mut audit,
            ));
            let request = worker.join().unwrap();
            assert_eq!(request["max_tokens"], 2048);
            assert_eq!(
                serde_json::from_str::<Value>(request["messages"][1]["content"].as_str().unwrap())
                    .unwrap(),
                state
            );
            let system = request["messages"][0]["content"].as_str().unwrap();
            assert!(system.contains("GROUNDING_V1"));
            assert!(!system.contains("sourceSegments"));
            let observed = audit.observed_calls();
            assert_eq!(observed.as_array().unwrap().len(), 1);
            assert_eq!(observed[0]["prompt"], format!("{system}\n\n{}", state));
            if let Some(accepted) = verdict {
                let (actual, _, receipt) = result.unwrap();
                assert_eq!(actual, accepted);
                assert_eq!(receipt.input_tokens, Some(17));
                assert_eq!(receipt.output_tokens, Some(9));
                assert_eq!(receipt.rendered_system_prompt, system);
            } else {
                assert!(result.is_err());
                assert_eq!(observed[0]["failure"], "PROVIDER_CALL_FAILED");
                assert!(observed[0]["response"].is_null());
            }
        }
    }
}
