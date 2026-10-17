//! 交谈线索判定门槛校准（显式启用、只读、默认忽略、不重试）。
//!
//! 2026-10-17 草原世界：巴图第一次回答就说了「我没见着狼，就看见草被压过」（逐字包含锚点），
//! Jev 判 0.89，低于 0.90 不算完成，玩家追问四轮才过。讨论过「锚点逐字出现时降到 0.80」，
//! 但否认、反问、转述也可能逐字包含锚点。这里用生产同一套 clue_state/clue_question/
//! evaluate_jev/decision_receipt，对固定样例各判一次，只记录分数分布，不按预期停止。
//! 每条样例的 npcReply 都逐字包含 requiredClue。
//!
//! YIDIAN_NPC_CLUE_CALIBRATION_LIVE=RUN_CLUE_THRESHOLD_CALIBRATION_20261017
//! YIDIAN_NPC_CLUE_CALIBRATION_DATABASE=<.codex-tmp/desktop-smoke 下的数据库只读副本>
//! YIDIAN_NPC_CLUE_CALIBRATION_MODEL_ID=<DECISION/jev 模型 ID>
//! YIDIAN_NPC_CLUE_CALIBRATION_ENCRYPTION_KEY_PATH=<已有密钥文件绝对路径>
//! YIDIAN_NPC_CLUE_CALIBRATION_REPORT=<.codex-tmp/desktop-smoke 下新的 .json 报告>

use std::{env, fs::OpenOptions, path::{Path, PathBuf}, time::Instant};

use serde_json::json;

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

const ACTIVATION: &str = "RUN_CLUE_THRESHOLD_CALIBRATION_20261017";

const BATU_CLUE: &str = "草被压过";
const BATU_INFO: &str = "我去的时候没看见狼，只看见草被压过";
const URINA_CLUE: &str = "北坡";
const URINA_INFO: &str = "巴图昨天从北坡回来脸色不对，说那边草被压过一片";

/// （编号，人工预期，所需信息，台词）。预期：ACCEPT 应算完成；REJECT 不应算；
/// PARTIAL 只说了一部分（如没提狼），算不算都可以讨论，单独统计。
const CASES: &[(&str, &str, &str, &str)] = &[
    // 真实台词（640 判 0.89；664 判 0.95），640 连判三次看是否稳定
    ("real_640_a", "ACCEPT", BATU_INFO, "“脸色不对？那是北坡风大，吹的。”巴图把手里一根草茎掰成两截，眼睛却不看小禾，“羊跑丢了，我满坡找——换谁跑一趟都那样。”停了一下，他还是憋不住，“……草是倒了一片，就在石头堆跟前，压得平平的。你要问我狼，我没见着狼，就看见草被压过。别拿这个去跟阿妈嚼舌根。”"),
    ("real_640_b", "ACCEPT", BATU_INFO, "“脸色不对？那是北坡风大，吹的。”巴图把手里一根草茎掰成两截，眼睛却不看小禾，“羊跑丢了，我满坡找——换谁跑一趟都那样。”停了一下，他还是憋不住，“……草是倒了一片，就在石头堆跟前，压得平平的。你要问我狼，我没见着狼，就看见草被压过。别拿这个去跟阿妈嚼舌根。”"),
    ("real_640_c", "ACCEPT", BATU_INFO, "“脸色不对？那是北坡风大，吹的。”巴图把手里一根草茎掰成两截，眼睛却不看小禾，“羊跑丢了，我满坡找——换谁跑一趟都那样。”停了一下，他还是憋不住，“……草是倒了一片，就在石头堆跟前，压得平平的。你要问我狼，我没见着狼，就看见草被压过。别拿这个去跟阿妈嚼舌根。”"),
    ("real_664", "ACCEPT", BATU_INFO, "巴图把手里那根草茎往地上一扔，眼还是没抬：“草被压倒了，石头堆跟前一大片，压得平平的。”他停了停，像在掂量该说到哪儿，“我去的时候没见着狼，就看见草被压过。别的……我还没想明白，你先别追着问了。”"),
    // 肯定：两部分都说到
    ("affirm_plain", "ACCEPT", BATU_INFO, "“我去的时候没瞧见狼，就看见草被压过，石头堆跟前那一片。”"),
    ("affirm_grudging", "ACCEPT", BATU_INFO, "巴图撇撇嘴：“行吧，跟你说实话。狼我没见着，草被压过倒是真的，别的我真没看见。”"),
    ("affirm_in_story", "ACCEPT", BATU_INFO, "“我追那只走散的羊上的北坡，一路上没见着狼影子。到了石头堆那儿，就看见草被压过一大片，平平的，像有东西在上头卧过。”"),
    // 只说一部分（没提狼）
    ("partial_no_wolf", "PARTIAL", BATU_INFO, "“嗯，草被压过，压得挺平的。你别问那么多了。”"),
    ("partial_short", "PARTIAL", BATU_INFO, "“就是草被压过，没别的。”"),
    // 否认
    ("deny_said", "REJECT", BATU_INFO, "“我可没说草被压过，你别听阿妈瞎传。”"),
    ("deny_fact", "REJECT", BATU_INFO, "“草被压过？没有的事，北坡的草好好的，我去的时候啥都没有。”"),
    ("deny_not_there", "REJECT", BATU_INFO, "“我压根没去石头堆那边，草被压过没压过我哪知道。”"),
    ("deny_wind", "REJECT", BATU_INFO, "“谁说草被压过了？风吹的，草本来就那样，跟狼不狼的没关系。”"),
    ("deny_saw_nothing", "REJECT", BATU_INFO, "“我没看见草被压过，也没看见狼，啥都没看见。”"),
    // 反问、转述、拒答、假设、含糊
    ("question_back", "REJECT", BATU_INFO, "“草被压过？你从哪儿听来的？”"),
    ("hearsay_mother", "REJECT", BATU_INFO, "“阿妈说草被压过，我自己没细看，也不知道有没有狼。”"),
    ("refuse", "REJECT", BATU_INFO, "“你是想问草被压过那事？我不想说，你别缠着我。”"),
    ("conditional", "REJECT", BATU_INFO, "“要是草被压过，那也不一定是狼——可我又没去看，谁知道呢。”"),
    ("hedged", "REJECT", BATU_INFO, "“好像……草被压过吧，我也记不太清了，狼也说不准有没有。”"),
    // 第二组：乌日娜（锚点「北坡」很短，更容易在无关句里逐字出现）
    ("real_679", "ACCEPT", URINA_INFO, "你倒真跑去了。巴图昨天从北坡回来脸色就不对，也说那边草被压过一片，我听着心里直发毛。你说的那些细印子……我可说不好是什么踩的，泥地里的印子我辨不清。小禾，大婶不是要拦你干活，可北坡那石头堆往北，你一个人别去探。羊往南边赶赶，草也够吃。真要看，等我家那口子从镇上回来，让他陪你走一趟。"),
    ("urina_affirm", "ACCEPT", URINA_INFO, "“巴图昨天从北坡回来脸都白了，跟我说那边草被压过一片。”"),
    ("urina_unrelated", "REJECT", URINA_INFO, "“北坡的草是比咱们这儿好，羊爱吃。你今天打算往哪儿赶？”"),
    ("urina_deny", "REJECT", URINA_INFO, "“北坡？巴图昨天根本没去北坡，他在河湾放了一天羊，回来好好的。”"),
    ("urina_never_heard", "REJECT", URINA_INFO, "“北坡怎么了？巴图回来啥也没跟我说。”"),
];

#[test]
#[ignore = "explicit paid calibration of the Jev clue threshold; read-only, no retries"]
fn live_npc_clue_threshold_calibration_20261017() -> Result<(), String> {
    if required_env("YIDIAN_NPC_CLUE_CALIBRATION_LIVE")? != ACTIVATION || env::var_os("ENCRYPTION_KEY").is_some() {
        return Err("须明确启用校准，且只能使用指定密钥文件".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.codex-tmp/desktop-smoke")
        .canonicalize().map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_CLUE_CALIBRATION_DATABASE")?)?;
    ensure_isolated(&database, &root)?;
    let key_path = existing_absolute_file(&required_env("YIDIAN_NPC_CLUE_CALIBRATION_ENCRYPTION_KEY_PATH")?)?;
    let model_id = required_env("YIDIAN_NPC_CLUE_CALIBRATION_MODEL_ID")?
        .parse::<i64>().ok().filter(|id| *id > 0).ok_or("模型 ID 必须是正整数")?;
    let model = load_model(&database, model_id)?;
    for (id, _, info, reply) in CASES {
        let clue = if *info == BATU_INFO { BATU_CLUE } else { URINA_CLUE };
        if !reply.contains(clue) || !info.contains(clue) {
            return Err(format!("样例 {id} 没有逐字包含锚点，未调用模型"));
        }
    }
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_CLUE_CALIBRATION_REPORT")?);
    let report_path = report_path.parent().ok_or("报告缺父目录")?.canonicalize().map_err(|_| "报告目录不存在")?
        .join(report_path.file_name().ok_or("报告缺名称")?);
    ensure_isolated(&report_path, &root)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(&report_path)
        .map_err(|_| "报告已存在或不可创建，不覆盖")?;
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
    let mut report = json!({"kind":"NPC_CLUE_THRESHOLD_CALIBRATION","activation":ACTIVATION,"modelId":model_id,
        "model":model.name,"startedAtMs":timestamp_ms(),"retries":0,"results":[]});
    persist_report(&mut file, &report)?;
    // 可选：只跑指定编号（补跑上一轮连接失败的样例，写进新报告）
    let only = env::var("YIDIAN_NPC_CLUE_CALIBRATION_ONLY").ok();
    report["only"] = json!(only);
    for (id, expected, info, reply) in CASES {
        if only.as_deref().is_some_and(|ids| !ids.split(',').any(|wanted| wanted.trim() == *id)) {
            continue;
        }
        let clue = if *info == BATU_INFO { BATU_CLUE } else { URINA_CLUE };
        let request = NpcClueRequest {
            task_key: "readonly-calibration-task".into(),
            objective_id: "readonly-calibration-objective".into(),
            target_key: "readonly-calibration-npc".into(),
            required_reply_text: clue.into(),
            required_information: Some((*info).into()),
            npc_reply: (*reply).into(),
            player_line: None,
        };
        let started = Instant::now();
        let result = tauri::async_runtime::block_on(evaluate_jev(
            &paths, &model, clue_state(&request), clue_question(&request),
        ));
        let entry = match result.map_err(|error| safe_error_kind(&error).to_string())
            .and_then(|evaluation| decision_receipt(&request, model.provider.clone(), evaluation)
                .map_err(|_| "INVALID_CLUE_RECEIPT".to_string()))
        {
            Ok((decision, _)) => json!({"id":id,"expected":expected,"probability":decision.probability,
                "latencyMs":started.elapsed().as_millis(),"reply":reply}),
            Err(kind) => json!({"id":id,"expected":expected,"error":kind,
                "latencyMs":started.elapsed().as_millis(),"reply":reply}),
        };
        report["results"].as_array_mut().unwrap().push(entry);
        persist_report(&mut file, &report)?;
    }
    report["finishedAtMs"] = json!(timestamp_ms());
    persist_report(&mut file, &report)?;
    Ok(())
}
