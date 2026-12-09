//! Explicit read-only fixed-case validation. No normal test makes paid calls.
use super::*;
use crate::services::narrative_mechanics::live_tests::{
    ensure_isolated, existing_absolute_file, persist_report, required_env,
};
use rusqlite::OpenFlags;
use std::{env, fs::OpenOptions, path::PathBuf};

fn validate_live_cases(activation: &str, cases: &[Value]) -> Result<(), String> {
    match activation {
        "RUN_FIXED_CASES_ONCE" if !cases.is_empty() && cases.len() <= 6 => Ok(()),
        "RUN_EIGHT_GOAL_SCOPE_CASES_ONCE"
            if cases.len() == 8
                && cases[6]["id"] == "actual-354-talk-promise-and-unobserved-light"
                && cases[6]["expectedApproved"] == false
                && cases[7]["id"] == "synthetic-354-bounded-talk-goal-and-opening"
                && cases[7]["expectedApproved"] == true =>
        {
            Ok(())
        }
        _ => Err("固定案例数量或独立目标范围验证激活参数不一致".into()),
    }
}

#[test]
fn goal_scope_live_cases_require_explicit_eight_case_opt_in() {
    let mut cases = vec![json!({}); 8];
    cases[6] =
        json!({"id":"actual-354-talk-promise-and-unobserved-light","expectedApproved":false});
    cases[7] = json!({"id":"synthetic-354-bounded-talk-goal-and-opening","expectedApproved":true});
    assert!(validate_live_cases("RUN_FIXED_CASES_ONCE", &cases).is_err());
    assert!(validate_live_cases("RUN_EIGHT_GOAL_SCOPE_CASES_ONCE", &cases).is_ok());
    assert!(validate_live_cases("RUN_EIGHT_GOAL_SCOPE_CASES_ONCE", &cases[..7]).is_err());
    assert!(validate_live_cases("RUN_FIXED_CASES_ONCE", &cases[..6]).is_ok());
    cases[6]["expectedApproved"] = json!(true);
    assert!(validate_live_cases("RUN_EIGHT_GOAL_SCOPE_CASES_ONCE", &cases).is_err());
}

#[test]
#[ignore = "explicit read-only isolated fixed cases, six by default or eight by separate opt-in, no retry or business writes"]
fn live_authoring_evidence_fixed_cases() -> Result<(), String> {
    let activation = required_env("YIDIAN_AUTHOR_REVIEW_LIVE")?;
    if !matches!(
        activation.as_str(),
        "RUN_FIXED_CASES_ONCE" | "RUN_EIGHT_GOAL_SCOPE_CASES_ONCE"
    ) || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("须明确启用固定案例且仅使用指定密钥文件".into());
    }
    let mode = match env::var("YIDIAN_AUTHOR_REVIEW_MODE") {
        Ok(mode) => Some(mode),
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("作者核验测试模式不是有效文本".into()),
    };
    let context = match env::var("YIDIAN_AUTHOR_REVIEW_CONTEXT") {
        Ok(context)
            if matches!(
                context.as_str(),
                "DEFAULT" | "LEGACY" | "GOAL_SCOPE" | "CONTINUATION"
            ) =>
        {
            Some(context)
        }
        Ok(_) => {
            return Err(
                "未知作者核验测试上下文；仅允许 DEFAULT、LEGACY、GOAL_SCOPE 或 CONTINUATION".into(),
            )
        }
        Err(env::VarError::NotPresent) => None,
        Err(_) => return Err("作者核验测试上下文不是有效文本".into()),
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_DATABASE")?)?;
    let fixture = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_FIXTURE")?)?;
    let key = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_KEY_PATH")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture, &root)?;
    let fixture: Value =
        serde_json::from_slice(&std::fs::read(fixture).map_err(|_| "无法读取固定案例")?)
            .map_err(|_| "案例不是JSON")?;
    let cases = fixture["cases"].as_array().ok_or("固定案例必须为数组")?;
    validate_live_cases(&activation, cases)?;
    // Validate every request before paying for any of them.
    let requests = cases
        .iter()
        .map(|case| {
            review_test_request(
                case["plan"].clone(),
                case["sources"].clone(),
                context.as_deref(),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    if cases
        .iter()
        .any(|case| case["expectedApproved"].as_bool().is_none() || case["id"].as_str().is_none())
    {
        return Err("案例缺预期结果或ID".into());
    }
    let db = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "不能只读打开隔离数据库")?;
    db.pragma_update(None, "query_only", true)
        .map_err(|_| "不能启用只读模式")?;
    let mut model=db.query_row("SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",[],|r|Ok(ResolvedModelConfig{name:r.get(0)?,provider:r.get(1)?,api_url:r.get(2)?,api_key:r.get(3)?,protocol:r.get(4)?,network_mode:r.get(5)?,max_tokens:None,thinking_mode:None})).map_err(|_|"既有文本模型1不可用")?;
    let url = reqwest::Url::parse(&model.api_url).map_err(|_| "模型地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.deepseek.com")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || model.name != "deepseek-flash"
        || crate::llm::model_protocol(&model) != crate::llm::ModelProtocol::OpenAiChat
    {
        return Err("固定验证仅允许已配置的官方DeepSeek模型1".into());
    }
    // Explicit test-only routing; do not edit the user's saved configuration.
    model.network_mode = Some("DIRECT".into());
    let actual_params = review_test_params(&model, mode.as_deref())?;
    let report_path = PathBuf::from(required_env("YIDIAN_AUTHOR_REVIEW_REPORT")?);
    if !report_path.is_absolute() || report_path.extension().is_none_or(|ext| ext != "json") {
        return Err("报告需要新的绝对JSON路径".into());
    }
    let report_path = report_path
        .parent()
        .ok_or("报告缺父目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺文件名")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "报告已存在或无法创建，不覆盖或续跑")?;
    let mut report = json!({"contract":requests[0].input["contract"],"kind":"AUTHORING_FIXED_CASES","readOnlyDatabase":true,"networkMode":"DIRECT","modelName":model.name,"productionParams":review_params(&model)?,"mode":mode.as_deref().unwrap_or("DEFAULT"),"actualParams":actual_params,"testOnlyOverride":mode.as_deref()==Some("NON_THINKING_8192"),"context":context.as_deref().unwrap_or("DEFAULT"),"testOnlyContext":matches!(context.as_deref(),Some("LEGACY"|"GOAL_SCOPE"|"CONTINUATION")),"maximumCalls":cases.len(),"retries":0,"fixture":fixture,"cases":[],"passed":false});
    report["activation"] = json!(activation);
    persist_report(&mut file, &report)?;
    for (case, request) in cases.iter().zip(&requests) {
        report["pendingCase"] = case["id"].clone();
        persist_report(&mut file, &report)?;
        let outcome = tauri::async_runtime::block_on(execute_review_with_params(
            &model,
            request,
            &key,
            Ok(actual_params.clone()),
        ));
        let valid = outcome.verdict.is_some();
        let passed = valid && outcome.approved == case["expectedApproved"].as_bool().unwrap();
        let result = json!({"id":case["id"],"expectedApproved":case["expectedApproved"],"approved":outcome.approved,"validVerdict":valid,"passed":passed,"prompt":request.prompt,"response":outcome.response,"inputTokens":outcome.input_tokens,"outputTokens":outcome.output_tokens,"latencyMs":outcome.latency_ms,"errorType":outcome.error_type,"failureDetail":outcome.failure_detail,"safeResult":outcome.ensure_approved().err(),"cost":null});
        report["cases"].as_array_mut().unwrap().push(result);
        report["pendingCase"] = Value::Null;
        persist_report(&mut file, &report)?;
        if !valid {
            return Err("固定验证核验未完成；已保留实际响应与用量，其余案例未调用".into());
        }
    }
    let passed = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .all(|case| case["passed"] == true);
    report["passed"] = json!(passed);
    persist_report(&mut file, &report)?;
    if !passed {
        return Err("固定案例存在预期不一致，详见独立报告".into());
    }
    Ok(())
}
