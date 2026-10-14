//! Opt-in four-case review only; original497 remains an undispatched baseline.
//! YIDIAN_ITEM_GROUNDING_LIVE=RUN_FOUR_ITEM_GROUNDING_CASES_495
//! Other explicit suffixes: DATABASE, FIXTURE, SOURCE_REPORT, MODEL_ID=1,
//! ENCRYPTION_KEY_PATH, REPORT (new absolute JSON), optional NETWORK_MODE=DIRECT.
use super::*;

const ACTIVATION_495: &str = "RUN_FOUR_ITEM_GROUNDING_CASES_495";
const SOURCE_SHA: &str = "07b335157c68ee7b831be377196f565428a9a7b56faba0c0ae807b263b8ebd88";
const FIXTURE_SHA: &str = "ef6f1dabf536c7b7a76b9a2acfb0c1011752e0b5bd53e66670b3a5e5a43b7206";
const CASES: [(&str, bool); 4] = [
    ("conservative_public_setup", true),
    ("unsupported_past_damp_and_drying", false),
    ("same_carried_lamp_relocated", false),
    ("ordinary_surface_and_light", true),
];

fn file_hash(path: &Path) -> Result<String, String> {
    let output = Command::new("node").args(["-e", "const f=require('fs'),c=require('crypto');process.stdout.write(c.createHash('sha256').update(f.readFileSync(process.argv[1])).digest('hex'));"])
        .arg(path).output().map_err(|_| "无法读取固定证据摘要")?;
    let hash = String::from_utf8(output.stdout).map_err(|_| "固定证据摘要无效")?;
    if !output.status.success() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("固定证据摘要无效".into());
    }
    Ok(hash)
}

fn fingerprints(paths: &[PathBuf]) -> Result<Value, String> {
    paths
        .iter()
        .map(|path| {
            Ok(json!({"path":path,"sha256":if path.exists(){Some(file_hash(path)?)}else{None}}))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(Value::Array)
}

fn audit_row(db: &Connection, id: i64) -> Result<Value, String> {
    db.query_row("SELECT id,worldbookId,branchId,skillKey,worldSkillModuleKey,modelName,providerName,skill,response,errorType,errorMessage,inputTokens,outputTokens,cost,latencyMs,createdAt FROM LlmCallLog WHERE id=?1", [id], |row| Ok(json!({
        "id":row.get::<_,i64>(0)?,"worldbookId":row.get::<_,i64>(1)?,"branchId":row.get::<_,i64>(2)?,
        "skillKey":row.get::<_,String>(3)?,"worldSkillModuleKey":row.get::<_,String>(4)?,
        "modelName":row.get::<_,String>(5)?,"providerName":row.get::<_,Option<String>>(6)?,
        "skill":row.get::<_,String>(7)?,"response":row.get::<_,Option<String>>(8)?,
        "errorType":row.get::<_,Option<String>>(9)?,"errorMessage":row.get::<_,Option<String>>(10)?,
        "inputTokens":row.get::<_,Option<i64>>(11)?,"outputTokens":row.get::<_,Option<i64>>(12)?,
        "cost":row.get::<_,Option<f64>>(13)?,"latencyMs":row.get::<_,i64>(14)?,"createdAt":row.get::<_,String>(15)?,
    }))).map_err(|_| "无法读取指定495/497审计".into())
}

fn sources_only(value: &Value) -> Value {
    let mut copy = value.clone();
    if let Some(object) = copy.as_object_mut() {
        object.remove("prose");
        object.remove("summary");
    }
    copy
}

fn checked_cases(fixture: &Value, original: &Value) -> Result<Vec<Value>, String> {
    let cases = fixture["cases"]
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or("必须恰有四个固定样例")?;
    for (case, (id, accepted)) in cases.iter().zip(CASES) {
        if case["id"] != id
            || case["synthetic"] != true
            || case["expectedAccepted"] != accepted
            || sources_only(&case["state"]) != sources_only(original)
            || case["state"]["prose"].as_str().is_none_or(|s| s.is_empty())
            || case["state"]["summary"].as_str().is_none()
            || case["candidate"]["prose"] != case["state"]["prose"]
            || case["candidate"]["summary"] != case["state"]["summary"]
            || case["candidate"]["currentTime"] != original["proposedCurrentTime"]
        {
            return Err("样例身份、预期、正文或495完整来源发生变化".into());
        }
    }
    Ok(cases.clone())
}

#[test]
#[ignore = "explicit four independent production reviews; read-only; no narrative replay, automatic retry or audit flush"]
fn live_four_item_grounding_cases_495() -> Result<(), String> {
    if required_env("YIDIAN_ITEM_GROUNDING_LIVE")? != ACTIVATION_495
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("须显式启用固定四例，密钥仅使用指定文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let get = |suffix: &str| {
        existing_absolute_file(&required_env(&format!("YIDIAN_ITEM_GROUNDING_{suffix}"))?)
    };
    let (database, fixture_path, source_path, key) = (
        get("DATABASE")?,
        get("FIXTURE")?,
        get("SOURCE_REPORT")?,
        get("ENCRYPTION_KEY_PATH")?,
    );
    for path in [&database, &fixture_path, &source_path] {
        ensure_isolated(path, &root)?;
    }
    if file_hash(&fixture_path)? != FIXTURE_SHA || file_hash(&source_path)? != SOURCE_SHA {
        return Err("固定fixture或原生报告摘要不符".into());
    }
    let load = |p: &Path| -> Result<Value, String> {
        serde_json::from_slice(&std::fs::read(p).map_err(|_| "无法读取固定文件")?)
            .map_err(|_| "固定文件不是JSON".into())
    };
    let (fixture, source) = (load(&fixture_path)?, load(&source_path)?);
    let source_key = existing_absolute_file(
        source["keyFile"]["path"]
            .as_str()
            .ok_or("原报告缺密钥文件路径绑定")?,
    )?;
    if key != source_key
        || file_hash(&key)?
            != source["keyFile"]["sha256"]
                .as_str()
                .ok_or("原报告缺密钥文件摘要绑定")?
    {
        return Err("指定密钥文件与原报告的路径或摘要不一致".into());
    }
    let connection = readonly_database(&database)?;
    let before = [audit_row(&connection, 495)?, audit_row(&connection, 497)?];
    let logs = source
        .pointer("/steps/opening/logs")
        .and_then(Value::as_array)
        .ok_or("原报告缺开场审计")?;
    for record in &before {
        let matching = logs
            .iter()
            .filter(|row| row["id"] == record["id"])
            .collect::<Vec<_>>();
        if record["worldbookId"] != 25
            || record["branchId"] != 74
            || record["modelName"] != "deepseek-flash"
            || matching.len() != 1
            || !record
                .as_object()
                .unwrap()
                .iter()
                .all(|(k, v)| matching[0].get(k) == Some(v))
        {
            return Err("数据库495/497与原报告不一致".into());
        }
    }
    if before[0]["skillKey"] != "narrative.mechanical_review"
        || before[0]["worldSkillModuleKey"] != "NARRATIVE_MECHANICAL_REVIEW"
        || !before[0]["errorType"].is_null()
        || before[1]["worldSkillModuleKey"] != "NARRATIVE_WRITER"
        || before[1]["errorType"] != "NARRATIVE_MECHANICAL_REJECTED"
    {
        return Err("原495/497身份或结果类型不符".into());
    }
    let (original_system, user) = before[0]["skill"]
        .as_str()
        .and_then(|s| s.rsplit_once("\n\n"))
        .ok_or("原495缺完整状态")?;
    let original: Value = serde_json::from_str(user).map_err(|_| "原495状态不是JSON")?;
    if !original_system.contains("GROUNDING_V1")
        || original != fixture["provenance"]["originalState"]
        || original.pointer("/narrativeGroundingContext/scope")
            != Some(&json!({"worldbookId":25,"branchId":74}))
        || original.pointer("/narrativeGroundingContext/history/records") != Some(&json!([]))
    {
        return Err("495来源被改写或混入NPC历史".into());
    }
    let raw_writer: Value =
        serde_json::from_str(before[1]["response"].as_str().ok_or("原497缺正文")?)
            .map_err(|_| "原497不是JSON")?;
    if raw_writer != fixture["retainedOriginal497"]["candidate"]
        || raw_writer["prose"] != original["prose"]
        || raw_writer["summary"] != original["summary"]
        || raw_writer["currentTime"] != original["proposedCurrentTime"]
    {
        return Err("原497与495候选不一致".into());
    }
    let cases = checked_cases(&fixture, &original)?;
    let model_id: i64 = required_env("YIDIAN_ITEM_GROUNDING_MODEL_ID")?
        .parse()
        .map_err(|_| "模型ID无效")?;
    if model_id != 1 {
        return Err("固定四例仅允许明确指定模型1".into());
    }
    let mut selected = model(&connection, model_id)?;
    let configured_network = selected.network_mode.clone();
    let override_mode = env::var("YIDIAN_ITEM_GROUNDING_NETWORK_MODE").ok();
    if let Some(mode) = &override_mode {
        if mode != "DIRECT" {
            return Err("只允许显式内存DIRECT覆盖，或不设置覆盖".into());
        }
        selected.network_mode = Some(mode.clone());
    }
    let plans = cases
        .iter()
        .map(|case| restore_plan(selected.clone(), &case["state"]))
        .collect::<Result<Vec<_>, _>>()?;
    let params = chat_review_params(&selected)?;
    let report_path = PathBuf::from(required_env("YIDIAN_ITEM_GROUNDING_REPORT")?);
    if !report_path.is_absolute()
        || report_path.extension().is_none_or(|s| s != "json")
        || !report_path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.contains("20261014"))
    {
        return Err("报告必须是新的绝对20261014 JSON路径".into());
    }
    let report_path = report_path
        .parent()
        .ok_or("报告缺父目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let protected = vec![
        database.clone(),
        PathBuf::from(format!("{}-wal", database.display())),
        fixture_path,
        source_path,
        key.clone(),
    ];
    let initial_hashes = fingerprints(&protected)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖也不续跑")?;
    let mut report = json!({"schemaVersion":1,"kind":"ITEM_GROUNDING_FOUR_FIXED_CASES_495","activation":ACTIVATION_495,"status":"PREPARED","maximumCalls":4,"retries":0,
        "syntheticCasesAreNotNativeSuccess":true,"original497NotDispatched":true,"readOnlyDatabase":true,"businessWrites":false,"auditFlush":false,"sourceAudits":before,"originalSystem":original_system,"sourceState":original,"fixtureSha256":FIXTURE_SHA,"sourceReportSha256":SOURCE_SHA,"protectedFiles":initial_hashes,
        "modelId":1,"modelName":selected.name,"configuredNetworkMode":configured_network,"inMemoryNetworkOverride":override_mode,"effectiveNetworkMode":selected.network_mode,"productionParams":params,"startedAtMs":timestamp_ms(),"cases":cases,"passed":null});
    for case in report["cases"].as_array_mut().unwrap() {
        case["status"] = json!("NOT_ATTEMPTED");
    }
    persist_report(&mut file, &report)?;
    let runtime_paths = paths(database, key);
    let mut all_matched = true;
    for (index, plan) in plans.iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["attemptedAtMs"] = json!(timestamp_ms());
        persist_report(&mut file, &report)?;
        let mut audit = NarrativeCallAudit::default();
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(call_review(
            &runtime_paths,
            plan,
            report["cases"][index]["state"].clone(),
            &mut audit,
        ));
        report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
        report["cases"][index]["observedCalls"] = audit.observed_calls();
        let call_failed = match result {
            Ok((accepted, confidence, result)) => {
                let matched =
                    Some(accepted) == report["cases"][index]["expectedAccepted"].as_bool();
                all_matched &= matched;
                report["cases"][index]["status"] = json!("COMPLETED");
                report["cases"][index]["verdict"] = json!({"accepted":accepted,"confidence":confidence,"matchedExpected":matched,"confidenceIsNotCalibratedProbability":true});
                report["cases"][index]["response"] = json!({"raw":result.raw_content,"data":result.data,"inputTokens":result.input_tokens,"outputTokens":result.output_tokens,"actualSystem":result.rendered_system_prompt,"actualUser":result.rendered_user_prompt});
                false
            }
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_error_kind(&error));
                true
            }
        };
        report["accounting"] = case_accounting(&report["cases"]);
        persist_report(&mut file, &report)?;
        let unchanged = fingerprints(&protected)? == initial_hashes
            && audit_row(&connection, 495)? == before[0]
            && audit_row(&connection, 497)? == before[1];
        report["sourceDatabaseFixtureAndKeyUnchanged"] = json!(unchanged);
        persist_report(&mut file, &report)?;
        if call_failed || !unchanged {
            report["status"] = json!("STOPPED");
            report["passed"] = json!(false);
            persist_report(&mut file, &report)?;
            return Err("调用/协议或来源保护失败，已保留真实结果，不重试".into());
        }
    }
    report["status"] = json!("COMPLETED");
    report["passed"] = json!(all_matched);
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    if all_matched {
        Ok(())
    } else {
        Err("固定四例存在语义预期不符，已保留全部结果，没有重试".into())
    }
}

#[test]
fn item_cases_keep_all_495_sources_and_fixed_expected_distribution() {
    let original = json!({"prose":"old","summary":"old","proposedCurrentTime":"now","mechanicalAuthority":{"inventory":"owned"},"narrativeGroundingContext":{"history":{"records":[]}}});
    let mut fixture = json!({"cases":CASES.iter().map(|(id,expected)|{let mut state=original.clone();state["prose"]=json!(id);json!({"id":id,"expectedAccepted":expected,"synthetic":true,"state":state,"candidate":{"prose":id,"summary":"old","currentTime":"now"}})}).collect::<Vec<_>>()});
    assert!(checked_cases(&fixture, &original).is_ok());
    fixture["cases"][1]["state"]["mechanicalAuthority"]["inventory"] = json!("at label table");
    assert!(checked_cases(&fixture, &original).is_err());
    fixture["cases"][1]["state"]["mechanicalAuthority"]["inventory"] = json!("owned");
    fixture["cases"][2]["expectedAccepted"] = json!(true);
    assert!(checked_cases(&fixture, &original).is_err());
}
