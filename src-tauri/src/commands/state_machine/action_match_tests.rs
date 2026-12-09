use super::*;
use crate::models::IntentMatchConfirmation;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch(r#"
        INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'材料站','TEMPLATE_JSON','{}',1),(2,'异世界','TEMPLATE_JSON','{}',3);
        INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'材料站','TEMPLATE_JSON','{}');
        INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(1,1,'main','主线',10),(2,1,'other','另线',NULL),(3,2,'main','异世界',NULL);
        INSERT INTO Actor(id,worldbookId,name,isPlayable,profile) VALUES(1,1,'旅人',1,'{}');
        INSERT INTO NarrativeNode(id,worldbookId,worldbookVersionId,branchId,actorId,nodeType,mode,status,planningData) VALUES(10,1,1,1,1,'NARRATIVE','MIXED','COMPLETED','{}');
        INSERT INTO NarrativeSegment(nodeId,prose) VALUES(10,'旧旁白不可作为匹配候选。');
        INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState) VALUES(1,1,1,'工作间','检查材料','','{}','{}');
        INSERT INTO SimulationEntity(id,worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES
        (1,1,1,'ACTOR','actor-1','旅人','ACTIVE','{"isPlayable":true,"inventoryInitialized":true,"attributes":{"energy":3}}'),
        (2,1,1,'LOCATION','room','工作间','ACTIVE','{"description":"PRIVATE_DESCRIPTION_NOT_NEEDED"}'),
        (3,1,1,'TASK','task','检查材料','ACTIVE','{"progression":{"authoredFinding":"FUTURE_SECRET"}}'),
        (4,1,1,'ITEM','scanner','材料扫描器','AVAILABLE','{"quantity":1,"secret":"ITEM_SECRET"}'),
        (5,1,1,'ACTOR','remote','异地人物','ACTIVE','{"profile":{"secret":"NPC_SECRET"}}'),
        (6,1,2,'ITEM','scanner','他支扫描器','AVAILABLE','{"quantity":1}');
        INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload) VALUES
        (1,1,1,2,'ACTOR_AT','ACTIVE','{}'),(1,1,1,3,'ACTOR_FOCUS_ON','ACTIVE','{}'),(1,1,1,4,'ACTOR_OWNS_ITEM','ACTIVE','{}');
    "#).unwrap();
    let schema = get_world_state_schema(&db, 1).unwrap();
    let mut entities = schema.entity_types;
    entities
        .iter_mut()
        .find(|entry| entry.key == "ACTOR")
        .unwrap()
        .payload_schema = Some(
        json!({"attributes":[{"key":"energy","name":"电量","type":"number","min":0,"max":10}]}),
    );
    let rules = json!({"actionTemplates":[
        {"id":"scan_material_scanner","name":"扫描","intent":"use_item","kind":"ITEM","labelTemplate":"使用{itemName}扫描材料","difficulty":"低","preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"scanner"}],"effects":[{"type":"CONSUME_RESOURCE","resource":"energy","amount":2}]},
        {"id":"remote_{targetKey}","name":"交谈","intent":"talk","kind":"INTERACT","targetEntityType":"ACTOR","labelTemplate":"向{targetName}询问","isDialogueAction":true},
        {"id":"free_input","name":"自由输入","intent":"talk","kind":"SELF","labelTemplate":"说点什么","isDialogueAction":true}
    ]});
    db.execute("INSERT INTO WorldStateSchema(worldbookVersionId,entityTypes,relationTypes,transitionRules) VALUES(1,?1,?2,?3)",params![serde_json::to_string(&entities).unwrap(),serde_json::to_string(&schema.relation_types).unwrap(),rules.to_string()]).unwrap();
    db
}
fn input() -> MatchCurrentActionInput {
    MatchCurrentActionInput {
        worldbook_id: 1,
        branch_id: 1,
        expected_head_node_id: 10,
        input_text: "我把材料扫描器对准样片，读取一份仪器记录。".into(),
    }
}

fn current_task_payload() -> Value {
    json!({"privateNotes":"TASK_PRIVATE_NOTE","progression":{"version":1,
    "completedObjectiveIds":["earlier"],"chapter":{"resolution":"FUTURE_RESOLUTION"},
    "objectiveEvidence":{"earlier":{"evidence":{"text":"OLD_NPC_QUOTE_NOT_NEEDED"}}},
    "objectives":[
        {"id":"earlier","kind":"TALK","targetKey":"remote","description":"OLD_DESCRIPTION"},
        {"id":"read","kind":"INSPECT","targetKey":"room",
            "description":"用材料扫描器查看样片，读取表面记录。",
            "toolAction":{"actionId":"scan_material_scanner","itemKey":"scanner"},
            "requiredReplyText":"PRIVATE_REPLY_ANCHOR",
            "authoredFinding":{"content":"FUTURE_FINDING"}},
        {"id":"later","kind":"TALK","targetKey":"remote","description":"FUTURE_DESCRIPTION"}
    ]}})
}

fn request_with_task(payload: &Value, status: &str, current_name: &str) -> Value {
    let db = database();
    db.execute(
        "UPDATE SimulationEntity SET payload=?1,status=?2 WHERE id=3",
        params![payload.to_string(), status],
    )
    .unwrap();
    db.execute(
        "UPDATE SimulationState SET currentTask=?1 WHERE worldbookId=1 AND branchId=1",
        [current_name],
    )
    .unwrap();
    let snapshot = load(&db, 1, 1).unwrap();
    let candidates = catalog(&snapshot.context, &snapshot.scene).unwrap();
    public_request(
        &snapshot.scene,
        &snapshot.context.current_task,
        &input().input_text,
        &candidates,
    )
    .unwrap()
}

#[test]
fn matching_receives_only_the_next_public_objective_with_its_real_tool_binding() {
    let request = request_with_task(&current_task_payload(), "ACTIVE", "检查材料");
    assert_eq!(request["inputText"], input().input_text);
    assert_eq!(
        request["currentObjective"],
        json!({"taskKey":"task","objectiveId":"read","kind":"INSPECT",
        "targetKey":"room","description":"用材料扫描器查看样片，读取表面记录。",
        "toolAction":{"actionId":"scan_material_scanner","itemKey":"scanner"}})
    );
    assert_eq!(request["candidates"].as_array().unwrap().len(), 1);
    assert!(request["candidates"][0]["costs"][0]
        .as_str()
        .unwrap()
        .contains('3'));
    for hidden in [
        "TASK_PRIVATE_NOTE",
        "FUTURE_RESOLUTION",
        "OLD_NPC_QUOTE_NOT_NEEDED",
        "OLD_DESCRIPTION",
        "PRIVATE_REPLY_ANCHOR",
        "FUTURE_FINDING",
        "FUTURE_DESCRIPTION",
        "authoredFinding",
        "requiredReplyText",
    ] {
        assert!(!request.to_string().contains(hidden), "{hidden}");
    }
}

#[test]
fn ledger_input_keeps_every_field_and_uses_only_the_current_location_goal_as_context() {
    let db = database();
    let mut payload = current_task_payload();
    payload["progression"]["objectives"][1]
        .as_object_mut()
        .unwrap()
        .remove("toolAction");
    let description =
        "把接收簿翻到七月十二日那一行，看清日期、收件编号、书名、件数和送件人栏的记载。";
    payload["progression"]["objectives"][1]["description"] = json!(description);
    db.execute(
        "UPDATE SimulationEntity SET payload=?1 WHERE id=3",
        [payload.to_string()],
    )
    .unwrap();
    let rule = json!({"id":"inspect_{targetKey}","name":"调查","kind":"INTERACT","targetEntityType":"LOCATION",
        "intent":"inspect","labelTemplate":"查看{targetName}","preconditions":[{"type":"SAME_LOCATION"}],"effects":[]});
    db.execute("UPDATE WorldStateSchema SET transitionRules=json_insert(transitionRules,'$.actionTemplates[#]',json(?1))",[rule.to_string()]).unwrap();
    let snapshot = load(&db, 1, 1).unwrap();
    let before = snapshot.baseline.clone();
    let candidates = catalog(&snapshot.context, &snapshot.scene).unwrap();
    assert!(candidates
        .iter()
        .any(|candidate| candidate.display.action_id == "inspect_room"));
    let original =
        "翻到接收簿七月十二日那一行，看看日期、收件编号、书名、件数和送件人分别写了什么。";
    input_guard(original).unwrap();
    let request = public_request(
        &snapshot.scene,
        &snapshot.context.current_task,
        original,
        &candidates,
    )
    .unwrap();
    assert_eq!(request["inputText"], original);
    assert_eq!(
        request["currentObjective"],
        json!({"taskKey":"task","objectiveId":"read","kind":"INSPECT",
        "targetKey":"room","description":description})
    );
    assert!(!request.to_string().contains("FUTURE_FINDING"));
    assert_eq!(load(&db, 1, 1).unwrap().baseline, before);
    // A same-name task is not resolved by selecting whichever appears first.
    db.execute("INSERT INTO SimulationEntity(worldbookId,branchId,entityType,entityKey,name,status,payload) VALUES(1,1,'TASK','duplicate','检查材料','ACTIVE',?1)",[payload.to_string()]).unwrap();
    let duplicate_id = db.last_insert_rowid();
    db.execute("INSERT INTO SimulationRelation(worldbookId,branchId,fromEntityId,toEntityId,relationType,status,payload) VALUES(1,1,1,?1,'ACTOR_FOCUS_ON','ACTIVE','{}')",[duplicate_id]).unwrap();
    let changed = load(&db, 1, 1).unwrap();
    let request = public_request(
        &changed.scene,
        &changed.context.current_task,
        original,
        &catalog(&changed.context, &changed.scene).unwrap(),
    )
    .unwrap();
    assert!(request.get("currentObjective").is_none());
}

#[test]
fn matching_omits_hidden_completed_noncurrent_or_invalid_goal_context() {
    let original = current_task_payload();
    for (status, name) in [
        ("COMPLETED", "检查材料"),
        ("HIDDEN", "检查材料"),
        ("ACTIVE", "另一任务"),
    ] {
        assert!(request_with_task(&original, status, name)
            .get("currentObjective")
            .is_none());
    }
    let mut variants = vec![];
    for (key, value) in [
        ("isVisible", json!(false)),
        ("visible", json!(false)),
        ("hidden", json!(true)),
    ] {
        let mut payload = original.clone();
        payload[key] = value;
        variants.push(payload);
    }
    for visibility in ["PRIVATE", "SECRET"] {
        let mut payload = original.clone();
        payload["visibility"] = json!(visibility);
        variants.push(payload);
    }
    for (key, value) in [
        ("version", json!(2)),
        ("completedObjectiveIds", json!(["unknown"])),
        ("completedObjectiveIds", json!(["earlier", "earlier"])),
        ("completedObjectiveIds", json!(["earlier", "read", "later"])),
    ] {
        let mut payload = original.clone();
        payload["progression"][key] = value;
        variants.push(payload);
    }
    for (key, value) in [
        ("id", json!("earlier")),
        ("targetKey", json!("remote-room")),
        ("toolAction", json!(null)),
        (
            "toolAction",
            json!({"actionId":"invented","itemKey":"scanner"}),
        ),
        (
            "toolAction",
            json!({"actionId":"scan_material_scanner","itemKey":"scanner","secret":"extra"}),
        ),
    ] {
        let mut payload = original.clone();
        payload["progression"]["objectives"][1][key] = value;
        variants.push(payload);
    }
    for payload in variants {
        assert!(request_with_task(&payload, "ACTIVE", "检查材料")
            .get("currentObjective")
            .is_none());
    }
}
fn matched() -> Value {
    json!({"status":"MATCHED","selection":{"actionId":"scan_material_scanner","kind":"ITEM","targetEntityType":"ITEM","targetEntityKey":"scanner"},"coversWholeInput":true,"constraintsSatisfied":true})
}
fn confirmation(revision: String, candidate: &ActionMatchCandidate) -> GenerateNarrativeTurnInput {
    GenerateNarrativeTurnInput {
        worldbook_id: 1,
        branch_id: Some(1),
        mode: "CHOICE".into(),
        selected_choice: Some(candidate.label.clone()),
        custom_input: Some(input().input_text),
        target_entity_type: Some("ITEM".into()),
        target_entity_key: Some("scanner".into()),
        action_id: Some(candidate.action_id.clone()),
        interaction_mode: Some("FREE_ROAM".into()),
        intent_match_confirmation: Some(IntentMatchConfirmation { revision }),
        continuation_revision_call_id: None,
        opening_mode: None,
        continuation_worldbook_version_id: None,
    }
}

#[test]
fn catalog_uses_exact_public_fresh_actions_and_actual_cost_not_private_task_or_npc_data() {
    let db = database();
    let state = load(&db, 1, 1).unwrap();
    let choices = catalog(&state.context, &state.scene).unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].display.action_id, "scan_material_scanner");
    assert!(choices[0].display.costs[0].contains('3') && choices[0].display.costs[0].contains('1'));
    let request = public_request(
        &state.scene,
        &state.context.current_task,
        &input().input_text,
        &choices,
    )
    .unwrap();
    for secret in [
        "NPC_SECRET",
        "FUTURE_SECRET",
        "ITEM_SECRET",
        "PRIVATE_DESCRIPTION_NOT_NEEDED",
        "异地人物",
        "他支扫描器",
        "说点什么",
    ] {
        assert!(!request.to_string().contains(secret), "{secret}");
    }
    db.execute(
        "UPDATE SimulationEntity SET payload=json_set(payload,'$.visibility','PRIVATE') WHERE id=4",
        [],
    )
    .unwrap();
    let hidden = load(&db, 1, 1).unwrap();
    assert!(catalog(&hidden.context, &hidden.scene).unwrap().is_empty());
    db.execute(
        "UPDATE SimulationEntity SET payload=json_remove(payload,'$.visibility') WHERE id=4",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE SimulationEntity SET payload=json_set(payload,'$.attributes.energy',1) WHERE id=1",
        [],
    )
    .unwrap();
    let state = load(&db, 1, 1).unwrap();
    assert!(catalog(&state.context, &state.scene).unwrap().is_empty());
}

#[test]
fn same_execution_id_with_a_second_kind_cannot_issue_a_different_template_receipt() {
    let db = database();
    let rules = json!({"actionTemplates":[
        {"id":"inspect_{targetKey}","name":"调查","kind":"LOCATION","intent":"inspect","labelTemplate":"调查{targetName}","effects":[]},
        {"id":"inspect_{targetKey}","name":"调查","kind":"INTERACT","targetEntityType":"LOCATION","intent":"inspect","labelTemplate":"调查{targetName}","effects":[]}
    ]});
    db.execute(
        "UPDATE WorldStateSchema SET transitionRules=?1",
        [rules.to_string()],
    )
    .unwrap();
    let state = load(&db, 1, 1).unwrap();
    assert_eq!(
        state
            .scene
            .action_groups
            .iter()
            .flat_map(|group| &group.actions)
            .filter(|action| action.id == "inspect_room")
            .count(),
        2
    );
    assert!(catalog(&state.context, &state.scene).unwrap().is_empty());
}

#[test]
fn receipt_binds_original_full_tuple_database_and_expiry_without_writing_business_state() {
    let db = database();
    let state = load(&db, 1, 1).unwrap();
    let candidate = catalog(&state.context, &state.scene).unwrap().remove(0);
    let path = Path::new("action-match-test-memory");
    let token = issue(path, &input(), &state, candidate.clone(), 37).unwrap();
    let valid = confirmation(token, &candidate.display);
    let meta = validate_action_match_confirmation(&db, path, &valid)
        .unwrap()
        .unwrap();
    assert_eq!(meta["sourceCallId"], 37);
    for case in 0..7 {
        let mut changed = valid.clone();
        match case {
            0 => changed.custom_input = Some(format!("{} ", input().input_text)),
            1 => changed.action_id = Some("free_input".into()),
            2 => changed.target_entity_key = Some("other".into()),
            3 => changed.mode = "DIALOGUE".into(),
            4 => changed.branch_id = Some(2),
            5 => changed.worldbook_id = 2,
            _ => changed.selected_choice = Some("擅自改标签".into()),
        };
        assert!(
            validate_action_match_confirmation(&db, path, &changed).is_err(),
            "case {case}"
        );
    }
    assert!(validate_action_match_confirmation(&db, Path::new("other-db"), &valid).is_err());
    let mut receipt = RECEIPTS
        .get()
        .unwrap()
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.token == valid.intent_match_confirmation.as_ref().unwrap().revision)
        .unwrap()
        .clone();
    receipt.at = Instant::now() - TTL - Duration::from_secs(1);
    assert!(check_confirmation(&receipt, &valid, &state).is_err());
    assert_eq!(state.baseline, load(&db, 1, 1).unwrap().baseline);
}

#[test]
fn confirmation_rejects_head_graph_rule_author_and_active_branch_changes() {
    for mutation in [
        "UPDATE SimulationEntity SET payload=json_set(payload,'$.quantity',0) WHERE id=4",
        "UPDATE SimulationRelation SET status='INACTIVE' WHERE relationType='ACTOR_OWNS_ITEM'",
        "UPDATE SimulationEntity SET sourceNodeId=9 WHERE id=2",
        "UPDATE SimulationState SET currentTime='稍后'",
        "UPDATE WorldStateSchema SET transitionRules='{}'",
        "UPDATE WorldbookVersion SET rules='只能在另一地点扫描'",
        "UPDATE Worldbook SET activeBranchId=2 WHERE id=1",
        "UPDATE NarrativeBranch SET headNodeId=NULL WHERE id=1",
    ] {
        let db = database();
        let state = load(&db, 1, 1).unwrap();
        let candidate = catalog(&state.context, &state.scene).unwrap().remove(0);
        let path = Path::new("action-match-cas-test");
        let token = issue(path, &input(), &state, candidate.clone(), 38).unwrap();
        let valid = confirmation(token, &candidate.display);
        db.execute(mutation, []).unwrap();
        assert!(
            validate_action_match_confirmation(&db, path, &valid).is_err(),
            "{mutation}"
        );
    }
}

#[cfg(windows)]
#[test]
fn canonical_windows_database_receipt_survives_both_confirmation_checks() {
    let source = database();
    let mut bytes = [0_u8; 12];
    getrandom::fill(&mut bytes).unwrap();
    let path = std::env::temp_dir().join(format!(
        "yidian-action-match-canonical-{}.sqlite",
        hex::encode(bytes)
    ));
    source
        .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
        .unwrap();
    drop(source);
    let canonical = std::fs::canonicalize(&path).unwrap();
    // This is the actual transformation in AppState::freeze_paths_for_request,
    // not a simulated prefix or a relaxed path comparison.
    assert_ne!(path, canonical);
    let mut db = Connection::open(&canonical).unwrap();
    let snapshot = load(&db, 1, 1).unwrap();
    let candidate = catalog(&snapshot.context, &snapshot.scene)
        .unwrap()
        .remove(0);
    let old_token = issue(&path, &input(), &snapshot, candidate.clone(), 41).unwrap();
    let old_input = confirmation(old_token, &candidate.display);
    assert_eq!(
        validate_action_match_confirmation(&db, &canonical, &old_input).unwrap_err(),
        EXPIRED
    );

    let token = issue(&canonical, &input(), &snapshot, candidate.clone(), 42).unwrap();
    let valid = confirmation(token, &candidate.display);
    let first = validate_action_match_confirmation(&db, &canonical, &valid)
        .unwrap()
        .unwrap();
    assert_eq!(first["sourceCallId"], 42);
    let transaction = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let second = validate_action_match_confirmation(&transaction, &canonical, &valid)
        .unwrap()
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(
        snapshot.baseline,
        load(&transaction, 1, 1).unwrap().baseline
    );
    transaction.rollback().unwrap();

    // A different database with identical business rows must remain invalid.
    let other_path = path.with_extension("other.sqlite");
    db.execute("VACUUM INTO ?1", [other_path.to_string_lossy().as_ref()])
        .unwrap();
    let other_canonical = std::fs::canonicalize(&other_path).unwrap();
    let other = Connection::open(&other_canonical).unwrap();
    assert!(validate_action_match_confirmation(&other, &other_canonical, &valid).is_err());
    drop(other);
    drop(db);
    std::fs::remove_file(other_path).unwrap();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn event_lock_and_unopened_scope_are_not_matchable_even_without_player_free_precondition() {
    let db = database();
    db.execute("UPDATE SimulationEntity SET payload=json_object('lifecycle',json_object('interactionMode','STORY_LOCKED','freeInputAllowed',0)) WHERE id=3",[]).unwrap();
    let state = load(&db, 1, 1).unwrap();
    assert!(catalog(&state.context, &state.scene).is_err());
    db.execute("UPDATE NarrativeBranch SET headNodeId=NULL WHERE id=1", [])
        .unwrap();
    assert!(load(&db, 1, 1).is_err());
    assert!(load(&db, 2, 1).is_err());
}

fn mock(body: String, status: &str) -> (ResolvedModelConfig, thread::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let status = status.to_string();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("mock accept: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut bytes = vec![];
        let request = loop {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(end) = bytes.windows(4).position(|p| p == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let count = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if bytes.len() >= end + 4 + count {
                    break serde_json::from_slice::<Value>(&bytes[end + 4..end + 4 + count])
                        .unwrap();
                }
            }
        };
        write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        request
    });
    (
        ResolvedModelConfig {
            network_mode: None,
            name: "local-match-mock".into(),
            provider: Some("local".into()),
            api_url: format!("http://{addr}/v1?key=URL_SECRET_SENTINEL"),
            api_key: Some("HEADER_SECRET_SENTINEL".into()),
            protocol: Some("openai-chat".into()),
            max_tokens: None,
            thinking_mode: None,
        },
        worker,
    )
}
fn paths(path: PathBuf) -> AppPaths {
    AppPaths {
        database_path: path.clone(),
        app_data_dir: path.clone(),
        vector_dir: path.clone(),
        vector_model_dir: path.clone(),
        log_dir: path.clone(),
        settings_path: path.clone(),
        clean_uninstall_script_path: path.clone(),
        encryption_key_path: path.with_extension("unused-key"),
        legacy_database_path: None,
    }
}

#[test]
fn localhost_match_has_one_audit_and_no_business_writes_even_when_provider_or_json_fails() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for case in 0..4 {
        let db = database();
        let mut bytes = [0_u8; 12];
        getrandom::fill(&mut bytes).unwrap();
        let path =
            std::env::temp_dir().join(format!("yidian-action-match-{}.sqlite", hex::encode(bytes)));
        db.execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .unwrap();
        drop(db);
        let paths = paths(path.clone());
        let db = Connection::open(&path).unwrap();
        let snapshot = load(&db, 1, 1).unwrap();
        let before = snapshot.baseline.clone();
        let candidates = catalog(&snapshot.context, &snapshot.scene).unwrap();
        let request = public_request(
            &snapshot.scene,
            &snapshot.context.current_task,
            &input().input_text,
            &candidates,
        )
        .unwrap();
        drop(db);
        let content = match case {
            0 => matched().to_string(),
            1 => "not JSON".into(),
            2 => "{\"status\":\"MATCHED\",\"effects\":[\"injected\"]}".into(),
            _ => "PROVIDER_SECRET_SENTINEL".into(),
        };
        let body = if case == 3 {
            content.clone()
        } else {
            json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}]}).to_string()
        };
        let (model, worker) = mock(
            body,
            if case == 3 {
                "401 Unauthorized"
            } else {
                "200 OK"
            },
        );
        let result = runtime.block_on(execute_match(
            &paths,
            &input(),
            snapshot,
            candidates,
            model,
            request,
        ));
        let sent = worker.join().unwrap();
        assert_eq!(sent["max_tokens"], 2048);
        assert_eq!(sent["temperature"], 0);
        assert_eq!(result.is_ok(), case == 0);
        let db = Connection::open(&path).unwrap();
        assert_eq!(before, load(&db, 1, 1).unwrap().baseline);
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let (prompt, raw, input_tokens, output_tokens, error): (
            String,
            Option<String>,
            Option<i64>,
            Option<i64>,
            Option<String>,
        ) = db
            .query_row(
                "SELECT skill,response,inputTokens,outputTokens,errorType FROM LlmCallLog",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&prompt).unwrap(),
            sent["messages"]
        );
        assert!(input_tokens.is_none() && output_tokens.is_none());
        assert_eq!(error.is_none(), case == 0);
        if case != 3 {
            assert_eq!(raw.as_deref(), Some(content.as_str()));
        } else {
            assert!(raw.is_none());
        }
        let log = format!("{prompt}{raw:?}{error:?}{result:?}");
        for secret in [
            "URL_SECRET_SENTINEL",
            "HEADER_SECRET_SENTINEL",
            "PROVIDER_SECRET_SENTINEL",
            "NPC_SECRET",
            "FUTURE_SECRET",
            "ITEM_SECRET",
        ] {
            assert!(!log.contains(secret), "{secret}");
        }
        if let Ok(result) = result {
            let meta = validate_action_match_confirmation(
                &db,
                &path,
                &confirmation(result.revision, result.candidate.as_ref().unwrap()),
            )
            .unwrap()
            .unwrap();
            assert_eq!(meta["sourceCallId"], 1);
        }
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn gemini_native_action_match_uses_thinking_safe_budget_and_filters_thoughts() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let path = std::env::temp_dir().join(format!(
        "action-match-gemini-{}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    {
        let source = database();
        source
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .unwrap();
    }
    let db = Connection::open(&path).unwrap();
    let snapshot = load(&db, 1, 1).unwrap();
    let candidates = catalog(&snapshot.context, &snapshot.scene).unwrap();
    let request = public_request(
        &snapshot.scene,
        &snapshot.context.current_task,
        &input().input_text,
        &candidates,
    )
    .unwrap();
    drop(db);

    let reply = matched();
    let wire = json!({
        "candidates": [{
            "content": {
                "parts": [
                    {"text": "NEVER_LOG_MATCH_THOUGHT", "thought": true},
                    {"text": reply.to_string()}
                ]
            },
            "finishReason": "STOP"
        }],
        "usageMetadata": {
            "promptTokenCount": 55,
            "candidatesTokenCount": 14,
            "thoughtsTokenCount": 120
        }
    })
    .to_string();
    let (mut model, worker) = mock(wire, "200 OK");
    model.name = "gemini-2.5-pro".into();
    model.provider = Some("gemini".into());
    model.protocol = Some("gemini-native".into());
    model.api_url = model.api_url.split('?').next().unwrap().trim_end_matches("/v1").to_string();
    model.api_key = None;

    let mut paths = crate::app_state::AppPaths {
        app_data_dir: std::env::temp_dir(),
        database_path: path.clone(),
        vector_dir: "unused".into(),
        vector_model_dir: "unused".into(),
        log_dir: "unused".into(),
        settings_path: "unused".into(),
        clean_uninstall_script_path: "unused".into(),
        encryption_key_path: "unused".into(),
        legacy_database_path: None,
    };
    paths.database_path = path.clone();

    let matched = runtime
        .block_on(execute_match(&paths, &input(), snapshot, candidates, model, request))
        .unwrap();
    let sent = worker.join().unwrap();
    assert_eq!(sent["generationConfig"]["maxOutputTokens"], 8192);
    assert_eq!(sent["generationConfig"]["temperature"], 0);
    assert_eq!(matched.status, "MATCHED");

    let db = Connection::open(&path).unwrap();
    let (provider_name, response, in_tok, out_tok): (Option<String>, String, Option<i64>, Option<i64>) = db
        .query_row(
            "SELECT providerName,response,inputTokens,outputTokens FROM LlmCallLog",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(provider_name.as_deref(), Some("gemini"));
    assert_eq!(response, reply.to_string());
    assert_eq!(in_tok, Some(55));
    assert!(matches!(out_tok, Some(14 | 134)));
    assert!(!response.contains("NEVER_LOG_MATCH_THOUGHT"));
    drop(db);
    let _ = std::fs::remove_file(path);
}
