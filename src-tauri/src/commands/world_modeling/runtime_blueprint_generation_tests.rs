//! One explicit preview call against an isolated SQLite database and loopback model.
use super::*;
use crate::{
    app_state::AppPaths,
    commands::{
        skill::model::save_model_record_for_test,
        state_machine::schema::{
            default_entity_types_with_payload, default_relation_types, default_transition_rules,
        },
        world_modeling::runtime_drafts::{create_runtime_draft, save_runtime_blueprint},
    },
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Snapshot = BTreeMap<String, Vec<String>>;

struct Fixture {
    paths: AppPaths,
    target: i64,
    editor: Value,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "eden-runtime-blueprint-preview-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let paths = AppPaths {
            app_data_dir: root.clone(),
            database_path: root.join("test.sqlite"),
            vector_dir: root.join("unused-vector"),
            vector_model_dir: root.join("unused-models"),
            log_dir: root.join("unused-logs"),
            settings_path: root.join("unused-settings"),
            clean_uninstall_script_path: root.join("unused-script"),
            encryption_key_path: root.join("no-key"),
            legacy_database_path: None,
        };
        crate::db::bootstrap_database(&paths.database_path).unwrap();
        let mut db = Connection::open(&paths.database_path).unwrap();
        let raw = json!({
            "world":{"name":"潮线","privateAnswer":"PRIVATE_WORLD_ANSWER"},
            "playableActor":{"name":"观察者","attributes":{"focus":10},
                "biography":"PRIVATE_ORIGINAL_BIOGRAPHY",
                "initialResources":[{"key":"notebook","name":"记录簿","quantity":1}]},
            "initialState":{"location":"海边","taskContext":"PRIVATE_ORIGINAL_SETUP"},
            "payloadSchema":{"ACTOR":{"attributes":[{"key":"focus","name":"专注",
                "type":"number","min":0,"max":10,"default":10}]},"ITEM":{"attributes":[]}}
        });
        db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,publishedVersionId,activeBranchId) VALUES(1,'潮线','CUSTOM',?1,10,3),(2,'别的世界','CUSTOM','{}',NULL,NULL)", [raw.to_string()]).unwrap();
        db.execute("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'潮线','CUSTOM',?1),(20,2,1,'别的世界','CUSTOM','{}')", [raw.to_string()]).unwrap();
        db.execute_batch(r#"INSERT INTO Actor(id,worldbookId,name,isPlayable) VALUES(1,1,'观察者',1);
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(3,1,'main','主线',45);
            INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,choiceSet,planningData) VALUES(45,1,10,3,1,'START','MIXED','COMPLETED','[]','{}');
            INSERT INTO NarrativeSegment(nodeId,prose,structured) VALUES(45,'观察者来到海边。','{}');
            INSERT INTO SimulationState(id,worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,10,3,'海边','查验灯塔记录','清晨','{"privateAnswer":"PRIVATE_GLOBAL_STATE"}','{}');"#).unwrap();
        let types = default_entity_types_with_payload(&raw).unwrap();
        db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(10,?1,?2,?3)", params![json!(types).to_string(),json!(default_relation_types()).to_string(),json!(default_transition_rules()).to_string()]).unwrap();
        for (id, kind, key, name, status, payload) in [
            (
                1,
                "ACTOR",
                "actor-1",
                "观察者",
                "ACTIVE",
                json!({"actorId":1,"isPlayable":true,"attributes":{"focus":6},"privateProfile":"PRIVATE_ACTOR_PROFILE"}),
            ),
            (
                2,
                "LOCATION",
                "shore",
                "海边",
                "ACTIVE",
                json!({"description":"潮水打湿了石阶。","privateAnswer":"PRIVATE_LOCATION_ANSWER"}),
            ),
            (
                3,
                "TASK",
                "lighthouse",
                "查验灯塔记录",
                "ACTIVE",
                json!({"privateAnswer":"PRIVATE_TASK_ANSWER","progression":{"version":1,"objectives":[{"id":"inspect","kind":"INSPECT","targetKey":"shore","description":"查看海边记录","requiredReplyText":"PRIVATE_COMPLETION_ANCHOR","authoredFinding":{"id":"future","content":"PRIVATE_UNSEEN_FINDING"}}],"completedObjectiveIds":[],"objectiveEvidence":{},"chapter":{"resolution":"PRIVATE_FUTURE_RESOLUTION"}}}),
            ),
            (
                4,
                "LOCATION",
                "hidden",
                "PRIVATE_HIDDEN_LOCATION",
                "HIDDEN",
                json!({"isVisible":false}),
            ),
        ] {
            db.execute("INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(?1,1,3,?2,?3,?4,?5,?6)", params![id,kind,key,name,status,payload.to_string()]).unwrap();
        }
        db.execute_batch("INSERT INTO SimulationRelation(id,worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload) VALUES(1,1,3,1,2,'ACTOR_AT','ACTIVE','{}'),(2,1,3,1,3,'ACTOR_FOCUS_ON','ACTIVE','{}');").unwrap();
        let draft = create_runtime_draft(&mut db, 1, 10).unwrap();
        Self {
            paths,
            target: draft.worldbook_version_id,
            editor: draft.blueprint.unwrap(),
        }
    }

    fn db(&self) -> Connection {
        let db = Connection::open(&self.paths.database_path).unwrap();
        db.busy_timeout(Duration::from_secs(3)).unwrap();
        db
    }

    fn model(&self, name: &str, url: &str, kind: &str) -> i64 {
        save_model_record_for_test(
            &mut self.db(),
            serde_json::from_value(json!({"name":name,"provider":"loopback","apiUrl":url,
                "callMethod":if kind=="DECISION" {"jev-systemone"} else {"openai-chat"},
                "networkMode":"DIRECT","modelType":kind,"isActive":true}))
            .unwrap(),
            &self.paths.encryption_key_path,
        )
        .unwrap()
        .id
    }

    fn candidate(&self) -> Value {
        let mut candidate = self.editor.clone();
        candidate["name"] = json!("潮线第二阶段");
        candidate["narrativeGuidance"] = json!(["GENERATED_PREVIEW_GUIDANCE"]);
        candidate["actionTemplates"].as_array_mut().unwrap().push(json!({
            "id":"stage_listen","name":"听潮","intent":"observe","kind":"SELF",
            "labelTemplate":"听潮","preconditions":[{"type":"PLAYER_RESOURCE_GTE","resource":"focus","value":2}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"focus","amount":2}]
        }));
        crate::services::world_blueprint::validate(&candidate).unwrap();
        candidate
    }

    fn generate(&self, world: i64, target: i64, editor: Value) -> Result<Value, String> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(generate(
                &self.paths,
                world,
                target,
                "保留现有事实，增加听潮玩法。".into(),
                editor,
            ))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.paths.app_data_dir);
    }
}

fn snapshot(db: &Connection) -> Snapshot {
    [
        "Worldbook",
        "WorldbookVersion",
        "WorldStateSchema",
        "WorldSkillPack",
        "WorldSkillModule",
        "WorldSkillModuleVersion",
        "Actor",
        "NarrativeBranch",
        "NarrativeNode",
        "NarrativeSegment",
        "SimulationState",
        "SimulationEntity",
        "SimulationRelation",
        "SimulationEntityState",
        "WorldbookSnapshot",
    ]
    .into_iter()
    .map(|table| {
        let mut statement = db
            .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
            .unwrap();
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |row| {
                (0..columns)
                    .map(|i| Ok(format!("{:?}", row.get_ref(i)?)))
                    .collect::<Result<Vec<_>, rusqlite::Error>>()
                    .map(|values| values.join("|"))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        (table.into(), rows)
    })
    .collect()
}

#[derive(Clone, Copy, Debug)]
enum Mutation {
    Target,
    Graph,
    Head,
    Branch,
}

struct ServerResult {
    request: Value,
    after_mutation: Option<Snapshot>,
}

fn server(
    fixture: &Fixture,
    raw: String,
    finish: &str,
    mutation: Option<Mutation>,
) -> (String, thread::JoinHandle<ServerResult>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let path = fixture.paths.database_path.clone();
    let target = fixture.target;
    let mut edited = fixture.editor.clone();
    edited["narrativeGuidance"] = json!(["CONCURRENT_EDITOR_GUIDANCE"]);
    let finish = finish.to_string();
    let worker = thread::spawn(move || {
        let started = Instant::now();
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        started.elapsed() < Duration::from_secs(10),
                        "preview request missing"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("preview loopback accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let request = loop {
            let mut buffer = [0; 4096];
            let n = socket.read(&mut buffer).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&buffer[..n]);
            assert!(
                bytes.len() < 1_000_000,
                "unexpectedly large preview request"
            );
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let length = String::from_utf8_lossy(&bytes[..end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= end + 4 + length {
                    break serde_json::from_slice::<Value>(&bytes[end + 4..end + 4 + length])
                        .unwrap();
                }
            }
        };
        assert_eq!(request["stream"], false);
        let after_mutation = mutation.map(|mutation| {
            let mut db = Connection::open(&path).unwrap();
            db.busy_timeout(Duration::from_secs(3)).unwrap();
            match mutation {
                Mutation::Target => { save_runtime_blueprint(&mut db, 1, target, edited).unwrap(); }
                Mutation::Graph => { db.execute("UPDATE SimulationEntity SET payload=json_set(payload,'$.attributes.focus',5) WHERE id=1", []).unwrap(); }
                Mutation::Head => {
                    db.execute_batch("INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,choiceSet,planningData) VALUES(46,1,10,3,1,'TURN','MIXED','COMPLETED','[]','{}'); UPDATE NarrativeBranch SET headNodeId=46 WHERE id=3;").unwrap();
                }
                Mutation::Branch => {
                    db.execute_batch("INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(4,1,'other','另一个分支',45); UPDATE Worldbook SET activeBranchId=4 WHERE id=1;").unwrap();
                }
            }
            snapshot(&db)
        });
        let response = json!({"choices":[{"message":{"content":raw},"finish_reason":finish}],
            "usage":{"prompt_tokens":31,"completion_tokens":17}})
        .to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
        socket.flush().unwrap();
        // Exactly one response: dropping the listener prevents any second paid stage.
        drop(listener);
        ServerResult {
            request,
            after_mutation,
        }
    });
    (url, worker)
}

fn audit(fixture: &Fixture, raw: &str, rejected: bool, model: &str) {
    let db = fixture.db();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let value = db.query_row("SELECT json_object('world',worldbookId,'version',worldbookVersionId,'branch',branchId,'skill',skillKey,'model',modelName,'response',response,'input',inputTokens,'output',outputTokens,'error',errorType,'prompt',skill) FROM LlmCallLog", [], |r| r.get::<_, String>(0)).unwrap();
    let value: Value = serde_json::from_str(&value).unwrap();
    assert_eq!(value["world"], 1);
    assert_eq!(value["version"], fixture.target);
    assert_eq!(value["branch"], 3);
    assert_eq!(value["skill"], "meta.world_skill_blueprint");
    assert_eq!(value["model"], model);
    assert_eq!(value["response"], raw);
    assert_eq!(value["input"], 31);
    assert_eq!(value["output"], 17);
    assert_eq!(!value["error"].is_null(), rejected);
    assert!(!fixture.paths.encryption_key_path.exists());
    assert_private_free(value["prompt"].as_str().unwrap());
}

fn assert_private_free(text: &str) {
    for marker in [
        "PRIVATE_WORLD_ANSWER",
        "PRIVATE_ORIGINAL_BIOGRAPHY",
        "PRIVATE_ORIGINAL_SETUP",
        "PRIVATE_GLOBAL_STATE",
        "PRIVATE_ACTOR_PROFILE",
        "PRIVATE_LOCATION_ANSWER",
        "PRIVATE_TASK_ANSWER",
        "PRIVATE_COMPLETION_ANCHOR",
        "PRIVATE_UNSEEN_FINDING",
        "PRIVATE_FUTURE_RESOLUTION",
        "PRIVATE_HIDDEN_LOCATION",
    ] {
        assert!(!text.contains(marker), "private source escaped: {marker}");
    }
}

#[test]
fn preview_returns_one_candidate_and_preserves_all_business_rows() {
    let fixture = Fixture::new();
    let candidate = fixture.candidate();
    let raw = candidate.to_string();
    let (url, worker) = server(&fixture, raw.clone(), "stop", None);
    fixture.model("preview-default", &url, "CHAT");
    let before = snapshot(&fixture.db());
    let mut editor = fixture.editor.clone();
    editor["narrativeGuidance"] = json!(["UNSAVED_EDITOR_GUIDANCE"]);
    let result = fixture.generate(1, fixture.target, editor).unwrap();
    let request = worker.join().unwrap().request;
    assert_eq!(result, candidate);
    assert_eq!(snapshot(&fixture.db()), before);
    let prompt = request["messages"].to_string();
    assert_private_free(&prompt);
    assert!(prompt.contains("UNSAVED_EDITOR_GUIDANCE"));
    assert!(prompt.contains("增加听潮玩法"));
    audit(&fixture, &raw, false, "preview-default");
}

#[test]
fn invalid_json_invalid_blueprint_and_truncated_response_keep_one_raw_audit() {
    for case in ["json", "blueprint", "truncated", "current_attributes"] {
        let fixture = Fixture::new();
        let mut value = fixture.candidate();
        let finish = if case == "truncated" {
            "length"
        } else {
            "stop"
        };
        let raw = match case {
            "json" => "PRIVATE_INVALID_RESPONSE not JSON".to_string(),
            "blueprint" => {
                value["actionTemplates"][0]["effects"] = json!([{"type":"PRIVATE_INVALID_EFFECT"}]);
                value.to_string()
            }
            "current_attributes" => {
                value["payloadSchema"]["ACTOR"]["attributes"][0]["max"] = json!(5);
                value["payloadSchema"]["ACTOR"]["attributes"][0]["default"] = json!(5);
                crate::services::world_blueprint::validate(&value).unwrap();
                value.to_string()
            }
            _ => value.to_string(),
        };
        let (url, worker) = server(&fixture, raw.clone(), finish, None);
        fixture.model("preview-default", &url, "CHAT");
        let before = snapshot(&fixture.db());
        let error = fixture
            .generate(1, fixture.target, fixture.editor.clone())
            .unwrap_err();
        worker.join().unwrap();
        assert!(!error.is_empty(), "{case}");
        assert!(!error.contains("PRIVATE_INVALID_RESPONSE"), "{case}");
        assert!(!error.contains(&url), "{case}");
        assert_eq!(snapshot(&fixture.db()), before, "{case}");
        audit(&fixture, &raw, true, "preview-default");
    }
}

#[test]
fn stale_target_graph_head_and_active_branch_reject_without_saving_the_candidate() {
    for mutation in [
        Mutation::Target,
        Mutation::Graph,
        Mutation::Head,
        Mutation::Branch,
    ] {
        let fixture = Fixture::new();
        let raw = fixture.candidate().to_string();
        let (url, worker) = server(&fixture, raw.clone(), "stop", Some(mutation));
        fixture.model("preview-default", &url, "CHAT");
        let error = fixture
            .generate(1, fixture.target, fixture.editor.clone())
            .unwrap_err();
        let result = worker.join().unwrap();
        assert!(!error.is_empty(), "{mutation:?}");
        assert!(!error.contains("GENERATED_PREVIEW_GUIDANCE"));
        assert_eq!(
            snapshot(&fixture.db()),
            result.after_mutation.unwrap(),
            "{mutation:?}"
        );
        audit(&fixture, &raw, true, "preview-default");
    }
}

#[test]
fn used_wrong_world_and_invalid_editor_are_rejected_before_any_call_or_audit() {
    for case in ["used", "wrong_world", "editor"] {
        let fixture = Fixture::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        fixture.model("preview-default", &url, "CHAT");
        let world = if case == "wrong_world" { 2 } else { 1 };
        let mut editor = fixture.editor.clone();
        if case == "used" {
            fixture.db().execute("INSERT INTO WorldbookSnapshot(worldbookId,branchId,title,stateSnapshot) VALUES(1,3,'已使用',?1)", [json!({"worldbookVersionId":fixture.target}).to_string()]).unwrap();
        } else if case == "editor" {
            editor["runtimeRevision"] = json!({"worldbookId":2});
        }
        let before = snapshot(&fixture.db());
        assert!(
            fixture.generate(world, fixture.target, editor).is_err(),
            "{case}"
        );
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "{case}"
        );
        assert_eq!(snapshot(&fixture.db()), before, "{case}");
        assert_eq!(
            fixture
                .db()
                .query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0,
            "{case}"
        );
    }
}

#[test]
fn configured_blueprint_chat_binding_and_preferences_override_default_chat() {
    let fixture = Fixture::new();
    let unused = TcpListener::bind("127.0.0.1:0").unwrap();
    unused.set_nonblocking(true).unwrap();
    fixture.model(
        "unused-default",
        &format!("http://{}/v1", unused.local_addr().unwrap()),
        "CHAT",
    );
    let raw = fixture.candidate().to_string();
    let (url, worker) = server(&fixture, raw.clone(), "stop", None);
    let selected = fixture.model("configured-blueprint-chat", &url, "CHAT");
    let db = fixture.db();
    db.execute(
        "UPDATE SkillTemplate SET selectedModelId=?1 WHERE key='meta.world_skill_blueprint'",
        [selected],
    )
    .unwrap();
    db.execute("UPDATE SkillVersion SET systemPrompt='CONFIGURED_BLUEPRINT_PREF',userPrompt='CONFIGURED_BLUEPRINT_USER',params=?1 WHERE templateId=(SELECT id FROM SkillTemplate WHERE key='meta.world_skill_blueprint') AND isPublished=1", [json!({"temperature":0.17}).to_string()]).unwrap();
    let before = snapshot(&db);
    fixture
        .generate(1, fixture.target, fixture.editor.clone())
        .unwrap();
    let request = worker.join().unwrap().request;
    assert_eq!(request["model"], "configured-blueprint-chat");
    assert_eq!(request["temperature"], 0.17);
    assert!(request["messages"]
        .to_string()
        .contains("CONFIGURED_BLUEPRINT_PREF"));
    assert!(request["messages"]
        .to_string()
        .contains("CONFIGURED_BLUEPRINT_USER"));
    assert_eq!(
        unused.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(snapshot(&db), before);
    audit(&fixture, &raw, false, "configured-blueprint-chat");
}

#[test]
fn decision_binding_is_never_used_as_the_blueprint_writer() {
    let fixture = Fixture::new();
    let raw = fixture.candidate().to_string();
    let (url, worker) = server(&fixture, raw.clone(), "stop", None);
    fixture.model("preview-default", &url, "CHAT");
    let decision = TcpListener::bind("127.0.0.1:0").unwrap();
    decision.set_nonblocking(true).unwrap();
    let selected = fixture.model(
        "decision-only",
        &format!("http://{}/v1", decision.local_addr().unwrap()),
        "DECISION",
    );
    fixture
        .db()
        .execute(
            "UPDATE SkillTemplate SET selectedModelId=?1 WHERE key='meta.world_skill_blueprint'",
            [selected],
        )
        .unwrap();
    let before = snapshot(&fixture.db());
    fixture
        .generate(1, fixture.target, fixture.editor.clone())
        .unwrap();
    assert_eq!(worker.join().unwrap().request["model"], "preview-default");
    assert_eq!(
        decision.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(snapshot(&fixture.db()), before);
    audit(&fixture, &raw, false, "preview-default");
}
