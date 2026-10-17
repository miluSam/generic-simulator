//! Opt-in replay of one saved NPC disclosure and three fixed modal contrasts.
//! Normal tests never call a provider. Run the ignored test only with:
//! YIDIAN_NPC_CLUE_MODAL_LIVE=RUN_FOUR_MODAL_CLUE_CASES
//! YIDIAN_NPC_CLUE_MODAL_DATABASE=<absolute existing smoke database>
//! YIDIAN_NPC_CLUE_MODAL_MODEL_ID=<active DECISION/jev-systemone id>
//! YIDIAN_NPC_CLUE_MODAL_ENCRYPTION_KEY_PATH=<absolute existing key file>
//! YIDIAN_NPC_CLUE_MODAL_REPORT=<absolute NEW .json file in desktop-smoke>
//! ENCRYPTION_KEY must be absent. At most four calls, no retry or resume;
//! stop on the first provider/protocol error or unexpected verdict. No DB writes.

use std::{
    env,
    fs::OpenOptions,
    path::{Path, PathBuf},
    time::Instant,
};

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::{clue_question, clue_state, decision_receipt};
use crate::{
    app_state::AppPaths,
    llm::jev::evaluate_jev,
    services::{
        narrative_mechanics::live_tests::{
            ensure_isolated, existing_absolute_file, load_model, persist_report, required_env,
            safe_error_kind, timestamp_ms,
        },
        story_progression::NpcClueRequest,
    },
};

const ACTIVATION: &str = "RUN_FOUR_MODAL_CLUE_CASES";
const MAX_CALLS: usize = 4;
const THRESHOLD: f64 = 0.90;
const SOURCE_LOG_ID: i64 = 376;
const SOURCE_INFORMATION: &str = "那天下午送来的书不止这一册，我登记的时候可能把两册的页数记串了。";
const SOURCE_CLUE: &str = "可能把两册的页数记串了";
const SOURCE_REPLY: &str = "哎，你这么一问，我还真得认个错。那天是上周三下午送来的，送书的是旧书店街那家老板，登记本上日期和书名都写着。可那天下午送来的书不止这一册——我登记的时候，可能把两册的页数记串了，页数那栏我现在真不敢跟你打包票。要不然你先别急，收件柜最下层抽屉里还有一沓没归档的散页，就是那几天陆续夹出来的，我翻一翻，兴许能把对得上的页数找回来。";

struct ReplayCase {
    id: &'static str,
    expected_accepted: bool,
    request: NpcClueRequest,
}

fn parse_source_skill(skill: &str) -> Result<(Value, Value), String> {
    if skill.chars().count() > 64_000 {
        return Err("固定来源审计超出完整读取上限".into());
    }
    let mut values = serde_json::Deserializer::from_str(skill).into_iter::<Value>();
    let questions = values
        .next()
        .ok_or("固定来源缺少问题 JSON")?
        .map_err(|_| "固定来源问题 JSON 无效")?;
    let state = values
        .next()
        .ok_or("固定来源缺少输入 JSON")?
        .map_err(|_| "固定来源输入 JSON 无效")?;
    if values.next().is_some()
        || questions["disclosed"]["type"] != "noul"
        || state.as_object().is_none_or(|value| value.len() != 3)
        || state["requiredInformation"] != SOURCE_INFORMATION
        || state["requiredClue"] != SOURCE_CLUE
        || state["npcReply"] != SOURCE_REPLY
    {
        return Err("固定来源与已审阅的日志 376 原问题/原话不一致，未调用模型".into());
    }
    Ok((questions, state))
}

fn load_source(database: &Path) -> Result<(Value, Value), String> {
    let connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "无法只读打开固定来源数据库")?;
    connection
        .pragma_update(None, "query_only", true)
        .map_err(|_| "无法启用只读查询")?;
    let skill: String = connection
        .query_row(
            "SELECT skill FROM LlmCallLog WHERE id=?1 AND worldbookId=20 AND branchId=58 \
             AND skillKey='npc.clue.jev' AND worldSkillModuleKey='NPC_CLUE'",
            [SOURCE_LOG_ID],
            |row| row.get(0),
        )
        .map_err(|_| "指定隔离数据库缺少已审阅的 NPC_CLUE 日志 376")?;
    parse_source_skill(&skill)
}

fn replay_cases(source: &Value) -> Vec<ReplayCase> {
    let request = NpcClueRequest {
        task_key: "readonly-modal-fixture-task".into(),
        objective_id: "readonly-modal-fixture-objective".into(),
        target_key: "readonly-modal-fixture-npc".into(),
        required_reply_text: source["requiredClue"].as_str().unwrap().into(),
        required_information: Some(source["requiredInformation"].as_str().unwrap().into()),
        npc_reply: source["npcReply"].as_str().unwrap().into(),
        player_line: None,
    };
    let mut denies_possibility = request.clone();
    denies_possibility.npc_reply =
        "那天下午送来的书不止这一册，但我从没把两册页数记串，也没有记串的可能。我登记得很清楚。"
            .into();
    let mut repeats_question = request.clone();
    repeats_question.npc_reply = "你问的是‘那天下午送来的书不止这一册，我登记的时候可能把两册的页数记串了’，对吗？这是你的说法，我还没有确认。".into();
    let mut requires_certainty = request.clone();
    requires_certainty.required_reply_text = "把两册的页数记串了".into();
    requires_certainty.required_information =
        Some("那天下午送来的书不止这一册，我登记的时候把两册的页数记串了。".into());
    vec![
        ReplayCase {
            id: "real_log_376_preserves_owned_uncertainty",
            expected_accepted: true,
            request,
        },
        ReplayCase {
            id: "explicitly_denies_the_possibility",
            expected_accepted: false,
            request: denies_possibility,
        },
        ReplayCase {
            id: "repeats_players_question_without_endorsement",
            expected_accepted: false,
            request: repeats_question,
        },
        ReplayCase {
            id: "uncertainty_does_not_satisfy_a_certain_claim",
            expected_accepted: false,
            request: requires_certainty,
        },
    ]
}

#[test]
#[ignore = "explicit opt-in and a new report required; makes at most four paid Jev requests"]
fn live_npc_clue_modal_cases() -> Result<(), String> {
    if required_env("YIDIAN_NPC_CLUE_MODAL_LIVE")? != ACTIVATION {
        return Err("回放未得到显式 RUN_FOUR_MODAL_CLUE_CASES 配置".into());
    }
    if env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("回放必须使用显式密钥文件；请先移除 ENCRYPTION_KEY 环境覆盖".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "本仓库隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_CLUE_MODAL_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key_path =
        existing_absolute_file(&required_env("YIDIAN_NPC_CLUE_MODAL_ENCRYPTION_KEY_PATH")?)?;
    let model_id = required_env("YIDIAN_NPC_CLUE_MODAL_MODEL_ID")?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or("回放模型 ID 必须是正整数")?;
    let model = load_model(&database, model_id)?;
    let (original_questions, original_state) = load_source(&database)?;
    let cases = replay_cases(&original_state);
    if cases.len() != MAX_CALLS {
        return Err("回放固定样例数量异常".into());
    }
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_CLUE_MODAL_REPORT")?);
    if !report_path.is_absolute() || report_path.extension().is_none_or(|ext| ext != "json") {
        return Err("回放报告必须是绝对路径的新 .json 文件".into());
    }
    let parent = report_path
        .parent()
        .ok_or("回放报告缺少父目录")?
        .canonicalize()
        .map_err(|_| "回放报告父目录不存在")?;
    let report_path = parent.join(report_path.file_name().ok_or("回放报告缺少文件名")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "回放报告已存在或无法新建；不覆盖、不恢复、不自动重试")?;
    let mut report = json!({
        "schemaVersion":1,"kind":"LIVE_NPC_CLUE_MODAL_FIXED_REPLAY",
        "startedAtMs":timestamp_ms(),"modelId":model_id,"maximumCalls":MAX_CALLS,
        "threshold":THRESHOLD,"status":"PREPARED","passed":null,
        "readOnlyDatabase":true,"retries":0,"stopOnUnexpectedVerdict":true,
        "source":{"logId":SOURCE_LOG_ID,"worldbookId":20,"branchId":58,
            "originalQuestions":original_questions,"originalState":original_state},
        "productionFunctions":["clue_question","clue_state","evaluate_jev","decision_receipt"],
        "responseScope":"adapter-validated answers/usage; NPC_SAID only, no world truth or task progress is committed",
        "cases":cases.iter().map(|case|json!({
            "id":case.id,"expectedAccepted":case.expected_accepted,"status":"NOT_ATTEMPTED",
            "request":{"model":model.name,"state":clue_state(&case.request),"questions":clue_question(&case.request)}
        })).collect::<Vec<_>>()
    });
    persist_report(&mut file, &report)?;
    let paths = AppPaths {
        app_data_dir: root.clone(),
        database_path: database,
        vector_dir: root.join("unused-vector"),
        vector_model_dir: root.join("unused-vector-model"),
        log_dir: root.join("unused-log"),
        settings_path: root.join("unused-settings.json"),
        clean_uninstall_script_path: root.join("unused-uninstall"),
        encryption_key_path: key_path,
        legacy_database_path: None,
    };
    for (index, case) in cases.iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["attemptedAtMs"] = json!(timestamp_ms());
        persist_report(&mut file, &report)?;
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(evaluate_jev(
            &paths,
            &model,
            clue_state(&case.request),
            clue_question(&case.request),
        ));
        let evaluation = match result {
            Ok(evaluation) => evaluation,
            Err(error) => {
                report["cases"][index]["status"] = json!("ERROR");
                report["cases"][index]["errorKind"] = json!(safe_error_kind(&error));
                report["cases"][index]["latencyMs"] = json!(started.elapsed().as_millis());
                report["cases"][index]["usage"] = Value::Null;
                report["status"] = json!("STOPPED_AFTER_ERROR");
                report["passed"] = json!(false);
                persist_report(&mut file, &report)?;
                return Err("NPC 线索回放调用失败，已保存安全错误类别并停止；未重试".into());
            }
        };
        report["cases"][index]["adapterResponse"] =
            json!({"model":evaluation.model,"answers":evaluation.answers});
        report["cases"][index]["usage"] =
            json!({"inputTokens":evaluation.input_tokens,"outputTokens":evaluation.output_tokens});
        report["cases"][index]["latencyMs"] = json!(evaluation.latency_ms);
        let (decision, _) =
            match decision_receipt(&case.request, model.provider.clone(), evaluation) {
                Ok(receipt) => receipt,
                Err(_) => {
                    report["cases"][index]["status"] = json!("ERROR");
                    report["cases"][index]["errorKind"] = json!("INVALID_CLUE_RECEIPT");
                    report["status"] = json!("STOPPED_AFTER_ERROR");
                    report["passed"] = json!(false);
                    persist_report(&mut file, &report)?;
                    return Err("NPC 线索收据无效，实际响应已保存；未重试".into());
                }
            };
        let accepted = decision.probability >= THRESHOLD;
        let matched = accepted == case.expected_accepted;
        report["cases"][index]["status"] = json!("COMPLETED");
        report["cases"][index]["verdict"] = json!({
            "accepted":accepted,"probability":decision.probability,"matchedExpected":matched
        });
        if !matched {
            report["status"] = json!("STOPPED_AFTER_UNEXPECTED_VERDICT");
            report["passed"] = json!(false);
            persist_report(&mut file, &report)?;
            return Err("NPC 线索判定与固定预期不符，已停止；未重试或调整阈值".into());
        }
        persist_report(&mut file, &report)?;
    }
    report["status"] = json!("COMPLETED");
    report["finishedAtMs"] = json!(timestamp_ms());
    report["passed"] = json!(true);
    persist_report(&mut file, &report)
}

#[test]
fn modal_cases_keep_the_real_reply_and_change_only_the_intended_claim() {
    let source = json!({"requiredClue":SOURCE_CLUE,"requiredInformation":SOURCE_INFORMATION,"npcReply":SOURCE_REPLY});
    let cases = replay_cases(&source);
    assert_eq!(cases.len(), MAX_CALLS);
    assert_eq!(
        cases
            .iter()
            .map(|case| case.expected_accepted)
            .collect::<Vec<_>>(),
        [true, false, false, false]
    );
    assert_eq!(clue_state(&cases[0].request), source);
    assert_eq!(cases[0].request.npc_reply, cases[3].request.npc_reply);
    assert!(!cases[3]
        .request
        .required_information
        .as_ref()
        .unwrap()
        .contains("可能"));
    for case in &cases[1..3] {
        assert_eq!(
            case.request.required_information,
            cases[0].request.required_information
        );
        assert_eq!(
            case.request.required_reply_text,
            cases[0].request.required_reply_text
        );
    }
    for case in cases {
        assert_eq!(clue_question(&case.request)["disclosed"]["type"], "noul");
        assert_eq!(clue_state(&case.request).as_object().unwrap().len(), 3);
        assert!(!clue_state(&case.request)
            .to_string()
            .contains("readonly-modal-fixture"));
    }
    assert_eq!(THRESHOLD, 0.90);
}

#[test]
fn modal_source_requires_exact_saved_state_and_only_two_json_values() {
    let questions = json!({"disclosed":{"type":"noul","instructions":"old question"}});
    let state = json!({"requiredClue":SOURCE_CLUE,"requiredInformation":SOURCE_INFORMATION,"npcReply":SOURCE_REPLY});
    let skill = format!("{questions}\n\n{state}");
    assert_eq!(
        parse_source_skill(&skill).unwrap(),
        (questions.clone(), state.clone())
    );
    assert!(parse_source_skill(&format!("{skill}\n{{}}")).is_err());
    assert!(parse_source_skill(&format!("{questions}\ninvalid")).is_err());
    for field in ["requiredClue", "requiredInformation", "npcReply"] {
        let mut changed = state.clone();
        changed[field] = json!("different");
        assert!(parse_source_skill(&format!("{questions}\n{changed}")).is_err());
    }
}
