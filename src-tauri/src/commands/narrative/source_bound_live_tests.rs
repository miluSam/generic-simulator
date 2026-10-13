//! Explicit read-only comparison of source-bound narration. Normal tests never
//! call a provider. The contract remains test-only until the fixed cases pass.
//! Activation: YIDIAN_SOURCE_BOUND_LIVE=RUN_NINE_READONLY_CASES and absolute
//! DATABASE, FIXTURE, ENCRYPTION_KEY_PATH, REPORT paths under the same prefix;
//! MODEL_ID names an active Jev config. No retries or report overwrites.
use super::{source_bound, turn_facts};
use crate::{
    app_state::AppPaths,
    llm::jev::evaluate_jev,
    services::narrative_mechanics::live_tests::{
        ensure_isolated, existing_absolute_file, load_model, persist_report, required_env,
        safe_error_kind, timestamp_ms,
    },
};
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

#[test]
#[ignore = "explicit opt-in only: nine paid Jev requests, no retries or business writes"]
fn live_nine_source_bound_cases() -> Result<(), String> {
    if required_env("YIDIAN_SOURCE_BOUND_LIVE")? != "RUN_NINE_READONLY_CASES"
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("来源分段回放须显式启用并仅使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_SOURCE_BOUND_DATABASE")?)?;
    let fixture_path = existing_absolute_file(&required_env("YIDIAN_SOURCE_BOUND_FIXTURE")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture_path, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_SOURCE_BOUND_ENCRYPTION_KEY_PATH")?)?;
    let verified = Command::new("node")
        .arg(root.join("source-bound-fixture-v2-20261013.cjs"))
        .arg("--verified-json")
        .arg(&fixture_path)
        .output()
        .map_err(|_| "无法核对离线来源")?;
    if !verified.status.success() || verified.stdout.len() > 1_500_000 {
        return Err("来源分段样本的来源核对失败，未调用模型".into());
    }
    let fixture: Value = serde_json::from_slice(&verified.stdout).map_err(|_| "离线样本无效")?;
    let cases = fixture["cases"]
        .as_array()
        .filter(|cases| cases.len() == CASE_IDS.len())
        .ok_or("来源分段回放必须恰有九例")?;
    if fixture["schemaVersion"] != 1 || fixture["kind"] != "NARRATIVE_SOURCE_BOUND_FIXED_CASES" {
        return Err("来源分段样本版本无效".into());
    }
    let mut requests = Vec::new();
    for (case, id) in cases.iter().zip(CASE_IDS) {
        if case["id"] != id || !case["expectedAccepted"].is_boolean() {
            return Err("来源分段样本身份或预期无效".into());
        }
        let original = &case["state"];
        let packet = turn_facts::build_turn_fact_packet(
            &original["mechanicalAuthority"],
            &original["publicObservationContext"],
            &original["narrativeGroundingContext"],
        );
        let (state, questions) = source_bound::prepare_review(&packet, &case["candidate"])?;
        requests.push((state, questions));
    }
    let id = required_env("YIDIAN_SOURCE_BOUND_MODEL_ID")?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or("模型 ID 必须为正整数")?;
    let model = load_model(&database, id)?;
    let raw_report = PathBuf::from(required_env("YIDIAN_SOURCE_BOUND_REPORT")?);
    if !raw_report.is_absolute() || raw_report.extension().is_none_or(|ext| ext != "json") {
        return Err("报告必须是新的绝对 json 路径".into());
    }
    let parent = raw_report
        .parent()
        .ok_or("报告无父目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?;
    let report_path = parent.join(raw_report.file_name().ok_or("报告无文件名")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(report_path)
        .map_err(|_| "报告已存在或无法创建，不覆盖或续跑")?;
    let mut report = json!({"schemaVersion":1,"kind":"SOURCE_BOUND_FIXED_REPLAY","status":"PREPARED",
        "startedAtMs":timestamp_ms(),"modelId":id,"maximumCalls":9,"retries":0,"readOnlyDatabase":true,
        "productionBehaviorChanged":false,"threshold":0.9,"passed":null,
        "fixtureSha256":fixture["verifiedFixtureSha256"],"sourceHashes":fixture["upstreamSourceHashes"],"sourceFixture":fixture["sourceFixture"],
        "cases":cases.iter().zip(&requests).map(|(case,(state,questions))|json!({
            "id":case["id"],"expectedAccepted":case["expectedAccepted"],"status":"NOT_ATTEMPTED",
            "request":{"model":model.name,"state":state,"questions":questions}
        })).collect::<Vec<_>>()});
    persist_report(&mut file, &report)?;
    let paths = AppPaths {
        app_data_dir: root.clone(),
        database_path: database,
        vector_dir: root.join("unused-vector"),
        vector_model_dir: root.join("unused-model"),
        log_dir: root.join("unused-log"),
        settings_path: root.join("unused-settings"),
        clean_uninstall_script_path: root.join("unused-uninstall"),
        encryption_key_path: key,
        legacy_database_path: None,
    };
    let mut passed = true;
    for (index, (state, questions)) in requests.into_iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        persist_report(&mut file, &report)?;
        let started = Instant::now();
        let response =
            tauri::async_runtime::block_on(evaluate_jev(&paths, &model, state, questions.clone()));
        match response {
            Ok(response) => {
                report["cases"][index]["adapterResponse"] =
                    json!({"model":response.model,"answers":response.answers});
                report["cases"][index]["usage"] = json!({"inputTokens":response.input_tokens,"outputTokens":response.output_tokens});
                report["cases"][index]["latencyMs"] = json!(response.latency_ms);
                match source_bound::accepted_answers(&response.answers, &questions) {
                    Ok((accepted, probability)) => {
                        let matched = cases[index]["expectedAccepted"] == accepted;
                        passed &= matched;
                        report["cases"][index]["status"] = json!("COMPLETED");
                        report["cases"][index]["verdict"] = json!({"accepted":accepted,"minimumProbability":probability,"matchedExpected":matched});
                    }
                    Err(_) => {
                        passed = false;
                        report["cases"][index]["status"] = json!("INVALID_ANSWERS");
                    }
                }
            }
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_error_kind(&error));
                report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
                report["status"] = json!("STOPPED_AFTER_PROVIDER_ERROR");
                report["passed"] = json!(false);
                persist_report(&mut file, &report)?;
                return Err("来源分段回放服务失败，报告已保存；未重试".into());
            }
        }
        // A semantic mismatch is evidence, not a transport retry. Finish each
        // separately declared counterexample once to expose false acceptance.
        persist_report(&mut file, &report)?;
    }
    report["status"] = json!("COMPLETED");
    report["passed"] = json!(passed);
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    if passed {
        Ok(())
    } else {
        Err("来源分段固定验收存在不符项，完整报告已保留".into())
    }
}
