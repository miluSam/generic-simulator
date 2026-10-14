//! Guidance is author input, never a new factual source or executable rule.
use super::*;

fn blueprint() -> Value {
    json!({"version":1,"name":"沿岸记录","experience":"从记录中的差异形成新的问题。",
        "narrativeGuidance":["NARRATOR_ONLY"],"npcGuidance":["NPC_ONLY"],
        "progressionGuidance":["  后续关注不同记录之间仍未解的关联。  "],
        "stageDirections":["未来可以进入海岛阶段，尚未发生；没有对应动作时不能强行进入。"],
        "payloadSchema":{},"actionTemplates":[{"id":"look","name":"观察","kind":"SELF",
            "intent":"observe","labelTemplate":"观察","preconditions":[],"effects":[]}]})
}

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch(r#"INSERT INTO ModelConfig(name,apiUrl,callMethod,isDefaultChat) VALUES('author','https://example.invalid','openai-chat',1);
        INSERT INTO Worldbook(id,name,sourceType,rawDefinition,publishedVersionId) VALUES(1,'全局后续世界','TEMPLATE_JSON','{}',2),(2,'另一个世界','TEMPLATE_JSON','{}',NULL);
        INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'本分支固定版本','TEMPLATE_JSON','{}'),(2,1,2,'其它阶段','TEMPLATE_JSON','{}'),(3,2,1,'另一个世界','TEMPLATE_JSON','{}');
        INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(1,1,'PUBLISHED');
        INSERT INTO WorldSkillModule(id,packId,moduleKey) VALUES(1,1,'STORY_CONTINUATION');
        INSERT INTO WorldSkillModuleVersion(moduleId,version,userPrompt,params,isPublished) VALUES(1,1,'{{continuationContext}}','{"temperature":0.4}',1);"#).unwrap();
    db
}

#[test]
fn continuation_guidance_uses_pinned_version_without_changing_factual_revision_basis() {
    let db = database();
    let runtime = crate::services::story_continuation::tests::context();
    let sources=authoring_sources(&runtime,json!({"worldbookId":1,"worldbookVersionId":1,"branchId":3,"headNodeId":45,"purpose":"CONTINUE_STORY"}),None).unwrap();
    let original = sources.clone();
    let old = prepare_continuation_skill(&db, 1, Some(1), &sources, None).unwrap();
    assert!(!old
        .rendered_system_prompt
        .contains(CONTINUATION_AUTHOR_GUIDANCE_BOUNDARY));
    let bp = blueprint();
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=1",
        [json!({"worldSkillBlueprint":bp}).to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE Worldbook SET rawDefinition=?1 WHERE id=1",
        [json!({"worldSkillBlueprint":Value::Null}).to_string()],
    )
    .unwrap();
    let changes = db.total_changes();
    let mut prepared = prepare_continuation_skill(&db, 1, Some(1), &sources, None).unwrap();
    assert_eq!(sources, original);
    assert_eq!(db.total_changes(), changes);
    assert_eq!(prepared.params, old.params);
    let input = serde_json::Deserializer::from_str(&prepared.rendered_user_prompt)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(input.len(), 2);
    assert_eq!(input[0], input[1]["continuationContext"]);
    let guidance = &input[0]["authorGuidance"];
    assert_eq!(guidance["progressionGuidance"], bp["progressionGuidance"]);
    assert_eq!(guidance["stageDirections"], bp["stageDirections"]);
    assert_eq!(
        guidance["source"],
        json!({"kind":"WORLD_SKILL_BLUEPRINT","worldbookVersionId":1,"blueprintVersion":1})
    );
    assert_eq!(guidance["isFact"], false);
    assert_eq!(guidance["mechanicalAuthority"], false);
    assert_eq!(guidance["stageDirectionsScope"], "FUTURE_AUTHORING_ONLY");
    let mut without_guidance = input[0].clone();
    without_guidance
        .as_object_mut()
        .unwrap()
        .remove("authorGuidance");
    assert_eq!(without_guidance, sources);
    assert!(!prepared.rendered_user_prompt.contains("NARRATOR_ONLY"));
    assert!(!prepared.rendered_user_prompt.contains("NPC_ONLY"));
    super::super::continuation_revision::bind_writer_basis(&mut prepared, &sources).unwrap();
    let final_input: Value =
        serde_json::from_str(prepared.rendered_user_prompt.rsplit_once('\n').unwrap().1).unwrap();
    assert!(final_input["continuationRevisionBasis"]["sourceKeys"]
        .as_array()
        .unwrap()
        .iter()
        .all(|key| key != "authorGuidance"));
    assert_eq!(
        final_input["continuationContext"]["authorGuidance"],
        *guidance
    );
    assert_eq!(
        authoring_sources(&runtime, sources["origin"].clone(), None).unwrap(),
        sources
    );
}

#[test]
fn continuation_guidance_rejects_bad_or_cross_world_blueprint_and_preserves_legacy_input() {
    let db = database();
    let context = json!({"currentScene":{"name":"码头"}});
    assert!(prepare_continuation_skill(&db, 1, Some(3), &context, None).is_err());
    assert!(prepare_continuation_skill(&db, 1, Some(999), &context, None).is_err());
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=1",
        [json!({"worldSkillBlueprint":Value::Null}).to_string()],
    )
    .unwrap();
    assert!(prepare_continuation_skill(&db, 1, Some(1), &context, None).is_err());
    let legacy = prepare_continuation_skill(&db, 1, None, &context, None).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(legacy.rendered_user_prompt.trim()).unwrap(),
        json!({"continuationContext":context,"direction":null})
    );
    assert!(!legacy
        .rendered_system_prompt
        .contains(CONTINUATION_AUTHOR_GUIDANCE_BOUNDARY));
    let mut forged = context.clone();
    forged["authorGuidance"] = json!({"source":{"worldbookVersionId":1},"isFact":true});
    assert!(prepare_continuation_skill(&db, 1, None, &forged, None).is_err());
}
