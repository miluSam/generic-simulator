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
        let projection = writer_context::project_writer(&mut prepared, &variables).unwrap();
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

fn graph_rows(db: &Connection) -> Vec<Vec<Vec<rusqlite::types::Value>>> {
    [
        "SimulationEntity",
        "SimulationRelation",
        "SimulationEntityState",
    ]
    .into_iter()
    .map(|table| {
        let mut statement = db
            .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
            .unwrap();
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |row| {
                (0..columns).map(|column| row.get(column)).collect()
            })
            .unwrap()
            .collect::<Result<Vec<Vec<rusqlite::types::Value>>, _>>()
            .unwrap();
        rows
    })
    .collect()
}

#[test]
fn not_executed_commit_preserves_graph_provenance_summaries_and_earned_evidence() {
    let (mut db, mut resolver) = fixture();
    let location = location_key("值班台");
    let task_payload = json!({"progression":{"version":1,
        "objectives":[
            {"id":"prior","kind":"INSPECT","targetKey":location,"description":"已完成的调查"},
            {"id":"next","kind":"INSPECT","targetKey":location,"description":"核对下一项记录"}],
        "completedObjectiveIds":["prior"],
        "objectiveEvidence":{"prior":{"kind":"INSPECT","targetKey":location,
            "sourceNodeId":1,"evidence":{"source":"ACTION","actionId":"prior-inspect","text":"原调查记录"}}}
    }});
    db.execute("UPDATE SimulationEntity SET status='IN_PROGRESS',summary='原调查结局摘要',payload=?1 WHERE entityType='TASK'", [task_payload.to_string()]).unwrap();
    db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload,sourceNodeId) VALUES(1,1,'ITEM','meter','诊断仪','AVAILABLE','{\"quantity\":1,\"attributes\":{\"spec\":\"MR-3\"}}',1)", []).unwrap();
    db.execute("INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload,sourceNodeId) SELECT 1,1,a.id,i.id,'ACTOR_OWNS_ITEM','ACTIVE','{\"sourceNodeId\":1}',1 FROM SimulationEntity a,SimulationEntity i WHERE a.entityKey='actor-7' AND i.entityKey='meter'", []).unwrap();
    db.execute("UPDATE SimulationRelation SET payload='{\"summary\":\"调查发现与结局必须保留\",\"sourceNodeId\":1}' WHERE relationType='LOCATION_HOSTS_TASK'", []).unwrap();
    db.execute("INSERT INTO SimulationState(worldbookId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,'值班台','核对记录','晚班','{}','{\"battery\":12}')", []).unwrap();
    // Include other scopes in the full-row snapshot; a no-op must not touch them either.
    sync_narrative_state_entities(
        &db,
        1,
        2,
        3,
        7,
        "学徒",
        "值班台",
        "其他分支任务",
        "旧行动",
        "其他分支摘要",
    )
    .unwrap();
    sync_narrative_state_entities(
        &db,
        2,
        1,
        4,
        8,
        "访客",
        "入口",
        "其他世界任务",
        "旧行动",
        "其他世界摘要",
    )
    .unwrap();
    resolver.entities = load_entities(&db, 1, 1).unwrap();
    resolver.relations = load_relations(&db, 1, 1).unwrap();
    let before = graph_rows(&db);
    let effects = crate::services::action_effects::prepare_action_effects(&resolver, None).unwrap();
    assert!(effects.changes.is_empty());
    let fallback = crate::services::narrative_mechanics::safe_local_fallback(
        None,
        &effects,
        "值班台",
        "核对记录",
        "晚班",
        false,
    )
    .unwrap();
    let draft = parse_narrative_draft(fallback.clone(), &context());
    let mut story = prepare_story_progression(
        &resolver,
        &StoryTurnEvidence {
            selected_action: None,
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: &draft.prose,
            destination_location_key: None,
        },
    )
    .unwrap();
    assert!(story.changes.is_empty());
    assert!(story.next_task_name.is_none());
    assert_eq!(story.current_objective.as_deref(), Some("核对下一项记录"));
    assert_eq!(story.state_proposal, json!({"entities":[],"relations":[]}));

    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let planning = json!({"outcome":"NOT_EXECUTED","mechanicalFallback":fallback["mechanicalFallback"],"objectiveEvidence":[]});
    tx.execute("INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,status,planningData) VALUES(2,1,1,'DIALOGUE','DIALOGUE','COMPLETED',?1)", [planning.to_string()]).unwrap();
    tx.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose) VALUES(2,?1)",
        [&draft.prose],
    )
    .unwrap();
    tx.execute("INSERT INTO SimulationState(worldbookId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) SELECT worldbookId,branchId,currentScene,currentTask,currentTime,globalState,resourceState FROM SimulationState WHERE worldbookId=1 AND branchId=1 ORDER BY id DESC LIMIT 1", []).unwrap();
    sync_turn_graph(
        &tx,
        1,
        1,
        2,
        7,
        "学徒",
        &draft,
        "安静听一会儿",
        false,
        true,
        None,
    )
    .unwrap();
    finalize_story_progression_source(&mut story, 2).unwrap();
    for proposal in [
        &effects.state_proposal,
        &fallback["stateProposal"],
        &story.state_proposal,
    ] {
        let applied = apply_state_change_proposal(&tx, 1, 1, 2, None, proposal).unwrap();
        assert!(applied.rejected.is_empty());
        assert_eq!(
            applied.entities_created
                + applied.entities_updated
                + applied.relations_created
                + applied.relations_removed,
            0
        );
    }
    tx.execute("INSERT INTO LlmCallLog(worldbookId,branchId,modelName,providerName,skill,response,inputTokens,outputTokens) VALUES(1,1,'local-mechanical-fallback','local','本地未执行回退',?1,0,0)", [fallback.to_string()]).unwrap();
    tx.commit().unwrap();

    assert_eq!(graph_rows(&db), before);
    assert_eq!(db.query_row("SELECT payload FROM SimulationEntity WHERE worldbookId=1 AND branchId=1 AND entityType='TASK'", [], |r| r.get::<_, String>(0)).unwrap(), task_payload.to_string());
    assert_eq!(db.query_row("SELECT resourceState FROM SimulationState WHERE worldbookId=1 AND branchId=1 ORDER BY id DESC LIMIT 1", [], |r| r.get::<_, String>(0)).unwrap(), "{\"battery\":12}");
    assert_eq!(
        db.query_row(
            "SELECT json_extract(planningData,'$.outcome') FROM NarrativeNode WHERE id=2",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "NOT_EXECUTED"
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM SimulationState WHERE worldbookId=1 AND branchId=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
}

#[test]
fn completed_turn_syncs_graph_but_item_record_lookup_preserves_it() {
    let (db, _) = fixture();
    let draft = parse_narrative_draft(
        json!({"prose":"你核对了眼前的记录。","summary":"正常获准行动摘要"}),
        &context(),
    );
    let before = graph_rows(&db);
    sync_turn_graph(
        &db,
        1,
        1,
        2,
        7,
        "学徒",
        &draft,
        "查看物品资料",
        true,
        false,
        None,
    )
    .unwrap();
    assert_eq!(graph_rows(&db), before);
    sync_turn_graph(
        &db,
        1,
        1,
        2,
        7,
        "学徒",
        &draft,
        "核对记录",
        false,
        false,
        None,
    )
    .unwrap();
    assert_ne!(graph_rows(&db), before);
    let relation: (i64, String) = db.query_row("SELECT sourceNodeId,json_extract(payload,'$.summary') FROM SimulationRelation WHERE worldbookId=1 AND branchId=1 AND relationType='LOCATION_HOSTS_TASK'", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(relation, (2, "正常获准行动摘要".into()));
}

#[test]
fn completed_free_input_saves_narrative_without_rewriting_graph_or_snapshots() {
    let (mut db, mut resolver) = fixture();
    let location = location_key("值班台");
    let task_payload = json!({"progression":{"version":1,
        "objectives":[{"id":"prior","kind":"INSPECT","targetKey":location,"description":"先前调查"},
            {"id":"next","kind":"INSPECT","targetKey":location,"description":"后续核对"}],
        "completedObjectiveIds":["prior"],
        "objectiveEvidence":{"prior":{"kind":"INSPECT","targetKey":location,"sourceNodeId":1,
            "evidence":{"source":"ACTION","actionId":"prior","text":"已保存的调查记录"}}}}
    });
    db.execute("UPDATE SimulationEntity SET status='IN_PROGRESS',summary='原任务摘要',payload=?1 WHERE entityType='TASK'", [task_payload.to_string()]).unwrap();
    db.execute("UPDATE SimulationRelation SET payload=?1,sourceNodeId=1 WHERE relationType IN ('ACTOR_FOCUS_ON','LOCATION_HOSTS_TASK')", [json!({"summary":"原发现记录","sourceNodeId":1}).to_string()]).unwrap();
    sync_narrative_state_entities(
        &db,
        1,
        2,
        5,
        7,
        "学徒",
        "其他分支",
        "旧任务",
        "旧行动",
        "其他分支摘要",
    )
    .unwrap();
    resolver.entities = load_entities(&db, 1, 1).unwrap();
    resolver.relations = load_relations(&db, 1, 1).unwrap();
    let actions = resolve_dynamic_actions(&resolver);
    let free = actions
        .iter()
        .find(|action| action.is_free_input_entry())
        .unwrap();
    let effects =
        crate::services::action_effects::prepare_action_effects(&resolver, Some(free)).unwrap();
    let original = context();
    let draft = enforce_draft_action_guardrails(
        parse_narrative_draft(
            json!({
                "prose":"你静静听着周围的细微声响。", "summary":"在原地聆听", "currentTime":"片刻后"
            }),
            &original,
        ),
        &original,
        Some(free),
        None,
    );
    let mut story = prepare_story_progression(
        &resolver,
        &StoryTurnEvidence {
            selected_action: Some(free),
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: &draft.prose,
            destination_location_key: None,
        },
    )
    .unwrap();
    let before = graph_rows(&db);
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    tx.execute("INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,status,planningData,inputText) VALUES(2,1,1,'DIALOGUE','DIALOGUE','COMPLETED','{\"outcome\":\"COMPLETED\"}','我静静地听一会儿周围的声音。')", []).unwrap();
    tx.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose) VALUES(2,?1)",
        [&draft.prose],
    )
    .unwrap();
    tx.execute("INSERT INTO SimulationState(worldbookId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,?1,?2,?3,'{}','{\"battery\":12}')", params![draft.current_scene,draft.current_task,draft.current_time]).unwrap();
    sync_turn_graph(
        &tx,
        1,
        1,
        2,
        7,
        "学徒",
        &draft,
        "我静静地听一会儿周围的声音。",
        false,
        false,
        Some(&FreeInputGraphGuard {
            context: &original,
            selected_action: Some(free),
            effects: &effects,
            story: &story,
            existing_turn: true,
            npc_interaction: false,
            continuation: false,
        }),
    )
    .unwrap();
    finalize_story_progression_source(&mut story, 2).unwrap();
    for proposal in [&effects.state_proposal, &story.state_proposal] {
        let applied = apply_state_change_proposal(&tx, 1, 1, 2, None, proposal).unwrap();
        assert!(applied.rejected.is_empty());
        assert_eq!(
            applied.entities_created
                + applied.entities_updated
                + applied.relations_created
                + applied.relations_removed,
            0
        );
    }
    tx.execute("INSERT INTO LlmCallLog(worldbookId,branchId,modelName,providerName,skill,response) VALUES(1,1,'mock-writer','test','写作资料',?1)", [&draft.prose]).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        graph_rows(&db),
        before,
        "all scoped and other-branch entities, relations and entity snapshots stay identical"
    );
    assert_eq!(
        db.query_row(
            "SELECT prose FROM NarrativeSegment WHERE nodeId=2",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        draft.prose
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(story.changes.is_empty());

    // The same graph guard must not suppress a real, explicitly bound action.
    let bound = actions
        .iter()
        .find(|action| {
            action.availability.available
                && action.intent == "observe"
                && !action.is_free_input_entry()
        })
        .unwrap();
    sync_turn_graph(
        &db,
        1,
        1,
        3,
        7,
        "学徒",
        &draft,
        "观察当前地点",
        false,
        false,
        Some(&FreeInputGraphGuard {
            context: &original,
            selected_action: Some(bound),
            effects: &effects,
            story: &story,
            existing_turn: true,
            npc_interaction: false,
            continuation: false,
        }),
    )
    .unwrap();
    assert_ne!(graph_rows(&db), before);
    let source:i64 = db.query_row("SELECT sourceNodeId FROM SimulationRelation WHERE worldbookId=1 AND branchId=1 AND relationType='LOCATION_HOSTS_TASK'", [], |row|row.get(0)).unwrap();
    assert_eq!(source, 3);
}

#[test]
fn free_input_graph_preservation_requires_local_no_change_contract() {
    let (_, resolver) = fixture();
    let free = resolve_dynamic_actions(&resolver)
        .into_iter()
        .find(|action| action.is_free_input_entry())
        .unwrap();
    let original = context();
    let draft = parse_narrative_draft(
        json!({"prose":"听着周围声音。","summary":"原地聆听"}),
        &original,
    );
    let effects = crate::services::action_effects::ActionEffectPlan::default();
    let story = local_item_record::unchanged_story();
    let guard = |existing_turn, npc_interaction, continuation| FreeInputGraphGuard {
        context: &original,
        selected_action: Some(&free),
        effects: &effects,
        story: &story,
        existing_turn,
        npc_interaction,
        continuation,
    };
    assert!(guard(true, false, false).preserves_graph(&draft));
    for (existing, npc, continuation) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        assert!(!guard(existing, npc, continuation).preserves_graph(&draft));
    }
    let mut changed = parse_narrative_draft(json!({"prose":"新场景","summary":"移动"}), &original);
    changed.current_scene = "走廊".into();
    assert!(!guard(true, false, false).preserves_graph(&changed));
    changed.current_scene = original.current_scene.clone();
    changed.current_task = "下一任务".into();
    assert!(!guard(true, false, false).preserves_graph(&changed));
    let mut costed = effects.clone();
    costed
        .changes
        .push(crate::services::action_effects::ActionEffectChange {
            kind: "RESOURCE_CONSUMED".into(),
            entity_key: "actor-7".into(),
            label: "电量减少".into(),
            before: json!(12),
            after: json!(11),
            source: json!({"actionId":free.id}),
        });
    let mut with_cost = guard(true, false, false);
    with_cost.effects = &costed;
    assert!(!with_cost.preserves_graph(&draft));
    let mut story = local_item_record::unchanged_story();
    story.state_proposal = json!({"entities":[{"entityKey":"existing-task"}],"relations":[]});
    let mut with_story = guard(true, false, false);
    with_story.story = &story;
    assert!(!with_story.preserves_graph(&draft));
    story.state_proposal = json!({"entities":[],"relations":[]});
    story.next_task_name = Some("已获准下一任务".into());
    let mut with_story = guard(true, false, false);
    with_story.story = &story;
    assert!(!with_story.preserves_graph(&draft));
}
