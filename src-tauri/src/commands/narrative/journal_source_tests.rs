use super::*;
use serde_json::json;

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch(
        "INSERT INTO Worldbook(id,name,sourceType,rawDefinition) VALUES(1,'甲','TEMPLATE_JSON','{}'),(2,'乙','TEMPLATE_JSON','{}');
         INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(10,1,'main','主线'),(11,1,'other','另一线'),(12,1,'restored','读档'),(20,2,'main','异世界');
         INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name) VALUES
         (1,10,'ACTOR','npc','馆员'),(1,10,'LOCATION','archive','档案室'),
         (1,11,'ACTOR','npc','馆员'),(1,11,'LOCATION','archive','档案室'),
         (1,12,'ACTOR','npc','馆员'),(1,12,'LOCATION','archive','档案室'),
         (2,20,'ACTOR','npc','异世界馆员'),(2,20,'LOCATION','archive','异世界档案室');",
    ).unwrap();
    db
}

fn payload(kind: &str, node: i64, text: &str) -> Value {
    let target = if kind == "TALK" { "npc" } else { "archive" };
    let source = if kind == "TALK" {
        json!({"source":"NPC_REPLY","text":text.chars().take(4000).collect::<String>(),"claimScope":"NPC_SAID"})
    } else {
        json!({"source":"ACTION","actionId":"inspect","text":text.chars().take(4000).collect::<String>()})
    };
    json!({"progression":{"version":1,"objectives":[{"id":"goal","kind":kind,"targetKey":target,"requiredReplyText":"短标签"}],
        "completedObjectiveIds":["goal"],"objectiveEvidence":{"goal":{"objectiveId":"goal","kind":kind,"targetKey":target,"sourceNodeId":node,"evidence":source}}}})
}

fn save_task(db: &Connection, world: i64, branch: i64, payload: &Value) {
    db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(?1,?2,'TASK','task','检查档案','COMPLETED',?3)
                ON CONFLICT(worldbookId,branchId,entityType,entityKey) DO UPDATE SET payload=excluded.payload",
        params![world,branch,payload.to_string()]).unwrap();
}

fn planning(payload: &Value) -> Value {
    json!({"objectiveEvidence":[{"kind":"OBJECTIVE_COMPLETED","entityKey":"task",
        "evidence":payload["progression"]["objectiveEvidence"]["goal"]}]})
}

fn save_node(db: &Connection, world: i64, branch: i64, id: i64, text: &str, planning: &Value) {
    db.execute("INSERT INTO NarrativeNode(id,worldbookId,branchId,nodeType,mode,status,planningData) VALUES(?1,?2,?3,'TURN','CHOICE','COMPLETED',?4)",
        params![id,world,branch,planning.to_string()]).unwrap();
    db.execute(
        "INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(?1,?2,'{}')",
        params![id, text],
    )
    .unwrap();
}

fn read(db: &Connection, branch: i64) -> Result<TaskObjectiveSourceDto, String> {
    load_task_objective_source(db, 1, branch, "task", "goal")
}

#[test]
fn same_branch_inspection_returns_whole_long_prose_as_narrative_not_confirmed_fact() {
    let db = database();
    let text = format!("{}这份记录未必可信。", "档案细节。".repeat(1500));
    let payload = payload("INSPECT", 100, &text);
    save_task(&db, 1, 10, &payload);
    save_node(&db, 1, 10, 100, &text, &planning(&payload));
    let before = db.total_changes();
    let result = read(&db, 10).unwrap();
    assert_eq!(result.source_kind, TaskObjectiveSourceKind::BranchNode);
    assert_eq!(result.text.as_deref(), Some(text.as_str()));
    assert_eq!(result.evidence_text.chars().count(), 4000);
    assert_eq!(result.claim_scope, "GENERATED_NARRATIVE_CLAIM");
    assert_eq!(result.evidence_claim_scope, "ACTION_EVIDENCE");
    assert!(result.npc_reply.is_none());
    assert!(result.created_at.is_some());
    assert_eq!(db.total_changes(), before);
}

#[test]
fn semantic_reply_preserves_full_npc_quote_without_exposing_private_receipt_or_chapter_suffix() {
    let db = database();
    let reply = format!(
        "{}我只是转述记录，不保证是真的。",
        "馆员的原话。".repeat(900)
    );
    let prose = format!("{reply}\n\n阶段结局：门外响起脚步。");
    let mut payload = payload("TALK", 101, &reply);
    payload["progression"]["objectiveEvidence"]["goal"]["evidence"]["anchorMatch"] = json!({
        "mode":"SEMANTIC_RECEIPT","model":"jev-actual","probability":0.99,"request":{
            "taskKey":"task","objectiveId":"goal","targetKey":"npc","requiredReplyText":"短标签",
            "requiredInformation":"PRIVATE_AUTHOR_FACT","npcReply":reply}});
    save_task(&db, 1, 10, &payload);
    save_node(&db, 1, 10, 101, &prose, &planning(&payload));
    let result = read(&db, 10).unwrap();
    assert_eq!(result.npc_reply.as_deref(), Some(reply.as_str()));
    assert_eq!(result.text.as_deref(), Some(prose.as_str()));
    assert_eq!(result.evidence_claim_scope, "NPC_SAID");
    assert!(result
        .message
        .as_deref()
        .unwrap()
        .contains("完整性未确认的旧片段"));
    let public = serde_json::to_string(&result).unwrap();
    for private in [
        "PRIVATE_AUTHOR_FACT",
        "anchorMatch",
        "requiredReplyText",
        "probability",
        "jev-actual",
    ] {
        assert!(!public.contains(private));
    }
    payload["progression"]["objectiveEvidence"]["goal"]["evidence"]["anchorMatch"]["request"]
        ["targetKey"] = json!("other");
    save_task(&db, 1, 10, &payload);
    assert!(read(&db, 10).unwrap().npc_reply.is_none());
}

#[test]
fn complete_npc_evidence_requires_exact_full_reply_and_valid_character_count() {
    let db = database();
    let reply = format!(
        "{}仅限那天；我不能确认其它日期也如此。",
        "🙂原话。".repeat(1100)
    );
    let mut payload = payload("TALK", 112, &reply);
    let source = &mut payload["progression"]["objectiveEvidence"]["goal"]["evidence"];
    source["text"] = json!(reply);
    source["textCoverage"] =
        json!({"version":1,"completeness":"COMPLETE","storedChars":reply.chars().count()});
    save_task(&db, 1, 10, &payload);
    save_node(&db, 1, 10, 112, &reply, &planning(&payload));
    save_memory(&db, 1, 10, 112, "npc", &reply);
    let result = read(&db, 10).unwrap();
    assert_eq!(result.npc_reply.as_deref(), Some(reply.as_str()));
    assert_eq!(result.evidence_text, reply);
    assert!(result.message.is_none());
    payload["progression"]["objectiveEvidence"]["goal"]["evidence"]["textCoverage"]
        ["storedChars"] = json!(reply.len());
    save_task(&db, 1, 10, &payload);
    assert!(read(&db, 10).unwrap().npc_reply.is_none());
}

#[test]
fn legacy_short_and_cutoff_evidence_are_labeled_unknown_without_reading_ancestor_tail() {
    for reply in [
        "仅此处知道。".to_string(),
        format!("{}但我并不确定。", "字".repeat(4100)),
    ] {
        let db = database();
        let payload = payload("TALK", 113, &reply);
        save_task(&db, 1, 12, &payload);
        save_node(&db, 1, 10, 113, &reply, &planning(&payload));
        save_memory(&db, 1, 10, 113, "npc", &reply);
        let before = db.total_changes();
        let result = read(&db, 12).unwrap();
        assert_eq!(result.source_kind, TaskObjectiveSourceKind::SavedExcerpt);
        assert!(result.npc_reply.is_none());
        assert_eq!(
            result.evidence_text,
            reply.chars().take(4000).collect::<String>()
        );
        assert!(result
            .message
            .as_deref()
            .unwrap()
            .contains("可能缺少尾部否定或条件"));
        assert_eq!(db.total_changes(), before);
    }
}

fn save_memory(db: &Connection, world: i64, branch: i64, node: i64, owner: &str, reply: &str) {
    let content = json!({"version":1,"worldbookId":world,"branchId":branch,"ownerEntityKey":owner,
        "sourceNodeId":node,"npcReply":{"kind":"NPC_UTTERANCE","text":reply,"isWorldFact":false},
        "transition":{"private":"SECRET_STIMULUS"},"playerUtterance":{"text":"PRIVATE_PLAYER_CLAIM"}});
    db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,nodeId,type,memoryKey,content) VALUES(?1,?2,?3,'NPC_EPISODE',?4,?5)",
        params![world,branch,node,format!("branch-{branch}-npc-{owner}-node-{node}"),content.to_string()]).unwrap();
}

#[test]
fn own_branch_memory_can_supply_only_exact_public_reply_and_never_other_owners_or_scopes() {
    for (world, branch, node, owner, matches) in [
        (1, 10, 102, "npc", true),
        (1, 10, 102, "other", false),
        (1, 11, 102, "npc", false),
        (2, 20, 102, "npc", false),
        (1, 10, 103, "npc", false),
    ] {
        let db = database();
        let reply = format!(
            "{}但末尾还有一个重要的否定条件。",
            "只说见过记录。".repeat(800)
        );
        let payload = payload("TALK", 102, &reply);
        save_task(&db, 1, 10, &payload);
        save_node(
            &db,
            1,
            10,
            102,
            &format!("{reply}\n章节总结"),
            &planning(&payload),
        );
        save_memory(&db, world, branch, node, owner, &reply);
        let result = read(&db, 10).unwrap();
        assert_eq!(result.npc_reply.is_some(), matches);
        if matches {
            assert_eq!(result.npc_reply.as_deref(), Some(reply.as_str()));
        }
        let public = serde_json::to_string(&result).unwrap();
        assert!(!public.contains("SECRET_STIMULUS"));
        assert!(!public.contains("PRIVATE_PLAYER_CLAIM"));
    }
}

#[test]
fn npc_memory_content_scope_marker_and_exact_four_thousand_boundary_are_not_guessed() {
    for (path, invalid) in [
        ("$.worldbookId", json!(2)),
        ("$.branchId", json!(11)),
        ("$.ownerEntityKey", json!("other")),
        ("$.sourceNodeId", json!(104)),
        ("$.npcReply.kind", json!("THOUGHT")),
        ("$.npcReply.isWorldFact", json!(true)),
        ("$.npcReply.text", json!("不匹配的原话")),
    ] {
        let db = database();
        let reply = "话".repeat(4000);
        let payload = payload("TALK", 103, &reply);
        save_task(&db, 1, 10, &payload);
        save_node(&db, 1, 10, 103, &reply, &planning(&payload));
        assert!(read(&db, 10).unwrap().npc_reply.is_none());
        save_memory(&db, 1, 10, 103, "npc", &reply);
        db.execute(
            "UPDATE MemoryEntry SET content=json_set(content,?1,json(?2))",
            params![path, invalid.to_string()],
        )
        .unwrap();
        assert!(read(&db, 10).unwrap().npc_reply.is_none());
    }
}

#[test]
fn incomplete_wrong_target_kind_source_and_world_are_rejected() {
    let db = database();
    let original = payload("TALK", 105, "原话");
    for (pointer, value) in [
        ("/progression/completedObjectiveIds", json!([])),
        (
            "/progression/objectiveEvidence/goal/objectiveId",
            json!("other"),
        ),
        (
            "/progression/objectiveEvidence/goal/targetKey",
            json!("other"),
        ),
        ("/progression/objectiveEvidence/goal/kind", json!("INSPECT")),
        (
            "/progression/objectiveEvidence/goal/sourceNodeId",
            json!(null),
        ),
        (
            "/progression/objectiveEvidence/goal/evidence/source",
            json!("ACTION"),
        ),
        (
            "/progression/objectiveEvidence/goal/evidence/claimScope",
            json!("WORLD_FACT"),
        ),
    ] {
        let mut invalid = original.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        save_task(&db, 1, 10, &invalid);
        assert!(read(&db, 10).is_err(), "{pointer}");
    }
    save_task(&db, 1, 10, &original);
    assert!(load_task_objective_source(&db, 2, 10, "task", "goal").is_err());
    assert!(read(&db, 11).is_err());
    save_node(
        &db,
        2,
        20,
        105,
        "OTHER_WORLD_PRIVATE_PROSE",
        &planning(&original),
    );
    assert!(read(&db, 10).unwrap_err().contains("不属于当前世界"));
}

#[test]
fn fallback_and_forged_node_evidence_never_become_completed_source_prose() {
    let db = database();
    let payload = payload("INSPECT", 106, "查看记录");
    save_task(&db, 1, 10, &payload);
    let mut forged = planning(&payload);
    forged["objectiveEvidence"][0]["entityKey"] = json!("another-task");
    save_node(&db, 1, 10, 106, "查看记录（不应作为本任务全文）", &forged);
    assert_eq!(
        read(&db, 10).unwrap().source_kind,
        TaskObjectiveSourceKind::SavedExcerpt
    );
    let mut fallback = planning(&payload);
    fallback["mechanicalFallback"] = json!({"source":"LOCAL_MECHANICAL_REVIEW_FALLBACK","actionCompleted":false,"objectiveEvidence":false});
    fallback["mechanicalReview"] = json!({"accepted":false,"fallback":true});
    db.execute(
        "UPDATE NarrativeNode SET planningData=?1 WHERE id=106",
        [fallback.to_string()],
    )
    .unwrap();
    assert!(read(&db, 10).unwrap_err().contains("未执行"));
}

fn freeze(db: &Connection, payload: &Value, prose: &str) {
    let source = payload["progression"]["objectiveEvidence"]["goal"]["sourceNodeId"]
        .as_i64()
        .unwrap();
    let narrative = json!({"node":{"id":source,"worldbookId":1,"planningData":planning(payload),"createdAt":"2026-10-13 10:00:00"},"segment":{"prose":prose}});
    let graph = json!({"entities":[{"entityType":"TASK","entityKey":"task","payload":payload}]});
    db.execute("INSERT INTO WorldbookSnapshot(id,worldbookId,branchId,sourceNodeId,title,narrativeSnapshot,graphSnapshot) VALUES(1,1,10,?1,'冻结',?2,?3)",
        params![source,narrative.to_string(),graph.to_string()]).unwrap();
    db.execute(
        "UPDATE NarrativeBranch SET sourceSnapshotId=1 WHERE id=12",
        [],
    )
    .unwrap();
}

#[test]
fn restored_source_uses_frozen_text_and_never_ancestor_live_prose() {
    let db = database();
    let prose = format!("{}原存档末尾。", "所见未必属实。".repeat(1000));
    let payload = payload("INSPECT", 107, &prose);
    save_task(&db, 1, 10, &payload);
    save_task(&db, 1, 12, &payload);
    save_node(&db, 1, 10, 107, &prose, &planning(&payload));
    freeze(&db, &payload, &prose);
    db.execute(
        "UPDATE NarrativeSegment SET prose='ANCESTOR_LIVE_SECRET' WHERE nodeId=107",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE NarrativeNode SET planningData='{}' WHERE id=107",
        [],
    )
    .unwrap();
    let result = read(&db, 12).unwrap();
    assert_eq!(result.source_kind, TaskObjectiveSourceKind::FrozenSnapshot);
    assert_eq!(result.text.as_deref(), Some(prose.as_str()));
    assert_eq!(result.created_at.as_deref(), Some("2026-10-13 10:00:00"));
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("ANCESTOR_LIVE_SECRET"));
}

#[test]
fn old_missing_or_mismatched_frozen_source_is_an_honest_excerpt_not_live_cross_branch_lookup() {
    for mutation in [
        "UPDATE NarrativeBranch SET sourceSnapshotId=NULL WHERE id=12",
        "UPDATE WorldbookSnapshot SET sourceNodeId=999 WHERE id=1",
        "UPDATE WorldbookSnapshot SET worldbookId=2 WHERE id=1",
        "UPDATE WorldbookSnapshot SET graphSnapshot=json_set(graphSnapshot,'$.entities[0].payload.progression.objectiveEvidence.goal.targetKey','other') WHERE id=1",
        "UPDATE WorldbookSnapshot SET narrativeSnapshot=json_set(narrativeSnapshot,'$.node.worldbookId',2) WHERE id=1",
        "UPDATE WorldbookSnapshot SET narrativeSnapshot='not-json' WHERE id=1",
        "DELETE FROM NarrativeSegment WHERE nodeId=108",
    ] {
        let db = database();
        let payload = payload("INSPECT",108,"已保存的观察摘录");
        save_task(&db,1,12,&payload);
        save_node(&db,1,10,108,"ANCESTOR_LIVE_SECRET",&planning(&payload));
        freeze(&db,&payload,"已保存的观察摘录完整冻结正文");
        db.execute_batch(mutation).unwrap();
        let result = read(&db,12).unwrap();
        // A missing live segment does not invalidate the independently frozen copy.
        if mutation.starts_with("DELETE FROM NarrativeSegment") {
            assert_eq!(result.source_kind,TaskObjectiveSourceKind::FrozenSnapshot);
        } else {
            assert_eq!(result.source_kind,TaskObjectiveSourceKind::SavedExcerpt,"{mutation}");
            assert_eq!(result.text.as_deref(),Some("已保存的观察摘录"));
            assert!(result.created_at.is_none());
        }
        assert!(!serde_json::to_string(&result).unwrap().contains("ANCESTOR_LIVE_SECRET"));
    }
    let db = database();
    let mut payload = payload("INSPECT", 999, "失去节点的摘录");
    save_task(&db, 1, 10, &payload);
    assert_eq!(
        read(&db, 10).unwrap().source_kind,
        TaskObjectiveSourceKind::SavedExcerpt
    );
    payload["progression"]["objectiveEvidence"]["goal"]["evidence"]["text"] = json!(null);
    save_task(&db, 1, 10, &payload);
    let result = read(&db, 10).unwrap();
    assert_eq!(result.source_kind, TaskObjectiveSourceKind::Unavailable);
    assert!(result.text.is_none());
}

#[test]
fn restored_npc_reply_is_read_only_from_current_branch_memory_not_ancestor_package() {
    let db = database();
    let reply = "公开回复。".repeat(1100);
    let payload = payload("TALK", 109, &reply);
    save_task(&db, 1, 12, &payload);
    save_node(&db, 1, 10, 109, &reply, &planning(&payload));
    save_memory(&db, 1, 10, 109, "npc", &reply);
    assert!(read(&db, 12).unwrap().npc_reply.is_none());
    save_memory(&db, 1, 12, 109, "npc", &reply);
    let result = read(&db, 12).unwrap();
    assert_eq!(result.source_kind, TaskObjectiveSourceKind::SavedExcerpt);
    assert_eq!(result.npc_reply.as_deref(), Some(reply.as_str()));
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("SECRET_STIMULUS"));
}

#[test]
fn matching_excerpt_does_not_authorize_a_different_npc_reply_tail() {
    let db = database();
    let reply = "话".repeat(5000);
    let payload = payload("TALK", 110, &reply);
    save_task(&db, 1, 10, &payload);
    save_node(&db, 1, 10, 110, &reply, &planning(&payload));
    save_memory(&db, 1, 10, 110, "npc", &format!("{reply}未说过的尾句"));
    let result = read(&db, 10).unwrap();
    assert_eq!(result.source_kind, TaskObjectiveSourceKind::BranchNode);
    assert!(result.npc_reply.is_none());
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("未说过的尾句"));
}

#[test]
fn a_frozen_unexecuted_turn_is_rejected_even_if_task_evidence_was_forged() {
    let db = database();
    let payload = payload("INSPECT", 111, "所见记录");
    save_task(&db, 1, 12, &payload);
    save_node(&db, 1, 10, 111, "所见记录", &planning(&payload));
    freeze(&db, &payload, "所见记录");
    db.execute("UPDATE WorldbookSnapshot SET narrativeSnapshot=json_set(narrativeSnapshot,
        '$.node.planningData.mechanicalFallback',json('{\"source\":\"LOCAL_MECHANICAL_REVIEW_FALLBACK\"}'))", []).unwrap();
    assert!(read(&db, 12).unwrap_err().contains("未执行"));
}
