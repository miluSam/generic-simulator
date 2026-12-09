//! NPC 对白空正文对照（显式启用、只读、默认忽略、不重试）。
//!
//! 2026-10-17 草原世界：玩家追问巴图「那你在北坡就只看见草被压过？没别的了？」，
//! NPC 对白连续三次（644/646/648）只返回空白，玩家无法继续交谈。原样回放 648 的请求，
//! 比较三种参数：生产参数（temperature 0.7 + JSON 输出）、去掉 JSON 输出模式、
//! 显式关闭推理。只记录是否空白与回复原文，供判断触发条件；不写业务数据。
//!
//! YIDIAN_NPC_EMPTY_LIVE=RUN_NPC_EMPTY_CONTENT_20261017
//! YIDIAN_NPC_EMPTY_DATABASE=<.codex-tmp/desktop-smoke 下含审计648的数据库只读副本>
//! YIDIAN_NPC_EMPTY_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_NPC_EMPTY_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>

use crate::{
    llm::{call_openai_compatible_model_observed, extract_json_payload, ResolvedModelConfig},
    services::narrative_mechanics::live_tests::{
        ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{env, fs::OpenOptions, path::{Path, PathBuf}, time::Instant};

const ACTIVATION: &str = "RUN_NPC_EMPTY_CONTENT_20261017";
const SOURCE_LOG_ID: i64 = 648;
const RUNS: usize = 4;

#[test]
#[ignore = "explicit paid replay of audit 648 NPC dialogue; read-only, no business writes or retries"]
fn live_npc_empty_content_20261017() -> Result<(), String> {
    if required_env("YIDIAN_NPC_EMPTY_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用对照，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_EMPTY_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_EMPTY_ENCRYPTION_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_EMPTY_REPORT")?);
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
    if !model.api_url.contains("api.deepseek.com") {
        return Err("对照仅允许官方 DeepSeek".into());
    }
    let (skill_key, prompt): (String, String) = connection
        .query_row("SELECT skillKey,skill FROM LlmCallLog WHERE id=?1", [SOURCE_LOG_ID], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| "读取审计648失败")?;
    if skill_key != "npc.npc_dialogue" {
        return Err("审计648不是 NPC 对白".into());
    }
    let (system, user) = prompt.rsplit_once("\n\n").ok_or("审计提示缺少用户资料")?;
    serde_json::from_str::<Value>(user).map_err(|_| "用户资料不是 JSON，切分位置不对")?;
    let messages = vec![json!({"role":"system","content":system}), json!({"role":"user","content":user})];
    let variants = [
        ("production", json!({"temperature":0.7,"response_format":{"type":"json_object"}})),
        ("no_json_mode", json!({"temperature":0.7})),
        ("thinking_disabled", json!({"temperature":0.7,"response_format":{"type":"json_object"},"thinking":{"type":"disabled"}})),
    ];

    let mut report = json!({"kind":"NPC_EMPTY_CONTENT","activation":ACTIVATION,"source":SOURCE_LOG_ID,
        "runs":RUNS,"model":model.name,"startedAtMs":timestamp_ms(),"results":[]});
    persist_report(&mut file, &report)?;
    for (variant, params) in &variants {
        for run in 0..RUNS {
            let started = Instant::now();
            let result = tauri::async_runtime::block_on(call_openai_compatible_model_observed(
                &model, messages.clone(), Some(params.clone()), &key,
            ));
            let entry = match result {
                Ok(call) => {
                    let prose = extract_json_payload(&call.content).ok()
                        .and_then(|data| data["prose"].as_str().map(str::to_string)).unwrap_or_default();
                    json!({"variant":variant,"run":run,"latencyMs":started.elapsed().as_millis(),
                        "outputTokens":call.completion_tokens,"blank":call.content.trim().is_empty(),
                        "prose":prose,"raw":call.content.chars().take(400).collect::<String>()})
                }
                Err(failure) => json!({"variant":variant,"run":run,"latencyMs":started.elapsed().as_millis(),
                    "status":"CALL_FAILED","error":failure.message}),
            };
            report["results"].as_array_mut().unwrap().push(entry);
            persist_report(&mut file, &report)?;
        }
    }
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}
