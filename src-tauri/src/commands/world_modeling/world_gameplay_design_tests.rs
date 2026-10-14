//! Loopback tests of the production blueprint -> author -> review path.
use super::worldbuilding_authoring_tests::{blueprint_author_review_server, ReviewReply};
use super::*;

pub(super) fn blueprint_world() -> (Value, Value) {
    let mut draft = worldbuilding_dialogue_tests::authored_world();
    // The legacy fixture relies on host defaults. Make the same three relevant
    // action templates explicit here without changing the shared old fixture.
    let actions = crate::commands::state_machine::schema::default_transition_rules()
        .action_templates
        .into_iter()
        .filter(|a| matches!(a.intent.as_str(), "talk" | "inspect_location" | "travel"))
        .collect::<Vec<_>>();
    draft["actionTemplates"] = json!(actions);
    let blueprint = json!({"version":1,"name":"桂雨镇访谈与纸签追查",
        "experience":"从人物有限的说法和亲自查看的材料逐步追查故友。",
        "narrativeGuidance":["雨声作为氛围，不由雨声推断发生过的事件。"],
        "npcGuidance":["街坊说清自己知道的事，保留各自的措辞与犹豫。"],
        "progressionGuidance":["交谈提供可走的方向，调查取得纸面材料。"],
        "stageDirections":["以后可探索纸签收件地点，当前尚未到达。"],
        "actionTemplates":draft["actionTemplates"],"payloadSchema":draft["payloadSchema"]});
    world_blueprint::validate(&blueprint).unwrap();
    assert!(collect_missing_world_fields(&draft).is_empty());
    (blueprint, draft)
}

fn model(url: String) -> ResolvedModelConfig {
    ResolvedModelConfig {
        network_mode: Some("DIRECT".into()),
        name: "design-loopback".into(),
        provider: Some("local-test".into()),
        api_url: url,
        api_key: None,
        protocol: Some("openai-chat".into()),
    }
}

fn audit(db: &Connection) -> Vec<(String, Option<String>, Option<String>)> {
    let mut s = db
        .prepare("SELECT skillKey,errorType,response FROM LlmCallLog ORDER BY id")
        .unwrap();
    let rows = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

fn no_creation(db: &Connection) {
    for table in [
        "Worldbook",
        "WorldbookVersion",
        "SimulationState",
        "NarrativeNode",
        "SimulationEntity",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn invalid_blueprint_stops_before_author_with_one_preserved_audit() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (mut blueprint, _) = blueprint_world();
    blueprint["actionTemplates"][0]["effects"] = json!([{"type":"MAKE_ANYTHING_TRUE"}]);
    let raw = blueprint.to_string();
    let (url, server) = blueprint_author_review_server(raw.clone(), None, false, None);
    let mut phases = Vec::new();
    let mut phase = |name: &str, data: Option<Value>| phases.push((name.to_string(), data));
    let result = runtime().block_on(execute_world_design_audited(
        &mut db,
        model(url),
        vec![json!({"role":"user","content":"创建桂雨镇"})],
        None,
        Path::new("unused"),
        json!({}),
        None,
        None::<fn(String)>,
        Some(&mut phase),
    ));
    assert!(result.unwrap_err().contains("玩法蓝图未通过结构检查"));
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(phases, vec![("blueprint_started".into(), None)]);
    assert_eq!(
        audit(&db),
        vec![(
            "meta.world_skill_blueprint".into(),
            Some("MODEL_OUTPUT_INVALID".into()),
            Some(raw)
        )]
    );
    no_creation(&db);
}

#[test]
fn author_provider_failure_keeps_valid_blueprint_checkpoint_without_review_or_retry() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (blueprint, draft) = blueprint_world();
    let (url, server) =
        blueprint_author_review_server(blueprint.to_string(), Some(Err(())), false, None);
    let mut phases = Vec::new();
    let mut phase = |name: &str, data: Option<Value>| phases.push((name.to_string(), data));
    let result = runtime().block_on(execute_world_design_audited(
        &mut db,
        model(url),
        vec![json!({"role":"user","content":"保留原稿修订玩法"})],
        None,
        Path::new("unused"),
        json!({}),
        Some(draft.clone()),
        None::<fn(String)>,
        Some(&mut phase),
    ));
    let error = result.unwrap_err();
    assert!(error.contains("HTTP 503"));
    assert!(!error.contains("PRIVATE_PROVIDER_ERROR"));
    assert_eq!(server.join().unwrap().len(), 2);
    assert_eq!(
        phases,
        vec![
            ("blueprint_started".into(), None),
            ("blueprint_ready".into(), Some(blueprint.clone())),
            ("world_authoring".into(), None)
        ]
    );
    let calls = audit(&db);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0],
        (
            "meta.world_skill_blueprint".into(),
            None,
            Some(blueprint.to_string())
        )
    );
    assert_eq!(calls[1].0, "world_generation_dialogue");
    assert_eq!(calls[1].1.as_deref(), Some("PROVIDER_CALL_FAILED"));
    assert!(calls[1].2.is_none());
    no_creation(&db);
}

#[test]
fn author_cannot_replace_blueprint_or_its_mechanics_and_never_reaches_review() {
    for change in ["blueprint", "mechanics"] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (blueprint, mut draft) = blueprint_world();
        if change == "blueprint" {
            let mut replacement = blueprint.clone();
            replacement["narrativeGuidance"] = json!(["擅自更换本轮风格"]);
            draft["worldSkillBlueprint"] = replacement;
        } else {
            draft["actionTemplates"][0]["effects"] =
                json!([{"type":"CONSUME_RESOURCE","resource":"stamina","amount":1}]);
        }
        let raw = json!({"assistantReply":"可以创建了。","readyToCreate":true,
            "missingFields":[],"worldDraft":draft})
        .to_string();
        let (url, server) = blueprint_author_review_server(
            blueprint.to_string(),
            Some(Ok(raw.clone())),
            false,
            None,
        );
        let mut phases = Vec::new();
        let mut phase = |name: &str, data: Option<Value>| phases.push((name.to_string(), data));
        let (turn, _) = runtime()
            .block_on(execute_world_design_audited(
                &mut db,
                model(url),
                vec![json!({"role":"user","content":"创建桂雨镇"})],
                None,
                Path::new("unused"),
                json!({}),
                None,
                None::<fn(String)>,
                Some(&mut phase),
            ))
            .unwrap();
        assert_eq!(server.join().unwrap().len(), 2, "{change}");
        assert!(!turn.ready_to_create, "{change}");
        assert!(turn.authoring_review_id.is_none());
        assert!(turn.missing_fields.iter().any(|m| m.contains("玩法蓝图")));
        assert_eq!(turn.world_draft["worldSkillBlueprint"], blueprint);
        assert!(!phases.iter().any(|(name, _)| name == "world_review"));
        let calls = audit(&db);
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1],
            (
                "world_generation_dialogue".into(),
                Some("MODEL_OUTPUT_INVALID".into()),
                Some(raw)
            )
        );
        no_creation(&db);
    }
}

#[test]
fn streaming_design_keeps_stage_order_and_reviews_the_combined_exact_draft() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (blueprint, mut draft) = blueprint_world();
    let raw=json!({"assistantReply":"草案准备好了。","readyToCreate":true,"missingFields":[],"worldDraft":draft}).to_string();
    let (url, server) = blueprint_author_review_server(
        blueprint.to_string(),
        Some(Ok(raw.clone())),
        true,
        Some(ReviewReply::Approve),
    );
    let mut phases = Vec::new();
    let mut phase = |name: &str, data: Option<Value>| phases.push((name.to_string(), data));
    let mut chunks = String::new();
    let (turn, _) = runtime()
        .block_on(execute_world_design_audited(
            &mut db,
            model(url),
            vec![json!({"role":"user","content":"创建桂雨镇"})],
            None,
            Path::new("unused"),
            json!({}),
            None,
            Some(|chunk: String| chunks.push_str(&chunk)),
            Some(&mut phase),
        ))
        .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(chunks, raw);
    assert_eq!(
        phases
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec![
            "blueprint_started",
            "blueprint_ready",
            "world_authoring",
            "world_review"
        ]
    );
    assert_eq!(phases[1].1, Some(blueprint.clone()));
    let author = requests[1]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(author.contains(&blueprint.to_string()));
    assert!(author.contains("逐值原样采用"));
    assert!(author.contains("未来stageDirections不会在创建时激活"));
    let review: Value = serde_json::from_str(
        requests[2]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    draft["worldSkillBlueprint"] = blueprint;
    assert_eq!(review["plan"], draft);
    assert_eq!(turn.world_draft, draft);
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    assert!(turn.authoring_review_id.is_some());
    assert_eq!(audit(&db).len(), 3);
    assert_eq!(
        db.query_row(
            "SELECT outputTokens FROM LlmCallLog WHERE skillKey='world_generation_dialogue'",
            [],
            |r| r.get::<_, Option<i64>>(0)
        )
        .unwrap(),
        None
    );
    no_creation(&db);
}

#[test]
fn persisted_world_blueprints_drive_distinct_resource_rules_without_cross_world_defaults() {
    use crate::services::{action_effects, state_machine, world_properties};
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let mut versions = Vec::new();
    for (key, label, cost, item_mark) in [
        ("tide_focus", "辨潮专注", 3, "潮尺"),
        ("coolant_reserve", "冷却储备", 7, "冷却管"),
    ] {
        let (mut blueprint, mut draft) = blueprint_world();
        blueprint["name"] = json!(label);
        blueprint["payloadSchema"] = json!({
            "ACTOR":{"attributes":[{"key":key,"name":label,"type":"number","min":0,"max":40}]},
            "ITEM":{"attributes":[{"key":"mark","name":"物品特性","type":"text"}]}
        });
        blueprint["actionTemplates"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "id":"world_specific_action","name":label,"intent":"observe","kind":"SELF",
                "labelTemplate":label,"difficulty":"低","isDialogueAction":false,
                "preconditions":[{"type":"PLAYER_RESOURCE_GTE","resource":key,"value":cost}],
                "effects":[{"type":"CONSUME_RESOURCE","resource":key,"amount":cost}]
            }));
        draft["worldSkillBlueprint"] = blueprint.clone();
        draft["payloadSchema"] = blueprint["payloadSchema"].clone();
        draft["actionTemplates"] = blueprint["actionTemplates"].clone();
        draft["playableActor"]["stats"] = json!({key:20});
        draft["playableActor"]["initialResources"] = json!([
            {"key":"world_tool","name":item_mark,"quantity":1,"attributes":{"mark":item_mark}}
        ]);
        assert!(collect_missing_world_fields(&draft).is_empty());
        let prepared = prepare_template_worldbook(Some(draft.to_string())).unwrap();
        let version = create_worldbook_in_connection(&mut db, prepared, "测试题材").unwrap();
        let world = get_worldbook_version_summary(&db, version)
            .unwrap()
            .worldbook_id;
        let (branch, actor): (i64, i64) = db.query_row(
            "SELECT w.activeBranchId,a.id FROM Worldbook w JOIN Actor a ON a.worldbookId=w.id AND a.isPlayable=1 WHERE w.id=?1",
            [world], |row| Ok((row.get(0)?,row.get(1)?))).unwrap();
        let schema =
            crate::commands::state_machine::schema::get_world_state_schema(&db, version).unwrap();
        let context = RuntimeActionResolverContext {
            property_schemas: world_properties::schema_map(&schema.entity_types).unwrap(),
            entities: load_entities(&db, world, branch).unwrap(),
            relations: load_relations(&db, world, branch).unwrap(),
            player_entity_key: format!("actor-{actor}"),
            current_scene: "桂雨茶馆".into(),
            current_task: "与老板交谈".into(),
            known_regions: vec!["桂雨茶馆".into(), "药铺".into()],
            transition_rules: schema.transition_rules,
        };
        let action = state_machine::resolve_dynamic_actions(&context)
            .into_iter()
            .find(|a| a.id == "world_specific_action")
            .unwrap();
        assert!(action.availability.available);
        let plan = action_effects::prepare_action_effects(&context, Some(&action)).unwrap();
        assert_eq!(plan.changes.len(), 1);
        assert_eq!(plan.changes[0].before, 20);
        assert_eq!(plan.changes[0].after, 20 - cost);
        assert_eq!(
            plan.state_proposal["entities"][0]["payload"]["attributes"][key],
            20 - cost
        );
        assert!(context
            .entities
            .iter()
            .filter(|e| e.entity_type == "ACTOR" && e.entity_key != context.player_entity_key)
            .all(|e| e.payload["attributes"].get(key).is_none()));
        let item = context
            .entities
            .iter()
            .find(|e| e.entity_key == "world_tool")
            .unwrap();
        assert_eq!(item.payload["attributes"], json!({"mark":item_mark}));
        // This tests the persisted rule's real settlement plan, not a model's
        // promise. Preparing a plan itself must not spend saved player values.
        assert_eq!(
            context
                .entities
                .iter()
                .find(|e| e.entity_key == context.player_entity_key)
                .unwrap()
                .payload["attributes"],
            json!({key:20})
        );
        versions.push((version, key, blueprint));
    }
    for (version, key, blueprint) in versions {
        let raw: String = db
            .query_row(
                "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
                [version],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap()["worldSkillBlueprint"],
            blueprint
        );
        let schema =
            crate::commands::state_machine::schema::get_world_state_schema(&db, version).unwrap();
        let actor = schema
            .entity_types
            .iter()
            .find(|e| e.key == "ACTOR")
            .unwrap();
        let properties =
            world_properties::parse_property_schema(actor.payload_schema.as_ref().unwrap())
                .unwrap();
        assert_eq!(properties.attributes.len(), 1);
        assert_eq!(properties.attributes[0].key, key);
    }
}
