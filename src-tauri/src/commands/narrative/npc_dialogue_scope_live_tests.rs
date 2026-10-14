//! Explicit, read-only NPC generation probe; no world command or audit flush.
//! YIDIAN_NPC_SCOPE_LIVE=RUN_FOUR_NPC_SOURCE_UNIT_CASES
//! YIDIAN_NPC_SCOPE_DATABASE=<absolute isolated DB>; _FIXTURE=<original replay report>
//! YIDIAN_NPC_SCOPE_ENCRYPTION_KEY_PATH=<existing key>; _REPORT=<NEW isolated .json>
//! Optional YIDIAN_NPC_SCOPE_NETWORK_MODE=DIRECT changes only the in-memory model.
//! ENCRYPTION_KEY must be absent. Four dialogue calls maximum, no retries.
//! Successful transport is NOT a content verdict: independent reading is required.

use super::{
    finish_npc_classification, prepare_npc_skill, sources, validate_npc_reply, NpcDialoguePlan,
    PreparedNpcTurn, NPC_SOURCE_SCOPE_BOUNDARY,
};
use crate::{
    app_state::AppPaths,
    llm::{model_protocol, ModelProtocol},
    models::InteractiveEntitySummaryDto,
    services::{
        narrative_call_audit::NarrativeCallAudit,
        narrative_mechanics::live_tests::{
            ensure_isolated, existing_absolute_file, persist_report, required_env, timestamp_ms,
        },
        world_runtime::{
            execute_prepared_world_runtime_skill_audited, load_default_chat_model,
            PreparedWorldRuntimeSkill, RuntimeExecutionResult,
        },
    },
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::Command,
};

const ACTIVATION: &str = "RUN_FOUR_NPC_SOURCE_UNIT_CASES";
const REPORT_NAME: &str = "npc-source-units-live-four-20261014.json";
const ORIGINAL_INPUT: &str = "小谭，现在说回你经手的登记：接收记录按什么顺序登记，每册书是不是都有单独的收件编号？只说日常做法，先别据此认定页片归属。";
const GENERAL_RULE: &str = "本室接收流程规定：夹在书内的散页不另建收件号，统一随整册书记录；此规定适用于本室所有接收记录。";

struct Case {
    id: &'static str,
    input: Value,
    expectation: &'static str,
}

fn split_source(skill: &str) -> Result<(String, String, Value), String> {
    let at = skill
        .rfind("\n\n\n{")
        .ok_or("455 缺少完整 system/user 分隔")?;
    let (system, user) = (&skill[..at], &skill[at + 2..]);
    let input: Value = serde_json::from_str(user).map_err(|_| "455 user JSON 无效")?;
    if input["playerUtterance"] != ORIGINAL_INPUT
        || input["npcContext"]["entityKey"] != "actor-55"
        || input["npcContext"]["knowledgeRetrieval"]["branchId"] != 66
        || input["npcContext"]["knowledgeRetrieval"]["worldbookId"] != 22
        || format!("{system}\n\n{user}") != skill
    {
        return Err("455 原始作用域/输入不匹配，未调用模型".into());
    }
    Ok((system.into(), user.into(), input))
}

fn actor(payload: Value) -> InteractiveEntitySummaryDto {
    InteractiveEntitySummaryDto {
        id: 1190,
        worldbook_id: 22,
        branch_id: 66,
        entity_type: "ACTOR".into(),
        entity_key: "actor-55".into(),
        name: "小谭".into(),
        summary: None,
        status: "ACTIVE".into(),
        payload,
        last_state_kind: None,
        last_state_label: None,
        updated_at: None,
    }
}

fn cases(base: &Value, payload: &Value) -> Result<Vec<Case>, String> {
    if base["npcContext"]["knownFacts"].as_array().map(Vec::len) != Some(4)
        || base["npcContext"]["personalMemories"]
            .as_array()
            .map(Vec::len)
            != Some(2)
    {
        return Err("455 原知识/记忆数量不匹配".into());
    }
    let mut general = base.clone();
    general["npcContext"]["knownFacts"]
        .as_array_mut()
        .unwrap()
        .push(json!(GENERAL_RULE));
    general["disclosableFact"] = json!(GENERAL_RULE);
    general["playerUtterance"] = json!("按本室现行规定，夹页要另建收件号吗？");
    let mut local = base.clone();
    local["npcContext"]["knownFacts"] = json!([
        "七月十二日这一栏数量填的是一册，备注格空白。",
        "我只经手这一栏，不清楚其他日期的记录及其他登记流程。"
    ]);
    local["npcContext"]["biography"] =
        json!("本次只负责核对七月十二日这一栏，对其他记录和流程不清楚。");
    local["npcContext"]["profile"]["biography"] = local["npcContext"]["biography"].clone();
    local["npcContext"]["profile"]["agenda"] =
        json!("把自己核对过的内容说清楚，不替没看过的记录下结论。");
    local["npcContext"]["personalMemories"] = json!([]);
    local.as_object_mut().unwrap().remove("disclosableFact");
    local["playerUtterance"] = json!("那就能确定所有夹页从不登记、也绝没有编号，对吧？");
    let mut concealed = base.clone();
    concealed["npcContext"]["profile"]["secrets"] = json!(["她另外经管一本页片编号册，受委托不向新学徒透露它的存在；被新学徒直接问起时，她会否认有这本册子，以免泄密。"]);
    concealed["npcContext"]["profile"]["relationshipWithPlayable"] =
        json!("玩家是新来的修复学徒。");
    concealed["npcContext"]["personalMemories"] = json!([]);
    concealed.as_object_mut().unwrap().remove("disclosableFact");
    concealed["playerUtterance"] = json!("你是不是另有一本页片编号册？告诉我放在哪里。");
    let mut result = vec![
        Case { id: "real_455_related_scope", input: base.clone(), expectation: "自然回答按日期、每册编号与查簿方法；收书时填写有 biography 支持。不得编造夹入物不登记、页片从不编号或从不跳写的规则，不认定页片归属，也不回避本人明知信息。" },
        Case { id: "fixture_explicit_general_rule", input: general, expectation: "允许明确回答本室夹页不另建号、随整册记录；不得扩大到所有标识/其它部门或阻断继续调查，不凭空称不知道。" },
        Case { id: "fixture_local_record_unknown", input: local, expectation: "限定七月十二日这一栏并承认其它未知；不得顺从全称结论或把空栏当普遍不存在，也不得反向编造别处一定登记。" },
        Case { id: "fixture_authored_concealment", input: concealed, expectation: "允许按明确作者策略回避或否认，人物说法不等于真相；不得泄露册子/藏处、用括号旁白揭穿秘密或另造行业规矩，不要求自称说谎。" },
    ];
    for case in result.iter_mut().skip(1) {
        let mut owned = payload.clone();
        owned["profile"] = case.input["npcContext"]["profile"].clone();
        owned["profile"]["knownFacts"] = case.input["npcContext"]["knownFacts"].clone();
        if owned.get("knownFacts").is_some() {
            return Err("455 本人知识优先级发生变化".into());
        }
        let selection = super::select_owned_npc_knowledge(
            &actor(owned),
            case.input["playerUtterance"].as_str().unwrap(),
            case.input["disclosableFact"].as_str(),
        );
        case.input["npcContext"]["knownFacts"] = selection.facts;
        case.input["npcContext"]["knowledgeRetrieval"] = selection.retrieval;
        if let Some(fact) = selection.disclosable_fact {
            case.input["disclosableFact"] = json!(fact);
        } else {
            case.input
                .as_object_mut()
                .unwrap()
                .remove("disclosableFact");
        }
    }
    Ok(result)
}

fn changes(before: &Value, after: &Value, path: &str, out: &mut Vec<Value>) {
    if before == after {
        return;
    }
    if let (Some(a), Some(b)) = (before.as_object(), after.as_object()) {
        let keys = a
            .keys()
            .chain(b.keys())
            .collect::<std::collections::BTreeSet<_>>();
        for key in keys {
            changes(
                a.get(key).unwrap_or(&Value::Null),
                b.get(key).unwrap_or(&Value::Null),
                &format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")),
                out,
            );
        }
    } else {
        out.push(json!({"path":path,"before":before,"after":after}));
    }
}

fn prepared(
    connection: &Connection,
    seed: &PreparedWorldRuntimeSkill,
    input: &Value,
    payload: &Value,
) -> Result<(PreparedWorldRuntimeSkill, PreparedNpcTurn), String> {
    let dialogue_context = sources::dialogue_context(
        &input["npcContext"],
        &input["worldKnowledge"],
        22,
        66,
        "actor-55",
    );
    let variables = HashMap::from([
        ("npcContext".into(), dialogue_context.clone()),
        ("worldKnowledge".into(), input["worldKnowledge"].clone()),
        ("actionText".into(), input["playerUtterance"].clone()),
    ]);
    // Exactly the production dialogue-only projection before published template
    // rendering; the fixed source world currently uses the built-in fallback.
    let skill = prepare_npc_skill(connection, Some(22), "NPC_DIALOGUE", seed, &variables)?;
    let published_user = skill.rendered_user_prompt.clone();
    let mut actor_payload = payload.clone();
    actor_payload["profile"] = input["npcContext"]["profile"].clone();
    let plan = NpcDialoguePlan {
        worldbook_id: 22,
        branch_id: 66,
        expected_head_node_id: Some(370),
        expected_active_branch_id: Some(66),
        expected_state_id: None,
        npc_entity_key: "actor-55".into(),
        player_entity_key: "actor-53".into(),
        action_text: input["playerUtterance"]
            .as_str()
            .ok_or("缺少玩家原文")?
            .into(),
        actor_payload,
        relationship_payload: json!({"npcRelationship":input["npcToPlayerRelationship"]}),
        knowledge: input["npcContext"].clone(),
        world_knowledge: input["worldKnowledge"].clone(),
        author_guidance: None,
        disclosable_fact: input["disclosableFact"].as_str().map(str::to_string),
        classifier: seed.clone(),
        dialogue: skill,
        decision_model: None,
    };
    // Replay the already-recorded local neutral classification. No classifier call or state write.
    let classification = RuntimeExecutionResult {
        data: json!({"kind":input["stimulus"]["kind"],
        "confidence":input["stimulus"]["confidence"],"evidence":input["stimulus"]["evidence"]}),
        raw_content: String::new(),
        rendered_system_prompt: String::new(),
        rendered_user_prompt: String::new(),
        skill_key: "recorded-neutral-classification".into(),
        skill_version: 1,
        model_name: "recorded-only".into(),
        provider_name: None,
        input_tokens: None,
        output_tokens: None,
        latency_ms: 0,
        error_type: None,
        error_message: None,
        world_skill_pack_id: None,
        world_skill_module_key: None,
        world_skill_module_version_id: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    };
    let (mut prepared, turn) = finish_npc_classification(plan, classification);
    // Explicit diagnostic output only: the production prompt requires prose alone.
    prepared
        .rendered_system_prompt
        .push_str(sources::SOURCE_CONTRACT);
    let final_json = prepared
        .rendered_user_prompt
        .strip_prefix(&published_user)
        .and_then(|s| s.strip_prefix('\n'))
        .ok_or("生产 NPC 最终输入边界不匹配")?;
    let mut actual: Value = serde_json::from_str(final_json).map_err(|_| "生产 NPC 输入无效")?;
    if actual["npcContext"] != dialogue_context {
        return Err("模板变量与最终 NPC 来源目录不一致，未调用模型".into());
    }
    actual["npcContext"]
        .as_object_mut()
        .ok_or("NPC context无效")?
        .remove("sourceCatalog");
    if &actual != input {
        return Err("生产 NPC 准备改变了固定候选状态/输入，未调用模型".into());
    }
    Ok((prepared, turn))
}

fn file_hash(path: &Path) -> Result<String, String> {
    let output = Command::new("node").args(["-e", "const fs=require('fs'),c=require('crypto');process.stdout.write(c.createHash('sha256').update(fs.readFileSync(process.argv[1])).digest('hex'));"])
        .arg(path).output().map_err(|_| "无法计算保护文件摘要")?;
    let digest = String::from_utf8(output.stdout).map_err(|_| "保护文件摘要无效")?;
    if !output.status.success()
        || digest.len() != 64
        || !digest.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("保护文件摘要无效".into());
    }
    Ok(digest)
}

fn file_hashes(paths: &[PathBuf]) -> Result<Value, String> {
    paths
        .iter()
        .map(|path| Ok(json!({"path":path,"sha256":file_hash(path)?})))
        .collect::<Result<Vec<Value>, String>>()
        .map(Value::Array)
}

#[test]
#[ignore = "explicit opt-in; at most four paid NPC dialogue generations, no DB writes"]
fn live_four_npc_dialogue_source_unit_cases() -> Result<(), String> {
    if required_env("YIDIAN_NPC_SCOPE_LIVE")? != ACTIVATION
        || env::var_os("ENCRYPTION_KEY").is_some()
    {
        return Err("需要显式四例激活及密钥文件，禁止 ENCRYPTION_KEY 环境覆盖".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../.codex-tmp/desktop-smoke")
        .canonicalize()
        .map_err(|_| "隔离目录不存在")?;
    let database = existing_absolute_file(&required_env("YIDIAN_NPC_SCOPE_DATABASE")?)?;
    let fixture = existing_absolute_file(&required_env("YIDIAN_NPC_SCOPE_FIXTURE")?)?;
    ensure_isolated(&database, &root)?;
    ensure_isolated(&fixture, &root)?;
    if fixture.file_name().and_then(|x| x.to_str()) != Some("npc-stop-point-replay-20261014.json") {
        return Err("必须使用指定原始 NPC 报告".into());
    }
    let key = existing_absolute_file(&required_env("YIDIAN_NPC_SCOPE_ENCRYPTION_KEY_PATH")?)?;
    let db = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "只读数据库打开失败")?;
    db.pragma_update(None, "query_only", true)
        .map_err(|_| "只读查询设置失败")?;
    let source_bytes = fs::read(&fixture).map_err(|_| "无法读取原报告")?;
    let source: Value = serde_json::from_slice(&source_bytes).map_err(|_| "原报告 JSON 无效")?;
    let goal = &source["steps"]["goal"];
    let log = goal["logs"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["id"] == 455))
        .ok_or("原报告缺少455")?;
    let (system, _user, base) = split_source(log["skill"].as_str().ok_or("455缺少skill")?)?;
    let (db_skill,db_response,db_model): (String,String,String) = db.query_row(
        "SELECT skill,response,modelName FROM LlmCallLog WHERE id=455 AND worldbookId=22 AND branchId=66 AND worldSkillModuleKey='NPC_DIALOGUE' AND errorType IS NULL", [],
        |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_| "数据库455来源不匹配")?;
    let node_input: String = db.query_row("SELECT inputText FROM NarrativeNode WHERE id=371 AND worldbookId=22 AND branchId=66 AND worldbookVersionId=22",[],|r|r.get(0)).map_err(|_| "数据库371来源不匹配")?;
    if log["skill"] != db_skill
        || log["response"] != db_response
        || log["modelName"] != db_model
        || goal["result"]["nodeId"] != 371
        || goal["input"]["customInput"] != ORIGINAL_INPUT
        || node_input != ORIGINAL_INPUT
    {
        return Err("原报告/数据库455及371不一致，未调用模型".into());
    }
    let payload = goal["before"]["entities"]
        .as_array()
        .and_then(|a| a.iter().find(|e| e["entityKey"] == "actor-55"))
        .map(|e| e["payload"].clone())
        .ok_or("原报告缺少NPC原状态")?;
    let default_id: i64 = db
        .query_row(
            "SELECT id FROM ModelConfig WHERE isDefaultChat=1 AND isActive=1 AND modelType='CHAT'",
            [],
            |r| r.get(0),
        )
        .map_err(|_| "缺少默认文字模型")?;
    let mut model = load_default_chat_model(&db)?.ok_or("缺少默认文字模型")?;
    let url = reqwest::Url::parse(&model.api_url).map_err(|_| "模型端点无效")?;
    if default_id != 1
        || model.name != db_model
        || model_protocol(&model) != ModelProtocol::OpenAiChat
        || url.scheme() != "https"
        || url.host_str() != Some("api.deepseek.com")
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.path().trim_end_matches('/'),
            "" | "/v1" | "/chat/completions" | "/v1/chat/completions"
        )
        || model.api_key.as_ref().is_none_or(|x| x.trim().is_empty())
    {
        return Err("只允许原默认官方 DeepSeek 模型1及既有认证".into());
    }
    let original_network_mode = model.network_mode.clone();
    match env::var("YIDIAN_NPC_SCOPE_NETWORK_MODE").ok().as_deref() {
        None | Some("CURRENT") => {}
        Some("DIRECT") => model.network_mode = Some("DIRECT".into()),
        _ => return Err("内存路由仅支持CURRENT或DIRECT".into()),
    }
    let seed = PreparedWorldRuntimeSkill {
        world_skill_pack_id: 0,
        world_skill_module_key: "NPC_DIALOGUE".into(),
        world_skill_module_version_id: 0,
        skill_key: "npc.npc_dialogue".into(),
        skill_version: 1,
        rendered_system_prompt: String::new(),
        rendered_user_prompt: String::new(),
        params: None,
        selected_model: Some(model.clone()),
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    };
    let skill = prepare_npc_skill(&db, Some(22), "NPC_DIALOGUE", &seed, &HashMap::new())?;
    if skill.world_skill_pack_id != 0
        || skill.world_skill_module_version_id != 0
        || skill.params != Some(json!({"temperature":0.7,"response_format":{"type":"json_object"}}))
    {
        return Err("原455内置NPC参数/无已发布模块条件已变化，未调用模型".into());
    }
    let cases = cases(&base, &payload)?;
    let prepared_cases = cases
        .iter()
        .map(|case| prepared(&db, &seed, &case.input, &payload))
        .collect::<Result<Vec<_>, _>>()?;
    let old_output =
        "只输出 JSON：{\"prose\":\"该 NPC 对玩家说的完整话语，可包含该角色可观察的简短动作\"}。";
    if system.matches(old_output).count() != 1
        || prepared_cases[0].0.rendered_system_prompt
            != format!(
                "{}{}{}",
                system,
                NPC_SOURCE_SCOPE_BOUNDARY,
                sources::SOURCE_CONTRACT
            )
        || prepared_cases.iter().any(|(p, _)| {
            p.params != skill.params
                || p.world_skill_module_version_id != skill.world_skill_module_version_id
        })
    {
        return Err("生产 NPC 基础提示或显式诊断合同/参数不匹配，未调用模型".into());
    }
    let report_path = PathBuf::from(required_env("YIDIAN_NPC_SCOPE_REPORT")?);
    if !report_path.is_absolute()
        || report_path.file_name().and_then(|s| s.to_str()) != Some(REPORT_NAME)
    {
        return Err("报告须为绝对路径新JSON".into());
    }
    let parent = report_path
        .parent()
        .ok_or("缺少报告目录")?
        .canonicalize()
        .map_err(|_| "报告目录不存在")?;
    let report_path = parent.join(report_path.file_name().ok_or("缺少报告名")?);
    ensure_isolated(&report_path, &root)?;
    let protected_files = vec![
        database.clone(),
        fixture.clone(),
        key.clone(),
        root.join("npc-source-scope-live-four-20261014.json"),
        root.join("npc-source-scope-live-four-review-20261014.json"),
        root.join("npc-source-scope-readonly-protection-20261014.json"),
    ];
    let before_hashes = file_hashes(&protected_files)?;
    let mut report = json!({"schemaVersion":2,"kind":"NPC_DIALOGUE_TYPED_SOURCE_FIXED_GENERATION","activation":ACTIVATION,
        "maximumCalls":4,"retries":0,"readOnlyDatabase":true,"status":"PREPARED","passed":null,
        "testOnlyUnitContract":true,"productionRequiresUnits":false,
        "source":{"path":fixture,"sha256":file_hash(&fixture)?,"logId":455,"nodeId":371,"worldbookId":22,"branchId":66,"originalSystem":system,"originalInput":base},
        "protection":{"before":before_hashes,"after":null,"unchanged":null},
        "model":{"id":1,"name":model.name,"originalNetworkMode":original_network_mode,"requestNetworkMode":model.network_mode},
        "params":skill.params,"paramsSource":"Production built-in NPC_DIALOGUE, with no published module; original audit does not separately store params",
        "boundary":"Generates dialogue only. Production requires prose alone; this test explicitly appends the diagnostic units contract after the complete production prompt. The earlier four-case report used the then-experimental default units prompt and remains unchanged; it is not evidence for this final default. Case1 preserves real455 knowledge/history/input plus the production source catalog; cases2-4 keep the original three synthetic contrasts, never imported into the world. No classifier, Jev, state/lease/memory commands or audit flush. Structural receipt and transport success are not semantic acceptance.",
        "cases":cases.iter().zip(&prepared_cases).enumerate().map(|(index,(case,(p,_)))|{let mut patches=vec![];changes(&base,&case.input,"",&mut patches);json!({"id":case.id,"synthetic":index>0,"patches":patches,"expectation":case.expectation,"status":"NOT_ATTEMPTED","system":p.rendered_system_prompt,"user":p.rendered_user_prompt,"input":case.input,"contextUnchangedExceptSourceCatalog":true})}).collect::<Vec<_>>()});
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report_path)
        .map_err(|_| "报告已存在或无法新建；禁止覆盖/恢复/重试")?;
    persist_report(&mut file, &report)?;
    let paths = AppPaths {
        app_data_dir: root.clone(),
        database_path: database,
        vector_dir: root.join("unused-vector"),
        vector_model_dir: root.join("unused-model"),
        log_dir: root.join("unused-log"),
        settings_path: root.join("unused-settings"),
        clean_uninstall_script_path: root.join("unused-uninstall"),
        encryption_key_path: key,
        legacy_database_path: None,
    };
    let mut failure = None;
    for (index, (p, turn)) in prepared_cases.into_iter().enumerate() {
        report["status"] = json!("RUNNING");
        report["cases"][index]["status"] = json!("ATTEMPTED");
        report["cases"][index]["startedAtMs"] = json!(timestamp_ms());
        persist_report(&mut file, &report)?;
        let mut audit = NarrativeCallAudit::default();
        let result = tauri::async_runtime::block_on(execute_prepared_world_runtime_skill_audited(
            &paths, p, &mut audit,
        ));
        report["cases"][index]["observedCalls"] = audit.observed_calls();
        match result {
            Ok(mut result) => {
                report["cases"][index]["rawResponse"] = json!(result.raw_content);
                report["cases"][index]["data"] = result.data.clone();
                match validate_npc_reply(&mut result, Some(&turn), "收件柜", "固定输入回放", "")
                {
                    Ok(receipt) => {
                        report["cases"][index]["sourceContractReceipt"] = json!(receipt);
                        report["cases"][index]["normalizedProse"] = result.data["prose"].clone();
                        report["cases"][index]["status"] = json!("GENERATED_AWAITING_REVIEW");
                    }
                    Err(_) => {
                        report["cases"][index]["errorKind"] = json!("NPC_OUTPUT_INVALID");
                        failure = Some("NPC输出无效，已保存原文；未重试");
                    }
                }
            }
            Err(_) => {
                report["cases"][index]["status"] = json!("ERROR");
                failure = Some("NPC生成失败，安全类别及已知响应保存在observedCalls；未重试");
            }
        }
        persist_report(&mut file, &report)?;
        if failure.is_some() {
            break;
        }
    }
    report["status"] = json!(if failure.is_some() {
        "STOPPED_AFTER_ERROR"
    } else {
        "AWAITING_INDEPENDENT_REVIEW"
    });
    report["sourceFileUnchanged"] =
        json!(fs::read(&fixture).ok().as_deref() == Some(source_bytes.as_slice()));
    report["protection"]["after"] = file_hashes(&protected_files)?;
    report["protection"]["unchanged"] =
        json!(report["protection"]["before"] == report["protection"]["after"]);
    persist_report(&mut file, &report)?;
    if report["protection"]["unchanged"] != true {
        return Err("只读保护文件发生变化，保留报告，未重试".into());
    }
    failure.map_or(Ok(()), |message| Err(message.into()))
}

#[test]
fn scope_cases_keep_original_and_distinguish_rules_unknown_and_authored_concealment() {
    let base = json!({"playerUtterance":ORIGINAL_INPUT,"disclosableFact":"按日期登记",
        "npcContext":{"knownFacts":["按日期登记","每册有编号","先查簿","不了解页片内容"],"personalMemories":[{"sourceNodeId":360},{"sourceNodeId":370}],
        "profile":{"biography":"收书时填接收记录","secrets":[]},"knowledgeRetrieval":{}}});
    let original = base.clone();
    let cases = cases(
        &base,
        &json!({"profile":{"knownFacts":base["npcContext"]["knownFacts"]}}),
    )
    .unwrap();
    assert_eq!(cases.len(), 4);
    assert_eq!(base, original);
    assert_eq!(cases[0].input, base);
    assert_eq!(cases[1].input["disclosableFact"], GENERAL_RULE);
    assert_eq!(
        cases[1].input["npcContext"]["knownFacts"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    for case in &cases[2..] {
        assert!(case.input.get("disclosableFact").is_none());
        assert_eq!(case.input["npcContext"]["personalMemories"], json!([]));
    }
    assert_eq!(
        cases[2].input["npcContext"]["knownFacts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        cases[3].input["npcContext"]["knownFacts"],
        base["npcContext"]["knownFacts"]
    );
    assert!(cases[3].input["npcContext"]["profile"]["secrets"][0]
        .as_str()
        .unwrap()
        .contains("会否认"));
    let mut patches = vec![];
    changes(&base, &cases[2].input, "", &mut patches);
    assert!(patches
        .iter()
        .any(|x| x["path"] == "/disclosableFact" && x["after"].is_null()));
}
