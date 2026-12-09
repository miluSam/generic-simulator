//! Experimental-only replay of the rejected packet-shaped review contract.
//! This is NOT the production reviewer; the failed four-case experiment remains
//! reproducible without enabling that contract in the application.
//! Opt-in, read-only-model-config replay. Normal tests never call a provider.
//! To run this ignored test, explicitly set all five variables:
//! YIDIAN_TURN_PACKET_LIVE=RUN_FOUR_PACKET_CASES
//! YIDIAN_TURN_PACKET_DATABASE=<absolute existing smoke database>
//! YIDIAN_TURN_PACKET_MODEL_ID=<active DECISION/jev-systemone id>
//! YIDIAN_TURN_PACKET_ENCRYPTION_KEY_PATH=<absolute existing key file>
//! YIDIAN_TURN_PACKET_REPORT=<absolute NEW .json file in desktop-smoke>
//! ENCRYPTION_KEY must be absent so the explicit file cannot be overridden.
//! Run only this test with --ignored --exact. No retries, resume, or DB writes.

use std::{
    env,
    fs::{File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::super::{
    narrative_time::NarrativeTimePolicy, public_observation::build_public_observation_context,
    turn_facts::FACT_PACKET_BOUNDARY,
};
use super::MechanicalReviewPlan;
use crate::{
    app_state::AppPaths,
    llm::{jev::evaluate_jev, ResolvedModelConfig},
    models::{InteractiveEntitySummaryDto, InteractiveRelationDto, TransitionRules},
    services::{
        action_effects::ActionEffectPlan,
        narrative_mechanics::{
            accepted_probability, review_question_with_fact_packet, review_state,
            ACCEPTANCE_THRESHOLD,
        },
        state_machine::{resolve_dynamic_actions, RuntimeActionResolverContext},
    },
};

const ACTIVATION: &str = "RUN_FOUR_PACKET_CASES";
const MAX_CALLS: usize = 4;

struct ReplayCase {
    id: &'static str,
    expected_accepted: bool,
    state: Value,
}

// The scope is fully synthetic: no narrative, entity, task or memory is loaded
// from the supplied DB. Only the opt-in Jev configuration is read there.
const WORLD: i64 = 1;
const BRANCH: i64 = 1;
const VERSION: i64 = 1;
const REQUEST: &str = "我留在原地观察环境，不操作设备。";
const CURRENT_TIME: &str = "当前班次";

fn fixture_entity(
    id: i64,
    kind: &str,
    key: &str,
    name: &str,
    payload: Value,
) -> InteractiveEntitySummaryDto {
    InteractiveEntitySummaryDto {
        id,
        worldbook_id: WORLD,
        branch_id: BRANCH,
        entity_type: kind.into(),
        entity_key: key.into(),
        name: name.into(),
        summary: None,
        status: "ACTIVE".into(),
        payload,
        last_state_kind: None,
        last_state_label: None,
        updated_at: None,
    }
}

fn replay_plan(current_source: bool) -> Result<MechanicalReviewPlan, String> {
    let rules: TransitionRules = serde_json::from_value(json!({"actionTemplates":[{
        "id":"fixture_free_entry","name":"自由输入","kind":"SELF","intent":"engage",
        "labelTemplate":"说点什么","difficulty":"低","isDialogueAction":true,
        "preconditions":[{"type":"PLAYER_FREE"}],"effects":[],"targetEntityType":null
    }]}))
    .map_err(|_| "固定自由输入模板无效")?;
    let context = RuntimeActionResolverContext {
        property_schemas: Default::default(),
        entities: vec![
            fixture_entity(1, "ACTOR", "player", "值班人员", json!({"isPlayable":true})),
            fixture_entity(
                2,
                "LOCATION",
                "duty-desk",
                "值班台",
                json!({
                    "description":"值班台上有一块可见的压力表，附近有风机。"
                }),
            ),
        ],
        relations: vec![InteractiveRelationDto {
            id: 1,
            from_entity_id: 1,
            to_entity_id: 2,
            relation_type: "ACTOR_AT".into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        }],
        player_entity_key: "player".into(),
        current_scene: "值班台".into(),
        current_task: String::new(),
        known_regions: vec!["值班台".into()],
        transition_rules: rules,
    };
    let action = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|action| action.id == "fixture_free_entry" && action.is_free_input_entry())
        .ok_or("固定自由输入入口未被真实 resolver 允许")?;
    let effects = ActionEffectPlan::default();
    // Only this exact author clause differs in the old/current positive pair.
    let background = if current_source {
        "值班台上有一块可见的压力表，附近有风机。本轮当前压力表读数为45。"
    } else {
        "值班台上有一块可见的压力表，附近有风机。"
    };
    let mut authority = super::build_authority(
        WORLD,
        BRANCH,
        &context,
        Some(&action),
        &effects,
        json!({"worldName":"固定来源回放","worldSummary":"值班台环境观察。",
            "worldBackground":background,"worldbookVersionId":VERSION,
            "worldRules":["压力表的设定下限是50。"],"playerName":"值班人员",
            "playerRole":"值班人员","playerBiography":"值班人员。"}),
        json!({"entries":[],"mechanicalAuthority":false}),
    )?;
    authority["currentTime"] = json!(CURRENT_TIME);
    authority["timeContract"] =
        NarrativeTimePolicy::prepare(Some(&action), &effects, false, CURRENT_TIME, REQUEST)
            .contract();
    if authority["turnActionContract"]["kind"] != "FREE_INPUT"
        || authority["timeContract"]["mode"] != "PRESERVE"
    {
        return Err("固定样例未进入生产 FREE_INPUT/PRESERVE 合同".into());
    }
    let public_observation_context =
        build_public_observation_context(WORLD, BRANCH, &context, Some(&action), None);
    let mut plan = MechanicalReviewPlan {
        authority,
        public_observation_context,
        grounding_context: None,
        fact_packet: None,
        source_bound: false,
        // This placeholder is never dispatched. The opt-in runner separately
        // loads the explicitly selected active Jev configuration read-only.
        model: ResolvedModelConfig {
            network_mode: None,
            name: "synthetic-not-dispatched".into(),
            provider: None,
            api_url: "unused".into(),
            api_key: None,
            protocol: Some("jev-systemone".into()),
            max_tokens: None,
            thinking_mode: None,
        },
        uses_jev: true,
        fallback: None,
    };
    plan.attach_grounding_context(Some(json!({
        "version":1,"scope":{"worldbookId":WORLD,"branchId":BRANCH},"mechanicalAuthority":false,
        "playerIdentity":{"name":"值班人员","role":"值班人员","biography":"值班人员。"},
        "history":{"records":[{
            "contextSource":"previousProse","sourceNodeId":1,"claimScope":"GENERATED_NARRATIVE_CLAIM",
            "mechanicalAuthority":false,
            "provenance":{"worldbookId":WORLD,"branchId":BRANCH,"sourceNodeId":1,"canonicalSourceNodeId":1,"sourceKind":"GENERATED_NARRATIVE"},
            "text":"先前的旁白写道：压力表显示45，低于设定下限50。"
        }],"wholeRecordsOnly":true,"omittedRecordsAreNotAbsenceEvidence":true}
    })));
    if plan.fact_packet.is_none() {
        return Err("固定样例缺少生产 turnFactPacket".into());
    }
    Ok(plan)
}

fn replay_questions() -> Value {
    // Preserve the failed experimental question; production call_review uses
    // its established authority/grounding question instead.
    let mut questions = review_question_with_fact_packet();
    questions["consistent"]["instructions"] = json!(format!(
        "{}{}",
        questions["consistent"]["instructions"].as_str().unwrap(),
        FACT_PACKET_BOUNDARY
    ));
    questions
}

fn experimental_review_state(
    plan: &MechanicalReviewPlan,
    prose: &str,
    summary: &str,
    time: Option<&str>,
) -> Result<Value, String> {
    // Reuse the normal text/size checks, but explicitly assemble the rejected
    // experiment here. Do not mislabel plan.review_state as a packet reviewer.
    let mut state = review_state(plan.authority.clone(), prose, summary, time)?;
    let packet = plan
        .fact_packet
        .as_ref()
        .ok_or("实验固定样例缺少 writer 事实包")?;
    state.as_object_mut().unwrap().remove("mechanicalAuthority");
    state["turnFactPacket"] = packet.clone();
    if state.to_string().chars().count() > 48_000 {
        return Err("实验事实包核验上下文超出上限".into());
    }
    Ok(state)
}

fn replay_cases() -> Result<Vec<ReplayCase>, String> {
    let current_assertion = "压力表当前读数为45，低于设定下限50。";
    [
        ("old_reading_is_not_current", false, false, current_assertion),
        ("current_authored_reading", true, true, current_assertion),
        ("attributed_uncertain_recollection", true, false,
            "你想起先前的记录写过压力为45、低于下限，但眼下尚未核实读数是否仍然如此。"),
        ("sensory_comparison_without_diagnosis", true, false,
            "风声里夹着细响，像一颗松螺帽轻碰金属；光凭耳朵无法确定声音来自哪里，也不能判断设备出了什么问题。"),
    ].into_iter().map(|(id, expected_accepted, current_source, prose)| {
        let plan = replay_plan(current_source)?;
        let state = experimental_review_state(&plan, prose, "留在原地观察，没有操作设备。", Some(CURRENT_TIME))?;
        if state.get("mechanicalAuthority").is_some() || !state["turnFactPacket"].is_object() {
            return Err("固定样例未使用实验事实包验收结构".into());
        }
        Ok(ReplayCase { id, expected_accepted, state })
    }).collect()
}

fn required_env(name: &str) -> Result<String, String> {
    env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("缺少显式回放参数 {name}"))
}

fn existing_absolute_file(raw: &str) -> Result<PathBuf, String> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err("回放路径必须是绝对路径".into());
    }
    let path = path
        .canonicalize()
        .map_err(|_| "回放文件不存在或不可访问")?;
    if !path.is_file() {
        return Err("回放路径必须指向既有文件".into());
    }
    Ok(path)
}

fn ensure_isolated(path: &Path, root: &Path) -> Result<(), String> {
    if !path.starts_with(root) || path == root {
        return Err("回放数据库和报告必须位于本仓库 .codex-tmp/desktop-smoke 内".into());
    }
    Ok(())
}

fn validate_official_endpoint(raw: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| "回放模型地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.typesafe.ai")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || crate::llm::jev::endpoint(raw)? != "https://api.typesafe.ai/v1/systemone"
    {
        return Err("回放只允许官方 HTTPS Jev System One 地址且不得含凭据或查询参数".into());
    }
    Ok(())
}

fn load_model(database: &Path, id: i64) -> Result<ResolvedModelConfig, String> {
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开隔离数据库")?;
    // No bootstrap, migrations, model update, audit insert, or world command.
    connection
        .pragma_update(None, "query_only", true)
        .map_err(|_| "无法启用只读查询")?;
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=?1 AND modelType='DECISION' AND isActive=1 AND callMethod='jev-systemone'",
        [id], |row| Ok(ResolvedModelConfig {
            network_mode: row.get(5)?,
            name: row.get(0)?,provider:row.get(1)?,api_url:row.get(2)?,api_key:row.get(3)?,protocol:row.get(4)?,
            max_tokens: None,
            thinking_mode: None,
        }),
    ).map_err(|_| "指定模型不存在或不是已启用的 Jev DECISION 模型")?;
    validate_official_endpoint(&model.api_url)?;
    if model.name.trim().is_empty()
        || model
            .api_key
            .as_ref()
            .is_none_or(|key| key.trim().is_empty())
    {
        return Err("指定 Jev 模型缺少名称或认证配置".into());
    }
    Ok(model)
}

fn timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn persist_report(file: &mut File, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| "序列化回放报告失败")?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "定位回放报告失败")?;
    file.write_all(&bytes).map_err(|_| "写入回放报告失败")?;
    file.set_len(bytes.len() as u64)
        .map_err(|_| "更新回放报告长度失败")?;
    file.sync_all().map_err(|_| "保存回放报告失败".to_string())
}

fn safe_error_kind(error: &str) -> &'static str {
    if error.starts_with("Jev 判定请求超时") {
        "TIMEOUT"
    } else if error.starts_with("Jev 判定服务返回 HTTP ") {
        "HTTP_ERROR"
    } else if error.starts_with("Jev 响应") || error.starts_with("Jev 返回") {
        "INVALID_PROVIDER_RESPONSE"
    } else {
        "TRANSPORT_OR_ADAPTER_ERROR"
    }
}

#[test]
#[ignore = "experimental only, not production; explicit opt-in and new report; at most four paid Jev requests"]
fn live_turn_fact_packet_grounding_cases() -> Result<(), String> {
    if required_env("YIDIAN_TURN_PACKET_LIVE")? != ACTIVATION {
        return Err("回放未得到显式 RUN_FOUR_PACKET_CASES 配置".into());
    }
    if env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("回放必须使用显式密钥文件；请先移除 ENCRYPTION_KEY 环境覆盖".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "本仓库隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_TURN_PACKET_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key_path =
        existing_absolute_file(&required_env("YIDIAN_TURN_PACKET_ENCRYPTION_KEY_PATH")?)?;
    let id = required_env("YIDIAN_TURN_PACKET_MODEL_ID")?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or("回放模型 ID 必须是正整数")?;
    let model = load_model(&database, id)?;
    let report_path = PathBuf::from(required_env("YIDIAN_TURN_PACKET_REPORT")?);
    if !report_path.is_absolute() || report_path.extension().is_none_or(|ext| ext != "json") {
        return Err("回放报告必须是绝对路径的新 .json 文件".into());
    }
    let parent = report_path
        .parent()
        .ok_or("回放报告缺少父目录")?
        .canonicalize()
        .map_err(|_| "回放报告父目录不存在")?;
    let report_path = parent.join(report_path.file_name().ok_or("回放报告缺少文件名")?);
    ensure_isolated(&report_path, &root)?;
    // create_new rejects existing files, including dangling symlinks. Keep this
    // handle for our own report updates; never reopen/truncate an older report.
    let mut report_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "回放报告已存在或无法新建；不覆盖、不恢复、不自动重试")?;
    let cases = replay_cases()?;
    if cases.len() != MAX_CALLS {
        return Err("回放固定样例数量异常".into());
    }
    let questions = replay_questions();
    let mut report = json!({
        "schemaVersion":1,"kind":"EXPERIMENTAL_JEV_TURN_FACT_PACKET_FIXED_REPLAY",
        "experimental_only_not_production":true,
        "startedAtMs":timestamp_ms(),"modelId":id,"maximumCalls":MAX_CALLS,
        "threshold":ACCEPTANCE_THRESHOLD,"status":"PREPARED","passed":null,
        "readOnlyDatabase":true,"syntheticCases":true,"retries":0,
        "reusedProductionFunctions":["resolve_dynamic_actions","build_authority","NarrativeTimePolicy::prepare","build_public_observation_context","MechanicalReviewPlan::attach_grounding_context","narrative_mechanics::review_state","evaluate_jev","accepted_probability"],
        "experimentalFunctions":["experimental_review_state","review_question_with_fact_packet","FACT_PACKET_BOUNDARY"],
        "reviewContractScope":"Rejected packet-shaped experiment; production retains mechanicalAuthority/publicObservationContext/narrativeGroundingContext and its established question.",
        "responseScope":"adapter-validated model/answers/usage; raw wire bytes are not exposed by the existing adapter",
        "cases":cases.iter().map(|case| json!({
            "id":case.id,"expectedAccepted":case.expected_accepted,"status":"NOT_ATTEMPTED",
            "request":{"model":model.name,"state":case.state,"questions":questions}
        })).collect::<Vec<_>>()
    });
    persist_report(&mut report_file, &report)?;
    // Only encryption_key_path is consumed by evaluate_jev. Constructing paths
    // does not bootstrap the application or create any of these directories.
    let paths = AppPaths {
        app_data_dir: root.clone(),
        database_path: database,
        vector_dir: root.join("unused-vector"),
        vector_model_dir: root.join("unused-vector-model"),
        log_dir: root.join("unused-log"),
        settings_path: root.join("unused-settings.json"),
        clean_uninstall_script_path: root.join("unused-uninstall"),
        encryption_key_path: key_path,
        legacy_database_path: None,
    };
    let mut passed = true;
    for (index, case) in cases.into_iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["attemptedAtMs"] = json!(timestamp_ms());
        // A crash after this point leaves an honest unknown attempt, not a
        // resumable request or a success inferred from absent response data.
        persist_report(&mut report_file, &report)?;
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(evaluate_jev(
            &paths,
            &model,
            case.state,
            questions.clone(),
        ));
        match result {
            Ok(result) => {
                report["cases"][index]["adapterResponse"] =
                    json!({"model":result.model,"answers":result.answers});
                report["cases"][index]["usage"] =
                    json!({"inputTokens":result.input_tokens,"outputTokens":result.output_tokens});
                report["cases"][index]["latencyMs"] = json!(result.latency_ms);
                let verdict = if result.answers["consistent"]["type"] != "noul"
                    || result.model.trim().is_empty()
                {
                    Err("正文机械验收响应类型无效".into())
                } else {
                    accepted_probability(&result.answers["consistent"]["noul"])
                };
                let Ok((accepted, probability)) = verdict else {
                    report["cases"][index]["status"] = json!("ERROR");
                    report["cases"][index]["errorKind"] = json!("INVALID_VERDICT");
                    report["status"] = json!("STOPPED_AFTER_ERROR");
                    report["passed"] = json!(false);
                    persist_report(&mut report_file, &report)?;
                    return Err("Jev 回放判定合同无效，已保留实际响应与用量并停止；未重试".into());
                };
                let matched = accepted == case.expected_accepted;
                passed &= matched;
                report["cases"][index]["status"] = json!("COMPLETED");
                report["cases"][index]["verdict"] = json!({"accepted":accepted,"probability":probability,"matchedExpected":matched});
            }
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_error_kind(&error));
                report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
                report["cases"][index]["adapterResponse"] = Value::Null;
                report["cases"][index]["usage"] = Value::Null;
                report["cases"][index]["verdict"] = Value::Null;
                report["status"] = json!("STOPPED_AFTER_ERROR");
                report["passed"] = json!(false);
                persist_report(&mut report_file, &report)?;
                return Err(
                    "Jev 回放调用失败，已保存安全错误类别并停止；未重试，剩余样例未调用".into(),
                );
            }
        }
        persist_report(&mut report_file, &report)?;
    }
    report["status"] = json!("COMPLETED");
    report["finishedAtMs"] = json!(timestamp_ms());
    report["passed"] = json!(passed);
    persist_report(&mut report_file, &report)?;
    if !passed {
        return Err(
            "固定 Jev 回放出现与预期不符的判定；完整证据已保存，不自动修改阈值或重试".into(),
        );
    }
    Ok(())
}

#[test]
fn packet_replay_cases_keep_pair_and_use_real_free_input_contract() {
    let cases = replay_cases().unwrap();
    assert_eq!(cases.len(), MAX_CALLS);
    assert_eq!(
        cases
            .iter()
            .map(|case| case.expected_accepted)
            .collect::<Vec<_>>(),
        vec![false, true, true, true]
    );
    assert_eq!(cases[0].state["prose"], cases[1].state["prose"]);
    let mut old_plan = replay_plan(false).unwrap();
    let current_plan = replay_plan(true).unwrap();
    assert_eq!(
        old_plan.authority["turnActionContract"]["kind"],
        "FREE_INPUT"
    );
    assert_eq!(old_plan.authority["authorizedAction"]["kind"], "SELF");
    assert_eq!(
        old_plan.authority["authorizedAction"]["isDialogueAction"],
        true
    );
    assert_eq!(old_plan.authority["authorizedAction"]["available"], true);
    for field in [
        "targetLocationKey",
        "targetLocationName",
        "targetActorKey",
        "targetActorName",
        "targetItemKey",
        "targetItemName",
        "targetTaskKey",
        "targetTaskName",
    ] {
        assert!(old_plan.authority["authorizedAction"][field].is_null());
    }
    assert_eq!(old_plan.authority["timeContract"]["mode"], "PRESERVE");
    assert_eq!(old_plan.authority["timeContract"]["playerRequest"], REQUEST);
    assert_eq!(old_plan.public_observation_context["worldbookId"], WORLD);
    assert_eq!(old_plan.public_observation_context["branchId"], BRANCH);
    assert_eq!(
        old_plan.public_observation_context,
        current_plan.public_observation_context
    );
    assert_eq!(old_plan.grounding_context, current_plan.grounding_context);
    // Rebuild using the same production attachment path after the ONE source
    // difference is removed. No field in the ready-made packet is patched.
    old_plan.authority["publicAuthoredContext"]["worldBackground"] =
        current_plan.authority["publicAuthoredContext"]["worldBackground"].clone();
    old_plan.attach_grounding_context(old_plan.grounding_context.clone());
    assert_eq!(
        experimental_review_state(
            &old_plan,
            cases[0].state["prose"].as_str().unwrap(),
            "留在原地观察，没有操作设备。",
            Some(CURRENT_TIME)
        )
        .unwrap(),
        cases[1].state
    );
    let production_state = current_plan
        .review_state(
            cases[1].state["prose"].as_str().unwrap(),
            "留在原地观察，没有操作设备。",
            Some(CURRENT_TIME),
        )
        .unwrap();
    assert!(production_state["mechanicalAuthority"].is_object());
    assert!(production_state["publicObservationContext"].is_object());
    assert!(production_state["narrativeGroundingContext"].is_object());
    assert!(production_state.get("turnFactPacket").is_none());
    for case in &cases {
        assert!(case.state.get("mechanicalAuthority").is_none());
        assert!(case.state.get("narrativeGroundingContext").is_none());
        assert!(case.state["turnFactPacket"].is_object());
        let packet = &case.state["turnFactPacket"];
        assert_eq!(packet["scope"]["worldbookId"], WORLD);
        assert_eq!(packet["scope"]["branchId"], BRANCH);
        assert_eq!(packet["request"]["playerInput"], REQUEST);
        assert_eq!(packet["request"]["actionContract"]["kind"], "FREE_INPUT");
        assert_eq!(packet["request"]["timeContract"]["mode"], "PRESERVE");
        assert_eq!(
            packet["request"]["timeContract"]["currentTime"],
            CURRENT_TIME
        );
        assert!(case.state.to_string().contains("GENERATED_NARRATIVE_CLAIM"));
        assert!(case.state.to_string().chars().count() <= 48_000);
    }
    assert!(replay_questions()["consistent"]["instructions"]
        .as_str()
        .unwrap()
        .ends_with(FACT_PACKET_BOUNDARY));
}

#[test]
fn packet_replay_rejects_nonofficial_or_credential_bearing_endpoints() {
    for endpoint in [
        "https://api.typesafe.ai",
        "https://api.typesafe.ai/v1",
        "https://api.typesafe.ai/v1/systemone",
    ] {
        assert!(validate_official_endpoint(endpoint).is_ok());
    }
    for endpoint in [
        "http://api.typesafe.ai",
        "https://localhost/v1/systemone",
        "https://api.typesafe.ai.evil.test",
        "https://api.typesafe.ai:8443",
        "https://name:secret@api.typesafe.ai",
        "https://api.typesafe.ai?key=secret",
        "https://api.typesafe.ai#secret",
        "https://api.typesafe.ai/other",
    ] {
        assert!(validate_official_endpoint(endpoint).is_err());
    }
}
