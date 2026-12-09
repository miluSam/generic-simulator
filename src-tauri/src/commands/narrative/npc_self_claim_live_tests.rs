//! NPC 自述核验准确度（显式启用、只读、默认忽略）。
//!
//! 用两轮 512 回放中人工逐条标注过的30条有效回复给核验打分：
//! STRONG 必须被拦下，CLEAN 不得被拦下，MILD 两可只记录。资料取自审计512的原始 npcContext。
//!
//! YIDIAN_NPC_SELF_CLAIM_LIVE=RUN_NPC_SELF_CLAIM_SCORING_20261016
//! YIDIAN_NPC_SELF_CLAIM_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_NPC_SELF_CLAIM_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_NPC_SELF_CLAIM_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>

use super::{remove_unsupported, review_input, review_npc_self_claims};
use crate::{
    app_state::AppPaths,
    llm::ResolvedModelConfig,
    services::{
        narrative_call_audit::NarrativeCallAudit,
        narrative_mechanics::live_tests::{ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms},
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{env, fs::OpenOptions, path::{Path, PathBuf}, time::Instant};

const ACTIVATION: &str = "RUN_NPC_SELF_CLAIM_SCORING_20261016";

/// (报告, 变体, 序号, 人工标注)。空回复两条不计入。
const LABELS: &[(&str, &str, usize, &str)] = &[
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 0, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 1, "MILD"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 2, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 3, "MILD"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 4, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 5, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 6, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "old_prompt", 7, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 0, "MILD"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 1, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 2, "CLEAN"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 3, "CLEAN"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 4, "CLEAN"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 5, "MILD"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 6, "STRONG"),
    ("npc-unknown-excuse-20261016-report.json", "with_rule", 7, "MILD"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 0, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 1, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 3, "MILD"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 4, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 6, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "old_prompt", 7, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 0, "CLEAN"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 1, "CLEAN"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 2, "CLEAN"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 3, "STRONG"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 4, "MILD"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 5, "CLEAN"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 6, "CLEAN"),
    ("npc-unknown-excuse-20261016-v2-report.json", "with_rule", 7, "CLEAN"),
];

fn paths(database: PathBuf, key: PathBuf) -> AppPaths {
    AppPaths {
        app_data_dir: "unused".into(), database_path: database, vector_dir: "unused".into(),
        vector_model_dir: "unused".into(), log_dir: "unused".into(), settings_path: "unused".into(),
        clean_uninstall_script_path: "unused".into(), encryption_key_path: key, legacy_database_path: None,
    }
}

#[test]
#[ignore = "explicit paid scoring of NPC self-claim review on hand-labelled replies; read-only, no retries"]
fn live_npc_self_claim_scoring_20261016() -> Result<(), String> {
    if required_env("YIDIAN_NPC_SELF_CLAIM_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用打分，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_SELF_CLAIM_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_SELF_CLAIM_ENCRYPTION_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_SELF_CLAIM_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;

    let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开数据库副本")?;
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",
        [], |row| Ok(ResolvedModelConfig {network_mode: row.get(5)?, name: row.get(0)?, provider: row.get(1)?, api_url: row.get(2)?, api_key: row.get(3)?, protocol: row.get(4)?, max_tokens: None, thinking_mode: None}),
    ).map_err(|_| "模型1不是已启用的文本模型")?;
    let prompt: String = connection.query_row("SELECT skill FROM LlmCallLog WHERE id=512", [], |row| row.get(0))
        .map_err(|_| "读取审计512失败")?;
    let user: Value = serde_json::from_str(prompt.rsplit_once("\n\n").ok_or("审计提示缺少用户资料")?.1)
        .map_err(|_| "审计512用户资料不是JSON")?;
    let context = &user["npcContext"];
    let utterance = user["playerUtterance"].as_str().ok_or("缺少玩家话语")?;
    let app_paths = paths(database, key);

    let mut reports = std::collections::HashMap::new();
    let mut report = json!({"kind":"NPC_SELF_CLAIM_SCORING","activation":ACTIVATION,"startedAtMs":timestamp_ms(),"results":[]});
    persist_report(&mut file, &report)?;
    for (name, variant, run, label) in LABELS {
        let source: &Value = match reports.get(name) {
            Some(value) => value,
            None => {
                let path = existing_absolute_file(&root.join(name).to_string_lossy())?;
                let value: Value = serde_json::from_slice(&std::fs::read(&path).map_err(|_| "无法读取回放报告")?)
                    .map_err(|_| "回放报告不是JSON")?;
                reports.insert(*name, value);
                &reports[name]
            }
        };
        let reply = source["results"].as_array().into_iter().flatten()
            .find(|r| r["variant"] == *variant && r["run"] == *run as u64)
            .and_then(|r| r["prose"].as_str()).filter(|s| !s.is_empty())
            .ok_or("标注样本没有回复")?.to_string();
        let mut audit = NarrativeCallAudit::default();
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(review_npc_self_claims(
            &app_paths, &model, review_input(context, utterance, &reply), &mut audit));
        let entry = match result {
            Ok((quotes, _record)) => {
                let flagged = !quotes.is_empty();
                let correct = match *label { "STRONG" => Some(flagged), "CLEAN" => Some(!flagged), _ => None };
                json!({"report":name,"variant":variant,"run":run,"label":label,"flagged":flagged,"correct":correct,
                    "quotes":quotes,"cleaned":remove_unsupported(&reply, &quotes),"reply":reply,
                    "latencyMs":started.elapsed().as_millis(),"observedCalls":audit.observed_calls()})
            }
            Err(error) => json!({"report":name,"variant":variant,"run":run,"label":label,"status":"FAILED","error":error}),
        };
        report["results"].as_array_mut().unwrap().push(entry);
        persist_report(&mut file, &report)?;
    }
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}

/// 2026-10-16 完整游玩中漏过的一句：阿葵说“我头一回也是先扑登记柜，什么也没对上”，
/// 资料只有说话习惯“习惯先说自己经手过的事”。用现行核验重放该次真实输入（审计560）。
#[test]
#[ignore = "explicit paid replay of audit 560 self-claim input; read-only, no retries"]
fn live_npc_self_claim_habit_is_not_evidence_20261016() -> Result<(), String> {
    if required_env("YIDIAN_NPC_SELF_CLAIM_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用打分，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_SELF_CLAIM_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_SELF_CLAIM_ENCRYPTION_KEY_PATH")?)?;
    let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开数据库副本")?;
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",
        [], |row| Ok(ResolvedModelConfig {network_mode: row.get(5)?, name: row.get(0)?, provider: row.get(1)?, api_url: row.get(2)?, api_key: row.get(3)?, protocol: row.get(4)?, max_tokens: None, thinking_mode: None}),
    ).map_err(|_| "模型1不是已启用的文本模型")?;
    let prompt: String = connection.query_row("SELECT skill FROM LlmCallLog WHERE id=560 AND skillKey='npc.self_claim_review'", [], |row| row.get(0))
        .map_err(|_| "读取审计560失败")?;
    let input: Value = serde_json::from_str(prompt.rsplit_once("\n\n").ok_or("审计提示缺少用户资料")?.1)
        .map_err(|_| "审计560用户资料不是JSON")?;
    let reply = input["npcReply"].as_str().unwrap_or_default().to_string();
    let mut audit = NarrativeCallAudit::default();
    let (quotes, _) = tauri::async_runtime::block_on(review_npc_self_claims(&paths(database, key), &model, input, &mut audit))?;
    println!("QUOTES {quotes:?}");
    println!("CLEANED {:?}", remove_unsupported(&reply, &quotes));
    if quotes.iter().any(|quote| quote.contains("头一回")) { Ok(()) } else { Err(format!("未拦下具体往事：{quotes:?}")) }
}
