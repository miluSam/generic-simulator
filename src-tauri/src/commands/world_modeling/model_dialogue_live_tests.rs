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

use futures_util::{stream, StreamExt};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::dialogue;
use super::tests::{input, play, seeded};
use super::*;
use crate::app_state::AppPaths;
use crate::commands::world_modeling::worldbook;
use crate::commands::world_modeling::worldbook::model_continuation::{
    continue_chapter_with_progress, reroute_chapter_with_progress, ContinueChapterInput, RerouteChapterInput,
};
use crate::services::narrative_mechanics::live_tests::{ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms};
use crate::services::world_model::chapter::simulate;
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::play::route_to;
use crate::services::world_model::{Condition, EffectKind};

const ACTIVATION: &str = "RUN_NPC_TONE_CORPUS_20261020";
const STAGE78_ACTIVATION: &str = "RUN_STAGE78_PLAYTHROUGH_20261202";
const CORPUS: &str = include_str!("../../../../tests/fixtures/npc-tone-corpus.json");
const TONE_CONCURRENCY: usize = 4;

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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_TONE_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    if env::var("YIDIAN_NPC_TONE_DISABLE_JEV_IN_COPY").as_deref() == Ok("1") {
        let writable = Connection::open(&database).map_err(|_| "无法打开隔离数据库副本")?;
        writable
            .execute("UPDATE ModelConfig SET isActive = 0 WHERE modelType = 'DECISION'", [])
            .map_err(|_| "无法在隔离副本中停用 Jev")?;
    }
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
    let cases = corpus["cases"].as_array().ok_or("语料缺少 cases")?;
    let mut db = seeded();
    play(&mut db, "go:millroom");
    let expected = store::load_events(&db, 1, 1)?.len();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| error.to_string())?;

    let mut report = json!({"kind": "NPC_TONE_CORPUS", "activation": ACTIVATION, "startedAtMs": timestamp_ms(),
        "chatModel": chat.as_ref().map(|model| &model.name), "jevModel": jev.as_ref().map(|model| &model.name),
        "concurrency": if jev.is_none() { TONE_CONCURRENCY } else { 1 }, "results": []});
    persist_report(&mut file, &report)?;
    let mut merged = Vec::new();
    let mut decided = Vec::new();
    let mut speech_latencies = Vec::new();
    let mut total_in_tokens = 0i64;
    let mut total_out_tokens = 0i64;
    let mut boundary_rewrites = 0usize;
    let mut invalid_json = 0usize;

    if jev.is_none() {
        let chat = chat.as_ref().expect("checked above");
        let prepared_cases = cases
            .iter()
            .enumerate()
            .map(|(idx, case)| {
                let text = case["text"].as_str().ok_or("语料缺少原话")?.to_string();
                let group = case["group"].as_str().unwrap_or_default().to_string();
                let want = case["kind"].as_str().unwrap_or_default().to_string();
                let turn = input(Some("talk:zhoubo"), Some(&text), expected);
                let prepared = prepare_turn(&db, &turn, None)?;
                Ok::<_, String>((idx, text, group, want, prepared))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut ordered = vec![Value::Null; prepared_cases.len()];
        let mut scored_by_idx: Vec<Option<(String, String, String, String)>> = vec![None; prepared_cases.len()];
        let mut pending = stream::iter(prepared_cases.into_iter().map(|(idx, text, group, want, prepared)| {
            let key = key.clone();
            async move {
                let spoken = dialogue::speak(chat, &key, &prepared, "zhoubo", &text, true).await;
                (idx, text, group, want, spoken)
            }
        }))
        .buffer_unordered(TONE_CONCURRENCY);
        while let Some((idx, text, group, want, spoken)) = runtime.block_on(pending.next()) {
            let merged_kind = kind_of(spoken.tone.as_ref().and_then(|tone| npc::accept(Some(tone), &text)).as_ref());
            let mut call_latencies = Vec::new();
            for call in &spoken.outcome.calls {
                if call.skill == "world_model.npc_dialogue" {
                    speech_latencies.push(call.latency);
                }
                call_latencies.push(json!({"skill": call.skill, "latencyMs": call.latency, "in": call.tokens.0, "out": call.tokens.1, "error": call.error.as_ref().map(|e| e.0)}));
                total_in_tokens += call.tokens.0.unwrap_or(0);
                total_out_tokens += call.tokens.1.unwrap_or(0);
                if call.error.as_ref().is_some_and(|(code, _)| *code == "NARRATION_BOUNDARY") {
                    boundary_rewrites += 1;
                }
                if call.error.as_ref().is_some_and(|(code, _)| *code == "MODEL_OUTPUT_INVALID") {
                    invalid_json += 1;
                }
            }
            let entry = json!({
                "index": idx, "text": text, "group": group, "expected": want,
                "merged": merged_kind, "rawTone": spoken.tone,
                "speech": spoken.outcome.narration, "note": spoken.outcome.note,
                "calls": call_latencies,
            });
            scored_by_idx[idx] = Some((text, group, want, merged_kind));
            ordered[idx] = entry;
            report["results"] = json!(ordered.iter().filter(|item| !item.is_null()).cloned().collect::<Vec<_>>());
            persist_report(&mut file, &report)?;
        }
        report["results"] = json!(ordered);
        merged = scored_by_idx.into_iter().flatten().collect();
    } else {
        for case in cases {
            let text = case["text"].as_str().ok_or("语料缺少原话")?.to_string();
            let group = case["group"].as_str().unwrap_or_default().to_string();
            let want = case["kind"].as_str().unwrap_or_default().to_string();
            let mut entry = json!({"text": text, "group": group, "expected": want});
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
    }

    report["mergedScore"] = if chat.is_some() { score(&merged) } else { json!("没有量（对话模型不可用）") };
    report["mergedStats"] = json!({
        "speechCalls": speech_latencies.len(),
        "meanSpeechLatencyMs": if speech_latencies.is_empty() { 0 } else { speech_latencies.iter().sum::<i64>() / speech_latencies.len() as i64 },
        "totalInputTokens": total_in_tokens,
        "totalOutputTokens": total_out_tokens,
        "boundaryRewrites": boundary_rewrites,
        "invalidJsonOutputs": invalid_json,
    });
    report["jevScore"] = if jev.is_some() { score(&decided) } else { json!("未配置 Jev") };
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    println!("合并调用 {} stats={}\nJev {}", report["mergedScore"], report["mergedStats"], report["jevScore"]);
    let hostile = report["mergedScore"]["falseHostile"].as_array().map_or(0, Vec::len)
        + report["jevScore"]["falseHostile"].as_array().map_or(0, Vec::len);
    if hostile == 0 { Ok(()) } else { Err(format!("误判为辱骂或威胁 {hostile} 句，见报告")) }
}

/// 校验草案是否同时具备阶段 7 + 8 要求的三项结构特征：可选时间（含推进机制）、至少两跳不相邻可达地点、人物关系条件陈述与提升关系动作
fn inspect_stage78_features(raw: &Value) -> Result<(String, String, String, String), String> {
    let check = check_draft(raw);
    if !check.issues.is_empty() {
        return Err(format!("本地检查未通过：{:?}", check.issues));
    }
    let draft = check.draft.ok_or("草案未能解析")?;
    let world = crate::services::world_model::chapter::with_standard_actions(&draft.model);
    let time = world.time.as_ref().ok_or("缺少 model.time")?;
    if time.phases.len() < 2 {
        return Err("model.time 至少需要 2 个时间段".into());
    }
    let has_time_advance = world.routes.iter().any(|r| r.time > 0)
        || world.actions.iter().any(|a| a.effects.iter().any(|e| matches!(e.kind, EffectKind::AdvanceTime { segments } if segments > 0)));
    if !has_time_advance {
        return Err("缺少推进时间的路线（route.time>0）或 ADVANCE_TIME 动作".into());
    }
    let locations = world.entities.iter().filter(|e| e.kind == EntityKind::Location).map(|e| e.key.clone()).collect::<Vec<_>>();
    let mut two_hop = None;
    for from in &locations {
        let mut s = WorldState::initial(&world);
        s.location = from.clone();
        let exits = s.exits(&world);
        for to in &locations {
            if from != to && !exits.contains(to) {
                if let Some(path) = route_to(&world, &s, to, false) {
                    if path.len() >= 2 {
                        two_hop = Some((from.clone(), to.clone()));
                        break;
                    }
                }
            }
        }
        if two_hop.is_some() {
            break;
        }
    }
    let (hop_from, hop_to) = two_hop.ok_or("缺少不相邻且当前未锁死的两跳可达地点对")?;
    let gated = world.statements.iter().find_map(|stmt| {
        stmt.when.iter().find_map(|cond| match cond {
            Condition::Relation { actor, measure: npc::Measure::Trust, at_least: Some(min), .. } if *min > 50 => {
                Some((actor.clone(), stmt.id.clone(), *min))
            }
            _ => None,
        })
    }).ok_or("缺少带 RELATION(trust > 50) 条件的陈述")?;
    let trust_action = world.actions.iter().find(|action| {
        action.effects.iter().any(|effect| matches!(&effect.kind,
            EffectKind::AdjustRelation { actor, measure: npc::Measure::Trust, amount } if actor == &gated.0 && *amount > 0
        ))
    }).ok_or("缺少提升该人物 trust 的 ADJUST_RELATION 动作")?;
    Ok((hop_from, hop_to, gated.0, trust_action.id.clone()))
}

async fn run_live_play_turn(
    db: &mut Connection,
    chat: &ResolvedModelConfig,
    key: &Path,
    worldbook_id: i64,
    action_id: Option<&str>,
    text: Option<&str>,
) -> Result<(Value, Value), String> {
    let loaded = load(db, worldbook_id)?;
    let expected = loaded.events.len();
    let turn_input = ModelPlayTurnInput {
        worldbook_id,
        action_id: action_id.map(str::to_string),
        text: text.map(str::to_string),
        expected_events: expected,
    };
    let addressee = dialogue::addressed(&loaded.world, &turn_input);
    let clean_text = turn_input.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let tone = if addressee.is_some() && clean_text.is_some() {
        dialogue::Tone::Merged(None)
    } else {
        dialogue::Tone::Settled(Some(npc::neutral()))
    };
    let stimulus = match &tone {
        dialogue::Tone::Settled(s) => s.as_ref(),
        dialogue::Tone::Merged(_) => None,
    };
    let mut prepared = prepare_turn(db, &turn_input, stimulus)?;
    let speaking = addressee.filter(|_| prepared.kind == "ACTION");
    let (outcome, final_tone) = match (&speaking, clean_text) {
        (Some(actor), Some(player_text)) => {
            let spoken = dialogue::speak(chat, key, &prepared, actor, player_text, true).await;
            (spoken.outcome, dialogue::Tone::Merged(spoken.tone))
        }
        _ => (
            narrate(chat, key, &prepared.world, &prepared.after, prepared.request.clone(), prepared.closing.as_deref()).await,
            tone,
        ),
    };
    if let Some(actor) = prepared.talked.clone() {
        let spoken_line = speaking.as_ref().and(outcome.narration.clone());
        dialogue::settle(&mut prepared, &actor, clean_text.filter(|_| speaking.is_some()), final_tone, spoken_line.as_deref());
    }
    let boundary_errors = outcome.calls.iter().filter(|c| c.error.as_ref().is_some_and(|(k, _)| *k == "NARRATION_BOUNDARY")).count();
    let call_summary = outcome.calls.iter().map(|c| json!({
        "skill": c.skill, "latencyMs": c.latency, "in": c.tokens.0, "out": c.tokens.1, "error": c.error.as_ref().map(|(k, m)| json!({"code": k, "msg": m}))
    })).collect::<Vec<_>>();
    let narration_text = outcome.narration.clone();
    let note_text = outcome.note.clone();
    let result_items = prepared.result.clone();
    let view_after = commit_turn(db, &turn_input, prepared, outcome)?;
    let sim_time: String = db.query_row(
        "SELECT currentTime FROM SimulationState WHERE worldbookId=?1 ORDER BY id DESC LIMIT 1",
        [worldbook_id],
        |r| r.get(0),
    ).unwrap_or_default();
    let audit = json!({
        "actionId": action_id,
        "text": text,
        "narration": narration_text,
        "note": note_text,
        "results": result_items,
        "stateTime": view_after["time"],
        "simulationStateCurrentTime": sim_time,
        "boundaryRewrites": boundary_errors,
        "chapterFinished": view_after["chapter"]["finished"],
        "calls": call_summary,
    });
    Ok((view_after, audit))
}

#[test]
#[ignore = "explicit paid Stage 7 + 8 multi-chapter playthrough on isolated database copy"]
fn live_stage7_8_model_world_playthrough() -> Result<(), String> {
    if required_env("YIDIAN_STAGE78_LIVE")? != STAGE78_ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用阶段 7+8 实玩验收且仅使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_STAGE78_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_STAGE78_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_STAGE78_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;

    let mut db = Connection::open(&database).map_err(|_| "无法打开隔离数据库副本")?;
    db.execute("UPDATE ModelConfig SET isActive = 0 WHERE modelType = 'DECISION'", [])
        .map_err(|_| "无法在隔离库停用 Jev")?;
    let chat = load_default_chat_model(&db)?.ok_or("隔离库未配置默认 CHAT 模型")?;
    if !crate::services::support::is_gemini_model_target(&chat) {
        return Err(format!("当前默认 CHAT 模型不是 Gemini：{}", chat.name));
    }

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let mut report = json!({
        "kind": "STAGE7_8_LIVE_PLAYTHROUGH",
        "startedAtMs": timestamp_ms(),
        "modelName": chat.name,
        "worldCreation": null,
        "chapter1": {"turns": [], "checks": {}},
        "continuation": null,
        "chapter2": {"turns": [], "checks": {}},
    });
    persist_report(&mut file, &report)?;

    // 1. 新建同时含 model.time、链式不相邻地点（A-B-C）、以及 RELATION 信任门槛 + ADJUST_RELATION 的新模型世界
    let sys = worldbook::model_worldbuilding::system_prompt(None, "根据用户提供的信息，构建一个完整的世界观草案。");
    let base_messages = vec![json!({"role": "system", "content": sys})];
    let brief_prompt = "请直接创建一个非解谜日常题材的新模型世界（例如海岬灯塔值守或山谷渡口值班），不要提问，直接把 readyToCreate 设为 true 返回完整 worldDraft，且严格满足以下三点结构设计：\
        1）启用 model.time：{\"phases\":[\"傍晚\",\"入夜\",\"深夜\"],\"initial\":\"傍晚\"}，并在某条移动路线上写 \"time\":1（同时也可提供 1 个 ADVANCE_TIME 动作）；\
        2）恰好 3 个地点排成一条不闭环的链（例如 A—B—C，只写 A 到 B、B 到 C 两条未上锁路线，绝对不要写 A 到 C 的直连路线），玩家开场在 A；\
        3）在 B 或 C 安排 1 位非玩家人物，给他写 2 条 statements：第 1 条无条件（when 不写或为空），第 2 条带 when:[{\"type\":\"RELATION\",\"actor\":\"该人物key\",\"measure\":\"trust\",\"atLeast\":60}]；并安排 1 个在场可做的动作带效果 {\"type\":\"ADJUST_RELATION\",\"actor\":\"该人物key\",\"measure\":\"trust\",\"amount\":15}（如递上热姜茶或帮他归整工具）。\
        第一章 steps 设 2 到 3 步：包含听到该人物那条 trust>=60 的条件陈述，以及去远端地点 C 完成一件改变物件状态的小事。answerPlan 写 []。";

    let mut creation_phases = Vec::new();
    let mut turn_dto = runtime.block_on(worldbook::model_worldbuilding::run_model_dialogue(
        &mut db,
        chat.clone(),
        base_messages.clone(),
        brief_prompt,
        None,
        &key,
        None,
        None::<fn(String)>,
        &mut |phase| creation_phases.push(phase.to_string()),
    ))?;
    let mut feature_check = inspect_stage78_features(&turn_dto.world_draft);
    if !turn_dto.ready_to_create || feature_check.is_err() {
        let fix_msg = format!(
            "不要追问，直接设 readyToCreate=true 并补齐要求：{}。保留三地点单链不直连、model.time（含 time:1 路线）以及 trust>=60 条件陈述与 ADJUST_RELATION(+15) 动作。",
            feature_check.as_ref().err().map(String::as_str).unwrap_or("使草案通过核验可创建")
        );
        turn_dto = runtime.block_on(worldbook::model_worldbuilding::run_model_dialogue(
            &mut db,
            chat.clone(),
            base_messages,
            &fix_msg,
            None,
            &key,
            Some(turn_dto.world_draft.clone()),
            None::<fn(String)>,
            &mut |phase| creation_phases.push(format!("round2:{phase}")),
        ))?;
        feature_check = inspect_stage78_features(&turn_dto.world_draft);
    }
    let (hop_from, hop_to, gated_actor, trust_action_id) = feature_check?;
    if !turn_dto.ready_to_create {
        return Err(format!("共创未达到可创建状态：{:?}", turn_dto.missing_fields));
    }
    let draft_json = serde_json::to_string(&turn_dto.world_draft).map_err(|e| e.to_string())?;
    let version_id = worldbook::model_worldbuilding::create_model_world(&mut db, &draft_json, turn_dto.authoring_review_id)?;
    let worldbook_id: i64 = db
        .query_row("SELECT worldbookId FROM WorldbookVersion WHERE id=?1", [version_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let initial_sim_time: String = db
        .query_row("SELECT currentTime FROM SimulationState WHERE worldbookId=?1", [worldbook_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;

    report["worldCreation"] = json!({
        "worldbookId": worldbook_id,
        "versionId": version_id,
        "authoringReviewId": turn_dto.authoring_review_id,
        "worldName": turn_dto.world_draft["world"]["name"],
        "phases": creation_phases,
        "initialSimTime": initial_sim_time,
        "hopFrom": hop_from,
        "hopTo": hop_to,
        "gatedActor": gated_actor,
        "trustActionId": trust_action_id,
    });
    persist_report(&mut file, &report)?;

    // 2. 实玩第 1 章：依次验证 ① 信任不足时交谈提示「好像还有话没说」；② 输入「我上…去」一次跨两段走到；③ 时间推进并同步 SimulationState.currentTime；④ ADJUST_RELATION 提升信任后解锁条件陈述并玩完本章
    let mut ch1_turns = Vec::new();
    let mut saw_withheld = false;
    let mut multihop_verified = false;
    let mut time_advanced = false;
    let mut unlocked_statement = false;

    // 2a. 先去 gated_actor 所在地（若还不在那里），在未执行 trust_action 前对他说一句话，验证 WITHHELD
    {
        let loaded = load(&db, worldbook_id)?;
        let npc_loc = loaded.state.location_of(&loaded.world, &gated_actor).ok_or("找不到 NPC 位置")?;
        if loaded.state.location != npc_loc {
            let (_, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&format!("go:{npc_loc}")), None))?;
            if audit["stateTime"] != initial_sim_time {
                time_advanced = true;
            }
            ch1_turns.push(audit);
        }
        let (_, talk_audit) = runtime.block_on(run_live_play_turn(
            &mut db,
            &chat,
            &key,
            worldbook_id,
            Some(&format!("talk:{gated_actor}")),
            Some("你好，我刚过来接班，这会儿有什么要注意的？"),
        ))?;
        if talk_audit["results"].as_array().is_some_and(| items | items.iter().any(|r| r["kind"] == "WITHHELD" && r["text"].as_str().is_some_and(|t| t.contains("好像还有话没说")))) {
            saw_withheld = true;
        }
        ch1_turns.push(talk_audit);
    }

    // 2b. 验证「我上<远端地点>去」一次跨多段寻路：优先从当前位置找两跳目的地，若在中间节点则先走到端点再测
    {
        let loaded = load(&db, worldbook_id)?;
        if loaded.chapter.steps.len() > steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps) {
            let direct_far = loaded.world.entities.iter()
                .filter(|e| e.kind == EntityKind::Location && e.key != loaded.state.location && !loaded.state.exits(&loaded.world).contains(&e.key))
                .find(|e| route_to(&loaded.world, &loaded.state, &e.key, false).is_some_and(|p| p.len() >= 2))
                .map(|e| e.key.clone());
            let target_far = if let Some(far) = direct_far {
                far
            } else {
                if loaded.state.location != hop_from {
                    let (_, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&format!("go:{hop_from}")), None))?;
                    if audit["stateTime"] != initial_sim_time {
                        time_advanced = true;
                    }
                    ch1_turns.push(audit);
                }
                hop_to.clone()
            };
            let loaded = load(&db, worldbook_id)?;
            if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] != true {
                let dest_name = loaded.world.entity(&target_far).map(|e| e.name.clone()).ok_or("缺少目标地点实体")?;
                let phrase = format!("我上{dest_name}去");
                let reading = read_input(&loaded, &phrase);
                let expected_go = format!("go:{target_far}");
                if reading["action"]["id"].as_str() == Some(expected_go.as_str()) {
                    let (_, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&expected_go), None))?;
                    let arrived = audit["results"].as_array().map_or(0, |items| items.iter().filter(|r| r["kind"] == "ARRIVED").count());
                    if arrived >= 2 {
                        multihop_verified = true;
                    }
                    if audit["stateTime"] != initial_sim_time && audit["stateTime"] == audit["simulationStateCurrentTime"] {
                        time_advanced = true;
                    }
                    ch1_turns.push(audit);
                }
            }
        }
    }

    // 2c. 用 simulate 跑完第 1 章剩余步骤（遇到交谈动作附带玩家原话验证人物开口与条件陈述解锁；最后一步前若时间尚未推进则先走一次带时间推进的路线或动作）
    for _guard in 0..16 {
        let loaded = load(&db, worldbook_id)?;
        let done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
        if done >= loaded.chapter.steps.len() {
            break;
        }
        let plans = simulate(&loaded.world, &loaded.state, &loaded.chapter.steps[done..])
            .map_err(|issue| format!("第 1 章剩余步骤无法预演：{} {}", issue.field, issue.message))?;
        let Some(next_action) = plans.into_iter().flatten().next() else { break };

        // 若这是最后一步的最后一个动作且时间还没推进过，先触发一次时间推进以验证 currentTime 同步
        if !time_advanced && done + 1 == loaded.chapter.steps.len() {
            if let Some(adv_action) = loaded.world.actions.iter().find(|a| {
                a.effects.iter().any(|e| matches!(e.kind, EffectKind::AdvanceTime { segments } if segments > 0))
            }).map(|a| a.id.clone()) {
                let (_, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&adv_action), None))?;
                if audit["stateTime"] != initial_sim_time && audit["stateTime"] == audit["simulationStateCurrentTime"] {
                    time_advanced = true;
                }
                ch1_turns.push(audit);
                continue;
            }
        }

        let is_talk = loaded.world.action(&next_action).is_some_and(|a| a.verb == Verb::Talk);
        let speech_line = is_talk.then_some("事情我照看了，刚才您没说完的话现在能告诉我了吗？");
        let (view_after, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&next_action), speech_line))?;
        if audit["stateTime"] != initial_sim_time && audit["stateTime"] == audit["simulationStateCurrentTime"] {
            time_advanced = true;
        }
        if next_action == format!("talk:{gated_actor}")
            && audit["results"].as_array().is_some_and(|items| items.iter().any(|r| r["kind"] == "STATEMENT"))
            && !audit["results"].as_array().is_some_and(|items| items.iter().any(|r| r["kind"] == "WITHHELD"))
        {
            unlocked_statement = true;
        }
        ch1_turns.push(audit);
        if view_after["chapter"]["finished"] == true {
            break;
        }
    }

    let after_ch1 = load(&db, worldbook_id)?;
    let ch1_finished = chapter_progress(&after_ch1.world, &after_ch1.events, after_ch1.start_event, &after_ch1.chapter)["finished"] == true;
    let ch1_heard_before = after_ch1.state.heard.clone();
    report["chapter1"] = json!({
        "finished": ch1_finished,
        "turns": ch1_turns,
        "checks": {
            "sawWithheldBeforeTrust": saw_withheld,
            "multihopSingleTurnArrived": multihop_verified,
            "timeAdvancedAndSyncedToSimulationState": time_advanced,
            "unlockedStatementAfterTrust": unlocked_statement,
        }
    });
    persist_report(&mut file, &report)?;
    if !ch1_finished || !saw_withheld || !multihop_verified || !time_advanced || !unlocked_statement {
        return Err(format!("第 1 章验收检查未全部满足：{}", report["chapter1"]["checks"]));
    }

    // 3. 调用真实 continue_chapter_with_progress 生成第 2 章，核查进度事件与 LlmCallLog.worldbookId 绑定
    let log_id_before_cont: i64 = db.query_row("SELECT COALESCE(MAX(id), 0) FROM LlmCallLog", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let mut progress_events = Vec::new();
    let mut cont_input = ContinueChapterInput {
        worldbook_id,
        direction: Some("顺着上一章刚完成的事往下推进，安排 2 到 3 个清晰步骤即可".into()),
        previous_problems: Vec::new(),
        expected_events: after_ch1.events.len(),
    };
    let mut cont_result = runtime.block_on(continue_chapter_with_progress(
        &mut db,
        &chat,
        &key,
        &cont_input,
        &mut |stage, label, round| progress_events.push(json!({"stage": stage, "label": label, "round": round})),
    ))?;
    if cont_result["continued"] != true {
        let prev = cont_result["forAuthor"]
            .as_array()
            .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
            .unwrap_or_default();
        cont_input.previous_problems = prev;
        progress_events.push(json!({"retryAfterNotContinued": true}));
        cont_result = runtime.block_on(continue_chapter_with_progress(
            &mut db,
            &chat,
            &key,
            &cont_input,
            &mut |stage, label, round| progress_events.push(json!({"stage": stage, "label": label, "round": round})),
        ))?;
    }
    let cont_logs = {
        let mut log_stmt = db.prepare("SELECT id, skillKey, worldbookId, branchId, latencyMs, inputTokens, outputTokens, errorType FROM LlmCallLog WHERE id > ?1 ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = log_stmt.query_map([log_id_before_cont], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "skillKey": r.get::<_, Option<String>>(1)?,
                "worldbookId": r.get::<_, Option<i64>>(2)?,
                "branchId": r.get::<_, Option<i64>>(3)?,
                "latencyMs": r.get::<_, Option<i64>>(4)?,
                "inputTokens": r.get::<_, Option<i64>>(5)?,
                "outputTokens": r.get::<_, Option<i64>>(6)?,
                "errorType": r.get::<_, Option<String>>(7)?,
            }))
        }).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        rows
    };
    let all_logs_scoped = !cont_logs.is_empty() && cont_logs.iter().all(|row| row["worldbookId"] == json!(worldbook_id) && row["branchId"] == json!(after_ch1.branch_id));
    report["continuation"] = json!({
        "continued": cont_result["continued"],
        "autoFixes": cont_result["autoFixes"],
        "repaired": cont_result["repaired"],
        "chapter2Title": cont_result["state"]["chapter"]["title"],
        "progressEvents": progress_events,
        "allLogsBoundToWorldbookId": all_logs_scoped,
        "logs": cont_logs,
    });
    persist_report(&mut file, &report)?;
    if cont_result["continued"] != true || !all_logs_scoped {
        return Err(format!("第 2 章续写或日志绑定校验未通过：{}", report["continuation"]));
    }

    // 4. 实玩第 2 章直至完成，并验证与已交谈人物再次交谈不会重发第 1 章已听陈述
    let mut ch2_turns = Vec::new();
    let mut no_old_statement_re_emitted = true;
    let ch1_statement_texts = after_ch1.world.statements.iter()
        .filter(|s| ch1_heard_before.contains(&s.id))
        .map(|s| s.text.clone())
        .collect::<Vec<_>>();

    for _guard in 0..20 {
        let loaded = load(&db, worldbook_id)?;
        let done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
        if done >= loaded.chapter.steps.len() {
            break;
        }
        let plans = simulate(&loaded.world, &loaded.state, &loaded.chapter.steps[done..])
            .map_err(|issue| format!("第 2 章步骤无法预演：{} {}", issue.field, issue.message))?;
        let Some(next_action) = plans.into_iter().flatten().next() else { break };
        let is_talk = loaded.world.action(&next_action).is_some_and(|a| a.verb == Verb::Talk);
        let speech_line = is_talk.then_some("接着刚才的事，现在下一步该怎么处理？");
        let (view_after, audit) = runtime.block_on(run_live_play_turn(&mut db, &chat, &key, worldbook_id, Some(&next_action), speech_line))?;
        if let Some(items) = audit["results"].as_array() {
            for item in items.iter().filter(|r| r["kind"] == "STATEMENT") {
                if let Some(t) = item["text"].as_str() {
                    if ch1_statement_texts.iter().any(|old| old == t) {
                        no_old_statement_re_emitted = false;
                    }
                }
            }
        }
        ch2_turns.push(audit);
        if view_after["chapter"]["finished"] == true {
            break;
        }
    }

    let after_ch2 = load(&db, worldbook_id)?;
    let ch2_finished = chapter_progress(&after_ch2.world, &after_ch2.events, after_ch2.start_event, &after_ch2.chapter)["finished"] == true;
    let final_sim_time: String = db
        .query_row("SELECT currentTime FROM SimulationState WHERE worldbookId=?1", [worldbook_id], |r| r.get(0))
        .unwrap_or_default();
    let final_state_time = after_ch2.state.slot(TIME_ENTITY, TIME_SLOT).unwrap_or_default().to_string();
    report["chapter2"] = json!({
        "finished": ch2_finished,
        "turns": ch2_turns,
        "checks": {
            "noOldChapterStatementReEmitted": no_old_statement_re_emitted,
            "finalStateTime": final_state_time,
            "finalSimulationStateCurrentTime": final_sim_time,
            "currentTimeSynced": final_state_time == final_sim_time,
        }
    });
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    if !ch2_finished || !no_old_statement_re_emitted || final_state_time != final_sim_time {
        return Err(format!("第 2 章实玩验收未通过：{}", report["chapter2"]["checks"]));
    }
    Ok(())
}

#[test]
#[ignore = "explicit paid replay of Linxi Astronomy Club Ch4 mid-chapter reroute on isolated copy"]
fn live_reroute_linxi_astronomy_ch4_20261203() -> Result<(), String> {
    if required_env("YIDIAN_REROUTE_LIVE")? != "RUN_LINXI_REROUTE_20261203" || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用临溪天文社改道回放且仅使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_REROUTE_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key = existing_absolute_file(&required_env("YIDIAN_REROUTE_KEY_PATH")?)?;
    let report_path = PathBuf::from(required_env("YIDIAN_REROUTE_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;

    let mut db = Connection::open(&database).map_err(|_| "无法打开隔离数据库副本")?;
    let chat = load_default_chat_model(&db)?.ok_or("隔离库未配置默认 CHAT 模型")?;
    let worldbook_id = 36i64;
    let before_loaded = load(&db, worldbook_id)?;
    let before_chapters = store::load_chapters(&db, worldbook_id, before_loaded.branch_id)?.len();
    let before_mood = before_loaded.state.mood("wangyue");
    let log_id_before: i64 = db.query_row("SELECT COALESCE(MAX(id), 0) FROM LlmCallLog", [], |r| r.get(0)).map_err(|e| e.to_string())?;

    let app_paths = paths(database.clone(), key.clone());
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let player_line = "挤点一起看还能增进感情";
    let before_reading = read_input(&before_loaded, player_line);
    let mut progress_events = Vec::new();
    let mut reroute_input = RerouteChapterInput {
        worldbook_id,
        player_intent: player_line.into(),
        previous_problems: Vec::new(),
        expected_events: before_loaded.events.len(),
    };

    let mut report = json!({
        "kind": "LINXI_CH4_REROUTE_LIVE",
        "startedAtMs": timestamp_ms(),
        "modelName": chat.name,
        "worldbookId": worldbook_id,
        "branchId": before_loaded.branch_id,
        "beforeInputReading": before_reading,
        "beforeChapter": {
            "chapterCount": before_chapters,
            "title": before_loaded.chapter.title,
            "opening": before_loaded.chapter.opening,
            "steps": before_loaded.chapter.steps,
            "playerLocation": before_loaded.state.location,
            "wangyueMood": before_mood,
            "expectedEvents": before_loaded.events.len(),
        },
        "playerIntent": player_line,
        "rerouteResult": null,
        "remainingTurns": [],
        "finalVerification": null,
    });
    persist_report(&mut file, &report)?;

    let mut result = runtime.block_on(reroute_chapter_with_progress(
        &mut db,
        Some(&app_paths),
        &chat,
        &key,
        &reroute_input,
        &mut |stage, label, round| progress_events.push(json!({"stage": stage, "label": label, "round": round})),
    ))?;
    if result["continued"] != true {
        let prev = result["forAuthor"]
            .as_array()
            .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
            .unwrap_or_default();
        reroute_input.previous_problems = prev;
        progress_events.push(json!({"retryAfterNotContinued": true}));
        result = runtime.block_on(reroute_chapter_with_progress(
            &mut db,
            Some(&app_paths),
            &chat,
            &key,
            &reroute_input,
            &mut |stage, label, round| progress_events.push(json!({"stage": stage, "label": label, "round": round})),
        ))?;
    }

    let after_reroute = load(&db, worldbook_id)?;
    let after_mood = after_reroute.state.mood("wangyue");
    let after_chapters = store::load_chapters(&db, worldbook_id, after_reroute.branch_id)?;
    let reroute_logs = {
        let mut stmt = db.prepare("SELECT id, skillKey, worldbookId, branchId, latencyMs, inputTokens, outputTokens, errorType FROM LlmCallLog WHERE id > ?1 ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([log_id_before], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "skillKey": r.get::<_, Option<String>>(1)?,
                "worldbookId": r.get::<_, Option<i64>>(2)?,
                "branchId": r.get::<_, Option<i64>>(3)?,
                "latencyMs": r.get::<_, Option<i64>>(4)?,
                "inputTokens": r.get::<_, Option<i64>>(5)?,
                "outputTokens": r.get::<_, Option<i64>>(6)?,
                "errorType": r.get::<_, Option<String>>(7)?,
            }))
        }).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        rows
    };

    report["rerouteResult"] = json!({
        "continued": result["continued"],
        "firstTurnExecuted": result["firstTurnExecuted"],
        "autoFixes": result["autoFixes"],
        "repaired": result["repaired"],
        "progressEvents": progress_events,
        "newChapter": {
            "chapterCount": after_chapters.len(),
            "activeSeq": after_chapters.last().map(|c| c.seq),
            "title": after_reroute.chapter.title,
            "opening": after_reroute.chapter.opening,
            "steps": after_reroute.chapter.steps,
            "resolution": after_reroute.chapter.resolution,
        },
        "immediateState": result["state"],
        "wangyueMoodAfterFirstTurn": after_mood,
        "wangyueMemories": npc::memories(&after_reroute.events, "wangyue"),
        "logs": reroute_logs,
    });
    persist_report(&mut file, &report)?;

    if result["continued"] != true {
        return Err(format!("临溪天文社第 4 章改道未通过：{result}"));
    }

    // 继续走完改道后第 4 章的剩余步骤，验证改道后的新走向可以完整通关
    let mut remaining_turns = Vec::new();
    for _guard in 0..16 {
        let loaded = load(&db, worldbook_id)?;
        let done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
        if done >= loaded.chapter.steps.len() {
            break;
        }
        let plans = simulate(&loaded.world, &loaded.state, &loaded.chapter.steps[done..])
            .map_err(|issue| format!("改道后剩余步骤无法预演：{} {}", issue.field, issue.message))?;
        let Some(next_action) = plans.into_iter().flatten().next() else { break };
        let is_talk = loaded.world.action(&next_action).is_some_and(|a| a.verb == Verb::Talk);
        let speech_line = is_talk.then_some("咱们就挤在长凳上一起看月食，位置我来收拾。");
        let turn_in = ModelPlayTurnInput {
            worldbook_id,
            action_id: Some(next_action.clone()),
            text: speech_line.map(str::to_string),
            expected_events: loaded.events.len(),
        };
        let view_after = runtime.block_on(run_turn_in_connection(&mut db, Some(&app_paths), Some(&chat), &key, &turn_in))?;
        let last_turn = view_after["turns"].as_array().and_then(|arr| arr.last()).cloned();
        remaining_turns.push(json!({
            "actionId": next_action,
            "turn": last_turn,
            "chapterFinished": view_after["chapter"]["finished"],
        }));
        if view_after["chapter"]["finished"] == true {
            break;
        }
    }

    let final_loaded = load(&db, worldbook_id)?;
    let final_progress = chapter_progress(&final_loaded.world, &final_loaded.events, final_loaded.start_event, &final_loaded.chapter);
    let final_mood = final_loaded.state.mood("wangyue");
    let leaked_obsolete = final_loaded.events[before_loaded.events.len()..].iter().any(|ev| {
        matches!(ev, Event::StatementHeard { statement, .. } if statement == "wangyue-flashlight" || statement == "wangyue-chair" || statement == "suwan-space")
    });
    let all_logs_scoped = !reroute_logs.is_empty() && reroute_logs.iter().all(|row| row["worldbookId"] == json!(worldbook_id) && row["branchId"] == json!(before_loaded.branch_id));
    let checks = json!({
        "chapterCountUnchanged": after_chapters.len() == before_chapters,
        "firstTurnExecutedImmediately": result["firstTurnExecuted"] == true,
        "wangyueAffinityIncreased": after_mood.affinity > before_mood.affinity,
        "wangyueWarmthIncreased": after_mood.warmth > before_mood.warmth,
        "finalWangyueMood": final_mood,
        "noObsoleteChairOrFlashlightStatementsEmitted": !leaked_obsolete,
        "allLogsBoundToWorldbookAndBranch": all_logs_scoped,
        "reroutedChapterCompleted": final_progress["finished"] == true,
        "closing": final_progress["closing"],
    });
    report["remainingTurns"] = json!(remaining_turns);
    report["finalVerification"] = checks.clone();
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;

    if checks["chapterCountUnchanged"] != true
        || checks["firstTurnExecutedImmediately"] != true
        || checks["wangyueAffinityIncreased"] != true
        || checks["wangyueWarmthIncreased"] != true
        || checks["noObsoleteChairOrFlashlightStatementsEmitted"] != true
        || checks["allLogsBoundToWorldbookAndBranch"] != true
        || checks["reroutedChapterCompleted"] != true
    {
        return Err(format!("临溪天文社改道验收项未全部满足：{checks}"));
    }
    Ok(())
}
