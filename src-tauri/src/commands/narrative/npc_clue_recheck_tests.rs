use super::*;

const REPLY: &str = "老人说：‘柜子里有那份交接记录。只是记录，我没有核实事情是否发生。’";

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch(r#"
      INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'镇','TEMPLATE_JSON','{}',1),(2,'别处','TEMPLATE_JSON','{}',3);
      INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'镇','TEMPLATE_JSON','{}');
      INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(1,1,'main','主线',10),(2,1,'other','另线',NULL),(3,2,'main','别处',NULL);
      INSERT INTO Actor(id,worldbookId,name,isPlayable,profile) VALUES(1,1,'玩家',1,'{}');
      INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,planningData) VALUES(10,1,1,1,1,'NARRATIVE','CHOICE','COMPLETED','{}');
      INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,1,'店内','询问记录','','{"world":"unchanged"}','{"battery":20}');
      INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,summary,payload) VALUES
        (1,1,1,'ACTOR','actor-1','玩家','ACTIVE','原人物摘要','{"isPlayable":true,"attributes":{"energy":5}}'),
        (2,1,1,'ACTOR','npc','老人','ACTIVE','原NPC摘要','{"isPlayable":false,"knownFacts":["柜子里有交接记录，但没有核实事情是否发生。"],"npcState":{"anger":21,"interactionCount":2}}'),
        (3,1,1,'LOCATION','shop','店内','ACTIVE','原地点摘要','{"description":"安静的店内。"}'),
        (4,1,1,'TASK','ask','询问记录','ACTIVE','原任务摘要','{}'),
        (5,1,1,'TASK','inspect','检查柜子','LOCKED','后续任务','{}'),
        (6,1,1,'LOCATION','back','后间','LOCKED','后间','{"unlocked":false}');
      INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload,sourceNodeId) VALUES
        (1,1,1,3,'ACTOR_AT','ACTIVE','{}',10),(1,1,2,3,'ACTOR_AT','ACTIVE','{}',10),
        (1,1,1,4,'ACTOR_FOCUS_ON','ACTIVE','{}',10),
        (1,1,2,1,'ACTOR_RELATION','ACTIVE','{"npcRelationship":{"trust":38,"apologyCount":2}}',10),
        (1,1,3,6,'LOCATION_CONNECTS','ACTIVE','{}',10);
    "#).unwrap();
    let payload = json!({"source":"original","custom":{"keep":true},"progression":{"version":1,
       "objectives":[{"id":"ask-record","kind":"TALK","targetKey":"npc","description":"向老人询问交接记录","requiredReplyText":"交接记录"}],
       "completedObjectiveIds":[],"objectiveEvidence":{},"unlockLocationKeys":["back"],"nextTaskKey":"inspect"}});
    db.execute(
        "UPDATE SimulationEntity SET payload=?1 WHERE id=4",
        [payload.to_string()],
    )
    .unwrap();
    db.execute("UPDATE SimulationEntity SET payload=?1 WHERE id=5",[json!({"progression":{"version":1,"objectives":[{"id":"inspect","kind":"INSPECT","targetKey":"back","description":"查看柜子"}],"completedObjectiveIds":[]}}).to_string()]).unwrap();
    db.execute("INSERT INTO SimulationEntityState(entityId,worldbookId,branchId,nodeId,stateKind,stateLabel,payload) VALUES(4,1,1,10,'TASK_RUNTIME','原目标',?1)",[payload.to_string()]).unwrap();
    db.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose) VALUES(10,?1)",
        [REPLY],
    )
    .unwrap();
    let memory = json!({"version":1,"worldbookId":1,"branchId":1,"sourceNodeId":10,"ownerEntityKey":"npc","speakerEntityKey":"actor-1",
        "npcReply":{"kind":"NPC_UTTERANCE","text":REPLY,"isWorldFact":false},"playerUtterance":{"text":"交接记录在哪里？","isWorldFact":false},"private":"不应作为API资料输出"});
    db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,nodeId,actorId,type,memoryKey,content) VALUES(1,1,10,1,'NPC_EPISODE','npc:10',?1)",[memory.to_string()]).unwrap();
    let schema = get_world_state_schema(&db, 1).unwrap();
    let context = RuntimeActionResolverContext {
        entities: load_entities(&db, 1, 1).unwrap(),
        relations: load_relations(&db, 1, 1).unwrap(),
        player_entity_key: "actor-1".into(),
        current_scene: "店内".into(),
        current_task: "询问记录".into(),
        known_regions: vec![],
        property_schemas: crate::services::world_properties::schema_map(&schema.entity_types)
            .unwrap(),
        transition_rules: schema.transition_rules,
    };
    let action = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|a| pending_npc_clue_request(&context, Some(a), REPLY).is_some())
        .unwrap();
    let request = pending_npc_clue_request(&context, Some(&action), REPLY).unwrap();
    let planning = json!({"outcome":"COMPLETED","selectedActionId":action.id,"npcCluePending":{"version":1,"request":request,"action":action.to_prompt_value(),"status":"UNAVAILABLE"}});
    db.execute(
        "UPDATE NarrativeNode SET planningData=?1 WHERE id=10",
        [planning.to_string()],
    )
    .unwrap();
    db
}

fn input(stored: &Stored) -> NpcClueRecheckInput {
    NpcClueRecheckInput {
        worldbook_id: 1,
        branch_id: 1,
        source_node_id: 10,
        expected_head_node_id: stored.head,
        revision: revision(stored),
    }
}
fn decision(stored: &Stored, p: f64) -> NpcClueDecision {
    NpcClueDecision {
        request: stored.request.clone(),
        probability: p,
        model: "actual-review-model".into(),
    }
}
fn call(db: &Connection) -> i64 {
    db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,skillVersion,modelName,skill,response) VALUES(1,1,1,'NPC_CLUE_RECHECK','npc.clue.chat',1,'actual-review-model','prompt','{\"disclosed\":0.96}')",[]).unwrap();
    db.last_insert_rowid()
}
fn unchanged(db: &Connection) -> Value {
    json!({"actors":rows(db,"SELECT json_object('id',id,'payload',payload,'summary',summary,'source',sourceNodeId,'updatedAt',updatedAt) FROM SimulationEntity WHERE worldbookId=?1 AND branchId=?2 AND entityType='ACTOR' ORDER BY id",1,1).unwrap(),
        "relations":rows(db,"SELECT json_object('id',id,'status',status,'payload',payload,'source',sourceNodeId,'updatedAt',updatedAt) FROM SimulationRelation WHERE worldbookId=?1 AND branchId=?2 AND relationType IN ('ACTOR_RELATION','ACTOR_AT') ORDER BY id",1,1).unwrap(),
        "memory":rows(db,"SELECT json_object('id',id,'content',content,'node',nodeId,'updatedAt',updatedAt) FROM MemoryEntry WHERE worldbookId=?1 AND branchId=?2 ORDER BY id",1,1).unwrap()})
}

fn save_test_schema(db: &Connection, schema: &crate::models::WorldStateSchemaDto) {
    db.execute("INSERT OR REPLACE INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(1,?1,?2,?3)",params![serde_json::to_string(&schema.entity_types).unwrap(),serde_json::to_string(&schema.relation_types).unwrap(),serde_json::to_string(&schema.transition_rules).unwrap()]).unwrap();
}

/// Save the exact receipt emitted by the real settlement service, then leave
/// the player unable to pay it again. No invented model cost is used here.
fn paid_dialogue_database() -> Connection {
    let db = database();
    let mut context = load(&db, 1, 1, 10).unwrap().context;
    let mut schema = get_world_state_schema(&db, 1).unwrap();
    schema
        .entity_types
        .iter_mut()
        .find(|e| e.key == "ACTOR")
        .unwrap()
        .payload_schema = Some(
        json!({"attributes":[{"key":"energy","name":"精力","type":"number","min":0,"max":10}]}),
    );
    let template = schema
        .transition_rules
        .action_templates
        .iter_mut()
        .find(|t| t.id == "talk_{targetKey}")
        .unwrap();
    template.effects = vec![serde_json::from_value(
        json!({"type":"CONSUME_RESOURCE","resource":"energy","amount":2}),
    )
    .unwrap()];
    save_test_schema(&db, &schema);
    context.property_schemas =
        crate::services::world_properties::schema_map(&schema.entity_types).unwrap();
    context.transition_rules = schema.transition_rules;
    context
        .entities
        .iter_mut()
        .find(|e| e.entity_key == "actor-1")
        .unwrap()
        .payload["attributes"]["energy"] = json!(2);
    let action = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|a| a.id == "talk_npc")
        .unwrap();
    assert!(action.availability.available);
    let effect =
        crate::services::action_effects::prepare_action_effects(&context, Some(&action)).unwrap();
    assert_eq!(effect.changes[0].before, 2);
    assert_eq!(effect.changes[0].after, 0);
    let request = pending_npc_clue_request(&context, Some(&action), REPLY).unwrap();
    let planning = json!({"outcome":"COMPLETED","selectedActionId":action.id,"actionEffects":effect.changes,
        "npcCluePending":{"version":1,"request":request,"action":action.to_prompt_value(),"status":"UNAVAILABLE"}});
    db.execute(
        "UPDATE NarrativeNode SET planningData=?1 WHERE id=10",
        [planning.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE SimulationEntity SET payload=json_set(payload,'$.attributes.energy',0) WHERE id=1",
        [],
    )
    .unwrap();
    db
}

#[test]
fn recheck_paid_dialogue_cost_requires_exact_local_receipt_and_never_pays_twice() {
    let mut db = paid_dialogue_database();
    let stored = load(&db, 1, 1, 10).unwrap();
    let before = unchanged(&db);
    let call_id = call(&db);
    commit(
        &mut db,
        &input(&stored),
        &decision(&stored, 0.96),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    assert_eq!(unchanged(&db), before);
    assert_eq!(
        db.query_row(
            "SELECT json_extract(payload,'$.attributes.energy') FROM SimulationEntity WHERE id=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    for path in [
        "$.actionEffects[0].entityKey",
        "$.actionEffects[0].source.templateId",
        "$.actionEffects[0].source.propertyKey",
        "$.actionEffects[0].source.effectIndex",
        "$.actionEffects[0].before",
    ] {
        let db = paid_dialogue_database();
        db.execute(
            "UPDATE NarrativeNode SET planningData=json_remove(planningData,?1) WHERE id=10",
            [path],
        )
        .unwrap();
        assert!(
            load(&db, 1, 1, 10).is_err(),
            "missing receipt binding {path}"
        );
    }
    let db = paid_dialogue_database();
    db.execute("UPDATE NarrativeNode SET planningData=json_remove(planningData,'$.actionEffects') WHERE id=10",[]).unwrap();
    assert!(load(&db, 1, 1, 10).is_err());
}

#[test]
fn recheck_paid_cost_does_not_waive_independent_resource_or_present_location_gate() {
    let db = paid_dialogue_database();
    let mut schema = get_world_state_schema(&db, 1).unwrap();
    schema
        .transition_rules
        .action_templates
        .iter_mut()
        .find(|t| t.id == "talk_{targetKey}")
        .unwrap()
        .preconditions
        .push(
            serde_json::from_value(
                json!({"type":"PLAYER_RESOURCE_GTE","resource":"energy","value":3}),
            )
            .unwrap(),
        );
    save_test_schema(&db, &schema);
    assert!(
        load(&db, 1, 1, 10).is_err(),
        "independent resource requirement is still checked now"
    );
    let db = paid_dialogue_database();
    db.execute("UPDATE SimulationRelation SET toEntityId=6 WHERE fromEntityId=2 AND relationType='ACTOR_AT'",[]).unwrap();
    assert!(
        load(&db, 1, 1, 10).is_err(),
        "a cost receipt never waives presence"
    );
}

#[test]
fn recheck_last_talk_preserves_original_reply_and_new_chapter_completion_source() {
    use crate::services::story_progression::{
        completed_story_resolution, finalize_story_progression_source, prepare_story_progression,
        sanitize_story_payload, StoryTurnEvidence,
    };
    let mut db = database();
    let mut context = load(&db, 1, 1, 10).unwrap().context;
    let task = context
        .entities
        .iter_mut()
        .find(|e| e.entity_key == "ask")
        .unwrap();
    let talk = task.payload["progression"]["objectives"][0].clone();
    task.payload["progression"]["chapter"] = json!({"question":"记录还留下什么？","resolution":"纸页留下柜子编号，老人的话仍是人物说法。","nextHook":"以后核对记录内容。"});
    task.payload["progression"]["objectives"] = json!([
        {"id":"look","kind":"INSPECT","targetKey":"shop","description":"查看纸页","authoredFinding":{"id":"page","title":"纸页","content":"纸页上写着柜子编号，签名栏留白。"}},talk]);
    let inspect = resolve_dynamic_actions(&context)
        .into_iter()
        .find(|a| {
            a.target_location_key.as_deref() == Some("shop") && a.intent == "inspect_location"
        })
        .unwrap();
    let mut found = prepare_story_progression(
        &context,
        &StoryTurnEvidence {
            selected_action: Some(&inspect),
            npc_reply: None,
            npc_clue_decision: None,
            narrative_prose: "查看纸页。",
            destination_location_key: None,
        },
    )
    .unwrap();
    finalize_story_progression_source(&mut found, 9).unwrap();
    db.execute("INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status) VALUES(9,1,1,1,1,'NARRATIVE','CHOICE','COMPLETED')",[]).unwrap();
    db.execute("UPDATE NarrativeNode SET parentId=9 WHERE id=10", [])
        .unwrap();
    let applied =
        apply_state_change_proposal(&db, 1, 1, 9, Some(1), &found.state_proposal).unwrap();
    assert!(applied.rejected.is_empty());
    db.execute("UPDATE SimulationEntityState SET payload=(SELECT payload FROM SimulationEntity WHERE id=4) WHERE entityId=4 AND nodeId=10",[]).unwrap();
    let stored = load(&db, 1, 1, 10).unwrap();
    let before = unchanged(&db);
    let call_id = call(&db);
    let result = commit(
        &mut db,
        &input(&stored),
        &decision(&stored, 0.96),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    let payload = parse(
        &db.query_row("SELECT payload FROM SimulationEntity WHERE id=4", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
    )
    .unwrap();
    let resolution = completed_story_resolution(&payload).unwrap();
    assert_eq!(resolution["sourceNodeId"], result.node_id.unwrap());
    assert_eq!(
        payload["progression"]["objectiveEvidence"]["ask-record"]["sourceNodeId"],
        10
    );
    assert_eq!(
        payload["progression"]["confirmedFindings"][0]["sourceNodeId"],
        9
    );
    assert_eq!(
        sanitize_story_payload(&payload)["progression"]["chapterResolution"],
        resolution
    );
    assert_eq!(unchanged(&db), before);
    for path in [
        "/progression/objectiveEvidence/ask-record/recheck/reviewCallId",
        "/progression/objectiveEvidence/ask-record/recheck/originalDialogueNodeId",
        "/progression/objectiveEvidence/ask-record/recheck/verificationNodeId",
        "/progression/objectiveEvidence/ask-record/evidence/claimScope",
        "/progression/objectiveEvidence/ask-record/targetKey",
    ] {
        let mut invalid = payload.clone();
        *invalid.pointer_mut(path).unwrap() = Value::Null;
        assert!(
            completed_story_resolution(&invalid).is_none(),
            "invalid dual source {path}"
        );
    }
}

#[test]
fn recheck_keeps_full_long_reply_and_source_tail_without_replaying_dialogue() {
    let mut db = database();
    let reply = format!(
        "{}但这仅是柜中当天的记录，我不能保证事实确实发生，也不保证别的日期如此。",
        "柜子里有交接记录。".repeat(480)
    );
    assert!(reply.chars().count() > 4000 && reply.chars().count() < 8000);
    db.execute(
        "UPDATE NarrativeSegment SET prose=?1 WHERE nodeId=10",
        [&reply],
    )
    .unwrap();
    db.execute("UPDATE MemoryEntry SET content=json_set(content,'$.npcReply.text',?1) WHERE type='NPC_EPISODE'", [&reply]).unwrap();
    db.execute("UPDATE NarrativeNode SET planningData=json_set(planningData,'$.npcCluePending.request.npcReply',?1) WHERE id=10", [&reply]).unwrap();
    let stored = load(&db, 1, 1, 10).unwrap();
    assert_eq!(stored.request.npc_reply, reply);
    let before = unchanged(&db);
    let call_id = call(&db);
    let result = commit(
        &mut db,
        &input(&stored),
        &decision(&stored, 0.96),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    assert_eq!(unchanged(&db), before);
    let payload = parse(
        &db.query_row("SELECT payload FROM SimulationEntity WHERE id=4", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
    )
    .unwrap();
    let record = &payload["progression"]["objectiveEvidence"]["ask-record"];
    assert_eq!(record["sourceNodeId"], 10);
    assert_eq!(
        record["recheck"]["verificationNodeId"],
        result.node_id.unwrap()
    );
    assert_eq!(record["evidence"]["text"], reply);
    assert_eq!(
        record["evidence"]["textCoverage"]["storedChars"],
        reply.chars().count()
    );
    let source =
        super::super::journal_source::load_task_objective_source(&db, 1, 1, "ask", "ask-record")
            .unwrap();
    assert_eq!(source.evidence_text, reply);
    assert_eq!(source.npc_reply.as_deref(), Some(reply.as_str()));
    assert_eq!(source.source_node_id, 10);
}

#[test]
fn recheck_commits_only_goal_progress_with_original_dialogue_source_and_no_replay() {
    let mut db = database();
    let stored = load(&db, 1, 1, 10).unwrap();
    let before = unchanged(&db);
    let request = input(&stored);
    let call_id = call(&db);
    let result = commit(
        &mut db,
        &request,
        &decision(&stored, 0.96),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    let node = result.node_id.unwrap();
    assert_eq!(result.status, "CONFIRMED");
    assert!(node > 10);
    assert_eq!(unchanged(&db), before);
    let payload: Value = parse(
        &db.query_row("SELECT payload FROM SimulationEntity WHERE id=4", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(payload["custom"]["keep"], true);
    assert_eq!(payload["source"], "original");
    let evidence = &payload["progression"]["objectiveEvidence"]["ask-record"];
    assert_eq!(evidence["sourceNodeId"], 10);
    assert_eq!(evidence["recheck"]["verificationNodeId"], node);
    assert_eq!(evidence["recheck"]["reviewCallId"], call_id);
    assert_eq!(evidence["evidence"]["anchorMatch"]["probability"], 0.96);
    assert_eq!(
        db.query_row("SELECT status FROM SimulationEntity WHERE id=5", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
        "ACTIVE"
    );
    assert_eq!(
        db.query_row(
            "SELECT json_extract(payload,'$.unlocked') FROM SimulationEntity WHERE id=6",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap(),
        true
    );
    let status:(String,String,String)=db.query_row("SELECT currentTask,currentTime,resourceState FROM SimulationState ORDER BY id DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(
        status,
        ("检查柜子".into(), "".into(), "{\"battery\":20}".into())
    );
    let source =
        super::super::journal_source::load_task_objective_source(&db, 1, 1, "ask", "ask-record")
            .unwrap();
    assert_eq!(source.source_node_id, 10);
    assert_eq!(source.text.as_deref(), Some(REPLY));
    assert_eq!(source.npc_reply.as_deref(), Some(REPLY));
    assert_eq!(
        source.source_kind,
        crate::models::TaskObjectiveSourceKind::BranchNode
    );
    assert!(commit(
        &mut db,
        &request,
        &decision(&stored, 0.96),
        call_id,
        &stored.baseline
    )
    .is_err());
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM NarrativeNode WHERE nodeType='NPC_CLUE_RECHECK'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn uncertain_or_changed_full_binding_cannot_create_a_recovery_node() {
    for variant in 0..5 {
        let mut db = database();
        let stored = load(&db, 1, 1, 10).unwrap();
        let request = input(&stored);
        let mut judgment = decision(&stored, 0.84);
        let call_id = call(&db);
        match variant {
            0 => {}
            1 => {
                judgment.probability = 0.99;
                judgment.request.npc_reply.push_str("不同原话");
            }
            2 => {
                judgment.probability = 0.99;
                db.execute(
                    "UPDATE SimulationEntity SET summary='并发修改' WHERE id=2",
                    [],
                )
                .unwrap();
            }
            3 => {
                judgment.probability = 0.99;
                db.execute("UPDATE WorldbookVersion SET rules='新规则' WHERE id=1", [])
                    .unwrap();
            }
            _ => {
                judgment.probability = 0.99;
                db.execute("UPDATE NarrativeBranch SET headNodeId=NULL WHERE id=1", [])
                    .unwrap();
            }
        }
        let before = unchanged(&db);
        assert!(commit(&mut db, &request, &judgment, call_id, &stored.baseline).is_err());
        assert_eq!(unchanged(&db), before);
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM NarrativeNode", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}

#[test]
fn legacy_requires_exact_unique_request_and_task_snapshot_not_log_recency() {
    let db = database();
    let stored = load(&db, 1, 1, 10).unwrap();
    db.execute("UPDATE NarrativeNode SET planningData=json_remove(planningData,'$.npcCluePending') WHERE id=10",[]).unwrap();
    assert!(load(&db, 1, 1, 10).is_err());
    let prompt = format!(
        "{{\"disclosed\":{{}}}}\n\n{}",
        super::super::generation::npc_clue_decision::clue_state(&stored.request)
    );
    db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,skillVersion,modelName,skill,errorType) VALUES(1,1,1,'NPC_CLUE','npc.clue.jev',1,'jev',?1,'PROVIDER_CALL_FAILED')",[&prompt]).unwrap();
    assert_eq!(load(&db, 1, 1, 10).unwrap().request, stored.request);
    // A duplicate exact log is ambiguous even if its timestamp happens to be latest.
    db.execute("INSERT INTO LlmCallLog(worldbookId,worldbookVersionId,branchId,worldSkillModuleKey,skillKey,skillVersion,modelName,skill) VALUES(1,1,1,'NPC_CLUE','npc.clue.jev',1,'jev',?1)",[&prompt]).unwrap();
    assert!(load(&db, 1, 1, 10).is_err());
    db.execute(
        "DELETE FROM LlmCallLog WHERE id=(SELECT MAX(id) FROM LlmCallLog)",
        [],
    )
    .unwrap();
    db.execute("DELETE FROM SimulationEntityState", []).unwrap();
    assert!(load(&db, 1, 1, 10).is_err());
}

#[test]
fn different_owner_scope_fact_or_changed_source_is_not_recheckable() {
    for sql in [
        "UPDATE MemoryEntry SET content=json_set(content,'$.ownerEntityKey','actor-1')",
        "UPDATE MemoryEntry SET content=json_set(content,'$.branchId',2)",
        "UPDATE NarrativeSegment SET prose='改过的原文'",
        "UPDATE SimulationEntity SET payload=json_set(payload,'$.knownFacts',json('[\"交接记录在别处。\"]')) WHERE id=2",
        "UPDATE SimulationEntityState SET payload=json_set(payload,'$.progression.completedObjectiveIds',json('[\"ask-record\"]'))",
        "UPDATE SimulationRelation SET toEntityId=6 WHERE fromEntityId=2 AND relationType='ACTOR_AT'",
    ] {let db=database();db.execute(sql,[]).unwrap();assert!(load(&db,1,1,10).is_err(),"{sql}");}
    let db = database();
    assert!(load(&db, 2, 3, 10).is_err());
    assert!(load(&db, 1, 2, 10).is_err());
}

#[test]
fn recheck_source_requires_committed_review_node_and_log_in_same_scope() {
    let mut db = database();
    let stored = load(&db, 1, 1, 10).unwrap();
    let call_id = call(&db);
    let result = commit(
        &mut db,
        &input(&stored),
        &decision(&stored, 0.94),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    db.execute("UPDATE LlmCallLog SET branchId=2 WHERE id=?1", [call_id])
        .unwrap();
    let source =
        super::super::journal_source::load_task_objective_source(&db, 1, 1, "ask", "ask-record")
            .unwrap();
    assert_eq!(
        source.source_kind,
        crate::models::TaskObjectiveSourceKind::SavedExcerpt
    );
    assert_eq!(source.npc_reply.as_deref(), Some(REPLY));
    db.execute("UPDATE LlmCallLog SET branchId=1 WHERE id=?1", [call_id])
        .unwrap();
    db.execute("UPDATE NarrativeNode SET planningData=json_set(planningData,'$.npcClueRecheck.originalDialogueNodeId',999) WHERE id=?1",[result.node_id.unwrap()]).unwrap();
    let source =
        super::super::journal_source::load_task_objective_source(&db, 1, 1, "ask", "ask-record")
            .unwrap();
    assert_eq!(
        source.source_kind,
        crate::models::TaskObjectiveSourceKind::SavedExcerpt
    );
}

#[test]
fn frozen_head_recheck_uses_snapshot_not_ancestor_live_text_or_facts() {
    let mut db = database();
    let original = load(&db, 1, 1, 10).unwrap();
    let original_planning: Value = parse(
        &db.query_row(
            "SELECT planningData FROM NarrativeNode WHERE id=10",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap(),
    )
    .unwrap();
    let narrative = json!({"node":{"id":10,"worldbookId":1,"worldbookVersionId":1,"actorId":1,"nodeType":"NARRATIVE","mode":"CHOICE","status":"COMPLETED","inputText":null,"selectedChoice":null,"choiceSet":null,"planningData":original_planning,"stateDelta":null},"segment":{"prose":REPLY}});
    let entities = load_entities(&db, 1, 1).unwrap();
    let graph = json!({"entities":entities.iter().map(|e|json!({"entityType":e.entity_type,"entityKey":e.entity_key,"payload":e.payload})).collect::<Vec<_>>()});
    let memories =
        crate::commands::state_machine::branch::build_memory_snapshot(&db, 1, 1).unwrap();
    db.execute("INSERT INTO WorldbookSnapshot(id,worldbookId,branchId,sourceNodeId,title,narrativeSnapshot,graphSnapshot,memorySnapshot) VALUES(1,1,1,10,'冻结',?1,?2,?3)",params![narrative.to_string(),graph.to_string(),memories.to_string()]).unwrap();
    db.execute(
        "UPDATE NarrativeBranch SET sourceSnapshotId=1,headNodeId=20 WHERE id=2",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,planningData,idempotencyKey) SELECT 20,worldbookId,worldbookVersionId,2,actorId,nodeType,mode,status,planningData,'snapshot-restore:1:2:20' FROM NarrativeNode WHERE id=10",[]).unwrap();
    db.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose) VALUES(20,?1)",
        [REPLY],
    )
    .unwrap();
    crate::commands::state_machine::graph::clone_state_graph_to_branch(&db, 1, 1, 2).unwrap();
    crate::commands::state_machine::branch::restore_memory_snapshot_to_branch(
        &db,
        1,
        1,
        2,
        Some(&memories.to_string()),
    )
    .unwrap();
    db.execute("INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) SELECT worldbookId,worldbookVersionId,2,currentScene,currentTask,currentTime,globalState,resourceState FROM SimulationState WHERE branchId=1",[]).unwrap();
    db.execute("UPDATE Worldbook SET activeBranchId=2 WHERE id=1", [])
        .unwrap();
    // These ancestor changes must not be read as the frozen head's content.
    db.execute(
        "UPDATE NarrativeSegment SET prose='祖先后来修改的正文' WHERE nodeId=10",
        [],
    )
    .unwrap();
    db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.knownFacts',json('[\"后来编写的秘密\"]')) WHERE id=2",[]).unwrap();
    let stored = load(&db, 1, 2, 20).unwrap();
    assert_eq!(stored.request, original.request);
    assert_eq!(stored.baseline["canonicalDialogueNodeId"], 10);
    let request = NpcClueRecheckInput {
        worldbook_id: 1,
        branch_id: 2,
        source_node_id: 20,
        expected_head_node_id: 20,
        revision: revision(&stored),
    };
    let call_id = call(&db);
    db.execute("UPDATE LlmCallLog SET branchId=2 WHERE id=?1", [call_id])
        .unwrap();
    let result = commit(
        &mut db,
        &request,
        &decision(&stored, 0.95),
        call_id,
        &stored.baseline,
    )
    .unwrap();
    assert_eq!(result.status, "CONFIRMED");
    let source =
        super::super::journal_source::load_task_objective_source(&db, 1, 2, "ask", "ask-record")
            .unwrap();
    assert_eq!(source.source_node_id, 20);
    assert_eq!(source.text.as_deref(), Some(REPLY));
    assert_eq!(source.npc_reply.as_deref(), Some(REPLY));
    // The original task remained incomplete in its own timeline.
    assert_eq!(db.query_row("SELECT json_array_length(payload,'$.progression.completedObjectiveIds') FROM SimulationEntity WHERE id=4",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}

fn paths(dir: &std::path::Path) -> AppPaths {
    AppPaths {
        app_data_dir: dir.into(),
        database_path: dir.join("test.sqlite"),
        vector_dir: dir.join("v"),
        vector_model_dir: dir.join("m"),
        log_dir: dir.join("logs"),
        settings_path: dir.join("settings.json"),
        clean_uninstall_script_path: dir.join("unused.ps1"),
        encryption_key_path: dir.join("not-used.key"),
        legacy_database_path: None,
    }
}

fn http_once(status: u16, content: &str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body = if status == 200 {
        json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],"usage":{"prompt_tokens":101,"completion_tokens":12}}).to_string()
    } else {
        "private upstream text must not escape".to_string()
    };
    let handle = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let started = std::time::Instant::now();
        let (mut socket, _) = loop {
            if let Ok(socket) = listener.accept() {
                break socket;
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "one request expected"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut received = vec![];
        let mut chunk = [0u8; 4096];
        loop {
            let count = socket.read(&mut chunk).unwrap();
            assert!(count > 0);
            received.extend_from_slice(&chunk[..count]);
            if let Some(end) = received.windows(4).position(|b| b == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&received[..end]);
                let size = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap();
                if received.len() >= end + 4 + size {
                    break;
                }
            }
        }
        let wire=format!("HTTP/1.1 {status} Result\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
        socket.write_all(wire.as_bytes()).unwrap();
        drop(socket);
        std::thread::sleep(std::time::Duration::from_millis(80));
        assert!(listener.accept().is_err(), "must not retry or cascade");
        String::from_utf8(received).unwrap()
    });
    (format!("http://{addr}/v1"), handle)
}

#[test]
fn explicit_recheck_one_http_call_keeps_failed_or_uncertain_dialogue_and_audits_it() {
    tauri::async_runtime::block_on(async {
        for (status, raw, expected, error_type) in [
            (503, "", "UNAVAILABLE", Some("PROVIDER_CALL_FAILED")),
            (200, "bad json", "UNAVAILABLE", Some("MODEL_JSON_INVALID")),
            (200, "{\"disclosed\":0.84}", "NOT_CONFIRMED", None),
            (200, "{\"disclosed\":0.96}", "CONFIRMED", None),
        ] {
            let dir = std::env::temp_dir().join(format!(
                "yidian-clue-recheck-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let paths = paths(&dir);
            let fixture = database();
            fixture
                .execute("VACUUM INTO ?1", [paths.database_path.to_str().unwrap()])
                .unwrap();
            drop(fixture);
            let (url, server) = http_once(status, raw);
            let db = Connection::open(&paths.database_path).unwrap();
            db.execute("INSERT INTO ModelConfig(name,modelType,apiUrl,callMethod,networkMode,isActive,isDefaultChat) VALUES('mock','CHAT',?1,'openai-chat','DIRECT',1,1)",[url]).unwrap();
            let stored = load(&db, 1, 1, 10).unwrap();
            let before = unchanged(&db);
            let request = input(&stored);
            drop(db);
            let result = execute_recheck(&paths, request).await.unwrap();
            assert_eq!(result.status, expected);
            let wire = server.join().unwrap();
            assert!(wire.contains("requiredInformation"));
            assert!(!wire.contains("不应作为API资料输出"));
            let db = Connection::open(&paths.database_path).unwrap();
            assert_eq!(unchanged(&db), before);
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
            let (kind, response, tokens): (Option<String>, Option<String>, Option<i64>) = db
                .query_row(
                    "SELECT errorType,response,inputTokens FROM LlmCallLog",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(kind.as_deref(), error_type);
            if status == 200 {
                assert_eq!(response.as_deref(), Some(raw));
                assert_eq!(tokens, Some(101));
            } else {
                assert!(response.is_none());
                assert!(tokens.is_none());
            }
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM NarrativeNode", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                if expected == "CONFIRMED" { 2 } else { 1 }
            );
            let receipt = generation_status(
                &resolve_generation_scope(&paths.database_path, 1, Some(1)).unwrap(),
            );
            assert!(!receipt.running);
            if expected != "CONFIRMED" {
                assert_eq!(receipt.stage, crate::models::NarrativeGenerationStage::Idle);
                assert!(receipt.result_node_id.is_none());
            }
            drop(db);
            std::fs::remove_dir_all(dir).unwrap();
        }
    });
}
