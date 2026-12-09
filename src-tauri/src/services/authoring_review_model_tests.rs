use std::collections::BTreeSet;

use rusqlite::Connection;
use serde_json::{json, Value};

use super::super::{parse_verdict, AuthoringReviewOutcome, AuthoringReviewRequest};
use super::*;
use crate::llm::ResolvedModelConfig;

const PASTURE: &str = include_str!("world_model/examples/pasture.json");
const MILL: &str = include_str!("world_model/examples/mill.json");

fn plan(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn required(request: &AuthoringReviewRequest) -> Vec<String> {
    request.input["requiredPaths"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().to_string()).collect()
}

fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE LlmCallLog(id INTEGER PRIMARY KEY,worldbookId INTEGER,worldbookVersionId INTEGER,branchId INTEGER,worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,modelName TEXT,providerName TEXT,skill TEXT,response TEXT,inputTokens INTEGER,outputTokens INTEGER,latencyMs INTEGER,errorType TEXT,errorMessage TEXT);").unwrap();
    db
}

fn model() -> ResolvedModelConfig {
    ResolvedModelConfig {
        name: "fixture".into(),
        provider: Some("local fixture".into()),
        api_url: "http://127.0.0.1".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    }
}

fn verdict(request: &AuthoringReviewRequest, issues: Value) -> Value {
    json!({"approved": issues.as_array().unwrap().is_empty(), "reviewedPaths": request.input["requiredPaths"], "issues": issues})
}

/// 保存一次核验（与真实核验同样的记录写法），返回调用 id
fn saved(db: &Connection, request: &AuthoringReviewRequest, issues: Value) -> i64 {
    let response = verdict(request, issues).to_string();
    let parsed = parse_verdict(request, &response).unwrap();
    let outcome = AuthoringReviewOutcome {
        approved: parsed.approved,
        request: request.clone(),
        error_type: (!parsed.approved).then_some("AUTHORING_REVIEW_REJECTED"),
        verdict: Some(parsed),
        response: Some(response),
        input_tokens: None,
        output_tokens: None,
        latency_ms: 1,
        failure_detail: None,
    };
    outcome.save(db, &model(), None).unwrap()
}

#[test]
fn every_material_is_reviewed_once_and_statements_are_context_only() {
    let request = AuthoringReviewRequest::world_model(plan(PASTURE)).unwrap();
    assert_eq!(request.input["contract"], CONTRACT);
    let paths = required(&request);
    // 三份材料都审（含留给后面章节的老松树草窝），陈述与引文不是核验字段
    for path in ["/plan/model/materials/0/content", "/plan/model/materials/2/content", "/plan/answerPlan/0/values/1/value",
        "/plan/chapter/opening", "/plan/chapter/steps/2/description", "/plan/chapter/resolution", "/plan/model/actions/0/label",
        "/plan/model/entities/3/description"] {
        assert!(paths.contains(&path.to_string()), "{path}");
    }
    assert!(!paths.iter().any(|path| path.contains("/statements/") || path.ends_with("/quote") || path.contains("/profile/")));
    // 人物描述不审，地点描述审
    assert!(!paths.contains(&"/plan/model/entities/0/description".to_string()));
    let context = &request.input["materialContext"];
    let nest = &context["materials"][2];
    assert_eq!(nest["inFirstChapter"], false);
    assert_eq!(nest["revealedBy"], json!([]));
    assert_eq!(nest["answerPlanQuestions"], json!(["lamb-trail"]));
    assert_eq!(context["materials"][1]["firstChapterStep"], 2);
    assert_eq!(context["statements"][0]["heardInFirstChapterStep"], 0);
    assert_eq!(context["statements"][1]["heardInFirstChapterStep"], Value::Null);
    assert_eq!(context["initialItems"][0], json!({"item": "铜哨", "place": "在阿远身上"}));
    // 非解谜世界没有问题与答案，也能完整核验
    let mill = AuthoringReviewRequest::world_model(plan(MILL)).unwrap();
    assert!(required(&mill).contains(&"/plan/model/actions/2/label".to_string()));
}

#[test]
fn a_draft_that_fails_local_checks_is_not_sent_to_review() {
    let mut broken = plan(PASTURE);
    broken["chapter"]["steps"][1]["goal"]["material"] = json!("ghost");
    assert!(AuthoringReviewRequest::world_model(broken).is_err());
}

#[test]
fn recheck_covers_changed_fields_and_the_whole_chapter_but_not_other_materials() {
    let base = plan(PASTURE);
    let full = AuthoringReviewRequest::world_model(base.clone()).unwrap();
    let mut revised = base.clone();
    revised["model"]["materials"][2]["content"] = json!("倒下的老松树后面的草被压出一个小窝，窝里留着几撮白色的毛。窝边没有看到小羊本身。");
    revised["answerPlan"][0]["values"][1]["quote"] = json!("倒下的老松树后面的草被压出一个小窝");
    let seeds = recheck_seeds(&full.claim_paths(), &base, &revised, &BTreeSet::new()).unwrap();
    assert_eq!(seeds, BTreeSet::from(["/plan/model/materials/2/content".to_string()]));
    let recheck = AuthoringReviewRequest::world_model_recheck(revised.clone(), 7, &seeds).unwrap();
    assert_eq!(required(&recheck), ["/plan/model/materials/2/content"]);
    // 改到第一章的一句：整章的字段都复核
    let mut opening = base.clone();
    opening["chapter"]["opening"] = json!("雷声刚过，羊圈门开着一道缝，刚满月的小羊不见了。巴叔就站在帐篷前。先问问巴叔该怎么唤它。");
    let seeds = recheck_seeds(&full.claim_paths(), &base, &opening, &BTreeSet::new()).unwrap();
    let paths = required(&AuthoringReviewRequest::world_model_recheck(opening, 7, &seeds).unwrap());
    assert!(paths.iter().all(|path| path.starts_with("/plan/chapter/")) && paths.contains(&"/plan/chapter/resolution".to_string()));
    // 改到不是核验字段的地方（人物陈述）：不缩小范围
    let mut said = base.clone();
    said["model"]["statements"][0]["text"] = json!("小羊听到铜哨会应声。");
    assert!(recheck_seeds(&full.claim_paths(), &base, &said, &BTreeSet::new()).is_none());
}

#[test]
fn receipts_bind_the_exact_draft_and_rechecks_inherit_the_full_review() {
    let db = db();
    let base = plan(PASTURE);
    let full = AuthoringReviewRequest::world_model(base.clone()).unwrap();
    // 完整核验通过：这份草案可以创建，改一个字就不行
    let approved = saved(&db, &full, json!([]));
    verify_receipt_for(&db, approved, &base).unwrap();
    let mut other = base.clone();
    other["chapter"]["resolution"] = json!("溪边的蹄印朝着东边的松林。");
    assert!(verify_receipt_for(&db, approved, &other).is_err());
    // 被拒：指出草窝材料里的身份判断；最近一次被拒的链能找回具体问题
    let mut flawed = base.clone();
    flawed["model"]["materials"][2]["content"] = json!("倒下的老松树后面的草被压出一个小窝，窝里的白毛一看就是那只小羊的。窝边没有看到小羊本身。");
    let flawed_full = AuthoringReviewRequest::world_model(flawed.clone()).unwrap();
    let rejected = saved(&db, &flawed_full, json!([{"path": "/plan/model/materials/2/content", "code": "IDENTITY_UNSUPPORTED",
        "quote": "一看就是那只小羊的", "reason": "凭毛色认定是哪只羊"}]));
    let chain = latest_rejected(&db, &flawed).unwrap();
    assert_eq!(chain.base_id, rejected);
    assert_eq!(chain.latest_findings[0]["path"], "/model/materials/2/content");
    // 修好那一句后复核通过：凭据成立
    let seeds = recheck_seeds(&flawed_full.claim_paths(), &flawed, &base, &chain.flagged).unwrap();
    let recheck = AuthoringReviewRequest::world_model_recheck(base.clone(), rejected, &seeds).unwrap();
    let rechecked = saved(&db, &recheck, json!([]));
    verify_receipt_for(&db, rechecked, &base).unwrap();
    // 复核范围之外还有改动：凭据不成立
    let mut drifted = base.clone();
    drifted["model"]["materials"][0]["content"] = json!("吹响铜哨后，溪对岸传来一声细细的羊叫。");
    assert!(verify_receipt_for(&db, rechecked, &drifted).is_err());
}

#[test]
fn rejections_tell_the_player_which_part_without_quoting_it() {
    let request = AuthoringReviewRequest::world_model(plan(PASTURE)).unwrap();
    let response = verdict(&request, json!([
        {"path": "/plan/model/materials/2/content", "code": "IDENTITY_UNSUPPORTED", "quote": "白色羊毛", "reason": "x"},
        {"path": "/plan/model/actions/0/label", "code": "ACTION_EFFECT_UNSUPPORTED", "quote": "吹响", "reason": "x"},
        {"path": "/plan/chapter/resolution", "code": "CERTAINTY_INFLATED", "quote": "蹄印", "reason": "x"}]));
    let parsed = parse_verdict(&request, &response.to_string()).unwrap();
    let outcome = AuthoringReviewOutcome { approved: false, request, error_type: Some("AUTHORING_REVIEW_REJECTED"), verdict: Some(parsed),
        response: None, input_tokens: None, output_tokens: None, latency_ms: 0, failure_detail: None };
    let messages = issue_messages(&outcome);
    assert!(messages[0].starts_with("调查材料：") && messages[1].starts_with("动作按钮：") && messages[2].starts_with("第一章收尾："), "{messages:?}");
    assert!(messages.iter().all(|message| !message.contains("白色羊毛")));
}
