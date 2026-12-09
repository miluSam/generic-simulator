use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// One loopback request, no public network and no model key. Return the exact
// review input as well as a valid approved/rejected response built from its paths.
fn review_server(approved: bool) -> (ResolvedModelConfig, std::thread::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let worker = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        started.elapsed() < Duration::from_secs(10),
                        "review request missing"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("loopback accept: {error}"),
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
        let mut buffer = [0; 4096];
        let (header_end, length) = loop {
            let count = socket.read(&mut buffer).unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&buffer[..count]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let length = String::from_utf8_lossy(&bytes[..end])
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .map(|(_, value)| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                break (end + 4, length);
            }
        };
        while bytes.len() < header_end + length {
            let count = socket.read(&mut buffer).unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&buffer[..count]);
        }
        let body: Value = serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
        let input: Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        let issues = if approved {
            json!([])
        } else {
            json!([{"path":"/plan/chapter/resolution","code":"OTHER_UNSUPPORTED",
                "quote":input["plan"]["chapter"]["resolution"],"reason":"fixture material does not establish the conclusion"}])
        };
        let content =
            json!({"approved":approved,"reviewedPaths":input["requiredPaths"],"issues":issues})
                .to_string();
        let response = json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":21,"completion_tokens":13}})
        .to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
        input
    });
    (
        ResolvedModelConfig {
            name: "author-model-fixture".into(),
            provider: Some("loopback".into()),
            api_url: format!("http://{address}/v1"),
            api_key: None,
            protocol: Some("openai-chat".into()),
            network_mode: Some("DIRECT".into()),
            max_tokens: None,
            thinking_mode: None,
        },
        worker,
    )
}

#[test]
fn continuation_review_is_independently_audited_without_publishing_or_mutating_the_plan() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for approved in [false, true] {
        let root = std::env::temp_dir().join(format!(
            "yidian-author-review-{}-{}-{approved}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let paths = AppPaths {
            database_path: root.join("test.db"),
            encryption_key_path: root.join("unused.key"),
            app_data_dir: root.clone(),
            vector_dir: root.join("vector"),
            vector_model_dir: root.join("models"),
            log_dir: root.join("logs"),
            settings_path: root.join("settings"),
            clean_uninstall_script_path: root.join("unused"),
            legacy_database_path: None,
        };
        let fixture = crate::db::open_ephemeral_database().unwrap();
        fixture.execute_batch("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'fixture','TEMPLATE_JSON','{}',3);
            INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'fixture','TEMPLATE_JSON','{}');
            INSERT INTO NarrativeBranch(id,worldbookId,key,name,headNodeId) VALUES(3,1,'main','fixture',NULL);").unwrap();
        fixture
            .execute("VACUUM INTO ?1", [paths.database_path.to_str().unwrap()])
            .unwrap();
        drop(fixture);
        let context = crate::services::story_continuation::tests::context();
        let response = crate::services::story_continuation::tests::response();
        let plan = crate::services::story_continuation::validate_story_continuation(
            &context, 45, &response,
        )
        .unwrap();
        let before = plan.state_proposal.clone();
        let origin = json!({"purpose":"CONTINUE_STORY","worldbookId":1,"worldbookVersionId":1,"branchId":3,"headNodeId":45});
        let request = prepare_authoring_review(&context, &plan, origin.clone(), None).unwrap();
        let (model, worker) = review_server(approved);
        let result = runtime.block_on(review_before_commit(
            &paths,
            &model,
            &request,
            1,
            Some(1),
            3,
            false,
        ));
        let sent = worker.join().unwrap();
        assert_eq!(result.is_ok(), approved);
        if !approved {
            assert_eq!(
                result.unwrap_err(),
                "AUTHORING_REVIEW_REJECTED:OTHER_UNSUPPORTED"
            );
        }
        assert_eq!(sent["plan"], review_plan_value(&plan));
        assert_eq!(sent["sources"]["origin"], origin);
        // The production presentation contract reuses the single existing call;
        // the failed larger phase-review experiment remains isolated.
        assert_eq!(sent["contract"], "AUTHORING_CONTINUATION_PRESENTATION_V2");
        for path in ["/plan/prose", "/plan/summary"] {
            assert_eq!(sent["claims"].as_array().unwrap().iter()
                .find(|claim| claim["path"] == path).unwrap()["kind"],
                "CURRENT_SCENE_CONTINUITY");
        }
        assert!(sent.get("reviewPurpose").is_none());
        assert!(sent.get("continuityContext").is_none());
        assert!(sent["claims"]
            .as_array()
            .unwrap()
            .iter()
            .all(|claim| claim.get("phase").is_none()));
        assert_eq!(plan.state_proposal, before);
        for secret in [
            "NPC_SECRET",
            "PLAYER_SECRET",
            "WORLD_SECRET",
            "PRIVATE_MEMORY",
            "OLD_NPC_REPLY",
        ] {
            assert!(!sent.to_string().contains(secret));
        }
        let db = Connection::open(&paths.database_path).unwrap();
        let (count, input, output, error):(i64,i64,i64,Option<String>) = db.query_row(
            "SELECT COUNT(*),inputTokens,outputTokens,errorType FROM LlmCallLog WHERE worldbookId=1 AND worldbookVersionId=1 AND branchId=3 AND modelName='author-model-fixture' AND worldSkillModuleKey='AUTHORING_REVIEW'",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).unwrap();
        assert_eq!((count, input, output), (1, 21, 13));
        assert_eq!(
            error.as_deref(),
            (!approved).then_some("AUTHORING_REVIEW_REJECTED")
        );
        for table in [
            "NarrativeNode",
            "SimulationState",
            "SimulationEntity",
            "MemoryEntry",
        ] {
            assert_eq!(
                db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        // The audit is already committed independently of a later failed business transaction.
        {
            let tx = db.unchecked_transaction().unwrap();
            tx.execute(
                "UPDATE NarrativeBranch SET name='not committed' WHERE id=3",
                [],
            )
            .unwrap();
        }
        assert_eq!(
            db.query_row("SELECT name FROM NarrativeBranch WHERE id=3", [], |row| row
                .get::<_, String>(0))
                .unwrap(),
            "fixture"
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}
