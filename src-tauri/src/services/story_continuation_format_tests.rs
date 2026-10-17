//! Layout compatibility does not repair prose or waive evidence validation.
use super::*;

fn answered_response() -> Value {
    let mut response = tests::response();
    response["chapter"]["answer"] = json!({
        "version":1,"status":"ANSWERED","remainingUnknowns":[],
        "values":[{"key":"index","label":"纸页上的索引","value":"北册第七行",
            "findingId":"torn-index","quote":"页上写着：北册第七行，签字处留空。"}]
    });
    response
}

fn misplaced(mut response: Value) -> Value {
    response["answer"] = response["chapter"]
        .as_object_mut()
        .unwrap()
        .remove("answer")
        .unwrap();
    response
}

fn assert_same_plan(left: &StoryContinuationPlan, right: &StoryContinuationPlan) {
    assert_eq!(left.task_name, right.task_name);
    assert_eq!(left.prose, right.prose);
    assert_eq!(left.summary, right.summary);
    assert_eq!(left.current_objective, right.current_objective);
    assert_eq!(left.state_proposal, right.state_proposal);
    assert_eq!(
        serde_json::to_value(&left.action_steps).unwrap(),
        serde_json::to_value(&right.action_steps).unwrap()
    );
}

#[test]
fn misplaced_answer_matches_nested_plan_without_rewriting_raw_or_earning_evidence() {
    let context = tests::context();
    let nested = answered_response();
    let raw = misplaced(nested.clone());
    let original = raw.clone();
    assert_eq!(
        canonicalize_continuation_answer(&raw).unwrap().unwrap(),
        nested
    );
    for source_node_id in [45, 46] {
        // Pre-review and final commit use the same public validator.
        let normal = validate_story_continuation(&context, source_node_id, &nested).unwrap();
        let relocated = validate_story_continuation(&context, source_node_id, &raw).unwrap();
        assert_same_plan(&normal, &relocated);
        let progression = &relocated.state_proposal["entities"][0]["payload"]["progression"];
        assert_eq!(progression["chapter"]["answer"], raw["answer"]);
        assert!(progression.get("answer").is_none());
        assert_eq!(progression["completedObjectiveIds"], json!([]));
        assert_eq!(progression["objectiveEvidence"], json!({}));
        assert_eq!(progression["confirmedFindings"], json!([]));
        assert!(progression.get("chapterResolution").is_none());
        assert_eq!(
            raw, original,
            "raw call audit must retain the actual layout"
        );
    }

    let legacy = tests::response();
    assert!(canonicalize_continuation_answer(&legacy).unwrap().is_none());
    assert!(canonicalize_continuation_answer(&nested).unwrap().is_none());
    assert_same_plan(
        &validate_story_continuation(&context, 45, &legacy).unwrap(),
        &validate_task_authoring(&context, 45, &legacy, None).unwrap(),
    );
}

#[test]
fn malformed_or_ambiguous_answer_locations_are_never_merged_or_defaulted() {
    let context = tests::context();
    let raw = misplaced(answered_response());
    let mut invalid = Vec::new();
    for value in [raw["answer"].clone(), Value::Null, json!({})] {
        let mut duplicate = raw.clone();
        duplicate["chapter"]["answer"] = value;
        invalid.push(duplicate);
    }
    for value in [Value::Null, json!([]), json!("answer"), json!(false)] {
        let mut wrong_answer = raw.clone();
        wrong_answer["answer"] = value.clone();
        invalid.push(wrong_answer);
        let mut wrong_chapter = raw.clone();
        wrong_chapter["chapter"] = value;
        invalid.push(wrong_chapter);
    }
    let mut no_chapter = raw.clone();
    no_chapter.as_object_mut().unwrap().remove("chapter");
    invalid.push(no_chapter);
    for response in invalid {
        let original = response.clone();
        assert!(canonicalize_continuation_answer(&response).is_err());
        assert!(validate_story_continuation(&context, 45, &response).is_err());
        assert_eq!(response, original);
    }
}

#[test]
fn misplaced_answer_keeps_exact_fields_and_material_quote_checks() {
    let context = tests::context();
    let raw = misplaced(answered_response());
    for path in ["", "/chapter", "/answer"] {
        let mut unknown = raw.clone();
        unknown.pointer_mut(path).unwrap()["hostProof"] = json!({"sourceNodeId":123});
        assert!(validate_story_continuation(&context, 45, &unknown).is_err());
    }
    let mut invented_quote = raw.clone();
    invented_quote["answer"]["values"][0]["quote"] =
        json!("页上写着：北册第七行，且已证实作者身份。");
    assert!(validate_story_continuation(&context, 45, &invented_quote)
        .unwrap_err()
        .contains("逐字来自指定调查材料"));
    let mut unknown_finding = raw.clone();
    unknown_finding["answer"]["values"][0]["findingId"] = json!("future-or-npc-claim");
    assert!(validate_story_continuation(&context, 45, &unknown_finding).is_err());
    let mut invalid_answer = raw;
    invalid_answer["answer"]["version"] = json!(2);
    assert!(validate_story_continuation(&context, 45, &invalid_answer).is_err());
}

#[test]
fn legacy_task_repair_does_not_accept_the_continuation_only_layout_alias() {
    let mut context = tests::context();
    let task = context
        .entities
        .iter_mut()
        .find(|e| e.entity_key == "old")
        .unwrap();
    task.status = "ACTIVE".into();
    task.payload = json!({"description":"原任务说明保留"});
    let mut nested = answered_response();
    nested["title"] = json!(task.name);
    let raw = misplaced(nested.clone());
    assert!(validate_task_authoring(&context, 45, &nested, Some("old")).is_ok());
    assert!(validate_task_authoring(&context, 45, &raw, Some("old"))
        .unwrap_err()
        .contains("未许可字段"));
}

#[test]
fn an_answered_chapter_that_lists_unknowns_is_treated_as_partial() {
    // 真实茶馆世界 771、776：标成完整解答又列出「谁留下的看不出」，连续两次被本地检查拒掉
    let context = tests::context();
    let mut overclaimed = answered_response();
    overclaimed["chapter"]["answer"]["remainingUnknowns"] = json!(["签字的人是谁，纸上看不出"]);
    let original = overclaimed.clone();
    let canonical = canonicalize_continuation_answer(&overclaimed).unwrap().unwrap();
    assert_eq!(canonical["chapter"]["answer"]["status"], "PARTIAL");
    assert_eq!(canonical["chapter"]["answer"]["remainingUnknowns"], original["chapter"]["answer"]["remainingUnknowns"]);
    let plan = validate_story_continuation(&context, 45, &overclaimed).unwrap();
    let progression = &plan.state_proposal["entities"][0]["payload"]["progression"];
    assert_eq!(progression["chapter"]["answer"]["status"], "PARTIAL");
    assert_eq!(overclaimed, original, "raw call audit must retain the actual response");
    // 同时放错位置也一样处理
    let misplaced_overclaim = misplaced(original.clone());
    assert_eq!(canonicalize_continuation_answer(&misplaced_overclaim).unwrap().unwrap()["chapter"]["answer"]["status"], "PARTIAL");
    // 列出的未知是空文字时不猜，照旧拒绝
    let mut blank = answered_response();
    blank["chapter"]["answer"]["remainingUnknowns"] = json!(["  "]);
    assert!(validate_story_continuation(&context, 45, &blank).is_err());
}
