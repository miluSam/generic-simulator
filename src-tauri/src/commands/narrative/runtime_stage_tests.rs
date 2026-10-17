//! Full command pipeline against an isolated SQLite database and loopback author/reviewer.
use super::*;
use crate::commands::world_modeling::runtime_drafts::{
    create_runtime_draft, save_runtime_blueprint,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

struct Fixture(AppPaths);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "eden-stage-flow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let paths = AppPaths {
            app_data_dir: root.clone(),
            database_path: root.join("test.db"),
            vector_dir: root.join("vector"),
            vector_model_dir: root.join("models"),
            log_dir: root.join("logs"),
            settings_path: root.join("settings"),
            clean_uninstall_script_path: root.join("unused"),
            encryption_key_path: root.join("no-key"),
            legacy_database_path: None,
        };
        crate::db::bootstrap_database(&paths.database_path).unwrap();
        let db = Connection::open(&paths.database_path).unwrap();
        let raw = json!({"meta":{"genre":"调查"},"world":{"secret":"ORIGINAL_WORLD_FACT"},
            "playableActor":{"name":"旅人","attributes":{"energy":10}},
            "payloadSchema":blueprint()["payloadSchema"]});
        db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,publishedVersionId,activeBranchId) VALUES(1,'海港','CUSTOM',?1,10,3)",[raw.to_string()]).unwrap();
        db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'海港','CUSTOM',?1)",[raw.to_string()]).unwrap();
        db.execute_batch("INSERT INTO Actor(id,worldbookId,name,isPlayable) VALUES(1,1,'旅人',1);
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(3,1,'main','主线',45);
            INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,choiceSet,planningData) VALUES(45,1,10,3,1,'START','MIXED','COMPLETED','[]','{}');
            INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(45,'旧案已经结束。','{}');
            INSERT INTO SimulationState(id,worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,10,3,'广场','已结束的旧章','清晨','{}','{}');").unwrap();
        let types = crate::commands::state_machine::schema::default_entity_types_with_payload(&raw)
            .unwrap();
        db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(10,?1,?2,?3)",params![json!(types).to_string(),json!(crate::commands::state_machine::schema::default_relation_types()).to_string(),json!(default_transition_rules()).to_string()]).unwrap();
        let mut context = crate::services::story_continuation::tests::context();
        context.entities[0].entity_key = "actor-1".into();
        context.entities[0].payload["isPlayable"] = json!(true);
        context.entities[0].payload["attributes"] = json!({"energy":8});
        context.entities[5].payload["worldbookVersionId"] = json!(10);
        context.entities[5].payload["source"] = json!("WORLD_TEMPLATE");
        context.entities[5].payload["progression"]["objectives"][0]["targetKey"] =
            json!(location_key("广场"));
        for mut e in context.entities {
            if e.entity_type == "LOCATION" {
                e.entity_key = location_key(&e.name);
            }
            db.execute("INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(?1,1,3,?2,?3,?4,?5,?6)",params![e.id,e.entity_type,e.entity_key,e.name,e.status,e.payload.to_string()]).unwrap();
        }
        for r in context.relations {
            db.execute("INSERT INTO SimulationRelation(id,worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload) VALUES(?1,1,3,?2,?3,?4,?5,?6)",params![r.id,r.from_entity_id,r.to_entity_id,r.relation_type,r.status,r.payload.to_string()]).unwrap();
        }
        Self(paths)
    }
    fn db(&self) -> Connection {
        Connection::open(&self.0.database_path).unwrap()
    }
    fn draft(&self) -> i64 {
        let mut db = self.db();
        let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
        save_runtime_blueprint(&mut db, 1, draft.worldbook_version_id, blueprint()).unwrap();
        draft.worldbook_version_id
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0.app_data_dir);
    }
}

fn blueprint() -> Value {
    let mut actions = json!(default_transition_rules().action_templates);
    for action in actions.as_array_mut().unwrap() {
        if action["intent"] == "inspect_location" {
            action["effects"] = json!([{"type":"CONSUME_RESOURCE","resource":"energy","amount":2}]);
        }
    }
    json!({"version":1,"name":"第二阶段：档案调查","experience":"每次调查消耗体力。",
        "narrativeGuidance":[],"npcGuidance":[],"progressionGuidance":["STAGE_GUIDANCE_ONLY"],"stageDirections":[],
        "payloadSchema":{"ACTOR":{"attributes":[{"key":"energy","name":"体力","type":"number","min":0,"max":10,"default":10}]},"ITEM":{"attributes":[]}},
        "actionTemplates":actions})
}

#[derive(Clone, Copy)]
enum Reply {
    Approve,
    Reject,
    EditBeforeCommit,
}

// Use the same authored location identities as world creation; the small pure
// continuation fixture otherwise uses abbreviated keys unsuitable for live graph sync.
fn location_key(name: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    name.trim().to_lowercase().hash(&mut hash);
    format!("location-{:x}", hash.finish())
}
fn response() -> Value {
    let mut value = crate::services::story_continuation::tests::response();
    value["objectives"][0]["targetKey"] = json!(location_key("广场"));
    value["objectives"][1]["targetKey"] = json!(location_key("北档案室"));
    value
}

fn server(fixture: &Fixture, target: i64, reply: Reply) -> std::thread::JoinHandle<Vec<Value>> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    crate::commands::skill::model::save_model_record_for_test(
        &mut fixture.db(),
        serde_json::from_value(
            json!({"name":"stage-loopback","provider":"loopback","apiUrl":url,
            "callMethod":"openai-chat","networkMode":"DIRECT","modelType":"CHAT","isActive":true}),
        )
        .unwrap(),
        &fixture.0.encryption_key_path,
    )
    .unwrap();
    let path = fixture.0.database_path.clone();
    std::thread::spawn(move || {
        let mut requests = vec![];
        for index in 0..2 {
            let started = Instant::now();
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            started.elapsed() < Duration::from_secs(10),
                            "stage request {index} missing"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = vec![];
            let mut buffer = [0; 4096];
            let (start, length) = loop {
                let n = socket.read(&mut buffer).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buffer[..n]);
                if let Some(end) = bytes.windows(4).position(|p| p == b"\r\n\r\n") {
                    let length = String::from_utf8_lossy(&bytes[..end])
                        .lines()
                        .find_map(|line| {
                            line.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while bytes.len() < start + length {
                let n = socket.read(&mut buffer).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buffer[..n]);
            }
            let body: Value = serde_json::from_slice(&bytes[start..start + length]).unwrap();
            let content = if index == 0 {
                response()
            } else {
                if matches!(reply, Reply::EditBeforeCommit) {
                    let mut updated = blueprint();
                    updated["progressionGuidance"] = json!(["A_CONCURRENT_EDIT"]);
                    save_runtime_blueprint(
                        &mut Connection::open(&path).unwrap(),
                        1,
                        target,
                        updated,
                    )
                    .unwrap();
                }
                let input: Value =
                    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                let approved = !matches!(reply, Reply::Reject);
                json!({"approved":approved,"reviewedPaths":input["requiredPaths"],"issues":if approved {json!([])} else {json!([
                    {"path":"/plan/chapter/resolution","code":"OTHER_UNSUPPORTED","quote":input["plan"]["chapter"]["resolution"],"reason":"Fixture rejection"}])}})
            };
            let response=json!({"choices":[{"message":{"content":content.to_string()},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":20}}).to_string();
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
            requests.push(body);
        }
        requests
    })
}

fn run(f: &Fixture, input: Value) -> Result<NarrativeTurnResultDto, String> {
    let mut audit = NarrativeCallAudit::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(run_narrative_turn_audited_for_test(
        &f.0,
        serde_json::from_value(input).unwrap(),
        false,
        &mut audit,
    ));
    audit.flush(&f.0, 1, 3, result.is_ok()).unwrap();
    result
}
fn continuation(target: i64) -> Value {
    json!({"worldbookId":1,"branchId":3,"mode":"CONTINUE_STORY","continuationWorldbookVersionId":target})
}
fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
fn payload(db: &Connection, id: i64) -> String {
    db.query_row(
        "SELECT payload FROM SimulationEntity WHERE id=?1",
        [id],
        |r| r.get(0),
    )
    .unwrap()
}
fn rows(db: &Connection, table: &str) -> Vec<String> {
    let mut statement = db
        .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
        .unwrap();
    let columns = statement.column_count();
    let result = statement
        .query_map([], |r| {
            Ok((0..columns)
                .map(|i| Ok(format!("{:?}", r.get_ref(i)?)))
                .collect::<Result<Vec<_>, rusqlite::Error>>()?
                .join("|"))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    result
}
fn snapshot(f: &Fixture, title: &str) -> i64 {
    crate::commands::state_machine::branch::create_snapshot_with_connection(
        &mut f.db(),
        serde_json::from_value(json!({"worldbookId":1,"branchId":3,"title":title})).unwrap(),
    )
    .unwrap()
    .id
}
fn restore(f: &Fixture, id: i64, key: &str) -> i64 {
    crate::commands::state_machine::branch::create_branch_from_snapshot_with_connection(
        &mut f.db(),
        serde_json::from_value(json!({"snapshotId":id,"key":key,"name":key})).unwrap(),
    )
    .unwrap()
    .id
}

#[test]
fn runtime_stage_pipeline_adopts_only_on_success_and_next_action_spends_new_cost() {
    let f = Fixture::new();
    let target = f.draft();
    let db = f.db();
    let parent_save = snapshot(&f, "阶段切换前");
    let old_player = payload(&db, 1);
    let old_task = payload(&db, 6);
    let worker = server(&f, target, Reply::Approve);
    let result = run(&f, continuation(target));
    assert!(result.is_ok(), "{result:?}");
    let result = result.unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].to_string().contains("STAGE_GUIDANCE_ONLY"));
    assert!(
        !requests[1].to_string().contains("STAGE_GUIDANCE_ONLY"),
        "guidance is not review fact authority"
    );
    let current_player: Value = serde_json::from_str(&payload(&db, 1)).unwrap();
    let old_player: Value = serde_json::from_str(&old_player).unwrap();
    assert_eq!(
        current_player["attributes"], old_player["attributes"],
        "adoption must not reinitialize resources"
    );
    assert_eq!(
        current_player["profile"], old_player["profile"],
        "adoption must preserve the original character"
    );
    assert_eq!(
        payload(&db, 6),
        old_task,
        "old completed chapter source stays exact"
    );
    assert_eq!(
        db.query_row(
            "SELECT worldbookVersionId FROM SimulationState ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        target
    );
    let (version, planning): (i64, String) = db
        .query_row(
            "SELECT worldbookVersionId,planningData FROM NarrativeNode WHERE id=?1",
            [result.node_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, target);
    let planning: Value = serde_json::from_str(&planning).unwrap();
    assert_eq!(
        planning["runtimeTransition"]["sourceWorldbookVersionId"],
        10
    );
    assert_eq!(planning["runtimeTransition"]["worldbookVersionId"], target);
    assert_eq!(
        db.query_row(
            "SELECT publishedVersionId FROM Worldbook WHERE id=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        10
    );
    assert_eq!(
        db.query_row(
            "SELECT worldbookVersionId FROM SimulationState WHERE id=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        10
    );
    assert!(
        !crate::commands::world_modeling::runtime_drafts::get_runtime_draft(&db, 1, target)
            .unwrap()
            .is_mutable
    );
    let child_save = snapshot(&f, "采用新阶段后");
    let square = location_key("广场");
    let inspected = run(
        &f,
        json!({"worldbookId":1,"branchId":3,"mode":"DIALOGUE","actionId":format!("inspect_location_{square}"),"targetEntityType":"LOCATION","targetEntityKey":square}),
    );
    assert!(inspected.is_ok(), "{inspected:?}");
    let player: Value = serde_json::from_str(&payload(&db, 1)).unwrap();
    assert_eq!(
        player["attributes"]["energy"], 6,
        "new stage cost must be applied by the next actual action"
    );
    for (save, key, expected) in [(parent_save, "parent", 10), (child_save, "child", target)] {
        let branch = restore(&f, save, key);
        for table in ["SimulationState", "NarrativeNode"] {
            assert_eq!(db.query_row(&format!("SELECT worldbookVersionId FROM {table} WHERE branchId=?1 ORDER BY id DESC LIMIT 1"),[branch],|r|r.get::<_,i64>(0)).unwrap(),expected);
        }
        let restored: String = db
            .query_row(
                "SELECT payload FROM SimulationEntity WHERE branchId=?1 AND entityKey='actor-1'",
                [branch],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&restored).unwrap()["attributes"]["energy"],
            8
        );
    }
    assert!(!f.0.encryption_key_path.exists());
}

fn prepare(f: &Fixture, input: Value) -> Result<NarrativeTurnResultDto, String> {
    let mut audit = NarrativeCallAudit::default();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let result = runtime.block_on(run_narrative_turn_audited(
        &f.0, serde_json::from_value(input).unwrap(), false, |_| {}, &mut audit, true));
    let prepared = matches!(&result, Err(error) if error == prepared_continuation::PREPARED);
    audit.flush(&f.0, 1, 3, prepared).unwrap();
    result
}

#[test]
fn a_prepared_chapter_is_committed_without_any_model_call_only_on_the_same_route() {
    let default_route = json!({"worldbookId":1,"branchId":3,"mode":"CONTINUE_STORY"});
    // 1. 预备：写作 + 核验两次调用，通过后只存下来，不提交任何剧情
    let f = Fixture::new();
    let db = f.db();
    let worker = server(&f, 0, Reply::Approve);
    assert_eq!(prepare(&f, default_route.clone()).unwrap_err(), prepared_continuation::PREPARED);
    assert_eq!(worker.join().unwrap().len(), 2);
    assert_eq!(count(&db, "NarrativeNode"), 1, "preparation never publishes a chapter");
    assert_eq!(count(&db, "PreparedContinuation"), 1);
    let writer_calls = |db: &Connection| db.query_row(
        "SELECT COUNT(*), SUM(outputTokens) FROM LlmCallLog WHERE worldSkillModuleKey IS NOT 'AUTHORING_REVIEW'",
        [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))).unwrap();
    assert_eq!(writer_calls(&db), (1, Some(20)), "the paid writer call is logged once");

    // 2. 换一条路线（写了想法）：请求不同，不取用预备结果；此时没有模型服务，只能失败
    let mut with_idea = default_route.clone();
    with_idea["customInput"] = json!("想去北档案室看看");
    assert!(run(&f, with_idea).is_err());
    assert_eq!(count(&db, "PreparedContinuation"), 1, "a different route leaves the prepared chapter alone");
    assert_eq!(count(&db, "NarrativeNode"), 1);

    // 3. 同一路线：没有模型服务也能成功，说明没有再调用模型；提交仍走正常事务
    let committed = run(&f, default_route).unwrap();
    assert!(committed.node_id > 45);
    assert_eq!(count(&db, "NarrativeNode"), 2);
    assert_eq!(count(&db, "PreparedContinuation"), 0, "a prepared chapter is used once");
    let (calls, tokens) = writer_calls(&db);
    assert_eq!(tokens, Some(20), "the reused chapter adds no second usage");
    assert!(calls >= 2);
    let note: String = db.query_row(
        "SELECT skill FROM LlmCallLog WHERE skill LIKE '[复用后台预备%'", [], |r| r.get(0)).unwrap();
    assert!(note.contains("本次未再调用模型"));
    assert!(committed.error_message.is_none(), "nothing extra is shown to the player: {:?}", committed.error_message);
}

#[test]
fn a_rejected_background_chapter_is_never_offered_for_revision() {
    let f = Fixture::new();
    let db = f.db();
    let worker = server(&f, 0, Reply::Reject);
    let result = prepare(&f, json!({"worldbookId":1,"branchId":3,"mode":"CONTINUE_STORY"}));
    assert!(result.unwrap_err().starts_with("AUTHORING_REVIEW_REJECTED"));
    assert_eq!(worker.join().unwrap().len(), 2);
    assert_eq!(count(&db, "PreparedContinuation"), 0);
    assert_eq!(count(&db, "NarrativeNode"), 1);
    // 修订面板只读这两种类型；后台预备被拒的记录用单独类型，玩家不会看到「修订这份预案」
    let revisable: i64 = db.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE branchId=3
        AND errorType IN ('AUTHORING_REVIEW_REJECTED','CONTINUATION_STRUCTURE_REJECTED')", [], |r| r.get(0)).unwrap();
    assert_eq!(revisable, 0);
    let marked: i64 = db.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE errorType=?1",
        [crate::services::narrative_call_audit::PREPARATION_REJECTED], |r| r.get(0)).unwrap();
    assert!(marked >= 1);
}

#[test]
fn runtime_stage_pipeline_rejection_and_concurrent_draft_edit_preserve_current_version() {
    for reply in [Reply::Reject, Reply::EditBeforeCommit] {
        let f = Fixture::new();
        let target = f.draft();
        let db = f.db();
        let tables = [
            "NarrativeNode",
            "NarrativeSegment",
            "NarrativeBranch",
            "SimulationState",
            "SimulationEntity",
            "SimulationRelation",
            "SimulationEntityState",
            "MemoryEntry",
            "Actor",
            "Worldbook",
        ];
        let before = tables.map(|t| rows(&db, t));
        let old_player = payload(&db, 1);
        let worker = server(&f, target, reply);
        let result = run(&f, continuation(target));
        assert!(result.is_err(), "{result:?}");
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(tables.map(|t| rows(&db, t)), before);
        assert_eq!(payload(&db, 1), old_player);
        assert_eq!(
            db.query_row(
                "SELECT headNodeId FROM NarrativeBranch WHERE id=3",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            45
        );
        assert_eq!(
            db.query_row(
                "SELECT worldbookVersionId FROM SimulationState ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            10
        );
        assert_eq!(
            db.query_row(
                "SELECT isPublished FROM WorldbookVersion WHERE id=?1",
                [target],
                |r| r.get::<_, bool>(0)
            )
            .unwrap(),
            false
        );
        assert!(
            crate::commands::world_modeling::runtime_drafts::get_runtime_draft(&db, 1, target)
                .unwrap()
                .is_mutable
        );
        assert!(
            count(&db, "LlmCallLog") >= 2,
            "failure keeps paid-call audits"
        );
        if matches!(reply, Reply::Reject) {
            let revision = continuation_revision::preview_for_test(&db, 1, 3)
                .unwrap()
                .unwrap();
            assert!(
                revision.can_revise,
                "unapplied valid stage remains explicitly revisable"
            );
            assert_eq!(revision.worldbook_version_id, Some(target));
            assert_eq!(revision.source_node_id, 45);
        }
    }
}

#[test]
fn runtime_stage_pipeline_rejects_implicit_adoption_before_any_model_call() {
    let f = Fixture::new();
    let target = f.draft();
    let error=run(&f,json!({"worldbookId":1,"branchId":3,"mode":"DIALOGUE","customInput":"看看周围","continuationWorldbookVersionId":target})).unwrap_err();
    assert!(error.contains("明确开启下一章"));
    assert_eq!(count(&f.db(), "NarrativeNode"), 1);
    assert_eq!(count(&f.db(), "LlmCallLog"), 0);
}
