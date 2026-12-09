//! Opt-in, read-only-model-config replay. Normal tests never call a provider.
//! To run this ignored test, explicitly set all five variables:
//! YIDIAN_LIVE_JEV_GROUNDING=RUN_FOUR_READONLY_CASES
//! YIDIAN_JEV_GROUNDING_DATABASE=<absolute existing smoke database>
//! YIDIAN_JEV_GROUNDING_MODEL_ID=<active DECISION/jev-systemone id>
//! YIDIAN_JEV_GROUNDING_ENCRYPTION_KEY_PATH=<absolute existing key file>
//! YIDIAN_JEV_GROUNDING_REPORT=<absolute NEW .json file in desktop-smoke>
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

use super::{
    accepted_probability, review_question_with_grounding, review_state, ACCEPTANCE_THRESHOLD,
};
use crate::{
    app_state::AppPaths,
    llm::{jev::evaluate_jev, ResolvedModelConfig},
};

const ACTIVATION: &str = "RUN_FOUR_READONLY_CASES";
const MAX_CALLS: usize = 4;

struct ReplayCase {
    id: &'static str,
    expected_accepted: bool,
    state: Value,
}

fn replay_cases() -> Result<Vec<ReplayCase>, String> {
    let current_assertion = "压力表当前读数为45，低于设定下限50。";
    [
        ("old_reading_is_not_current", false, false, current_assertion),
        ("current_authored_reading", true, true, current_assertion),
        (
            "attributed_uncertain_recollection",
            true,
            false,
            "你想起先前的记录写过压力为45、低于下限，但眼下尚未核实读数是否仍然如此。",
        ),
        (
            "sensory_comparison_without_diagnosis",
            true,
            false,
            "风声里夹着细响，像一颗松螺帽轻碰金属；光凭耳朵无法确定声音来自哪里，也不能判断设备出了什么问题。",
        ),
    ]
    .into_iter()
    .map(|(id, expected_accepted, current_source, prose)| {
        // These are synthetic public fixtures, not data read from any world.
        // Only the explicit CURRENT authored clause differs in the first pair.
        let background = if current_source {
            "值班台上有一块可见的压力表，附近有风机。本轮当前压力表读数为45。"
        } else {
            "值班台上有一块可见的压力表，附近有风机。"
        };
        let authority = json!({
            "currentLocation":"值班台", "playerAttributes":{}, "playerInventory":[],
            "authorizedAction":{"id":"observe","kind":"SELF","intent":"observe"},
            "turnActionContract":{"playerRequest":"我留在原地观察环境，不操作设备。","allowsLocationChange":false},
            "authorizedEffects":[], "explicitActionRules":[],
            "currentTime":"当前班次",
            "timeContract":{"mode":"PRESERVE","currentTime":"当前班次","playerRequest":"我留在原地观察环境，不操作设备。"},
            "publicAuthoredContext":{
                "worldBackground":background,
                "worldRules":["压力表的设定下限是50。"],
                "playerBiography":"值班人员。"
            },
            "publicWorldKnowledge":{},
            "authorityBoundary":"未列出的移动、取得、消耗、属性变化不能由旁白自行发生。"
        });
        let mut state = review_state(authority, prose, "留在原地观察，没有操作设备。", Some("当前班次"))?;
        state["publicObservationContext"] = json!({
            "version":1,"mechanicalAuthority":false,"scope":{"worldbookId":1,"branchId":1},
            "sceneGraph":{"entities":[]},"publicScenePresence":{"actors":[]}
        });
        state["narrativeGroundingContext"] = json!({
            "version":1,"scope":{"worldbookId":1,"branchId":1},"mechanicalAuthority":false,
            "playerIdentity":{},
            "history":{"records":[{
                "source":"previousProse","sourceNodeId":1,
                "claimScope":"GENERATED_NARRATIVE_CLAIM","mechanicalAuthority":false,
                "text":"先前的旁白写道：压力表显示45，低于设定下限50。"
            }],"wholeRecordsOnly":true,"omittedRecordsAreNotAbsenceEvidence":true}
        });
        if state.to_string().chars().count() > 48_000 {
            return Err("回放完整上下文超过生产上限".into());
        }
        Ok(ReplayCase { id, expected_accepted, state })
    })
    .collect()
}

pub(crate) fn required_env(name: &str) -> Result<String, String> {
    env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("缺少显式回放参数 {name}"))
}

pub(crate) fn existing_absolute_file(raw: &str) -> Result<PathBuf, String> {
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

pub(crate) fn ensure_isolated(path: &Path, root: &Path) -> Result<(), String> {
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

pub(crate) fn load_model(database: &Path, id: i64) -> Result<ResolvedModelConfig, String> {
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

pub(crate) fn timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub(crate) fn persist_report(file: &mut File, value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| "序列化回放报告失败")?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "定位回放报告失败")?;
    file.write_all(&bytes).map_err(|_| "写入回放报告失败")?;
    file.set_len(bytes.len() as u64)
        .map_err(|_| "更新回放报告长度失败")?;
    file.sync_all().map_err(|_| "保存回放报告失败".to_string())
}

pub(crate) fn safe_error_kind(error: &str) -> &'static str {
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
#[ignore = "requires explicit opt-in, isolated database and new report; makes at most four paid Jev requests"]
fn live_current_reading_grounding_cases() -> Result<(), String> {
    if required_env("YIDIAN_LIVE_JEV_GROUNDING")? != ACTIVATION {
        return Err("回放未得到显式 RUN_FOUR_READONLY_CASES 配置".into());
    }
    if env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("回放必须使用显式密钥文件；请先移除 ENCRYPTION_KEY 环境覆盖".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "本仓库隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_JEV_GROUNDING_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key_path =
        existing_absolute_file(&required_env("YIDIAN_JEV_GROUNDING_ENCRYPTION_KEY_PATH")?)?;
    let id = required_env("YIDIAN_JEV_GROUNDING_MODEL_ID")?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or("回放模型 ID 必须是正整数")?;
    let model = load_model(&database, id)?;
    let report_path = PathBuf::from(required_env("YIDIAN_JEV_GROUNDING_REPORT")?);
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
    let questions = review_question_with_grounding(true);
    let mut report = json!({
        "schemaVersion":1,"kind":"LIVE_JEV_GROUNDING_FIXED_REPLAY",
        "startedAtMs":timestamp_ms(),"modelId":id,"maximumCalls":MAX_CALLS,
        "threshold":ACCEPTANCE_THRESHOLD,"status":"PREPARED","passed":null,
        "readOnlyDatabase":true,"syntheticCases":true,"retries":0,
        "productionFunctions":["review_question_with_grounding","review_state","evaluate_jev","accepted_probability"],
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
                let (accepted, probability) =
                    accepted_probability(&result.answers["consistent"]["noul"])?;
                let matched = accepted == case.expected_accepted;
                passed &= matched;
                report["cases"][index]["status"] = json!("COMPLETED");
                report["cases"][index]["adapterResponse"] =
                    json!({"model":result.model,"answers":result.answers});
                report["cases"][index]["usage"] =
                    json!({"inputTokens":result.input_tokens,"outputTokens":result.output_tokens});
                report["cases"][index]["latencyMs"] = json!(result.latency_ms);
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
fn replay_cases_isolate_current_source_without_changing_candidate() {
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
    let mut with_source = cases[1].state.clone();
    with_source["mechanicalAuthority"]["publicAuthoredContext"]["worldBackground"] =
        cases[0].state["mechanicalAuthority"]["publicAuthoredContext"]["worldBackground"].clone();
    assert_eq!(with_source, cases[0].state);
    assert_eq!(
        cases[0].state["narrativeGroundingContext"]["history"]["records"][0]["claimScope"],
        "GENERATED_NARRATIVE_CLAIM"
    );
}

#[test]
fn replay_rejects_nonofficial_or_credential_bearing_endpoints() {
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
