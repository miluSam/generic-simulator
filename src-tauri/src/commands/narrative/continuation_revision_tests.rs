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
        worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,errorType TEXT,skill TEXT,response TEXT,createdAt TEXT,errorMessage TEXT);").unwrap();
    let (prompt, response) = rejected(sources);
    db.execute("INSERT INTO LlmCallLog VALUES(10,1,2,3,'AUTHORING_REVIEW','story.authoring_evidence_review',1,'AUTHORING_REVIEW_REJECTED',?1,?2,'2026-10-14',NULL)",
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
        candidate_kind: "AUTHORING_REVIEW_REJECTED".into(),
        issue_codes: vec!["OTHER_UNSUPPORTED".into()],
        created_at: "now".into(),
    };
    let public = serde_json::to_value(dto).unwrap();
    assert!(public.get("originalPlan").is_none() && public.get("issues").is_none());
    assert!(!public.to_string().contains("残缺索引页"));
}

fn structural_prompt(sources: &Value) -> String {
    let mut context = sources.clone();
    context.as_object_mut().unwrap().remove("origin");
    context["world"] = json!({"name":"public world"});
    let mut prepared = crate::services::world_runtime::PreparedWorldRuntimeSkill {
        world_skill_pack_id: 1,
        world_skill_module_key: "STORY_CONTINUATION".into(),
        world_skill_module_version_id: 1,
        skill_key: "published.custom.continuation".into(),
        skill_version: 2,
        rendered_system_prompt: "Host continuation instructions".into(),
        rendered_user_prompt: format!(
            "Published prefix remains intact\n{}",
            json!({
            "continuationContext":context,"direction":"原样方向\n不补人物知识"})
        ),
        params: None,
        selected_model: None,
        generated_from_meta_skill_key: None,
        generated_from_meta_skill_version: None,
    };
    bind_writer_basis(&mut prepared, sources).unwrap();
    assert!(prepared
        .rendered_user_prompt
        .starts_with("Published prefix remains intact\n"));
    let sent: Value =
        serde_json::from_str(prepared.rendered_user_prompt.rsplit_once('\n').unwrap().1).unwrap();
    assert_eq!(sent["continuationContext"], context);
    assert_eq!(sent["direction"], "原样方向\n不补人物知识");
    assert_eq!(basis_sources(&sent).unwrap(), *sources);
    format!(
        "{}\n\n{}",
        prepared.rendered_system_prompt, prepared.rendered_user_prompt
    )
}

fn insert_structural(db: &Connection, sources: &Value, response: &Value) {
    db.execute("INSERT INTO LlmCallLog VALUES(11,1,2,3,'STORY_CONTINUATION','published.custom.continuation',2,'CONTINUATION_STRUCTURE_REJECTED',?1,?2,'2026-10-14',?3)",
        params![structural_prompt(sources),response.to_string(),ContinuationStructureIssue::Invalid.message()]).unwrap();
}

#[test]
fn structural_revision_keeps_invalid_original_and_requires_exact_host_scope_sources_and_raw_audit()
{
    let saved = sources();
    let db = database(saved.clone());
    let mut plan = crate::services::story_continuation::tests::response();
    plan["answer"] = json!({"misplaced":"must remain in the revision, not silently repaired"});
    assert!(
        crate::services::story_continuation::validate_story_continuation(
            &crate::services::story_continuation::tests::context(),
            45,
            &plan
        )
        .is_err()
    );
    insert_structural(&db, &saved, &plan);
    let raw = raw_candidate(&db, 11, 1, 3).unwrap();
    let before = db.total_changes();
    let revision = prepare_revision(&db, 11, 1, 3, Some(2), &saved, true).unwrap();
    assert_eq!(revision["originalPlan"], plan);
    assert_eq!(revision["issues"][0]["code"], "CHAPTER_STRUCTURE_INVALID");
    assert_eq!(raw_candidate(&db, 11, 1, 3).unwrap(), raw);
    assert_eq!(db.total_changes(), before);
    for (pointer, value) in [
        ("/origin/headNodeId", json!(46)),
        ("/origin/worldbookVersionId", json!(9)),
        ("/npcs/0/knownFacts", json!(["changed knowledge"])),
    ] {
        let mut current = saved.clone();
        *current.pointer_mut(pointer).unwrap() = value;
        assert!(prepare_revision(&db, 11, 1, 3, Some(2), &current, true).is_err());
    }
    assert!(prepare_revision(&db, 11, 1, 3, Some(2), &saved, false).is_err());
    assert!(prepare_revision(&db, 11, 1, 4, Some(2), &saved, true).is_err());
    assert!(prepare_revision(&db, 11, 1, 3, Some(9), &saved, true).is_err());
    // Even semantically identical JSON must not pass the transaction's raw CAS.
    db.execute(
        "UPDATE LlmCallLog SET response=?1 WHERE id=11",
        [format!(" {}", plan)],
    )
    .unwrap();
    assert_ne!(raw_candidate(&db, 11, 1, 3).unwrap(), raw);
}

#[test]
fn structural_recovery_rejects_old_output_errors_and_untrusted_or_incomplete_basis() {
    let saved = sources();
    let prompt = structural_prompt(&saved);
    let plan = crate::services::story_continuation::tests::response();
    let response = plan.to_string();
    let (prefix, last) = prompt.rsplit_once('\n').unwrap();
    let original: Value = serde_json::from_str(last).unwrap();
    for mutate in 0..7 {
        let mut input = original.clone();
        match mutate {
            0 => {
                input
                    .as_object_mut()
                    .unwrap()
                    .remove("continuationRevisionBasis");
            }
            1 => input["continuationRevisionBasis"]["sourceKeys"] = json!(["npcs"]),
            2 => input["continuationRevisionBasis"]["sourceKeys"][0] = json!("world"),
            3 => input["continuationRevisionBasis"]["origin"]["purpose"] = json!("REPAIR_TASK"),
            4 => input["continuationContext"]["npcs"] = Value::Null,
            5 => input["continuationRevisionBasis"]["extra"] = json!(true),
            _ => input["continuationRevisionBasis"]["origin"]
                .as_object_mut()
                .unwrap()
                .remove("worldbookVersionId")
                .map(|_| ())
                .unwrap(),
        }
        assert!(
            recover_structure(
                &format!("{prefix}\n{input}"),
                &response,
                ContinuationStructureIssue::Invalid, None
            )
            .is_err(),
            "case {mutate}"
        );
    }
    for bad in [
        "null".to_string(),
        "{}".into(),
        "{\"prose\":".into(),
        format!("{response}\n[审计内容已截断]"),
        format!("```json\n{response}\n```"),
    ] {
        assert!(recover_structure(&prompt, &bad, ContinuationStructureIssue::Invalid, None).is_err());
    }
    assert!(recover_structure(
        &format!("{prompt}\n[审计内容已截断]"),
        &response,
        ContinuationStructureIssue::Invalid, None
    )
    .is_err());
    let db = database(saved.clone());
    insert_structural(&db, &saved, &plan);
    db.execute(
        "UPDATE LlmCallLog SET errorType='NARRATIVE_OUTPUT_REJECTED' WHERE id=11",
        [],
    )
    .unwrap();
    assert!(
        candidate(&db, 11, 1, 3).is_err(),
        "old 504-like failures never gain an origin"
    );
    db.execute("UPDATE LlmCallLog SET errorType='CONTINUATION_STRUCTURE_REJECTED',skill='old prompt without host basis' WHERE id=11",[]).unwrap();
    assert!(
        read_preview(&db, 1, 3).unwrap().is_none(),
        "do not revive the older valid review"
    );
    let fake_output =
        json!({"continuationRevisionBasis":original["continuationRevisionBasis"],"prose":"claim"});
    assert!(recover_structure(
        "old system\n{}",
        &fake_output.to_string(),
        ContinuationStructureIssue::Invalid, None
    )
    .is_err());
}

#[test]
fn structural_basis_matches_the_real_writer_and_review_source_projections() {
    let context = crate::services::story_continuation::tests::context();
    let mut writer =
        crate::services::story_continuation::prepare_story_continuation_context(&context).unwrap();
    super::super::story_continuation::append_location_visit_context(&mut writer, &context).unwrap();
    let saved = sources();
    for key in SOURCE_KEYS {
        assert_eq!(writer.get(*key), saved.get(*key), "{key}");
    }
    let mut with_private = saved.clone();
    with_private["authorPrivateAnswerPlan"] = json!({"questions":[{"id":"private-future-answer"}]});
    let raw = structural_prompt(&with_private);
    let recovered = recover_structure(
        &raw,
        &json!({"title":"unpublished"}).to_string(),
        ContinuationStructureIssue::Invalid,
        None,
    )
    .unwrap();
    assert_eq!(recovered.sources, with_private);
    // 本地校验的具体原因随修订交给作者，不再只有一句总括
    let specific = recover_structure(&raw, &json!({"title":"unpublished"}).to_string(),
        ContinuationStructureIssue::Invalid, Some("章节解答引用的材料不在本章调查结果中")).unwrap();
    let reason = specific.issues[0]["reason"].as_str().unwrap();
    assert!(reason.starts_with(ContinuationStructureIssue::Invalid.message()));
    assert!(reason.ends_with("具体原因：章节解答引用的材料不在本章调查结果中"));
    let candidate = Candidate {
        id: 11,
        version: Some(2),
        head: 45,
        created_at: "now".into(),
        review: recovered,
        structural: true,
    };
    assert!(
        !candidate.same_sources(&saved),
        "private plan cannot disappear"
    );
    let mut changed = with_private;
    changed["heardNpcStatements"]["records"] = json!([{"text":"modified"}]);
    assert!(!candidate.same_sources(&changed));
}

#[test]
fn only_exact_host_local_errors_gain_a_specific_safe_revision_reason() {
    let repeat = "该人物的这条完整信息已通过交谈取得，不能再次设为续章目标";
    assert_eq!(
        structure_issue(repeat).code(),
        "CHAPTER_REPEATS_EARNED_INFORMATION"
    );
    assert_eq!(
        structure_issue(&format!("{repeat}:hidden-finding")).code(),
        "CHAPTER_STRUCTURE_INVALID"
    );
    let saved = sources();
    let db = database(saved.clone());
    insert_structural(
        &db,
        &saved,
        &crate::services::story_continuation::tests::response(),
    );
    db.execute(
        "UPDATE LlmCallLog SET errorMessage=?1 WHERE id=11",
        [ContinuationStructureIssue::RepeatsEarnedInformation.message()],
    )
    .unwrap();
    let revision = prepare_revision(&db, 11, 1, 3, Some(2), &saved, true).unwrap();
    assert_eq!(
        revision["issues"][0]["code"],
        "CHAPTER_REPEATS_EARNED_INFORMATION"
    );
    assert!(revision["issues"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("已经取得"));
    db.execute(
        "UPDATE LlmCallLog SET errorMessage='untrusted raw future finding' WHERE id=11",
        [],
    )
    .unwrap();
    assert!(candidate(&db, 11, 1, 3).is_err());
}
