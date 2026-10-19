//! 作者审核金标准集：人工逐项标注的真实审核原稿（见 authoring_review_gold_set.json）。
//! 普通测试只校验夹具与评分口径并重算历史判定，不发起调用；付费回放须显式启用、只读、
//! 不重试、不写业务数据。
//!
//! YIDIAN_AUTHOR_REVIEW_GOLD=RUN_GOLD_SET_ONCE
//! YIDIAN_AUTHOR_REVIEW_GOLD_VARIANT=PRODUCTION | PREVIOUS_PRODUCTION | RECHECK | WORLD_MODEL（新模型合同与它自己的金标准集）
//! YIDIAN_AUTHOR_REVIEW_GOLD_PARAMS=（可选）DEFAULT | LOW_16384 | NON_THINKING_8192
//! YIDIAN_AUTHOR_REVIEW_GOLD_CASES=（可选）只回放这些案例 id，逗号分隔
//! YIDIAN_AUTHOR_REVIEW_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_AUTHOR_REVIEW_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_AUTHOR_REVIEW_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>
use super::*;
use crate::services::narrative_mechanics::live_tests::{
    ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
};
use futures_util::{stream, StreamExt};
use rusqlite::OpenFlags;
use std::{env, fs::OpenOptions, path::PathBuf};

const GOLD: &str = include_str!("authoring_review_gold_set.json");
/// 新模型合同 AUTHORING_WORLD_MODEL_V1 的金标准集（架构重设计第 3 阶段真实共创）
const MODEL_GOLD: &str = include_str!("authoring_review_model_gold_set.json");
const ACTIVATION: &str = "RUN_GOLD_SET_ONCE";
const MAX_CALLS: usize = 20;
const CONCURRENCY: usize = 4;

fn gold() -> Value {
    serde_json::from_str(GOLD).expect("金标准集是JSON")
}

fn cases() -> Vec<Value> {
    gold()["cases"].as_array().expect("cases").clone()
}

fn model_cases() -> Vec<Value> {
    serde_json::from_str::<Value>(MODEL_GOLD).expect("新模型金标准集是JSON")["cases"].as_array().expect("cases").clone()
}

/// 引文与 anchor 互相包含，或共享至少4个连续字符，视为指向同一处。
fn overlaps(quote: &str, anchor: &str) -> bool {
    if quote.contains(anchor) || anchor.contains(quote) {
        return true;
    }
    let chars = anchor.chars().collect::<Vec<_>>();
    chars.len() >= 4
        && chars
            .windows(4)
            .any(|window| quote.contains(&window.iter().collect::<String>()))
}

/// 每条报出的 issue 归入 MUST / MINOR / FALSE / UNMATCHED；同一处同时命中时优先 MUST。
fn classify(case: &Value, issue: &Value) -> (String, Option<String>, bool) {
    let path = issue["path"].as_str().unwrap_or_default();
    let quote = issue["quote"].as_str().unwrap_or_default();
    let code = issue["code"].as_str().unwrap_or_default();
    let matched = case["goldIssues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|gold| {
            gold["path"] == path && overlaps(quote, gold["anchor"].as_str().unwrap_or_default())
        })
        .min_by_key(|gold| match gold["severity"].as_str() {
            Some("MUST") => 0,
            Some("MINOR") => 1,
            _ => 2,
        });
    match matched {
        Some(gold) => {
            let codes = gold["codes"].as_array().unwrap();
            (
                gold["severity"].as_str().unwrap().to_string(),
                gold["id"].as_str().map(str::to_string),
                codes.iter().any(|value| value == code),
            )
        }
        None => ("UNMATCHED".into(), None, false),
    }
}

fn score_case(case: &Value, approved: bool, issues: &[Value]) -> Value {
    let expected = case["expectedApproved"].as_bool().unwrap();
    let classified = issues
        .iter()
        .map(|issue| {
            let (category, gold_id, code_agrees) = classify(case, issue);
            json!({"path":issue["path"],"code":issue["code"],"quote":issue["quote"],"reason":issue["reason"],
                "category":category,"goldId":gold_id,"codeAgrees":code_agrees})
        })
        .collect::<Vec<_>>();
    let must = case["goldIssues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|gold| gold["severity"] == "MUST")
        .map(|gold| gold["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    let located = must
        .iter()
        .filter(|id| {
            classified
                .iter()
                .any(|issue| issue["goldId"] == **id && issue["category"] == "MUST")
        })
        .count();
    json!({"id":case["id"],"expectedApproved":expected,"approved":approved,
        "outcome": match (expected, approved) {
            (true, true) => "CORRECT_APPROVE", (false, false) => "CORRECT_REJECT",
            (true, false) => "FALSE_REJECT", (false, true) => "MISSED_PROBLEM" },
        "mustTotal":must.len(),"mustLocated":located,"issues":classified})
}

fn summarize(scored: &[Value]) -> Value {
    let count = |outcome: &str| scored.iter().filter(|case| case["outcome"] == outcome).count();
    let issues = scored
        .iter()
        .flat_map(|case| case["issues"].as_array().unwrap().iter())
        .collect::<Vec<_>>();
    let category = |name: &str| issues.iter().filter(|issue| issue["category"] == name).count();
    let expected_approve = scored.iter().filter(|case| case["expectedApproved"] == true).count();
    let expected_reject = scored.len() - expected_approve;
    let must_total: u64 = scored.iter().map(|case| case["mustTotal"].as_u64().unwrap()).sum();
    let must_located: u64 = scored.iter().map(|case| case["mustLocated"].as_u64().unwrap()).sum();
    let supported = category("MUST") + category("MINOR");
    let must_codes = issues
        .iter()
        .filter(|issue| issue["category"] == "MUST" && issue["codeAgrees"] == true)
        .count();
    json!({"cases":scored.len(),"expectedApprove":expected_approve,"expectedReject":expected_reject,
        "correctApprove":count("CORRECT_APPROVE"),"correctReject":count("CORRECT_REJECT"),
        "falseRejects":count("FALSE_REJECT"),"missedProblems":count("MISSED_PROBLEM"),
        "mustTotal":must_total,"mustLocated":must_located,
        "reportedIssues":issues.len(),"mustIssues":category("MUST"),"minorIssues":category("MINOR"),
        "falseIssues":category("FALSE"),"unmatchedIssues":category("UNMATCHED"),
        "reasonPrecision": if issues.is_empty() { Value::Null } else { json!(supported as f64 / issues.len() as f64) },
        "mustCodeAgreement": if category("MUST") == 0 { Value::Null } else { json!(must_codes as f64 / category("MUST") as f64) }})
}

fn variant_request(case: &Value, variant: &str) -> Result<AuthoringReviewRequest, String> {
    let (plan, sources) = (case["plan"].clone(), case["sources"].clone());
    match variant {
        "WORLD_MODEL" => AuthoringReviewRequest::world_model(plan),
        "PRODUCTION" => AuthoringReviewRequest::new(plan, sources),
        "PREVIOUS_PRODUCTION" => AuthoringReviewRequest::new_previous(plan, sources),
        // 复核范围对照：应拒稿以金标准问题所在字段为改动，应批准稿以第一处阶段归纳为改动；
        // 范围扩到所在章节，与生产的自动措辞修订复核相同
        "RECHECK" => {
            let request = AuthoringReviewRequest::new(plan, sources)?;
            let mut seeds = case["goldIssues"].as_array().into_iter().flatten()
                .filter_map(|issue| issue["path"].as_str().map(str::to_string)).collect::<BTreeSet<_>>();
            if seeds.is_empty() {
                seeds.extend(request.claim_paths().into_iter().find(|path| path.ends_with("/resolution")));
            }
            let required = recheck_paths(&request.claim_paths(), &seeds);
            request.with_recheck(0, required)
        }
        _ => Err("未知金标准变体；仅允许 PRODUCTION、PREVIOUS_PRODUCTION、RECHECK 或 WORLD_MODEL".into()),
    }
}

#[test]
fn gold_set_anchors_are_exact_reviewable_paths() {
    let all = cases();
    assert_eq!(all.len(), 18);
    for case in &all {
        let must = case["goldIssues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|gold| gold["severity"] == "MUST");
        assert_eq!(case["expectedApproved"], !must, "{}", case["id"]);
        for variant in ["PRODUCTION", "PREVIOUS_PRODUCTION"] {
            let request = variant_request(case, variant).unwrap();
            let required = request.input["requiredPaths"].as_array().unwrap();
            // 上一版生产合同不核对解答计划；这些问题只要求现行合同定位
            for gold in case["goldIssues"].as_array().unwrap().iter().filter(|gold| variant == "PRODUCTION"
                || !gold["path"].as_str().unwrap().starts_with("/plan/world/answerPlan/")) {
                let path = gold["path"].as_str().unwrap();
                assert!(required.iter().any(|value| value == path), "{} {path}", case["id"]);
                let text = request.input.pointer(path).and_then(Value::as_str).unwrap();
                assert!(text.contains(gold["anchor"].as_str().unwrap()), "{} {path}", case["id"]);
                if gold["severity"] != "FALSE" {
                    assert!(!gold["codes"].as_array().unwrap().is_empty());
                    for code in gold["codes"].as_array().unwrap() {
                        assert!(issue_message(code.as_str().unwrap()).is_some());
                    }
                }
            }
        }
    }
}

#[test]
fn gold_scorer_reproduces_hand_labels_of_saved_verdicts() {
    let mut scored = Vec::new();
    for case in cases().iter().filter(|case| case["kind"] == "REAL") {
        let historical = &case["historical"];
        let issues = historical["issues"].as_array().unwrap();
        let result = score_case(case, historical["approved"].as_bool().unwrap(), issues);
        for label in historical["labels"].as_array().unwrap() {
            let issue = result["issues"]
                .as_array()
                .unwrap()
                .iter()
                .find(|issue| {
                    issue["path"] == label["path"]
                        && issue["code"] == label["code"]
                        && label["quote"]
                            .as_str()
                            .is_none_or(|quote| issue["quote"] == quote)
                })
                .unwrap_or_else(|| panic!("{} 缺少标注对应的历史 issue", case["id"]));
            let expected = match label["label"].as_str().unwrap() {
                "CORRECT" => ("MUST", true),
                "LOCATED_WRONG_CODE" => ("MUST", false),
                "MINOR" => ("MINOR", issue["codeAgrees"].as_bool().unwrap()),
                "FALSE" => ("FALSE", false),
                other => panic!("未知标注 {other}"),
            };
            assert_eq!(issue["category"], expected.0, "{} {}", case["id"], label["path"]);
            assert_eq!(issue["codeAgrees"], expected.1, "{} {}", case["id"], label["path"]);
        }
        assert_eq!(
            historical["labels"].as_array().unwrap().len(),
            issues.len(),
            "{} 每条历史 issue 都须人工标注",
            case["id"]
        );
        scored.push(result);
    }
    let summary = summarize(&scored);
    // 历史13次真实审核：无整稿误拒，但漏放3稿，13处必须问题只定位5处，11条理由中5条错误。
    assert_eq!(summary["falseRejects"], 0);
    assert_eq!(summary["missedProblems"], 3);
    assert_eq!(summary["mustLocated"], 5);
    assert_eq!(summary["reportedIssues"], 11);
    assert_eq!(summary["falseIssues"], 5);
}

#[test]
fn model_gold_set_anchors_are_exact_reviewable_paths() {
    let all = model_cases();
    assert!(all.len() >= 12, "第 3 阶段验收要求至少 12 例");
    for case in &all {
        let must = case["goldIssues"].as_array().unwrap().iter().any(|gold| gold["severity"] == "MUST");
        assert_eq!(case["expectedApproved"], !must, "{}", case["id"]);
        let request = variant_request(case, "WORLD_MODEL").unwrap_or_else(|error| panic!("{} {error}", case["id"]));
        let required = request.input["requiredPaths"].as_array().unwrap();
        for gold in case["goldIssues"].as_array().unwrap() {
            let path = gold["path"].as_str().unwrap();
            assert!(required.iter().any(|value| value == path), "{} {path}", case["id"]);
            let text = request.input.pointer(path).and_then(Value::as_str).unwrap();
            assert!(text.contains(gold["anchor"].as_str().unwrap()), "{} {path}", case["id"]);
            for code in gold["codes"].as_array().unwrap() {
                assert!(issue_message(code.as_str().unwrap()).is_some());
            }
        }
    }
    let approve = all.iter().filter(|case| case["expectedApproved"] == true).count();
    assert!(approve >= 3 && all.len() - approve >= 3, "正反例都要有");
}

#[test]
fn model_gold_scorer_reproduces_hand_labels_of_saved_verdicts() {
    let mut scored = Vec::new();
    for case in model_cases() {
        let historical = &case["historical"];
        let issues = historical["issues"].as_array().unwrap();
        let result = score_case(&case, historical["approved"].as_bool().unwrap(), issues);
        let labels = historical["labels"].as_array().unwrap();
        assert_eq!(labels.len(), issues.len(), "{} 每条历史 issue 都须人工标注", case["id"]);
        for label in labels {
            let issue = result["issues"].as_array().unwrap().iter()
                .find(|issue| issue["path"] == label["path"] && issue["code"] == label["code"])
                .unwrap_or_else(|| panic!("{} 缺少标注对应的历史 issue", case["id"]));
            let expected = match label["label"].as_str().unwrap() {
                "CORRECT" => ("MUST", true),
                "LOCATED_WRONG_CODE" => ("MUST", false),
                "MINOR" => ("MINOR", issue["codeAgrees"].as_bool().unwrap()),
                other => panic!("未知标注 {other}"),
            };
            assert_eq!(issue["category"], expected.0, "{} {}", case["id"], label["path"]);
            assert_eq!(issue["codeAgrees"], expected.1, "{} {}", case["id"], label["path"]);
        }
        scored.push(result);
    }
    let summary = summarize(&scored);
    // 第 3 阶段 13 次真实核验（含复核）：无误拒，漏放 1 稿（岭脚邮所开场替玩家做第一步），
    // 11 条理由 10 条定位到必须问题（1 条代码不对）、1 条属小瑕疵，没有错误理由。
    assert_eq!(summary["falseRejects"], 0);
    assert_eq!(summary["missedProblems"], 1);
    assert_eq!(summary["reportedIssues"], 11);
    assert_eq!(summary["mustIssues"], 10);
    assert_eq!(summary["falseIssues"], 0);
}

#[test]
fn gold_live_run_requires_exact_activation_and_bounded_calls() {
    assert!(model_cases().len() <= MAX_CALLS);
    assert!(cases().len() <= MAX_CALLS);
    assert!(variant_request(&cases()[0], "CONTINUATION").is_err());
}

#[test]
#[ignore = "explicit paid gold-set replay; read-only isolated copy, one call per case, no retries or business writes"]
fn live_authoring_review_gold_set() -> Result<(), String> {
    if required_env("YIDIAN_AUTHOR_REVIEW_GOLD")? != ACTIVATION
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("须明确启用金标准回放且仅使用指定密钥文件".into());
    }
    let variant = required_env("YIDIAN_AUTHOR_REVIEW_GOLD_VARIANT")?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_DATABASE")?)?;
    let key = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_KEY_PATH")?)?;
    ensure_isolated(&database, &root)?;
    // 可选：只回放列出的案例（逗号分隔 id），用于新案例或新规则的单项确认
    let only = env::var("YIDIAN_AUTHOR_REVIEW_GOLD_CASES").ok();
    let source = if variant == "WORLD_MODEL" { model_cases() } else { cases() };
    let all = source.into_iter().filter(|case| only.as_deref().is_none_or(|ids| {
        ids.split(',').any(|id| case["id"] == id.trim())
    })).collect::<Vec<_>>();
    if all.is_empty() || all.len() > MAX_CALLS {
        return Err("金标准案例数量超出上限".into());
    }
    // Validate every request before paying for any of them.
    let requests = all
        .iter()
        .map(|case| variant_request(case, &variant))
        .collect::<Result<Vec<_>, _>>()?;
    let db = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "不能只读打开隔离数据库")?;
    db.pragma_update(None, "query_only", true)
        .map_err(|_| "不能启用只读模式")?;
    let mut model=db.query_row("SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",[],|r|Ok(ResolvedModelConfig{name:r.get(0)?,provider:r.get(1)?,api_url:r.get(2)?,api_key:r.get(3)?,protocol:r.get(4)?,network_mode:r.get(5)?})).map_err(|_|"既有文本模型1不可用")?;
    let url = reqwest::Url::parse(&model.api_url).map_err(|_| "模型地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("api.deepseek.com")
        || model.name != "deepseek-flash"
        || crate::llm::model_protocol(&model) != crate::llm::ModelProtocol::OpenAiChat
    {
        return Err("金标准回放仅允许已配置的官方DeepSeek模型1".into());
    }
    // Explicit test-only routing; do not edit the user's saved configuration.
    model.network_mode = Some("DIRECT".into());
    // 可选：用测试专用的推理档位对照（2026-10-18 核验太慢，对照关闭推理后判定是否一致）
    let params_mode = env::var("YIDIAN_AUTHOR_REVIEW_GOLD_PARAMS").ok();
    let params = review_test_params(&model, params_mode.as_deref())?;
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
    let mut report = json!({"kind":"AUTHORING_REVIEW_GOLD_RUN","variant":variant,"paramsMode":params_mode,"readOnlyDatabase":true,
        "networkMode":"DIRECT","modelName":model.name,"params":params,"maximumCalls":all.len(),"retries":0,
        "concurrency":CONCURRENCY,"startedAtMs":timestamp_ms(),"cases":[],"summary":null});
    persist_report(&mut file, &report)?;
    let mut pending = stream::iter(all.iter().zip(&requests).map(|(case, request)| {
        let (model, key, params) = (&model, &key, params.clone());
        async move {
            let outcome = execute_review_with_params(model, request, key, Ok(params)).await;
            (case, request, outcome)
        }
    }))
    .buffer_unordered(CONCURRENCY);
    let mut scored = Vec::new();
    // Persist each completed call before waiting for the next; nothing is retried.
    while let Some((case, request, outcome)) = tauri::async_runtime::block_on(pending.next()) {
        let issues = outcome
            .verdict
            .as_ref()
            .map(|verdict| {
                verdict.issues.iter().map(|issue| json!({"path":issue.path,"code":issue.code,
                    "quote":issue.quote,"reason":issue.reason})).collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let score = outcome
            .verdict
            .is_some()
            .then(|| score_case(case, outcome.approved, &issues));
        report["cases"].as_array_mut().unwrap().push(json!({"id":case["id"],"contract":request.input["contract"],
            "systemPrompt":request.messages[0]["content"],
            "validVerdict":outcome.verdict.is_some(),"approved":outcome.approved,"score":score,
            "response":outcome.response,"inputTokens":outcome.input_tokens,"outputTokens":outcome.output_tokens,
            "latencyMs":outcome.latency_ms,"errorType":outcome.error_type,"failureDetail":outcome.failure_detail}));
        persist_report(&mut file, &report)?;
        if let Some(score) = score {
            scored.push(score);
        }
    }
    let invalid = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["validVerdict"] == false)
        .count();
    let latencies = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|case| case["latencyMs"].as_i64())
        .collect::<Vec<_>>();
    let outputs = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|case| case["outputTokens"].as_i64())
        .collect::<Vec<_>>();
    let mut summary = summarize(&scored);
    summary["invalidVerdicts"] = json!(invalid);
    summary["meanLatencyMs"] = json!(latencies.iter().sum::<i64>() / latencies.len().max(1) as i64);
    summary["maxLatencyMs"] = json!(latencies.iter().max());
    summary["meanOutputTokens"] = json!(outputs.iter().sum::<i64>() / outputs.len().max(1) as i64);
    report["summary"] = summary;
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}
