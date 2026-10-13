use super::*;
use crate::commands::state_machine::graph::{
    load_entities, load_relations, sync_narrative_state_entities,
};
use crate::services::state_machine::RuntimeActionResolverContext;

fn location_key(name: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.trim().to_lowercase().hash(&mut hasher);
    format!("location-{:x}", hasher.finish())
}

fn context() -> NarrativeContext {
    NarrativeContext {
        worldbook_name: "温室".into(),
        genre: String::new(),
        world_name: "温室".into(),
        world_summary: String::new(),
        world_tone: None,
        world_background: None,
        current_scene: "值班台".into(),
        current_task: "核对记录".into(),
        current_time: "晚班".into(),
        playable_actor_name: "学徒".into(),
        playable_actor_role: None,
        playable_actor_biography: None,
        playable_actor_identity: json!({}),
        actor_tags: vec![],
        regions: vec![],
        factions: vec![],
    }
}

fn fixture() -> (Connection, RuntimeActionResolverContext) {
    let db = crate::db::open_ephemeral_database().unwrap();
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
    db.execute("UPDATE SimulationEntity SET payload=json_patch(payload,'{\"attributes\":{\"battery\":12}}') WHERE entityKey='actor-7'", []).unwrap();
    for (name, status) in [
        ("走廊", "ACTIVE"),
        ("锁定温室", "LOCKED"),
        ("维修间", "ACTIVE"),
    ] {
        let key = location_key(name);
        db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(1,1,'LOCATION',?1,?2,?3,'{}')",params![key,name,status]).unwrap();
    }
    db.execute_batch("INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status)
        SELECT 1,1,home.id,dest.id,'LOCATION_CONNECTS','ACTIVE' FROM SimulationEntity home,SimulationEntity dest
        WHERE home.entityType='LOCATION' AND home.name='值班台' AND dest.name IN ('走廊','锁定温室');").unwrap();
    let resolver = RuntimeActionResolverContext {
        entities: load_entities(&db, 1, 1).unwrap(),
        relations: load_relations(&db, 1, 1).unwrap(),
        player_entity_key: "actor-7".into(),
        current_scene: "值班台".into(),
        current_task: "核对记录".into(),
        known_regions: vec![],
        transition_rules: default_transition_rules(),
        property_schemas: Default::default(),
    };
    (db, resolver)
}

fn unknown_choice(resolver: &RuntimeActionResolverContext) -> RuntimeResolvedAction {
    let mut actions = resolve_dynamic_actions(resolver);
    merge_narrative_choice_actions(
        &mut actions,
        &[NarrativeChoiceDto {
            id: "go_maintenance".into(),
            label: "去维修间翻备件柜".into(),
            intent: "找专用头，顺手给诊断仪充电".into(),
            difficulty: "medium".into(),
            available: true,
            reasons: vec![],
        }],
        resolver,
    );
    ensure_selected_action_allowed(
        "CHOICE",
        Some("go_maintenance"),
        None,
        None,
        None,
        None,
        &actions,
    )
    .unwrap()
    .unwrap()
}

fn commit_scene(db: &mut Connection, draft: &NarrativeDraft) {
    let tx = db.transaction().unwrap();
    tx.execute("INSERT INTO SimulationState(worldbookId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,?1,?2,?3,'{}','{}')",
        params![draft.current_scene,draft.current_task,draft.current_time]).unwrap();
    sync_narrative_state_entities(
        &tx,
        1,
        1,
        2,
        7,
        "学徒",
        &draft.current_scene,
        &draft.current_task,
        "本轮行动",
        &draft.summary,
    )
    .unwrap();
    tx.commit().unwrap();
}

#[test]
fn unbound_choice_cannot_move_or_create_places_through_scene_sync() {
    for destination in ["锁定温室", "维修间", "不存在的观测站"] {
        let (mut db, resolver) = fixture();
        let selected = unknown_choice(&resolver);
        assert_eq!(selected.kind, "NARRATIVE_CHOICE");
        assert!(!selected.allows_location_change());
        let draft = parse_narrative_draft(
            json!({"prose":"你查看当前处境。","summary":"查看当前处境",
            "currentScene":destination,"currentTask":"模型擅自授予的任务","currentTime":"五分钟后"}),
            &context(),
        );
        let guarded = enforce_draft_action_guardrails(draft, &context(), Some(&selected), None);
        assert_eq!(guarded.current_scene, "值班台");
        assert_eq!(guarded.current_task, "核对记录");
        assert_eq!(guarded.current_time, "晚班");
        assert!(!guarded.state_delta.scene_changed);
        assert!(!guarded.state_delta.task_changed);
        commit_scene(&mut db, &guarded);
        let state: (String, String) = db
            .query_row(
                "SELECT currentScene,currentTask FROM SimulationState ORDER BY id DESC LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(state, ("值班台".into(), "核对记录".into()));
        let place: String = db.query_row("SELECT target.name FROM SimulationRelation r JOIN SimulationEntity actor ON actor.id=r.fromEntityId JOIN SimulationEntity target ON target.id=r.toEntityId WHERE actor.entityKey='actor-7' AND r.relationType='ACTOR_AT' AND r.status='ACTIVE'", [], |row| row.get(0)).unwrap();
        assert_eq!(place, "值班台");
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM SimulationEntity WHERE entityType='LOCATION'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            4
        );
        assert_eq!(
            db.query_row(
                "SELECT status FROM SimulationEntity WHERE name='锁定温室'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
            "LOCKED"
        );
        assert_eq!(db.query_row("SELECT json_extract(payload,'$.attributes.battery') FROM SimulationEntity WHERE entityKey='actor-7'", [], |row| row.get::<_, i64>(0)).unwrap(), 12);
    }
}

#[test]
fn unbound_choice_cannot_grant_resources_inventory_or_routes() {
    let (_, resolver) = fixture();
    let selected = unknown_choice(&resolver);
    assert!(
        crate::services::action_effects::prepare_action_effects(&resolver, Some(&selected))
            .unwrap()
            .changes
            .is_empty()
    );
    let validation = NarrativePatchValidationContext {
        entities: resolver.entities.clone(),
        relations: resolver.relations.clone(),
        player_entity_key: resolver.player_entity_key.clone(),
        playable_actor_identity: json!({}),
        allowed_actions: resolve_dynamic_actions(&resolver),
        selected_action: Some(selected),
    };
    for proposal in [
        json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","payload":{"attributes":{"battery":100}}}]}),
        json!({"entities":[{"entityType":"ITEM","entityKey":"new_tool","name":"专用头","payload":{"quantity":1}}]}),
        json!({"relations":[{"relationType":"LOCATION_CONNECTS","fromEntityType":"LOCATION","fromEntityKey":location_key("值班台"),"toEntityType":"LOCATION","toEntityKey":location_key("维修间")}]}),
        json!({"relations":[{"relationType":"ACTOR_OWNS_ITEM","fromEntityType":"ACTOR","fromEntityKey":"actor-7","toEntityType":"ITEM","toEntityKey":"new_tool"}]}),
    ] {
        let errors = validate_narrative_state_patch(&validation, &proposal);
        assert!(
            errors.iter().any(|error| error.contains("只能原地叙述")),
            "{proposal}: {errors:?}"
        );
    }
    assert!(
        validate_narrative_state_patch(&validation, &json!({"entities":[],"relations":[]}))
            .is_empty()
    );
    let mut bound = validation;
    bound.selected_action = resolve_dynamic_actions(&resolver)
        .into_iter()
        .find(|action| action.kind == "SELF");
    assert!(validate_narrative_state_patch(&bound, &json!({"entities":[{"entityType":"ACTOR","entityKey":"actor-7","name":"学徒","payload":{"attributes":{"battery":12}}}]})).is_empty());
}

#[test]
fn opening_and_concrete_inspection_cannot_create_model_scene_or_task() {
    for opening in [true, false] {
        let (mut db, resolver) = fixture();
        let action = resolve_dynamic_actions(&resolver)
            .into_iter()
            .find(|action| {
                action.intent == "inspect_location"
                    && action.target_location_name.as_deref() == Some("值班台")
                    && action.availability.available
            })
            .expect("the current location has an explicit inspection action");
        let selected = (!opening).then_some(&action);
        let draft = parse_narrative_draft(
            json!({"prose":"你留在值班台核对记录。","summary":"核对记录",
                "currentScene":"模型新增的仓库","currentTask":"模型新增的取货任务",
                "currentTime":"下一天","stateDelta":{"sceneChanged":true,"taskChanged":true}}),
            &context(),
        );
        let guarded = enforce_draft_action_guardrails(draft, &context(), selected, None);
        assert_eq!(guarded.current_scene, "值班台");
        assert_eq!(guarded.current_task, "核对记录");
        assert!(!guarded.state_delta.scene_changed);
        assert!(!guarded.state_delta.task_changed);
        if opening {
            assert_eq!(guarded.current_time, "晚班");
        }
        commit_scene(&mut db, &guarded);
        let entities = load_entities(&db, 1, 1).unwrap();
        assert!(!entities
            .iter()
            .any(|entity| entity.name.starts_with("模型新增")));
        assert_eq!(
            entities
                .iter()
                .filter(|entity| entity.entity_type == "TASK")
                .count(),
            1
        );
        let focus: String = db.query_row("SELECT target.name FROM SimulationRelation r JOIN SimulationEntity actor ON actor.id=r.fromEntityId JOIN SimulationEntity target ON target.id=r.toEntityId WHERE actor.entityKey='actor-7' AND r.relationType='ACTOR_FOCUS_ON' AND r.status='ACTIVE'", [], |row| row.get(0)).unwrap();
        assert_eq!(focus, "核对记录");
        let place: String = db.query_row("SELECT target.name FROM SimulationRelation r JOIN SimulationEntity actor ON actor.id=r.fromEntityId JOIN SimulationEntity target ON target.id=r.toEntityId WHERE actor.entityKey='actor-7' AND r.relationType='ACTOR_AT' AND r.status='ACTIVE'", [], |row| row.get(0)).unwrap();
        assert_eq!(place, "值班台");
        assert_eq!(
            entities
                .iter()
                .find(|entity| entity.entity_key == "actor-7")
                .unwrap()
                .payload["attributes"]["battery"],
            12
        );
    }
}

#[test]
fn only_available_bound_routes_keep_movement_authority() {
    let (mut db, resolver) = fixture();
    let actions = resolve_dynamic_actions(&resolver);
    let corridor_key = location_key("走廊");
    let locked_key = location_key("锁定温室");
    let remote_key = location_key("维修间");
    let travel = actions
        .iter()
        .find(|action| {
            action.kind == "LOCATION"
                && action.target_location_key.as_deref() == Some(corridor_key.as_str())
        })
        .unwrap();
    assert!(travel.allows_location_change());
    let locked = actions
        .iter()
        .find(|action| {
            action.kind == "LOCATION"
                && action.target_location_key.as_deref() == Some(locked_key.as_str())
        })
        .unwrap();
    assert!(!locked.allows_location_change());
    assert!(ensure_selected_action_allowed(
        "CHOICE",
        None,
        None,
        Some(&locked.id),
        Some("LOCATION"),
        Some(&locked_key),
        &actions
    )
    .is_err());
    assert!(!actions.iter().any(|action| action.kind == "LOCATION"
        && action.target_location_key.as_deref() == Some(remote_key.as_str())));
    for change in 0..4 {
        let mut invalid = travel.clone();
        match change {
            0 => invalid.target_location_key = None,
            1 => invalid.target_location_name = Some(" ".into()),
            2 => invalid.availability.available = false,
            _ => invalid.kind = "NARRATIVE_CHOICE".into(),
        }
        assert!(!invalid.allows_location_change());
    }
    let draft = parse_narrative_draft(
        json!({"prose":"你来到走廊。","summary":"抵达走廊","currentScene":"模型改写的远地"}),
        &context(),
    );
    let guarded = enforce_draft_action_guardrails(draft, &context(), Some(travel), None);
    assert_eq!(guarded.current_scene, "走廊");
    assert!(guarded.state_delta.scene_changed);
    commit_scene(&mut db, &guarded);
    let actual: String = db
        .query_row(
            "SELECT currentScene FROM SimulationState ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(actual, "走廊");
    let destination_key: String = db.query_row("SELECT target.entityKey FROM SimulationRelation r JOIN SimulationEntity actor ON actor.id=r.fromEntityId JOIN SimulationEntity target ON target.id=r.toEntityId WHERE actor.entityKey='actor-7' AND r.relationType='ACTOR_AT' AND r.status='ACTIVE'", [], |row| row.get(0)).unwrap();
    assert_eq!(destination_key, corridor_key);
}

#[test]
fn manual_writer_variables_exclude_legacy_suggestions_but_keep_explicit_selection() {
    let (_, resolver) = fixture();
    let real_actions = resolve_dynamic_actions(&resolver);
    let expected = json!(real_actions
        .iter()
        .map(RuntimeResolvedAction::to_prompt_value)
        .collect::<Vec<_>>());
    let mut legacy = unknown_choice(&resolver);
    legacy.id = "find_38head".into();
    legacy.label = "去维修间找38专用头".into();
    let mut mixed_actions = real_actions;
    mixed_actions.push(legacy.clone());
    let memory = NarrativeMemoryContext {
        permanent_memories: vec![],
        summary_memories: vec![],
        active_story_state: None,
        recent_context: vec![],
    };
    let lifecycle = crate::services::state_machine::EventLifecycleState {
        status: "DORMANT".into(),
        active_event_key: None,
        phase: None,
        locked_action_ids: vec![],
        cooldown_until: None,
    };
    let stored_template = "候选={{allowedActions}}\n所选={{selectedAction}}";
    for selected in [None, Some(&legacy)] {
        let variables = build_narrative_variables(
            &context(),
            None,
            "CHOICE",
            "核对当前工具",
            &mixed_actions,
            selected,
            Some("FREE_ROAM"),
            &lifecycle,
            &memory,
            "",
            "",
            Value::Null,
            Value::Null,
            None,
        );
        assert_eq!(variables["allowedActions"], expected);
        assert_eq!(
            variables["selectedAction"],
            selected
                .map(RuntimeResolvedAction::to_prompt_value)
                .unwrap_or(Value::Null)
        );
        let rendered = crate::llm::render_template(stored_template, &variables);
        let mut prepared = PreparedWorldRuntimeSkill {
            world_skill_pack_id: 9,
            world_skill_module_key: "NARRATIVE_WRITER".into(),
            world_skill_module_version_id: 19,
            skill_key: "manual.narrative".into(),
            skill_version: 3,
            rendered_system_prompt: "按我的文字风格叙述。".into(),
            rendered_user_prompt: rendered.clone(),
            params: None,
            selected_model: None,
            generated_from_meta_skill_key: None,
            generated_from_meta_skill_version: None,
        };
        let projection = writer_context::project_writer(&mut prepared, &variables);
        let receipt = projection.receipt;
        assert!(projection.grounding_context.is_none());
        assert_eq!(receipt["mode"], "CUSTOM_PROMPT");
        assert_eq!(prepared.rendered_user_prompt, rendered);
        assert_eq!(prepared.rendered_system_prompt, "按我的文字风格叙述。");
        assert_eq!(prepared.world_skill_module_version_id, 19);
        let (candidates, selected_text) = rendered.split_once("\n所选=").unwrap();
        assert!(!candidates.contains("find_38head"));
        assert!(!candidates.contains("38专用头"));
        assert_eq!(selected_text.contains("find_38head"), selected.is_some());
    }
    assert_eq!(
        stored_template,
        "候选={{allowedActions}}\n所选={{selectedAction}}"
    );
    assert_eq!(mixed_actions.last().unwrap().id, "find_38head");
    assert!(!legacy.allows_location_change());
}
