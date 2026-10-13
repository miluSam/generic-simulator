use super::*;
use crate::commands::state_machine::{
    graph::{
        apply_state_change_proposal, load_entities, load_relations, sync_narrative_state_entities,
    },
    schema::{default_entity_types_with_payload, default_transition_rules},
};
use crate::services::{
    action_effect_commit::protect_action_effects,
    action_effects::{evaluate_template_effects, ActionEffectPlan},
    world_properties::parse_property_schema,
};
use rusqlite::Connection;

fn fixture() -> (
    Connection,
    NarrativePatchValidationContext,
    HashMap<String, crate::models::PayloadSchema>,
) {
    let db = crate::db::open_ephemeral_database().unwrap();
    let actor_schema = json!({"attributes":[
        {"key":"oxygen","name":"氧气","type":"number","min":0,"max":100}
    ]});
    let types = default_entity_types_with_payload(&json!({"payloadSchema":{"ACTOR":actor_schema}}))
        .unwrap();
    db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(1,?1,'[]','{}')",
        [serde_json::to_string(&types).unwrap()]).unwrap();
    sync_narrative_state_entities(
        &db,
        1,
        1,
        1,
        7,
        "学徒",
        "值班台",
        "核对记录",
        "开场",
        "值班中",
    )
    .unwrap();
    db.execute("UPDATE SimulationEntity SET payload=json_patch(payload,'{\"attributes\":{\"oxygen\":70}}') WHERE entityKey='actor-7'", []).unwrap();
    let schemas = HashMap::from([(
        "ACTOR".into(),
        parse_property_schema(&actor_schema).unwrap(),
    )]);
    let resolver = RuntimeActionResolverContext {
        property_schemas: schemas.clone(),
        entities: load_entities(&db, 1, 1).unwrap(),
        relations: load_relations(&db, 1, 1).unwrap(),
        player_entity_key: "actor-7".into(),
        current_scene: "值班台".into(),
        current_task: "核对记录".into(),
        known_regions: vec![],
        transition_rules: default_transition_rules(),
    };
    let actions = resolve_dynamic_actions(&resolver);
    let selected = actions
        .iter()
        .find(|action| action.is_free_input_entry())
        .unwrap()
        .clone();
    (
        db,
        NarrativePatchValidationContext {
            entities: resolver.entities,
            relations: resolver.relations,
            player_entity_key: resolver.player_entity_key,
            playable_actor_identity: json!({}),
            allowed_actions: actions,
            selected_action: Some(selected),
        },
        schemas,
    )
}

fn graph(db: &Connection) -> Value {
    json!({"entities":load_entities(db,1,1).unwrap(),"relations":load_relations(db,1,1).unwrap()})
}

#[test]
fn free_input_capability_uses_flags_and_all_target_fields_not_template_words() {
    let (_, context, _) = fixture();
    let original = context.selected_action.unwrap();
    for (id, label, intent) in [
        ("custom-entry", "说点什么", "engage"),
        ("free_input", "核对工具", "observe"),
        ("world-dialogue", "自由行动", "dialogue"),
    ] {
        let mut action = original.clone();
        action.id = id.into();
        action.label = label.into();
        action.intent = intent.into();
        assert!(action.is_free_input_entry());
    }
    for variant in 0..11 {
        let mut action = original.clone();
        match variant {
            0 => action.target_actor_key = Some("npc".into()),
            1 => action.target_actor_name = Some("人物".into()),
            2 => action.target_location_key = Some("place".into()),
            3 => action.target_location_name = Some("地点".into()),
            4 => action.target_item_key = Some("item".into()),
            5 => action.target_item_name = Some("物品".into()),
            6 => action.target_task_key = Some("task".into()),
            7 => action.target_task_name = Some("任务".into()),
            8 => action.availability.available = false,
            9 => action.kind = "INTERACT".into(),
            _ => action.is_dialogue_action = false,
        }
        action.id = "free_input".into();
        assert!(!action.is_free_input_entry(), "variant {variant}");
    }
}

#[test]
fn free_input_rejects_model_graph_changes_before_real_graph_persistence() {
    let (db, mut context, schemas) = fixture();
    let before = graph(&db);
    // This schema-valid amount previously passed an empty effect plan and the
    // generic validator even when the prose only described checking equipment.
    let resource_patch = json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","status":"ACTIVE","payload":{"attributes":{"oxygen":100}}}]});
    let changes = [
        resource_patch.clone(),
        json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","payload":{"stats":{"氧气":100}}}]}),
        json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","payload":{"profile":{"attributes":{"oxygen":100}}}}]}),
        json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"模型改名","status":"INJURED","payload":{"description":"新能力","tags":["工具齐全"]}}]}),
        json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","payload":null}]}),
        json!({"entities":[{"entityType":"ITEM","entityKey":"new-tool","name":"38毫米专用头","status":"AVAILABLE","payload":{"quantity":1}}],"relations":[{"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"actor-7","toEntityType":"ITEM","toEntityKey":"new-tool"}]}),
        json!({"entities":[{"entityType":"ITEM","entityKey":"used-item","name":"旧物","status":"AVAILABLE","payload":{"quantity":5}}]}),
        json!({"relations":[{"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"actor-7","toEntityType":"ITEM","toEntityKey":"new-tool"}]}),
    ];
    for raw in changes {
        let protected =
            protect_action_effects(&raw, &ActionEffectPlan::default(), &schemas).unwrap();
        let errors = validate_narrative_state_patch(&context, &protected.proposal);
        // Mirror the production guard-before-apply boundary on the real schema.
        if errors.is_empty() {
            apply_state_change_proposal(&db, 1, 1, 2, Some(1), &protected.proposal).unwrap();
        }
        assert!(
            errors
                .iter()
                .any(|error| error.contains("自由输入只能表达行动意图")),
            "{raw}: {errors:?}"
        );
        assert_eq!(graph(&db), before);
    }
    // A concrete, non-free template still uses the existing patch validator;
    // the same schema-valid patch really can persist in that permitted path.
    context.selected_action = context
        .allowed_actions
        .iter()
        .find(|action| action.kind == "SELF" && !action.is_dialogue_action)
        .cloned();
    assert!(context.selected_action.is_some());
    assert!(validate_narrative_state_patch(&context, &resource_patch).is_empty());
    let result = apply_state_change_proposal(&db, 1, 1, 2, Some(1), &resource_patch).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    assert_eq!(db.query_row("SELECT json_extract(payload,'$.attributes.oxygen') FROM SimulationEntity WHERE entityKey='actor-7'", [], |row| row.get::<_, i64>(0)).unwrap(), 100);
}

#[test]
fn free_input_empty_model_patch_preserves_independent_trusted_effect_settlement() {
    let (mut db, context, schemas) = fixture();
    let actor = context
        .entities
        .iter()
        .find(|entity| entity.entity_key == "actor-7")
        .unwrap();
    let mut template = default_transition_rules()
        .action_templates
        .into_iter()
        .find(|template| template.is_dialogue_action)
        .unwrap();
    template.effects = serde_json::from_value(json!([
        {"type":"CONSUME_RESOURCE","resource":"oxygen","amount":5}
    ]))
    .unwrap();
    let plan = evaluate_template_effects(&template, Some(actor), None, &schemas).unwrap();
    assert_eq!(plan.changes.len(), 1);
    let model = protect_action_effects(
        &json!({"entities":[],"relations":[],"transitions":[]}),
        &plan,
        &schemas,
    )
    .unwrap();
    assert!(validate_narrative_state_patch(&context, &model.proposal).is_empty());
    assert!(validate_narrative_state_patch(&context, &json!({})).is_empty());
    let tx = db.transaction().unwrap();
    let settled = apply_state_change_proposal(&tx, 1, 1, 2, Some(1), &plan.state_proposal).unwrap();
    assert!(settled.rejected.is_empty(), "{:?}", settled.rejected);
    let narrated = apply_state_change_proposal(&tx, 1, 1, 2, Some(1), &model.proposal).unwrap();
    assert!(narrated.rejected.is_empty());
    assert_eq!(narrated.entities_updated, 0);
    tx.commit().unwrap();
    assert_eq!(db.query_row("SELECT json_extract(payload,'$.attributes.oxygen') FROM SimulationEntity WHERE entityKey='actor-7'", [], |row| row.get::<_, i64>(0)).unwrap(), 65);
}
