//! 作者核验输出上限（显式启用、只读、默认忽略、不重试）。
//!
//! 2026-10-17 草原共创的真实核验 598 把 16384 输出全部用在推理上、没有结论（约1/9的核验如此）。
//! 用同一次请求原文、只把 max_tokens 提到 32768 重放一次：确认官方接口接受该上限，并看能否给出结论。
//!
//! YIDIAN_AUTHOR_REVIEW_LIMIT=RUN_REVIEW_LIMIT_20261017
//! YIDIAN_AUTHOR_REVIEW_LIMIT_DATABASE=<.codex-tmp/desktop-smoke 下含审计598的数据库只读副本>
//! YIDIAN_AUTHOR_REVIEW_LIMIT_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>

use super::review_params;
use crate::{
    llm::{call_openai_compatible_model_observed, extract_json_payload, ResolvedModelConfig},
    services::narrative_mechanics::live_tests::{ensure_isolated, existing_absolute_file, required_env},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{env, path::Path, time::Instant};

#[test]
#[ignore = "explicit paid replay of authoring review 598 with a larger output limit; read-only, no retries"]
fn live_author_review_larger_output_limit_20261017() -> Result<(), String> {
    if required_env("YIDIAN_AUTHOR_REVIEW_LIMIT")? != "RUN_REVIEW_LIMIT_20261017" || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_LIMIT_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_AUTHOR_REVIEW_LIMIT_ENCRYPTION_KEY_PATH")?)?;
    let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开数据库副本")?;
    let model = connection.query_row(
        "SELECT name,provider,apiUrl,apiKey,callMethod,networkMode FROM ModelConfig WHERE id=1 AND modelType='CHAT' AND isActive=1",
        [], |row| Ok(ResolvedModelConfig {network_mode: row.get(5)?, name: row.get(0)?, provider: row.get(1)?, api_url: row.get(2)?, api_key: row.get(3)?, protocol: row.get(4)?, max_tokens: None, thinking_mode: None}),
    ).map_err(|_| "模型1不是已启用的文本模型")?;
    let prompt: String = connection.query_row(
        "SELECT skill FROM LlmCallLog WHERE id=598 AND skillKey='story.authoring_evidence_review'", [], |row| row.get(0))
        .map_err(|_| "读取审计598失败")?;
    // 核验审计保存的是完整消息列表，原样重放
    let messages: Vec<Value> = serde_json::from_str(&prompt).map_err(|_| "审计598不是消息列表")?;
    let mut params = review_params(&model)?.ok_or("核验参数为空")?;
    params["max_tokens"] = json!(32768);
    let started = Instant::now();
    let result = tauri::async_runtime::block_on(call_openai_compatible_model_observed(
        &model,
        messages,
        Some(params),
        &key,
    ));
    let seconds = started.elapsed().as_secs();
    match result {
        Ok(result) => {
            let verdict = extract_json_payload(&result.content).map_err(|_| "结论不是JSON")?;
            println!("SECONDS {seconds} OUTPUT_TOKENS {:?}", result.completion_tokens);
            println!("APPROVED {} ISSUES {}", verdict["approved"], verdict["issues"]);
            Ok(())
        }
        Err(failure) => Err(format!("{seconds}s {:?} {}", failure.response.and_then(|r| r.completion_tokens), failure.message)),
    }
}
