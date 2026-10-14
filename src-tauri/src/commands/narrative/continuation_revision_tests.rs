use super::*;
use crate::services::authoring_review::AuthoringReviewRequest;

fn sources() -> Value {
    super::super::story_continuation::authoring_sources(
        &crate::services::story_continuation::tests::context(),
        origin(1, Some(2), 3, Some(45), None),
        None,
    )
    .unwrap()
}

#[test]
fn revision_cannot_silently_add_remove_or_change_private_answer_sources() {
    let old = sources();
    let mut now = old.clone();
    now["authorPrivateAnswerPlan"] = json!({"version":1,"questions":[{"id":"fixed"}]});
    assert!(!same_sources(&old, &now));
    assert!(!same_sources(&now, &old));
    assert!(same_sources(&now, &now));
    let mut altered = now.clone();
    altered["authorPrivateAnswerPlan"]["questions"][0]["id"] = json!("other");
    assert!(!same_sources(&now, &altered));
    let mut legacy = old;
    legacy["origin"].as_object_mut().unwrap().remove("purpose");
    legacy
        .as_object_mut()
        .unwrap()
        .remove("locationVisitContext");
    assert!(
        !same_sources(&legacy, &now),
        "legacy visit compatibility cannot grant new private facts"
    );
}

fn rejected(sources: Value) -> (String, String) {
    let plan = crate::services::story_continuation::tests::response();
    let request = AuthoringReviewRequest::new(plan.clone(), sources).unwrap();
    let messages: Value = serde_json::from_str(request.saved_prompt()).unwrap();
    let input: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    (
        request.saved_prompt().into(),
        json!({"approved":false,"reviewedPaths":input["requiredPaths"],
        "issues":[{"path":"/plan/chapter/resolution","code":"OTHER_UNSUPPORTED",
            "quote":plan["chapter"]["resolution"],"reason":"fixture rejection"}]})
        .to_string(),
    )
}

fn database(sources: Value) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE LlmCallLog(id INTEGER PRIMARY KEY,worldbookId INTEGER,worldbookVersionId INTEGER,branchId INTEGER,
        worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,errorType TEXT,skill TEXT,response TEXT,createdAt TEXT);").unwrap();
    let (prompt, response) = rejected(sources);
    db.execute("INSERT INTO LlmCallLog VALUES(10,1,2,3,'AUTHORING_REVIEW','story.authoring_evidence_review',1,'AUTHORING_REVIEW_REJECTED',?1,?2,'2026-10-14')",
        params![prompt,response]).unwrap();
    db
}

#[test]
fn revision_reuses_the_exact_unpublished_plan_and_feedback_without_writes() {
    let sources = sources();
    let db = database(sources.clone());
    let before: String = db
        .query_row(
            "SELECT skill||response FROM LlmCallLog WHERE id=10",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let revision = prepare_revision(&db, 10, 1, 3, Some(2), &sources, true).unwrap();
    assert_eq!(revision["reviewCallId"], 10);
    assert_eq!(
        revision["originalPlan"],
        crate::services::story_continuation::tests::response()
    );
    assert_eq!(revision["issues"][0]["code"], "OTHER_UNSUPPORTED");
    assert_eq!(db.total_changes(), 1);
    assert_eq!(
        before,
        db.query_row::<String, _, _>(
            "SELECT skill||response FROM LlmCallLog WHERE id=10",
            [],
            |row| row.get(0)
        )
        .unwrap()
    );
    for (id, world, branch, version, active) in [
        (11, 1, 3, Some(2), true),
        (10, 2, 3, Some(2), true),
        (10, 1, 4, Some(2), true),
        (10, 1, 3, Some(9), true),
        (10, 1, 3, Some(2), false),
    ] {
        assert!(prepare_revision(&db, id, world, branch, version, &sources, active).is_err());
    }
}

#[test]
fn only_missing_legacy_visit_projection_is_compatible_and_lineage_is_not_authority() {
    let current = sources();
    let mut old = current.clone();
    old["origin"].as_object_mut().unwrap().remove("purpose");
    old.as_object_mut().unwrap().remove("locationVisitContext");
    assert!(same_sources(&old, &current));
    let db = database(old.clone());
    assert!(prepare_revision(&db, 10, 1, 3, Some(2), &current, true).is_ok());
    for (pointer, value) in [
        ("/locationVisitContext", Value::Null),
        ("/legacyTask", json!({})),
        ("/origin/other", json!(true)),
        ("/origin/purpose", json!("REPAIR_TASK")),
        ("/origin/headNodeId", json!(46)),
        ("/origin/branchId", json!(4)),
    ] {
        let mut invalid = old.clone();
        let (prefix, key) = pointer.rsplit_once('/').unwrap();
        invalid
            .pointer_mut(prefix)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(key.into(), value);
        assert!(!same_sources(&invalid, &current), "{pointer}");
    }
    let mut with_lineage = current.clone();
    with_lineage["origin"]["revisionOfReviewCallId"] = json!(10);
    assert!(same_sources(&with_lineage, &current));
    with_lineage["origin"]["revisionOfReviewCallId"] = json!(0);
    assert!(!same_sources(&with_lineage, &current));
    let mut new_without_visits = current.clone();
    new_without_visits
        .as_object_mut()
        .unwrap()
        .remove("locationVisitContext");
    assert!(!same_sources(&new_without_visits, &current));
}

#[test]
fn same_head_but_changed_public_source_cannot_reuse_an_old_plan() {
    let saved = sources();
    let db = database(saved.clone());
    let mut current = saved;
    current["npcs"][0]["knownFacts"] = json!(["new authored fact"]);
    assert!(prepare_revision(&db, 10, 1, 3, Some(2), &current, true).is_err());
    current = sources();
    current
        .as_object_mut()
        .unwrap()
        .remove("heardNpcStatements");
    assert!(prepare_revision(&db, 10, 1, 3, Some(2), &current, true).is_err());
}

#[test]
fn legacy_excerpt_warning_is_compatible_only_when_all_text_source_and_budget_fields_match() {
    let mut saved = sources();
    let record = json!({"worldbookId":1,"branchId":3,"taskKey":"old","objectiveId":"talk",
        "targetKey":"keeper","sourceNodeId":40,"claimScope":"NPC_SAID","text":"我只看过这一页。"});
    saved["heardNpcStatements"]["records"] = json!([record]);
    saved["heardNpcStatements"]["retrieval"]["selectedChars"] =
        json!(record.to_string().chars().count());
    let mut current = saved.clone();
    current["heardNpcStatements"]["records"][0]["textCoverage"] =
        crate::services::story_progression::public_npc_reply_coverage(
            &json!({"text":record["text"]}),
        );
    let selected_chars = current["heardNpcStatements"]["records"][0]
        .to_string()
        .chars()
        .count();
    current["heardNpcStatements"]["retrieval"]["selectedChars"] = json!(selected_chars);
    assert!(same_sources(&saved, &current));
    let db = database(saved.clone());
    assert!(prepare_revision(&db, 10, 1, 3, Some(2), &current, true).is_ok());
    for (path, value) in [
        ("/records/0/textCoverage", Value::Null),
        ("/records/0/textCoverage/completeness", json!("COMPLETE")),
        ("/records/0/textCoverage/storedChars", json!(1)),
        ("/records/0/textCoverage/boundary", json!("full")),
        ("/records/0/text", json!("我只看过这一页，但不是原记录。")),
        ("/records/0/sourceNodeId", json!(41)),
        ("/records/0/branchId", json!(4)),
        ("/retrieval/selectedChars", json!(1)),
        ("/retrieval/omittedRecords", json!(1)),
    ] {
        let mut invalid = current.clone();
        *invalid["heardNpcStatements"].pointer_mut(path).unwrap() = value;
        assert!(!same_sources(&saved, &invalid), "{path}");
    }
    let mut bad_saved = saved.clone();
    bad_saved["heardNpcStatements"]["retrieval"]["selectedChars"] = json!(0);
    assert!(!same_sources(&bad_saved, &current));
    assert!(same_sources(&current, &current));
}

#[test]
fn same_review_module_never_makes_legacy_task_or_unavailable_a_continuation() {
    let mut legacy = sources();
    legacy["legacyTask"] = json!({"key":"old"});
    assert!(candidate(&database(legacy), 10, 1, 3).is_err());
    for (field, value) in [
        ("worldSkillModuleKey", "OTHER"),
        ("skillKey", "other"),
        ("errorType", "AUTHORING_REVIEW_UNAVAILABLE"),
        ("response", "{}"),
    ] {
        let db = database(sources());
        db.execute(&format!("UPDATE LlmCallLog SET {field}=?1"), [value])
            .unwrap();
        assert!(candidate(&db, 10, 1, 3).is_err(), "{field}");
    }
}

#[test]
fn revision_id_is_optional_for_old_clients_and_invalid_outside_continuation() {
    let mut input: GenerateNarrativeTurnInput =
        serde_json::from_value(json!({"worldbookId":1,"mode":"CHOICE"})).unwrap();
    validate_input(&input).unwrap();
    input.continuation_revision_call_id = Some(10);
    assert!(validate_input(&input).is_err());
    input.mode = "CONTINUE_STORY".into();
    validate_input(&input).unwrap();
    for id in [0, -1] {
        input.continuation_revision_call_id = Some(id);
        assert!(validate_input(&input).is_err());
    }
}

#[test]
fn revision_injection_uses_the_shared_skill_context_without_exposing_private_sources() {
    let sources = sources();
    for secret in [
        "NPC_SECRET",
        "PLAYER_SECRET",
        "WORLD_SECRET",
        "PRIVATE_MEMORY",
        "OLD_NPC_REPLY",
    ] {
        assert!(!sources.to_string().contains(secret));
    }
    let original = sources.clone();
    let revision = prepare_revision(
        &database(sources.clone()),
        10,
        1,
        3,
        Some(2),
        &sources,
        true,
    )
    .unwrap();
    assert_eq!(sources, original);
    assert!(revision.get("sources").is_none());
    let dto = StoryContinuationRevisionDto {
        review_call_id: 10,
        worldbook_id: 1,
        branch_id: 3,
        worldbook_version_id: Some(2),
        source_node_id: 45,
        can_revise: true,
        issue_codes: vec!["OTHER_UNSUPPORTED".into()],
        created_at: "now".into(),
    };
    let public = serde_json::to_value(dto).unwrap();
    assert!(public.get("originalPlan").is_none() && public.get("issues").is_none());
    assert!(!public.to_string().contains("残缺索引页"));
}
