//! NPC「不知道时补理由」对照（显式启用、只读、默认忽略）。
//!
//! 原样回放 405 的 NPC 对白请求（审计512），旧系统提示与插入
//! `NPC_UNKNOWN_WITHOUT_EXCUSE` 后的系统提示各调用 RUNS 次，参数与生产一致
//! （temperature 0.7、JSON 输出）。只记录回复与简单标记，供人工逐条阅读；
//! 不写业务数据、不刷审计、不改配置，失败不重试。
//!
//! YIDIAN_NPC_EXCUSE_LIVE=RUN_NPC_UNKNOWN_EXCUSE_AB_20261016
//! YIDIAN_NPC_EXCUSE_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_NPC_EXCUSE_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_NPC_EXCUSE_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>

use super::NPC_UNKNOWN_WITHOUT_EXCUSE;
use crate::{
    llm::{call_openai_compatible_model_observed, extract_json_payload, ResolvedModelConfig},
    services::narrative_mechanics::live_tests::{
        ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{env, fs::OpenOptions, path::{Path, PathBuf}, time::Instant};

const ACTIVATION: &str = "RUN_NPC_UNKNOWN_EXCUSE_AB_20261016";
const SOURCE_LOG_ID: i64 = 512;
const RUNS: usize = 8;
const ANCHOR: &str = "也不反向补造别处一定发生。";

/// 粗略标记，只用于排序人工阅读，不作为判定结论。
fn flags(prose: &str) -> Value {
    let excuse = ["不碰", "没碰", "没见过", "没经手", "不经手", "从不", "从来不", "不在场", "不归我"]
        .iter().filter(|w| prose.contains(**w)).collect::<Vec<_>>();
    let stretch = ["怎么错", "错的", "谁动", "谁放"].iter().filter(|w| prose.contains(**w)).collect::<Vec<_>>();
    json!({"selfExcuse":excuse,"scopeStretch":stretch,"keepsCoreAnswer":prose.contains("不等于")})
}

#[test]
#[ignore = "explicit paid replay of audit 512 NPC dialogue; read-only, no business writes or retries"]
fn live_npc_unknown_excuse_ab_20261016() -> Result<(), String> {
    if required_env("YIDIAN_NPC_EXCUSE_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用对照，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_EXCUSE_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_EXCUSE_ENCRYPTION_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_EXCUSE_REPORT")?);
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
    if model.name != "deepseek-flash" || !model.api_url.contains("api.deepseek.com") {
        return Err("对照仅允许官方 DeepSeek deepseek-flash".into());
    }
    let (skill_key, prompt): (String, String) = connection
        .query_row("SELECT skillKey,skill FROM LlmCallLog WHERE id=?1", [SOURCE_LOG_ID], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| "读取审计512失败")?;
    if skill_key != "npc.npc_dialogue" {
        return Err("审计512不是 NPC 对白".into());
    }
    let (old_system, user) = prompt.rsplit_once("\n\n").ok_or("审计提示缺少用户资料")?;
    if old_system.matches(ANCHOR).count() != 1 || old_system.contains(NPC_UNKNOWN_WITHOUT_EXCUSE) {
        return Err("旧系统提示锚点不唯一或已含新规则".into());
    }
    let new_system = old_system.replace(ANCHOR, &format!("{ANCHOR}{NPC_UNKNOWN_WITHOUT_EXCUSE}"));
    let params = Some(json!({"temperature":0.7,"response_format":{"type":"json_object"}}));

    let mut report = json!({"kind":"NPC_UNKNOWN_EXCUSE_AB","activation":ACTIVATION,"source":SOURCE_LOG_ID,
        "runs":RUNS,"params":params,"startedAtMs":timestamp_ms(),"results":[]});
    persist_report(&mut file, &report)?;
    for (variant, system) in [("old_prompt", old_system.to_string()), ("with_rule", new_system)] {
        for run in 0..RUNS {
            let started = Instant::now();
            let result = tauri::async_runtime::block_on(call_openai_compatible_model_observed(
                &model,
                vec![json!({"role":"system","content":system}), json!({"role":"user","content":user})],
                params.clone(), &key,
            ));
            let entry = match result {
                Ok(call) => {
                    let prose = extract_json_payload(&call.content).ok()
                        .and_then(|data| data["prose"].as_str().map(str::to_string)).unwrap_or_default();
                    json!({"variant":variant,"run":run,"latencyMs":started.elapsed().as_millis(),
                        "outputTokens":call.completion_tokens,"flags":flags(&prose),"prose":prose})
                }
                Err(failure) => json!({"variant":variant,"run":run,"status":"CALL_FAILED","error":failure.message}),
            };
            report["results"].as_array_mut().unwrap().push(entry);
            persist_report(&mut file, &report)?;
        }
    }
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}
