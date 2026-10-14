//! Deduplication is exact earned-information identity, not new NLP or world truth.
use super::*;
use crate::services::story_progression::{
    finalize_story_progression_source, pending_npc_clue_request, prepare_story_progression,
    NpcClueDecision, StoryTurnEvidence,
};

const FIRST: &str = "登记页按编号顺序放在铁皮柜里，编号对上了就能翻到对应那页。";
const SECOND: &str = "登记页上写了寄存人姓名和日期，但不会写录音内容。";
const REPLY: &str = "按编号顺序，在铁皮柜里。编号对上就能翻到那页。登记页上写了寄存人姓名和日期——姓名能查到。录音内容不在这上面。";

fn earned_context() -> RuntimeActionResolverContext {
    let mut context = tests::context();
    context.entities[1].payload = json!({"knownFacts":[FIRST,SECOND]});
    context.relations[1].to_entity_id = 3;
    context.entities[5].status = "ACTIVE".into();
    context.entities[5].payload = json!({"progression":{"version":1,
        "objectives":[{"id":"old-ask","kind":"TALK","targetKey":"keeper",
            "description":"问看守如何查找登记页","requiredReplyText":"登记页"}],
        "completedObjectiveIds":[]}});
    let action = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|action| talk_action(action, &context.entities[1]))
        .unwrap();
    let request = pending_npc_clue_request(&context, Some(&action), REPLY).unwrap();
    assert_eq!(request.required_information.as_deref(), Some(FIRST));
    let decision = NpcClueDecision {
        request,
        probability: 0.96,
        model: "offline-semantic-receipt".into(),
    };
    let mut outcome = prepare_story_progression(
        &context,
        &StoryTurnEvidence {
            selected_action: Some(&action),
            npc_reply: Some(REPLY),
            npc_clue_decision: Some(&decision),
            narrative_prose: REPLY,
            destination_location_key: None,
        },
    )
    .unwrap();
    finalize_story_progression_source(&mut outcome, 389).unwrap();
    let patch = &outcome.state_proposal["entities"][0];
    assert_eq!(patch["status"], "COMPLETED");
    context.entities[5].payload = patch["payload"].clone();
    context.entities[5].status = "COMPLETED".into();
    context
}

fn with_talk(anchor: &str) -> Value {
    let mut response = tests::response();
    response["objectives"] = json!([
        {"id":"new-ask","kind":"TALK","targetKey":"keeper",
            "description":"询问另一条本人信息","requiredReplyText":anchor},
        response["objectives"][0]
    ]);
    response
}

#[test]
fn earned_full_information_blocks_new_anchor_for_same_fact_but_not_other_information() {
    let context = earned_context();
    for anchor in [
        "登记页",
        "按编号顺序放在铁皮柜里",
        "编号对上了就能翻到对应那页",
    ] {
        assert!(
            validate_story_continuation(&context, 400, &with_talk(anchor))
                .unwrap_err()
                .contains("完整信息已通过交谈取得")
        );
    }
    // The actual 389 shape only verified FIRST. The reply also mentions name
    // and date, but neither that short substring nor a paraphrase earns SECOND.
    let second = with_talk("登记页上写了寄存人姓名和日期");
    assert!(REPLY.contains(
        second["objectives"][0]["requiredReplyText"]
            .as_str()
            .unwrap()
    ));
    assert!(validate_story_continuation(&context, 400, &second).is_ok());

    let mut other_npc = context.clone();
    let mut actor = other_npc.entities[1].clone();
    actor.id = 20;
    actor.entity_key = "other-keeper".into();
    actor.name = "另一名看守".into();
    other_npc.entities.push(actor);
    let mut location = other_npc.relations[1].clone();
    location.id = 20;
    location.from_entity_id = 20;
    other_npc.relations.push(location);
    let mut same_words_other_person = with_talk("登记页");
    same_words_other_person["objectives"][0]["targetKey"] = json!("other-keeper");
    assert!(validate_story_continuation(&other_npc, 400, &same_words_other_person).is_ok());
}

#[test]
fn only_exact_successful_bound_semantic_receipts_count_as_earned() {
    let context = earned_context();
    assert_eq!(earned_talk_facts(&context, &context.entities[0]).len(), 1);
    let prefix = "/progression/objectiveEvidence/old-ask";
    for (suffix, value) in [
        ("/sourceNodeId", json!(0)),
        ("/objectiveId", json!("different")),
        ("/targetKey", json!("different-npc")),
        ("/evidence/claimScope", json!("WORLD_FACT")),
        ("/evidence/textCoverage/storedChars", json!(1)),
        ("/evidence/anchorMatch/mode", json!("LOCAL_LOCATION_OBJECT")),
        ("/evidence/anchorMatch/model", json!("")),
        ("/evidence/anchorMatch/probability", json!(0.89)),
        ("/evidence/anchorMatch/probability", json!(1.1)),
        ("/evidence/anchorMatch/request/taskKey", json!("other-task")),
        (
            "/evidence/anchorMatch/request/objectiveId",
            json!("other-goal"),
        ),
        (
            "/evidence/anchorMatch/request/targetKey",
            json!("other-npc"),
        ),
        (
            "/evidence/anchorMatch/request/requiredReplyText",
            json!("姓名"),
        ),
        (
            "/evidence/anchorMatch/request/requiredInformation",
            json!(SECOND),
        ),
        (
            "/evidence/anchorMatch/request/requiredInformation",
            Value::Null,
        ),
        (
            "/evidence/anchorMatch/request/npcReply",
            json!(format!("{REPLY}但我不确定。")),
        ),
    ] {
        let mut invalid = context.clone();
        *invalid.entities[5]
            .payload
            .pointer_mut(&format!("{prefix}{suffix}"))
            .unwrap() = value;
        assert!(
            earned_talk_facts(&invalid, &invalid.entities[0]).is_empty(),
            "{suffix}"
        );
    }
    let mut unfinished = context.clone();
    unfinished.entities[5].payload["progression"]["completedObjectiveIds"] = json!([]);
    assert!(earned_talk_facts(&unfinished, &unfinished.entities[0]).is_empty());

    let mut old_unverified = context;
    let evidence = &mut old_unverified.entities[5].payload["progression"]["objectiveEvidence"]
        ["old-ask"]["evidence"];
    *evidence = json!({"source":"NPC_REPLY","claimScope":"NPC_SAID","text":FIRST});
    assert!(
        earned_talk_facts(&old_unverified, &old_unverified.entities[0]).is_empty(),
        "legacy text alone is not a success receipt for a full proposition"
    );
}

#[test]
fn earned_hints_preserve_all_sources_and_restore_original_dialogue_provenance() {
    let mut context = earned_context();
    let original = context.entities[5].payload.clone();
    let mut author = prepare_story_continuation_context(&context).unwrap();
    let hints = author
        .as_object_mut()
        .unwrap()
        .remove("earnedTalkFacts")
        .unwrap();
    assert_eq!(
        author,
        prepare_task_authoring_context(&context).unwrap(),
        "review/repair sources and the complete original history remain unchanged"
    );
    assert_eq!(author["npcs"][0]["knownFacts"], json!([FIRST, SECOND]));
    assert_eq!(author["heardNpcStatements"]["records"][0]["text"], REPLY);
    assert_eq!(hints["records"][0]["knownFactIndex"], 0);
    assert_eq!(hints["records"][0]["sourceNodeId"], 389);
    assert!(
        !hints.to_string().contains(FIRST),
        "index does not duplicate knowledge text"
    );
    assert!(hints["boundary"]
        .as_str()
        .unwrap()
        .contains("未列出也不表示未听过"));
    assert_eq!(context.entities[5].payload, original);

    let recheck = json!({"version":1,"originalDialogueNodeId":389,
        "verificationNodeId":400,"reviewCallId":500});
    context.entities[5].payload["progression"]["objectiveEvidence"]["old-ask"]["recheck"] =
        recheck.clone();
    for entity in &mut context.entities {
        entity.branch_id = 4;
    }
    let restored = prepare_story_continuation_context(&context).unwrap();
    assert_eq!(
        restored["earnedTalkFacts"]["records"][0]["sourceNodeId"],
        389
    );
    assert_eq!(
        restored["earnedTalkFacts"]["records"][0]["recheck"],
        recheck
    );
    assert!(validate_story_continuation(&context, 401, &with_talk("登记页")).is_err());

    for entity_index in [1, 5] {
        let mut foreign = context.clone();
        foreign.entities[entity_index].branch_id = 99;
        assert!(earned_talk_facts(&foreign, &foreign.entities[0]).is_empty());
        for marker in ["HIDDEN", "SECRET"] {
            let mut hidden = context.clone();
            hidden.entities[entity_index].payload["visibility"] = json!(marker);
            assert!(earned_talk_facts(&hidden, &hidden.entities[0]).is_empty());
        }
    }
}

fn one_inspection() -> Value {
    let mut response = tests::response();
    response["objectives"].as_array_mut().unwrap().truncate(1);
    response["chapter"]["answer"] = json!({"version":1,"status":"ANSWERED",
        "values":[{"key":"index","label":"纸页索引","value":"北册第七行",
            "findingId":"torn-index","quote":"页上写着：北册第七行，签字处留空。"}],
        "remainingUnknowns":[]});
    response
}

#[test]
fn one_local_new_inspection_can_earn_its_material_and_complete_a_chapter() {
    let mut context = tests::context();
    let response = one_inspection();
    let plan = validate_story_continuation(&context, 400, &response).unwrap();
    let mut new_task = context.entities[5].clone();
    new_task.id = 40;
    new_task.entity_key = "chapter-node-400".into();
    new_task.name = plan.task_name.clone();
    new_task.status = "ACTIVE".into();
    new_task.payload = plan.state_proposal["entities"][0]["payload"].clone();
    assert_eq!(
        new_task.payload["progression"]["completedObjectiveIds"],
        json!([])
    );
    assert!(new_task.payload["progression"]
        .get("chapterResolution")
        .is_none());
    context.current_task = plan.task_name;
    context
        .relations
        .iter_mut()
        .find(|r| r.relation_type == "ACTOR_FOCUS_ON")
        .unwrap()
        .to_entity_id = 40;
    context.entities.push(new_task);
    let action = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|a| a.id == plan.action_steps[0].action_id)
        .unwrap();
    let mut outcome = prepare_story_progression(
        &context,
        &StoryTurnEvidence {
            selected_action: Some(&action),
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: "你检查了广场的石缝。",
            destination_location_key: None,
        },
    )
    .unwrap();
    finalize_story_progression_source(&mut outcome, 401).unwrap();
    let patch = &outcome.state_proposal["entities"][0];
    assert_eq!(patch["status"], "COMPLETED");
    let progression = &patch["payload"]["progression"];
    assert_eq!(progression["completedObjectiveIds"], json!(["look"]));
    assert_eq!(progression["confirmedFindings"][0]["sourceNodeId"], 401);
    assert_eq!(
        progression["chapterResolution"]["answer"]["values"][0]["value"],
        "北册第七行"
    );
    assert_eq!(
        progression["chapterResolution"]["answer"]["values"][0]["evidence"]["sourceNodeId"],
        401
    );
    assert!(outcome.narrative_addendum.unwrap().contains("北册第七行"));
}

#[test]
fn single_goal_does_not_waive_finding_location_budget_answer_or_legacy_repair_rules() {
    let context = tests::context();
    let one = one_inspection();
    for goals in [json!([]), json!(vec![one["objectives"][0].clone(); 5])] {
        let mut invalid = one.clone();
        invalid["objectives"] = goals;
        assert!(validate_story_continuation(&context, 400, &invalid).is_err());
    }
    for index in [1, 2] {
        let mut no_finding = tests::response();
        no_finding["objectives"] = json!([no_finding["objectives"][index]]);
        assert!(validate_story_continuation(&context, 400, &no_finding).is_err());
    }
    let mut missing_finding = one.clone();
    missing_finding["objectives"][0]
        .as_object_mut()
        .unwrap()
        .remove("authoredFinding");
    assert!(validate_story_continuation(&context, 400, &missing_finding).is_err());
    let mut remote = one.clone();
    remote["objectives"][0]["targetKey"] = json!("archive");
    assert!(validate_story_continuation(&context, 400, &remote).is_err());
    let mut bad_quote = one.clone();
    bad_quote["chapter"]["answer"]["values"][0]["quote"] = json!("北册第七行不存在于该材料的附言");
    assert!(validate_story_continuation(&context, 400, &bad_quote).is_err());
    let mut costly = context.clone();
    for template in &mut costly.transition_rules.action_templates {
        if matches!(
            template.intent.as_str(),
            "inspect" | "observe" | "investigate" | "inspect_location"
        ) {
            template.effects = vec![crate::models::ActionEffect {
                effect_type: crate::models::ActionEffectType::ConsumeResource,
                resource: Some("unavailable-resource".into()),
                amount: Some(1),
            }];
        }
    }
    assert!(validate_story_continuation(&costly, 400, &one).is_err());

    let mut repair = context;
    repair.entities[5].status = "ACTIVE".into();
    repair.entities[5].payload = json!({"description":"保留旧任务"});
    let mut too_short = one;
    too_short["title"] = json!(repair.entities[5].name);
    assert!(
        validate_task_authoring(&repair, 400, &too_short, Some("old"))
            .unwrap_err()
            .contains("2 至 4")
    );
    let mut valid_repair = tests::response();
    valid_repair["title"] = too_short["title"].clone();
    assert!(validate_task_authoring(&repair, 400, &valid_repair, Some("old")).is_ok());
}
