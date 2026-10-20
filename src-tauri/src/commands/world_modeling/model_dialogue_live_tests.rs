//! 语气语料实测（第 8 阶段验收，显式启用、付费、默认忽略、不重试）。
//!
//! 用 `tests/fixtures/npc-tone-corpus.json` 给两种判定打分：没配 Jev 时与台词合成的一次调用（走真实的人物开口），
//! 配了 Jev 时的 Choice 判定。两种都经本地校验（`npc::accept`）。误判为辱骂或威胁必须为 0。
//! 只从数据库只读副本读模型配置；世界是内存里的磨坊示例，不写任何库。
//!
//! YIDIAN_NPC_TONE_LIVE=RUN_NPC_TONE_CORPUS_20261020
//! YIDIAN_NPC_TONE_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_NPC_TONE_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_NPC_TONE_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>
//! YIDIAN_NPC_TONE_ONLY=JEV（可选：对话模型不可用时只量 Jev）
use std::collections::BTreeMap;
use std::env;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::dialogue;
use super::tests::{input, play, seeded};
use super::*;
use crate::app_state::AppPaths;
use crate::services::narrative_mechanics::live_tests::{ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms};

const ACTIVATION: &str = "RUN_NPC_TONE_CORPUS_20261020";
const CORPUS: &str = include_str!("../../../../tests/fixtures/npc-tone-corpus.json");

fn paths(database: PathBuf, key: PathBuf) -> AppPaths {
    AppPaths {
        app_data_dir: "unused".into(), database_path: database, vector_dir: "unused".into(),
        vector_model_dir: "unused".into(), log_dir: "unused".into(), settings_path: "unused".into(),
        clean_uninstall_script_path: "unused".into(), encryption_key_path: key, legacy_database_path: None,
    }
}

fn kind_of(stimulus: Option<&crate::services::npc_state::NpcStimulus>) -> String {
    stimulus.map_or("UNKNOWN".into(), |stimulus| npc::stimulus_name(stimulus.kind()))
}

/// 每种判定的成绩：分组命中、误判为辱骂威胁的句子
fn score(results: &[(String, String, String, String)]) -> Value {
    let mut groups: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut false_hostile = Vec::new();
    for (text, group, expected, got) in results {
        let entry = groups.entry(group).or_default();
        entry.1 += 1;
        // 判定不可靠（UNKNOWN）对平常话算命中：数值不变
        if got == expected || (expected == "NEUTRAL" && got == "UNKNOWN") {
            entry.0 += 1;
        }
        if ["INSULT", "THREAT"].contains(&got.as_str()) && got != expected {
            false_hostile.push(text.clone());
        }
    }
    let hits = groups.values().map(|(hit, _)| hit).sum::<usize>();
    json!({"hits": hits, "total": results.len(), "groups": groups.iter().map(|(group, (hit, all))| (group.to_string(), format!("{hit}/{all}"))).collect::<BTreeMap<_, _>>(),
        "falseHostile": false_hostile})
}

#[test]
#[ignore = "explicit paid scoring of NPC tone classification with and without Jev; read-only, no retries"]
fn live_npc_tone_corpus_20261020() -> Result<(), String> {
    if required_env("YIDIAN_NPC_TONE_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用打分，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_TONE_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_TONE_ENCRYPTION_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_TONE_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;
    let only_jev = env::var("YIDIAN_NPC_TONE_ONLY").as_deref() == Ok("JEV");
    let (chat, jev) = {
        let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| "无法只读打开数据库副本")?;
        (load_default_chat_model(&connection)?.filter(|_| !only_jev), dialogue::decision_model(&connection))
    };
    if chat.is_none() && jev.is_none() {
        return Err("没有可量的判定：对话模型与 Jev 都不可用".into());
    }
    let app_paths = paths(database, key.clone());
    let corpus: Value = serde_json::from_str(CORPUS).map_err(|_| "语料不是 JSON")?;
    let mut db = seeded();
    play(&mut db, "go:millroom");
    let expected = store::load_events(&db, 1, 1)?.len();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())?;

    let mut report = json!({"kind": "NPC_TONE_CORPUS", "activation": ACTIVATION, "startedAtMs": timestamp_ms(),
        "chatModel": chat.as_ref().map(|model| &model.name), "jevModel": jev.as_ref().map(|model| &model.name), "results": []});
    persist_report(&mut file, &report)?;
    let mut merged = Vec::new();
    let mut decided = Vec::new();
    for case in corpus["cases"].as_array().ok_or("语料缺少 cases")? {
        let text = case["text"].as_str().ok_or("语料缺少原话")?.to_string();
        let group = case["group"].as_str().unwrap_or_default().to_string();
        let want = case["kind"].as_str().unwrap_or_default().to_string();
        let mut entry = json!({"text": text, "group": group, "expected": want});
        // 没配 Jev：真实的人物开口，判定与台词一次调用
        if let Some(chat) = &chat {
            let turn = input(Some("talk:zhoubo"), Some(&text), expected);
            let prepared = prepare_turn(&db, &turn, None)?;
            let spoken = runtime.block_on(dialogue::speak(chat, &key, &prepared, "zhoubo", &text, true));
            let merged_kind = kind_of(spoken.tone.as_ref().and_then(|tone| npc::accept(Some(tone), &text)).as_ref());
            merged.push((text.clone(), group.clone(), want.clone(), merged_kind.clone()));
            entry["merged"] = json!(merged_kind);
            entry["rawTone"] = json!(spoken.tone);
            entry["speech"] = json!(spoken.outcome.narration);
            entry["note"] = json!(spoken.outcome.note);
        }
        // 配了 Jev：先判定
        if let Some(jev) = &jev {
            let mut calls = Vec::new();
            let stimulus = runtime.block_on(dialogue::classify(&app_paths, jev, "周伯", &text, &mut calls));
            let jev_kind = kind_of(stimulus.as_ref());
            entry["jev"] = json!(jev_kind);
            entry["jevError"] = json!(calls.first().and_then(|call| call.error.as_ref()).map(|error| &error.1));
            decided.push((text.clone(), group.clone(), want.clone(), jev_kind));
        }
        report["results"].as_array_mut().ok_or("报告格式错误")?.push(entry);
        persist_report(&mut file, &report)?;
    }
    report["mergedScore"] = if chat.is_some() { score(&merged) } else { json!("没有量（对话模型不可用）") };
    report["jevScore"] = if jev.is_some() { score(&decided) } else { json!("未配置 Jev") };
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    println!("合并调用 {}\nJev {}", report["mergedScore"], report["jevScore"]);
    let hostile = report["mergedScore"]["falseHostile"].as_array().map_or(0, Vec::len)
        + report["jevScore"]["falseHostile"].as_array().map_or(0, Vec::len);
    if hostile == 0 { Ok(()) } else { Err(format!("误判为辱骂或威胁 {hostile} 句，见报告")) }
}
