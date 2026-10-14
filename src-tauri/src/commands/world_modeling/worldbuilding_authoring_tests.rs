use super::*;
#[path = "first_run_flow_tests.rs"]
mod first_run_flow_tests;

use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

#[derive(Clone, Copy)]
enum ReviewReply {
    Approve,
    Reject,
    Unavailable,
}

fn model_reply(content: &str, stream: bool) -> String {
    if stream {
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":content},"finish_reason":null}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]})
        )
    } else {
        json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":31,"completion_tokens":17}})
        .to_string()
    }
}

/// Exactly one author call and one review call on a loopback HTTP server. The
/// review response is built from the real production request's complete paths.
fn author_and_review_server(
    raw: String,
    streaming: bool,
    reply: ReviewReply,
) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for index in 0..2 {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("authoring mock accept failed: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut received = Vec::new();
            let request = loop {
                let mut buffer = [0; 4096];
                let count = socket.read(&mut buffer).unwrap();
                assert!(count > 0);
                received.extend_from_slice(&buffer[..count]);
                if let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&received[..end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if received.len() >= end + 4 + length {
                        break serde_json::from_slice::<Value>(
                            &received[end + 4..end + 4 + length],
                        )
                        .unwrap();
                    }
                }
            };
            let (status, body, is_stream) = if index == 0 {
                assert_eq!(request["stream"], streaming);
                ("200 OK", model_reply(&raw, streaming), streaming)
            } else if matches!(reply, ReviewReply::Unavailable) {
                (
                    "503 Service Unavailable",
                    "PRIVATE_PROVIDER_ERROR".into(),
                    false,
                )
            } else {
                assert_eq!(request["stream"], false);
                let packet: Value = serde_json::from_str(
                    request["messages"].as_array().unwrap().last().unwrap()["content"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap();
                let approved = matches!(reply, ReviewReply::Approve);
                let claim = packet["claims"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|claim| claim["path"].as_str().unwrap().ends_with("/resolution"))
                    .unwrap();
                let verdict = json!({"approved":approved,"reviewedPaths":packet["requiredPaths"],
                "issues":if approved {json!([])} else {json!([{
                    "path":claim["path"],"code":"IDENTITY_UNSUPPORTED",
                    "quote":claim["text"],"reason":"MOCK_REVIEW_REASON_NOT_FOR_UI"
                }])}});
                ("200 OK", model_reply(&verdict.to_string(), false), false)
            };
            requests.push(request);
            let content_type = if is_stream {
                "text/event-stream"
            } else {
                "application/json"
            };
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            socket.flush().unwrap();
        }
        // Dropping this listener also prevents an unexpected retry from being
        // accepted; approved/rejected/503 paths must finish with these two calls.
        requests
    });
    (format!("http://{address}/v1"), worker)
}

fn run_reviewed_turn(
    database: &mut Connection,
    streaming: bool,
    reply: ReviewReply,
) -> (
    WorldbuildingDialogueTurnDto,
    Value,
    Vec<Value>,
    Value,
    String,
) {
    let draft = super::worldbuilding_dialogue_tests::authored_world();
    assert!(collect_missing_world_fields(&draft).is_empty());
    let raw = json!({"assistantReply":"世界草案已整理。","readyToCreate":true,
        "missingFields":[],"worldDraft":draft})
    .to_string();
    let (url, worker) = author_and_review_server(raw.clone(), streaming, reply);
    let model = ResolvedModelConfig {
        network_mode: Some("DIRECT".into()),
        name: "author-review-loopback".into(),
        provider: Some("local-test".into()),
        api_url: url,
        api_key: None,
        protocol: Some("openai-chat".into()),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut chunks = String::new();
    let messages = vec![json!({"role":"user","content":"只为隔离测试整理完整世界。"})];
    let (turn, serialized) = if streaming {
        runtime.block_on(execute_worldbuilding_dialogue_audited(
            database,
            model,
            messages,
            None,
            Path::new("unused"),
            json!({}),
            None,
            Some(|chunk: String| chunks.push_str(&chunk)),
        ))
    } else {
        runtime.block_on(execute_worldbuilding_dialogue_audited(
            database,
            model,
            messages,
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
        ))
    }
    .unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(turn.world_draft, draft);
    assert_eq!(
        chunks,
        if streaming {
            raw.clone()
        } else {
            String::new()
        }
    );
    let serialized: Value = serde_json::from_str(&serialized).unwrap();
    assert_eq!(serialized["readyToCreate"], turn.ready_to_create);
    assert_eq!(
        serialized["authoringReviewId"],
        json!(turn.authoring_review_id)
    );
    let request: Value = serde_json::from_str(
        requests[1]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        request["plan"], draft,
        "review must receive the whole authored draft"
    );
    assert_eq!(request["sources"], json!({"kind":"NEW_WORLD"}));
    assert_eq!(
        database
            .query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(database.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE worldbookId IS NOT NULL OR worldbookVersionId IS NOT NULL OR branchId IS NOT NULL",[],|row|row.get::<_,i64>(0)).unwrap(),0);
    let author_response: String = database
        .query_row(
            "SELECT response FROM LlmCallLog WHERE skillKey='world_generation_dialogue'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        author_response, raw,
        "review does not replace original author evidence"
    );
    assert_eq!(
        database
            .query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    (turn, serialized, requests, draft, raw)
}

fn creation_input(draft: &Value, review_id: Option<i64>, mode: &str) -> CreateWorldbookInput {
    serde_json::from_value(json!({"mode":mode,"templateJson":draft.to_string(),
        "authoringReviewId":review_id}))
    .unwrap()
}

#[test]
fn both_transports_review_once_and_return_only_the_final_approved_receipt() {
    for streaming in [false, true] {
        let mut database = crate::db::open_ephemeral_database().unwrap();
        let (turn, _, _, draft, _) =
            run_reviewed_turn(&mut database, streaming, ReviewReply::Approve);
        assert!(turn.ready_to_create);
        assert!(turn.missing_fields.is_empty());
        let id = turn.authoring_review_id.unwrap();
        let payload = prepare_worldbook_payload_for_creation(
            &database,
            creation_input(&draft, Some(id), "AI_REVIEWED_JSON"),
            "悬疑",
        )
        .unwrap();
        create_worldbook_in_connection(&mut database, payload, "悬疑").unwrap();
        assert_eq!(
            database
                .query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            database
                .query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            2,
            "create must not call a provider again"
        );
    }
}

#[test]
fn rejected_or_unavailable_review_keeps_the_draft_without_claiming_readiness() {
    for streaming in [false, true] {
        for reply in [ReviewReply::Reject, ReviewReply::Unavailable] {
            let mut database = crate::db::open_ephemeral_database().unwrap();
            let (turn, serialized, _, draft, _) =
                run_reviewed_turn(&mut database, streaming, reply);
            assert!(!turn.ready_to_create);
            assert!(turn.authoring_review_id.is_none());
            assert!(!turn.missing_fields.is_empty());
            assert!(turn.assistant_reply.contains("草案已保留"));
            assert!(!serialized.to_string().contains("PRIVATE_PROVIDER_ERROR"));
            assert!(!serialized
                .to_string()
                .contains("MOCK_REVIEW_REASON_NOT_FOR_UI"));
            let rejected_id = database
                .query_row("SELECT MAX(id) FROM LlmCallLog", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap();
            assert!(prepare_worldbook_payload_for_creation(
                &database,
                creation_input(&draft, Some(rejected_id), "AI_REVIEWED_JSON"),
                "悬疑"
            )
            .is_err());
        }
    }
}

#[test]
fn reviewed_creation_binds_the_entire_draft_and_manual_import_remains_explicit() {
    let mut database = crate::db::open_ephemeral_database().unwrap();
    let (turn, _, _, draft, _) = run_reviewed_turn(&mut database, false, ReviewReply::Approve);
    let id = turn.authoring_review_id.unwrap();
    let mut changed = draft.clone();
    changed["world"]["background"] = json!("审核后修改的背景，也必须使原收据失效。");
    for input in [
        creation_input(&changed, Some(id), "AI_REVIEWED_JSON"),
        creation_input(&draft, None, "AI_REVIEWED_JSON"),
        creation_input(&draft, Some(id - 1), "AI_REVIEWED_JSON"),
    ] {
        assert!(prepare_worldbook_payload_for_creation(&database, input, "悬疑").is_err());
    }
    let old_input: CreateWorldbookInput =
        serde_json::from_value(json!({"mode":"TEMPLATE_JSON","templateJson":draft.to_string()}))
            .unwrap();
    assert!(old_input.authoring_review_id.is_none());
    assert!(prepare_worldbook_payload_for_creation(&database, old_input, "悬疑").is_ok());
    assert_eq!(
        database
            .query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
