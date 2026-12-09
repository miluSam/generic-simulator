//! Loopback tests of the production blueprint -> author -> review path.
use super::worldbuilding_authoring_tests::{blueprint_author_review_server, ReviewReply};
use super::world_gameplay_design::{is_fix_only_revision, FIX_ONLY_REVISION_PREFIX};
use super::*;

pub(super) fn blueprint_world() -> (Value, Value) {
    let mut draft = worldbuilding_dialogue_tests::authored_world();
    // The legacy fixture relies on host defaults. Make the same three relevant
    // action templates explicit here without changing the shared old fixture.
    let actions = crate::commands::state_machine::schema::default_transition_rules()
        .action_templates
        .into_iter()
        .filter(|a| matches!(a.intent.as_str(), "talk" | "inspect_location" | "travel" | "dialogue"))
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
        max_tokens: None,
        thinking_mode: None,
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

fn prompt_blueprint_example(system: &str) -> Value {
    let (_, example) = system.split_once("```json\n").unwrap();
    let (example, _) = example.split_once("\n```").unwrap();
    serde_json::from_str(example).unwrap()
}

#[test]
fn legacy_blueprint_shapes_are_rejected_without_repair_truncation_or_retry() {
    // Synthetic reproductions of observed format errors; no private response
    // or user draft is included in the source tree.
    for defect in [
        "initialState",
        "too_many_actions",
        "legacy_actions",
        "combined",
    ] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (mut blueprint, _) = blueprint_world();
        if matches!(defect, "initialState" | "combined") {
            blueprint["initialState"] = json!({"location":"示例院子"});
        }
        if matches!(defect, "too_many_actions" | "combined") {
            let template = blueprint["actionTemplates"][0].clone();
            blueprint["actionTemplates"] = json!((0..25)
                .map(|index| {
                    let mut action = template.clone();
                    action["id"] = json!(format!("action_{index}"));
                    action
                })
                .collect::<Vec<_>>());
        }
        if matches!(defect, "legacy_actions" | "combined") {
            for (index, action) in blueprint["actionTemplates"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                *action = json!({"key":format!("action_{index}"),"name":"示例交流",
                    "type":"INTERACT","targetType":"ACTOR","interactionType":"TALK",
                    "conditions":[{"type":"SAME_LOCATION"}],"description":"和对方互动","effects":[]});
            }
        }
        if defect == "combined" {
            blueprint["payloadSchema"]["ACTOR"]["initialResources"] = json!([]);
        }
        let raw = blueprint.to_string();
        let (url, server) = blueprint_author_review_server(raw.clone(), None, false, None);
        let result = runtime().block_on(execute_world_design_audited(
            &mut db,
            model(url),
            vec![],
            vec![json!({"role":"user","content":"我想当小狗狗"})],
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
            None,
        ));
        assert!(
            result.unwrap_err().contains("玩法蓝图未通过结构检查"),
            "{defect}"
        );
        assert_eq!(server.join().unwrap().len(), 1, "{defect}");
        assert_eq!(
            audit(&db),
            vec![(
                "meta.world_skill_blueprint".into(),
                Some("MODEL_OUTPUT_INVALID".into()),
                Some(raw)
            )],
            "{defect}"
        );
        no_creation(&db);
    }
}

#[test]
fn natural_dog_dialogue_and_prompt_example_complete_all_three_design_stages() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    assert_eq!(db.execute(
        "INSERT INTO SkillTemplate (key,name,scope) VALUES ('meta.world_skill_blueprint','玩法蓝图测试偏好','GLOBAL')",
        [],
    ).unwrap(), 1);
    assert_eq!(db.execute(
        "INSERT INTO SkillVersion (templateId,version,systemPrompt,userPrompt,isPublished) VALUES (?1,1,'OLD_BLUEPRINT_PREFERENCE','请输出modules与initialState',1)",
        [db.last_insert_rowid()],
    ).unwrap(), 1);
    let mut blueprint = prompt_blueprint_example(world_blueprint::prompt_contract());
    blueprint["name"] = json!("小狗的院子日常");
    blueprint["experience"] = json!("以小狗的感官亲近熟人、闻闻花草、散步和休息。");
    blueprint["actionTemplates"][3]["name"] = json!("闻闻周围");
    blueprint["actionTemplates"][3]["labelTemplate"] = json!("闻闻周围");
    // 宿主在蓝图通过检查后补上「自由交谈」，作者看到并沿用的是补齐后的规则
    world_blueprint::ensure_free_input_action(&mut blueprint);
    let draft = json!({
        "meta":{"genre":"温馨日常"},
        "world":{"name":"晴日小院","summary":"小狗与熟悉的人一起生活。","background":"小狗住在有花草的院子旁。",
            "timeScale":"按活动推进","geography":[{"name":"客厅"},{"name":"院子"}],"factions":[{"name":"家人"}],"worldSecrets":[]},
        "playableActor":{"name":"团团","role":"家里的小狗","biography":"喜欢闻花草和与家人玩耍。",
            "species":"狗","bodyForm":"小狗","currentForm":"小狗","desiredForm":"小狗","selfConcept":"我是一只小狗",
            "stats":{"energy":8},"initialResources":[{"key":"dog_snack","name":"小狗零食","quantity":1,"tags":["restorative"],"attributes":{"material":"食物"}}]},
        "supportingActors":[{"name":"阿婆","role":"家人","biography":"每天陪团团散步。","agenda":"陪小狗玩耍","initialLocation":"客厅","knownFacts":["院子里有团团的小球。"]}],
        "locations":[{"name":"客厅","connections":["院子"]},{"name":"院子","connections":["客厅"]}],
        "initialQuest":{"name":"向阿婆打招呼","description":"摇摇尾巴回应熟悉的人。",
            "objectives":[{"id":"greet","kind":"TALK","targetName":"阿婆","description":"回应阿婆的招呼","requiredReplyText":"院子"}],
            "nextQuest":{"name":"去院子玩","description":"走到院子里。","objectives":[{"id":"walk","kind":"TRAVEL","targetName":"院子","description":"到达院子"}],
                "nextQuest":{"name":"看看小球","description":"看看熟悉的玩具。",
                    "chapter":{"question":"院子里有什么可以玩？","resolution":"小球就在落叶旁，可以继续玩耍。","nextHook":"决定要玩球还是趴着休息。"},
                    "objectives":[{"id":"look","kind":"INSPECT","targetName":"院子","description":"看看落叶旁",
                        "authoredFinding":{"id":"yard-ball","title":"落叶旁的小球","content":"团团的小球放在落叶旁。"}}]}}},
        "initialState":{"location":"客厅","task":"向阿婆打招呼","taskContext":"阿婆正在身旁。"},
        "actionTemplates":blueprint["actionTemplates"],"payloadSchema":blueprint["payloadSchema"]
    });
    world_blueprint::validate(&blueprint).unwrap();
    assert!(
        collect_missing_world_fields(&draft).is_empty(),
        "{:?}",
        collect_missing_world_fields(&draft)
    );
    let raw = json!({"assistantReply":"小狗团团的一天准备好了。","readyToCreate":true,"missingFields":[],"worldDraft":draft}).to_string();
    let (url, server) = blueprint_author_review_server(
        blueprint.to_string(),
        Some(Ok(raw)),
        false,
        Some(ReviewReply::Approve),
    );
    let dialogue = vec![
        json!({"role":"assistant","content":"想体验怎样的一天？"}),
        json!({"role":"user","content":"我想当小狗狗"}),
    ];
    let author_messages = vec![
        json!({"role":"system","content":"WORLD_AUTHOR_ONLY_SYSTEM"}),
        json!({"role":"user","content":build_worldbuilding_dialogue_user_prompt("新世界","自由",None,&[],"我想当小狗狗")}),
    ];
    let (turn, _) = runtime()
        .block_on(execute_world_design_audited(
            &mut db,
            model(url),
            author_messages.clone(),
            dialogue.clone(),
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
            None,
        ))
        .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let design_input: Value =
        serde_json::from_str(requests[0]["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(design_input["dialogue"], json!(dialogue));
    assert_eq!(design_input["currentDraft"], Value::Null);
    assert_eq!(
        design_input["configuredAuthorPreferences"]["system"],
        "OLD_BLUEPRINT_PREFERENCE"
    );
    assert!(design_input["configuredAuthorPreferences"]["boundary"]
        .as_str()
        .unwrap()
        .contains("不是输出合同"));
    assert_eq!(requests[1]["messages"][0], author_messages[0]);
    assert_eq!(requests[1]["messages"][1], author_messages[1]);
    // Parse the example from the actual sent prompt, then run the real world
    // schema/seed validators; checking mirrored field-name strings is not enough.
    let sent_example =
        prompt_blueprint_example(requests[0]["messages"][0]["content"].as_str().unwrap());
    world_blueprint::validate(&sent_example).unwrap();
    let mut example_world = draft.clone();
    example_world["actionTemplates"] = sent_example["actionTemplates"].clone();
    example_world["payloadSchema"] = sent_example["payloadSchema"].clone();
    prepare_template_worldbook(Some(example_world.to_string())).unwrap();
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    assert!(turn.authoring_review_id.is_some());
    assert_eq!(turn.world_draft["worldSkillBlueprint"], blueprint);
    assert_eq!(turn.world_draft["playableActor"]["species"], "狗");
    assert_eq!(audit(&db).len(), 3);
    no_creation(&db);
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
    for change in ["blueprint", "mechanics", "empty_schema", "partial_schema"] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (blueprint, mut draft) = blueprint_world();
        if change == "blueprint" {
            let mut replacement = blueprint.clone();
            replacement["narrativeGuidance"] = json!(["擅自更换本轮风格"]);
            draft["worldSkillBlueprint"] = replacement;
        } else if change == "empty_schema" {
            draft["payloadSchema"] = json!({});
        } else if change == "partial_schema" {
            draft["payloadSchema"]
                .as_object_mut()
                .unwrap()
                .remove("ITEM");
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
fn author_can_omit_preserved_rules_and_review_receives_complete_creatable_draft() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (blueprint, mut complete_draft) = blueprint_world();
    let mut authored_content = complete_draft.clone();
    authored_content
        .as_object_mut()
        .unwrap()
        .remove("actionTemplates");
    authored_content
        .as_object_mut()
        .unwrap()
        .remove("payloadSchema");
    let raw = json!({"assistantReply":"草案准备好了。","readyToCreate":true,
        "missingFields":[],"worldDraft":authored_content})
    .to_string();
    let (url, server) = blueprint_author_review_server(
        blueprint.to_string(),
        Some(Ok(raw.clone())),
        false,
        Some(ReviewReply::Approve),
    );
    let (turn, _) = runtime()
        .block_on(execute_world_design_audited(
            &mut db,
            model(url),
            vec![json!({"role":"user","content":"创建桂雨镇"})],
            vec![json!({"role":"user","content":"创建桂雨镇"})],
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
            None,
        ))
        .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let review: Value = serde_json::from_str(
        requests[2]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    complete_draft["worldSkillBlueprint"] = blueprint;
    assert_eq!(review["plan"], complete_draft);
    assert_eq!(turn.world_draft, complete_draft);
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    assert!(turn.authoring_review_id.is_some());
    prepare_template_worldbook(Some(turn.world_draft.to_string())).unwrap();
    let calls = audit(&db);
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1].2.as_deref(), Some(raw.as_str()));
    assert!(calls.iter().all(|(_, error, _)| error.is_none()));
    no_creation(&db);
}

#[test]
fn fix_only_revision_keeps_the_checked_blueprint_without_redesigning() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (blueprint, mut draft) = blueprint_world();
    draft["worldSkillBlueprint"] = blueprint.clone();
    let raw = json!({"assistantReply":"改好了。","readyToCreate":true,"missingFields":[],"worldDraft":draft}).to_string();
    // 序列里第一个回复给作者：不应再有玩法设计调用
    let (url, server) = blueprint_author_review_server(raw, None, false, Some(ReviewReply::Approve));
    let fix = format!("{FIX_ONLY_REVISION_PREFIX}：\n- 第 1 章 · 阶段归纳：请限定观察范围。");
    let (turn, _) = runtime()
        .block_on(execute_world_design_audited(
            &mut db,
            model(url),
            vec![json!({"role":"user","content":fix})],
            vec![json!({"role":"user","content":fix})],
            None,
            Path::new("unused"),
            json!({}),
            Some(draft.clone()),
            None::<fn(String)>,
            None,
        ))
        .unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(turn.world_draft["worldSkillBlueprint"], blueprint);
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    let calls = audit(&db);
    assert!(calls.iter().all(|(skill, _, _)| skill != "meta.world_skill_blueprint"), "{calls:?}");

    // 普通修订（可能要改玩法）照常重新设计
    assert!(!is_fix_only_revision(&[json!({"role":"user","content":"加一个钓鱼玩法"})]));
    assert!(is_fix_only_revision(&[json!({"role":"user","content":format!("  {FIX_ONLY_REVISION_PREFIX}：\n- x\n另外茶馆名字别改")})]));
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
