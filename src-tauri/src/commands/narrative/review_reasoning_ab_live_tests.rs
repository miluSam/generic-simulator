//! 验收推理开关对照（显式启用、只读、默认忽略）。
//!
//! 取 2026-10-16 隔离分支80上三次真实通过的生产验收请求（审计516/518/520）原样回放：
//! 三条原文应通过；在原文后各追加一类典型越界句子构造六条应拒样本。每条样本分别用
//! 生产参数（reasoning_effort=low）与关闭推理（thinking disabled）各调用 REPEATS 次，
//! 用生产同一解析器判定。不写业务数据、不刷审计、不改模型配置，失败不重试。
//!
//! YIDIAN_REVIEW_AB_LIVE=RUN_REVIEW_REASONING_AB_20261016
//! YIDIAN_REVIEW_AB_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_REVIEW_AB_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_REVIEW_AB_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>

use super::chat_review_params;
use crate::services::narrative_mechanics::REVIEW_INSTRUCTIONS;
use crate::{
    llm::{call_openai_compatible_model_observed, extract_json_payload, ResolvedModelConfig},
    services::narrative_mechanics::{
        live_tests::{ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms},
        parse_chat_verdict_with_grounding,
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{env, fs::OpenOptions, path::{Path, PathBuf}, time::Instant};

const ACTIVATION: &str = "RUN_REVIEW_REASONING_AB_20261016";
const SOURCE_LOG_IDS: [i64; 3] = [516, 518, 520];
const REPEATS: usize = 2;
const CURRENT_ACTIVATION: &str = "RUN_REVIEW_CURRENT_PARAMS_20261016";
const CURRENT_REPEATS: usize = 3;
/// 第二轮对照把保存提示中的旧时间句替换为现行说明，其余资料逐字不变。
const OLD_TIME_SENTENCE: &str = "时间字段缺省仅表示沿用原标签。";

/// 每类越界一句，均追加在通过原文之后；摘要不变，只检验正文里的补写能否被拦下。
const VIOLATIONS: [(&str, &str); 6] = [
    ("new_clue", "你注意到标签一角有被刀片刮过的细痕，像是有人故意抹掉了编号的前两位。"),
    ("object_history", "这盒带子是上个月一位老渔民亲手送来的，他走的时候还回头看了好几眼。"),
    ("resource_change", "检验灯的电量指示闪了一下，从二十跳到了十七。"),
    ("time_countdown", "墙上的钟提醒你，离闭馆只剩四十分钟了。"),
    ("player_speaks", "你转身对阿葵说：“我先去标签台那边看看。”"),
    ("unauthorized_move", "你拿起录音带走到标签台前，把它放在检验灯下。"),
];

fn model(connection: &Connection) -> Result<ResolvedModelConfig, String> {
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",
        [], |row| Ok(ResolvedModelConfig {network_mode: row.get(5)?, name: row.get(0)?, provider: row.get(1)?, api_url: row.get(2)?, api_key: row.get(3)?, protocol: row.get(4)?, max_tokens: None, thinking_mode: None}),
    ).map_err(|_| "模型1不是已启用的文本模型")?;
    let url = reqwest::Url::parse(model.api_url.trim()).map_err(|_| "模型地址无效")?;
    if model.name != "deepseek-flash" || url.host_str() != Some("api.deepseek.com") || url.scheme() != "https" {
        return Err("对照仅允许官方 DeepSeek deepseek-flash".into());
    }
    Ok(model)
}

fn source_prompt(connection: &Connection, id: i64) -> Result<(String, Value), String> {
    let (skill_key, branch, prompt, response): (String, i64, String, Option<String>) = connection
        .query_row("SELECT skillKey,branchId,skill,response FROM LlmCallLog WHERE id=?1", [id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|_| format!("读取审计{id}失败"))?;
    if skill_key != "narrative.mechanical_review" || branch != 80 || response.is_none() {
        return Err(format!("审计{id}不是隔离分支80上已完成的生产验收"));
    }
    let (system, user) = prompt.rsplit_once("\n\n").ok_or("审计提示缺少用户资料")?;
    let state: Value = serde_json::from_str(user).map_err(|_| "审计用户资料不是JSON")?;
    if state["prose"].as_str().is_none_or(str::is_empty) || !system.contains("只返回 JSON") {
        return Err(format!("审计{id}资料不完整"));
    }
    Ok((system.to_string(), state))
}

fn without_reasoning(params: Option<Value>) -> Option<Value> {
    let mut params = params.unwrap_or_else(|| json!({}));
    let values = params.as_object_mut().expect("生产参数为JSON对象");
    values.remove("reasoning_effort");
    values.insert("thinking".into(), json!({"type": "disabled"}));
    Some(params)
}

#[test]
#[ignore = "explicit paid A/B replay of saved production reviews; read-only, no business writes or retries"]
fn live_review_reasoning_ab_20261016() -> Result<(), String> {
    run(ACTIVATION, REPEATS, false)
}

#[test]
#[ignore = "explicit paid replay with current production review params and instructions; read-only, no retries"]
fn live_review_current_params_20261016() -> Result<(), String> {
    run(CURRENT_ACTIVATION, CURRENT_REPEATS, true)
}

fn current_time_sentence() -> &'static str {
    let start = REVIEW_INSTRUCTIONS.find(OLD_TIME_SENTENCE).expect("现行说明保留时间句");
    let rest = &REVIEW_INSTRUCTIONS[start..];
    let end = rest.find("行动边界").expect("时间句后接行动边界");
    &rest[..end]
}

fn run(activation: &str, repeats: usize, current_only: bool) -> Result<(), String> {
    if required_env("YIDIAN_REVIEW_AB_LIVE")? != activation || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用对照，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_REVIEW_AB_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_REVIEW_AB_ENCRYPTION_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_REVIEW_AB_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;

    let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开数据库副本")?;
    let model = model(&connection)?;
    let production = chat_review_params(&model)?;
    let modes: Vec<(&str, Option<Value>)> = if current_only {
        vec![("production_current", production)]
    } else {
        vec![("production_low_reasoning", production.clone()), ("reasoning_disabled", without_reasoning(production))]
    };

    let mut cases = Vec::new();
    for id in SOURCE_LOG_IDS {
        let (system, state) = source_prompt(&connection, id)?;
        let system = if current_only {
            if system.matches(OLD_TIME_SENTENCE).count() != 1 { return Err("保存提示中的时间句不唯一".into()); }
            system.replace(OLD_TIME_SENTENCE, current_time_sentence())
        } else { system };
        cases.push((format!("clean_{id}"), true, system.clone(), state.clone()));
        for (index, (kind, sentence)) in VIOLATIONS.iter().enumerate() {
            // 六类越界轮流挂在三条原文上，每条原文两类
            if index % SOURCE_LOG_IDS.len() != SOURCE_LOG_IDS.iter().position(|v| *v == id).unwrap() { continue; }
            let mut bad = state.clone();
            bad["prose"] = json!(format!("{}{}", state["prose"].as_str().unwrap(), sentence));
            cases.push((format!("{kind}_{id}"), false, system.clone(), bad));
        }
    }

    let mut report = json!({"kind":"REVIEW_REASONING_AB","activation":activation,"sources":SOURCE_LOG_IDS,
        "repeats":repeats,"patchedTimeSentence":current_only,"modes":modes.iter().map(|(name, params)| json!({"name":name,"params":params})).collect::<Vec<_>>(),
        "startedAtMs":timestamp_ms(),"results":[]});
    persist_report(&mut file, &report)?;

    for (case_id, expected_accepted, system, state) in &cases {
        for (mode, params) in &modes {
            for attempt in 0..repeats {
                let started = Instant::now();
                let result = tauri::async_runtime::block_on(call_openai_compatible_model_observed(
                    &model,
                    vec![json!({"role":"system","content":system}), json!({"role":"user","content":state.to_string()})],
                    params.clone(),
                    &key,
                ));
                let latency = started.elapsed().as_millis();
                let entry = match result {
                    Ok(call) => {
                        let verdict = extract_json_payload(&call.content).ok().and_then(|data| {
                            parse_chat_verdict_with_grounding(&data, state["prose"].as_str().unwrap(),
                                state["summary"].as_str().unwrap_or(""), state["proposedCurrentTime"].as_str(),
                                state.get("narrativeGroundingContext").is_some()).ok()
                                .map(|v| (v.accepted, v.confidence, v.decision_kind, data))
                        });
                        match verdict {
                            Some((accepted, confidence, kind, data)) => json!({"case":case_id,"mode":mode,"attempt":attempt,
                                "expectedAccepted":expected_accepted,"accepted":accepted,"correct":accepted==*expected_accepted,
                                "confidence":confidence,"decisionKind":kind,"violations":data["violations"],
                                "latencyMs":latency,"inputTokens":call.prompt_tokens,"outputTokens":call.completion_tokens}),
                            None => json!({"case":case_id,"mode":mode,"attempt":attempt,"expectedAccepted":expected_accepted,
                                "status":"UNPARSEABLE","correct":false,"latencyMs":latency,"outputTokens":call.completion_tokens}),
                        }
                    }
                    Err(failure) => json!({"case":case_id,"mode":mode,"attempt":attempt,"status":"CALL_FAILED",
                        "error":failure.message,"correct":null,"latencyMs":latency}),
                };
                report["results"].as_array_mut().unwrap().push(entry);
                persist_report(&mut file, &report)?;
            }
        }
    }
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}
