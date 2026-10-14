use super::*;
use serde_json::json;

fn blueprint() -> Value {
    json!({"version":1,"name":"潮线记录","experience":"消耗专注调查，保留实际已得材料。",
        "narrativeGuidance":["记录潮线变化。"],"npcGuidance":[],"progressionGuidance":[],"stageDirections":[],
        "payloadSchema":{"ACTOR":{"attributes":[{"key":"focus","name":"专注","type":"number","min":0,"max":10,"default":10}]},"ITEM":{"attributes":[]}},
        "actionTemplates":[{"id":"listen","name":"听潮","intent":"observe","kind":"SELF","labelTemplate":"听潮","preconditions":[{"type":"PLAYER_RESOURCE_GTE","resource":"专注","value":2}],"effects":[{"type":"CONSUME_RESOURCE","resource":"专注","amount":2}]}]})
}

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    let raw = json!({"world":{"privateAnswer":"old-plan"},"playableActor":{"name":"观察者","attributes":{"focus":10},"initialResources":[{"key":"notebook","name":"记录簿","quantity":1}]},
        "initialState":{"location":"海边","taskContext":"旧开场不改写。"},
        "payloadSchema":blueprint()["payloadSchema"]});
    db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'潮线','CUSTOM',?1),(2,'别的世界','CUSTOM','{}')",[raw.to_string()]).unwrap();
    db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'潮线','CUSTOM',?1),(20,2,1,'别的世界','CUSTOM','{}')",[raw.to_string()]).unwrap();
    let mut types =
        crate::commands::state_machine::schema::default_entity_types_with_payload(&raw).unwrap();
    types
        .iter_mut()
        .find(|entry| entry.key == "ACTOR")
        .unwrap()
        .statuses
        .push("CUSTOM_RESTING".into());
    db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(10,?1,?2,?3)",params![json!(types).to_string(),json!(crate::commands::state_machine::schema::default_relation_types()).to_string(),json!(crate::commands::state_machine::schema::default_transition_rules()).to_string()]).unwrap();
    db
}

fn raw(db: &Connection, version: i64) -> String {
    db.query_row(
        "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
        [version],
        |row| row.get(0),
    )
    .unwrap()
}

#[test]
fn draft_commands_clone_and_edit_only_the_child_rules_and_keep_all_authored_facts() {
    let mut db = database();
    db.execute(
        "INSERT INTO SimulationState(id,worldbookId,worldbookVersionId,branchId) VALUES(1,1,10,1)",
        [],
    )
    .unwrap();
    let old = raw(&db, 10);
    let old_schema: String = db
        .query_row(
            "SELECT entityTypes FROM WorldStateSchema WHERE worldbookVersionId=10",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let source = get_runtime_draft(&db, 1, 10).unwrap();
    assert!(!source.is_runtime_draft && !source.is_mutable);
    assert!(source.source_version_id.is_none());
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    assert!(draft.is_runtime_draft && draft.is_mutable);
    assert_eq!(draft.source_version_id, Some(10));
    let edited =
        save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, blueprint()).unwrap();
    assert_eq!(edited.blueprint, Some(blueprint()));
    assert_eq!(raw(&db, 10), old);
    assert_eq!(
        db.query_row(
            "SELECT entityTypes FROM WorldStateSchema WHERE worldbookVersionId=10",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        old_schema
    );
    assert_eq!(
        db.query_row(
            "SELECT worldbookVersionId FROM SimulationState WHERE id=1",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        10
    );
    assert_eq!(
        db.query_row(
            "SELECT rawDefinition FROM Worldbook WHERE id=1",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        old
    );
    let saved: Value = serde_json::from_str(&raw(&db, draft.worldbook_version_id)).unwrap();
    assert_eq!(saved["world"]["privateAnswer"], "old-plan");
    assert_eq!(saved["playableActor"]["attributes"]["focus"], 10);
    assert_eq!(saved["initialState"]["taskContext"], "旧开场不改写。");
    assert_eq!(saved["actionTemplates"], blueprint()["actionTemplates"]);
    let schema = crate::commands::state_machine::schema::get_world_state_schema(
        &db,
        draft.worldbook_version_id,
    )
    .unwrap();
    assert!(schema
        .entity_types
        .iter()
        .find(|entry| entry.key == "ACTOR")
        .unwrap()
        .statuses
        .contains(&"CUSTOM_RESTING".into()));
    assert_eq!(
        schema.transition_rules.action_templates[0].effects[0]
            .resource
            .as_deref(),
        Some("focus")
    );
    assert_eq!(saved["runtimeRevision"]["sourceWorldbookVersionId"], 10);
    assert_eq!(
        saved["runtimeRevision"]["schemaMode"],
        "EDITED_SAVED_SCHEMA"
    );
    for table in [
        "SimulationEntity",
        "SimulationRelation",
        "NarrativeNode",
        "LlmCallLog",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn rejects_wrong_world_used_versions_unknown_fields_and_unsupported_resource_without_writes() {
    let mut db = database();
    assert!(create_runtime_draft(&mut db, 2, 10).is_err());
    assert!(save_runtime_blueprint(&mut db, 1, 10, blueprint()).is_err());
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let before = raw(&db, draft.worldbook_version_id);
    for mutation in ["resource", "amount", "extra", "host"] {
        let mut value = blueprint();
        match mutation {
            "resource" => {
                value["actionTemplates"][0]["effects"][0]["resource"] = json!("undefined")
            }
            "amount" => value["actionTemplates"][0]["effects"][0]["amount"] = json!(-3),
            "extra" => value["actionTemplates"][0]["hiddenFacts"] = json!(["unauthorized"]),
            _ => value["runtimeRevision"] = json!({"sourceWorldbookVersionId":20}),
        }
        assert!(
            save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value).is_err(),
            "{mutation}"
        );
        assert_eq!(raw(&db, draft.worldbook_version_id), before);
    }
    db.execute("INSERT INTO WorldbookSnapshot(worldbookId,branchId,title,stateSnapshot) VALUES(1,1,'已用草稿',?1)",[json!({"worldbookVersionId":draft.worldbook_version_id}).to_string()]).unwrap();
    assert!(
        !get_runtime_draft(&db, 1, draft.worldbook_version_id)
            .unwrap()
            .is_mutable
    );
    assert!(save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, blueprint()).is_err());
    assert!(
        world_runtime_versions::capture_activation(&db, 1, 10, draft.worldbook_version_id).is_err()
    );
}

#[test]
fn runtime_activation_baseline_rejects_changed_bytes_wrong_parent_and_changed_facts() {
    let mut db = database();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, blueprint()).unwrap();
    let baseline =
        world_runtime_versions::capture_activation(&db, 1, 10, draft.worldbook_version_id).unwrap();
    baseline.validate_baseline(&db).unwrap();
    assert!(
        world_runtime_versions::capture_activation(&db, 2, 10, draft.worldbook_version_id).is_err()
    );
    let grandchild = create_runtime_draft(&mut db, 1, draft.worldbook_version_id).unwrap();
    assert!(world_runtime_versions::capture_activation(
        &db,
        1,
        10,
        grandchild.worldbook_version_id
    )
    .is_err());
    let mut changed = blueprint();
    changed["narrativeGuidance"] = json!(["新的表达指导。"]);
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, changed).unwrap();
    assert!(baseline.validate_baseline(&db).is_err());
    db.execute("UPDATE WorldbookVersion SET rawDefinition=json_set(rawDefinition,'$.world.privateAnswer','changed') WHERE id=?1",[draft.worldbook_version_id]).unwrap();
    assert!(
        world_runtime_versions::capture_activation(&db, 1, 10, draft.worldbook_version_id).is_err()
    );
}

#[test]
fn schema_manifest_prevents_partial_edits_and_blueprint_schema_mismatch() {
    let mut db = database();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, blueprint()).unwrap();
    db.execute(
        "UPDATE WorldStateSchema SET transitionRules='{}' WHERE worldbookVersionId=?1",
        [draft.worldbook_version_id],
    )
    .unwrap();
    assert!(get_runtime_draft(&db, 1, draft.worldbook_version_id).is_err());
    let tx = db.transaction().unwrap();
    assert!(world_runtime_versions::refresh_runtime_draft_manifest(
        &tx,
        1,
        draft.worldbook_version_id
    )
    .is_err());
    tx.rollback().unwrap();
}

#[test]
fn legacy_initial_scene_and_quest_do_not_block_unrelated_draft_rules_or_weaken_item_references() {
    let mut db = database();
    let mut original: Value = serde_json::from_str(&raw(&db, 10)).unwrap();
    original["locations"] = json!([{"name":"旧海边"}]);
    original["initialState"]["location"] = json!("不存在的旧开场");
    original["initialQuest"] = json!("旧版任务原文");
    assert!(
        crate::services::world_seed::prepare_world_seed(&original, "不存在的旧开场", false)
            .is_err()
    );
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition=?1 WHERE id=10",
        [original.to_string()],
    )
    .unwrap();
    let authored = get_runtime_draft(&db, 1, 10).unwrap();
    assert!(authored.is_mutable && !authored.is_runtime_draft);
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let mut value = blueprint();
    value["actionTemplates"][0]["kind"] = json!("ITEM");
    value["actionTemplates"][0]["preconditions"] =
        json!([{"type":"TARGET_ITEM_IS","itemKey":"记录簿"}]);
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value.clone()).unwrap();
    let schema = crate::commands::state_machine::schema::get_world_state_schema(
        &db,
        draft.worldbook_version_id,
    )
    .unwrap();
    assert_eq!(
        schema.transition_rules.action_templates[0].preconditions[0]
            .item_key
            .as_deref(),
        Some("notebook")
    );
    let saved = raw(&db, draft.worldbook_version_id);
    let saved_value: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved_value["initialQuest"], original["initialQuest"]);
    assert_eq!(saved_value["initialState"], original["initialState"]);
    value["actionTemplates"][0]["preconditions"][0]["itemKey"] = json!("不存在的物品");
    assert!(save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value).is_err());
    assert_eq!(raw(&db, draft.worldbook_version_id), saved);
}

#[test]
fn legacy_draft_starts_with_exact_existing_mechanics_for_guidance_only_editing() {
    let mut db = database();
    let source_raw = raw(&db, 10);
    let source_schema =
        crate::commands::state_machine::schema::get_world_state_schema(&db, 10).unwrap();
    let mut types = source_schema.entity_types.clone();
    types.push(crate::models::EntityTypeDefinition {
        key: "WEATHER".into(),
        name: "天气".into(),
        description: Some("保留自定义类型".into()),
        statuses: vec!["CALM".into()],
        payload_schema: None,
    });
    let mut raw_types = json!(types);
    raw_types.as_array_mut().unwrap().last_mut().unwrap()["legacyMetadata"] =
        json!("preserved custom metadata");
    db.execute(
        "UPDATE WorldStateSchema SET entityTypes=?1 WHERE worldbookVersionId=10",
        [raw_types.to_string()],
    )
    .unwrap();
    let old_schema: (String,String,String) = db.query_row("SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=10",[],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let copied_schema: (String,String,String) = db.query_row("SELECT entityTypes,relationTypes,transitionRules FROM WorldStateSchema WHERE worldbookVersionId=?1",[draft.worldbook_version_id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
    assert_eq!(
        copied_schema, old_schema,
        "opening the editor preserves exact schema bytes"
    );
    let mut value = draft
        .blueprint
        .expect("legacy draft offers its real editable rules");
    assert_eq!(
        value["actionTemplates"],
        json!(source_schema.transition_rules.action_templates)
    );
    value["progressionGuidance"] = json!(["下阶段依次比较已取得的记录。"]);
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value).unwrap();
    let saved = crate::commands::state_machine::schema::get_world_state_schema(
        &db,
        draft.worldbook_version_id,
    )
    .unwrap();
    assert_eq!(json!(saved.entity_types), json!(types));
    assert_eq!(
        json!(saved.relation_types),
        json!(source_schema.relation_types)
    );
    assert_eq!(
        json!(saved.transition_rules),
        json!(source_schema.transition_rules)
    );
    let saved_types: String = db
        .query_row(
            "SELECT entityTypes FROM WorldStateSchema WHERE worldbookVersionId=?1",
            [draft.worldbook_version_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&saved_types)
            .unwrap()
            .as_array()
            .unwrap()
            .last()
            .unwrap()["legacyMetadata"],
        "preserved custom metadata"
    );
    assert_eq!(raw(&db, 10), source_raw);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM SimulationEntity", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn legacy_draft_does_not_replace_unrepresentable_rules_with_defaults() {
    let mut db = database();
    db.execute(
        "UPDATE WorldStateSchema SET transitionRules='{}' WHERE worldbookVersionId=10",
        [],
    )
    .unwrap();
    let error = create_runtime_draft(&mut db, 1, 10).unwrap_err();
    assert!(error.contains("未丢弃原规则"), "{error}");
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM WorldbookVersion", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row(
            "SELECT transitionRules FROM WorldStateSchema WHERE worldbookVersionId=10",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "{}"
    );
    let mut unsupported = json!(crate::commands::state_machine::schema::default_transition_rules());
    unsupported["actionTemplates"][0]["unsupportedField"] =
        json!("preserve rather than silently dropping");
    db.execute(
        "UPDATE WorldStateSchema SET transitionRules=?1 WHERE worldbookVersionId=10",
        [unsupported.to_string()],
    )
    .unwrap();
    let error = create_runtime_draft(&mut db, 1, 10).unwrap_err();
    assert!(error.contains("未丢弃原规则"), "{error}");
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM WorldbookVersion", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn graph_compatibility_preserves_legacy_alias_reads_and_does_not_expose_latent_values() {
    let mut db = database();
    db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(1,1,'ACTOR','player','观察者','ACTIVE','{\"stats\":{\"专注\":6,\"latent\":4}}')",[]).unwrap();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let mut value = draft.blueprint.unwrap();
    value["payloadSchema"]["ACTOR"]["attributes"][0]["name"] = json!("耐心");
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value.clone()).unwrap();
    assert!(world_runtime_versions::validate_graph_compatibility(
        &db,
        1,
        1,
        draft.worldbook_version_id
    )
    .is_err());
    value["payloadSchema"]["ACTOR"]["attributes"][0]["name"] = json!("专注");
    value["payloadSchema"]["ACTOR"]["attributes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":"latent","name":"新资源","type":"number","default":100}));
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value).unwrap();
    assert!(world_runtime_versions::validate_graph_compatibility(
        &db,
        1,
        1,
        draft.worldbook_version_id
    )
    .is_err());
    db.execute(
        "UPDATE SimulationEntity SET payload='{\"stats\":{\"专注\":6}}'",
        [],
    )
    .unwrap();
    world_runtime_versions::validate_graph_compatibility(&db, 1, 1, draft.worldbook_version_id)
        .unwrap();
    assert_eq!(
        db.query_row("SELECT payload FROM SimulationEntity", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        "{\"stats\":{\"专注\":6}}"
    );
}

#[test]
fn graph_compatibility_checks_current_values_and_never_applies_new_defaults() {
    let mut db = database();
    db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(1,1,'ACTOR','player','观察者','ACTIVE','{\"attributes\":{\"focus\":6}}')",[]).unwrap();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let mut value = blueprint();
    value["payloadSchema"]["ACTOR"]["attributes"][0]["max"] = json!(7);
    value["payloadSchema"]["ACTOR"]["attributes"][0]["default"] = json!(7);
    value["payloadSchema"]["ACTOR"]["attributes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key":"new_resource","name":"新资源","type":"number","default":100}));
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value.clone()).unwrap();
    // The original authored focus=10 is not reinitialized under max=7.
    world_runtime_versions::validate_graph_compatibility(&db, 1, 1, draft.worldbook_version_id)
        .unwrap();
    assert_eq!(
        db.query_row("SELECT payload FROM SimulationEntity", [], |row| row
            .get::<_, String>(0))
            .unwrap(),
        "{\"attributes\":{\"focus\":6}}"
    );
    value["payloadSchema"]["ACTOR"]["attributes"][0]["max"] = json!(5);
    value["payloadSchema"]["ACTOR"]["attributes"][0]["default"] = json!(5);
    save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, value).unwrap();
    assert!(world_runtime_versions::validate_graph_compatibility(
        &db,
        1,
        1,
        draft.worldbook_version_id
    )
    .is_err());
}

#[test]
fn module_refresh_tracks_publication_preserves_origin_and_cas_covers_exact_prompt_bytes() {
    let mut db = database();
    db.execute_batch("INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(1,10,'PUBLISHED');
        INSERT INTO WorldSkillModule(id,packId,moduleKey,status,activeVersion) VALUES(1,1,'NARRATIVE_WRITER','PUBLISHED',1);
        INSERT INTO WorldSkillModuleVersion(id,moduleId,version,userPrompt,isPublished) VALUES(1,1,1,'original',1);").unwrap();
    let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
    let value: Value = serde_json::from_str(&raw(&db, draft.worldbook_version_id)).unwrap();
    let binding = value["runtimeRevision"]["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|binding| binding["moduleKey"] == "NARRATIVE_WRITER")
        .unwrap();
    let module = binding["moduleId"].as_i64().unwrap();
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    world_runtime_versions::validate_runtime_draft(&tx, 1, draft.worldbook_version_id).unwrap();
    tx.execute("INSERT INTO WorldSkillModuleVersion(moduleId,version,userPrompt,isPublished) VALUES(?1,2,'new stage prompt',1)",[module]).unwrap();
    let published = tx.last_insert_rowid();
    world_runtime_versions::refresh_runtime_draft_manifest(&tx, 1, draft.worldbook_version_id)
        .unwrap();
    tx.commit().unwrap();
    let value: Value = serde_json::from_str(&raw(&db, draft.worldbook_version_id)).unwrap();
    let binding = value["runtimeRevision"]["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|binding| binding["moduleKey"] == "NARRATIVE_WRITER")
        .unwrap();
    assert_eq!(binding["moduleVersionId"], published);
    assert_eq!(binding["sourceModuleVersionId"], 1);
    let baseline =
        world_runtime_versions::capture_activation(&db, 1, 10, draft.worldbook_version_id).unwrap();
    db.execute(
        "UPDATE WorldSkillModuleVersion SET userPrompt='edited same published id' WHERE id=?1",
        [published],
    )
    .unwrap();
    assert!(baseline.validate_baseline(&db).is_err());
    assert_eq!(
        db.query_row(
            "SELECT userPrompt FROM WorldSkillModuleVersion WHERE id=1",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "original"
    );
}
