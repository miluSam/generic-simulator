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
pub(super) enum ReviewReply {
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
    worldbuilding_sequence_server(vec![
        MockReply::Content(raw, streaming),
        MockReply::Review(reply),
    ])
}

/// Production design-flow fixture: an optional author/review means the server
/// closes after the expected stop point, so an accidental extra call is visible.
pub(super) fn blueprint_author_review_server(
    blueprint: String,
    author: Option<Result<String, ()>>,
    streaming: bool,
    review: Option<ReviewReply>,
) -> (String, thread::JoinHandle<Vec<Value>>) {
    let mut replies = vec![MockReply::Content(blueprint, false)];
    if let Some(author) = author {
        replies.push(match author {
            Ok(raw) => MockReply::Content(raw, streaming),
            Err(()) => MockReply::Unavailable,
        });
    }
    if let Some(review) = review {
        replies.push(MockReply::Review(review));
    }
    worldbuilding_sequence_server(replies)
}

enum MockReply {
    Content(String, bool),
    Review(ReviewReply),
    Unavailable,
}

fn worldbuilding_sequence_server(
    replies: Vec<MockReply>,
) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for reply in replies {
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
            let (status, body, is_stream) = if let MockReply::Content(raw, streaming) = &reply {
                assert_eq!(request["stream"], *streaming);
                ("200 OK", model_reply(raw, *streaming), *streaming)
            } else if matches!(
                reply,
                MockReply::Unavailable | MockReply::Review(ReviewReply::Unavailable)
            ) {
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
                let approved = matches!(reply, MockReply::Review(ReviewReply::Approve));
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
        // accepted; each success/rejection/503 path has a fixed call budget.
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
        max_tokens: None,
        thinking_mode: None,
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
    assert_eq!(request["contract"], "AUTHORING_NEW_WORLD_SETUP_V2");
    let system = requests[1]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("同一待调查物件或材料"));
    assert!(system.contains("仅凭“眼前/那盒”或未明说视线关系不能认定矛盾"));
    // The wire request checks only original leaves; projections cannot move
    // props or promote an NPC's full statement into a world fact.
    for claim in request["claims"].as_array().unwrap() {
        assert_eq!(
            request.pointer(claim["path"].as_str().unwrap()),
            Some(&claim["text"])
        );
    }
    assert!(request["claims"]
        .as_array()
        .unwrap()
        .iter()
        .any(|claim| claim["path"] == "/plan/initialState/location"
            && claim["kind"] == "AUTHORED_INITIAL_PLACEMENT"));
    assert_eq!(
        database
            .query_row("SELECT COUNT(*) FROM LlmCallLog WHERE skillKey<>'story.authoring_span_repair'", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        2,
        "被拒时另有一次自动措辞修订，单独计"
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
            // 具体理由不经过前端，但下一轮作者能按同一份草案找回
            let findings = super::previous_review_findings(&database, Some(&draft));
            assert_eq!(
                findings.iter().any(|f| f["reason"] == "MOCK_REVIEW_REASON_NOT_FOR_UI"),
                matches!(reply, ReviewReply::Reject)
            );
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

#[test]
fn worldbuilding_writer_contract_clarifies_target_location_without_requiring_a_prop_graph() {
    let prompt = build_worldbuilding_dialogue_system_prompt(None, "保留用户题材与人物风格。");
    assert!(prompt.contains(
        "同一待调查物件/材料在开场、地点描述、NPC完整说法与调查目标中的指代和位置要一致"
    ));
    assert!(prompt.contains("普通背景物无需逐件建实体"));
    assert!(prompt.contains("TRAVEL只移动人物"));
    assert!(prompt.contains("保留用户题材与人物风格。"));
}

#[test]
fn frozen_review_at_original_prompt_limit_still_creates_the_exact_world_without_a_new_call() {
    let mut draft = super::worldbuilding_dialogue_tests::authored_world();
    draft["world"]["background"] = json!("");
    let base = AuthoringReviewRequest::frozen_new_world_for_test(draft.clone()).unwrap();
    // A real, structurally playable draft at the old 60,000-character limit.
    // Background remains original author data, not a fake extra review field.
    let padding = 60_000 - base.saved_prompt().chars().count();
    assert!(padding > 1_000);
    draft["world"]["background"] = json!("景".repeat(padding));
    let frozen = AuthoringReviewRequest::frozen_new_world_for_test(draft.clone()).unwrap();
    assert_eq!(frozen.saved_prompt().chars().count(), 60_000);
    assert!(
        new_world_review_request(&draft).is_err(),
        "new review budget is not relaxed"
    );
    assert!(collect_missing_world_fields(&draft).is_empty());

    let messages: Vec<Value> = serde_json::from_str(frozen.saved_prompt()).unwrap();
    let packet: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    let response = json!({"approved":true,"reviewedPaths":packet["requiredPaths"],"issues":[]});
    let mut database = crate::db::open_ephemeral_database().unwrap();
    database.execute("INSERT INTO LlmCallLog(worldSkillModuleKey,skillKey,skillVersion,modelName,skill,response) VALUES('AUTHORING_REVIEW','story.authoring_evidence_review',1,'offline-receipt-fixture',?1,?2)",
        params![frozen.saved_prompt(),response.to_string()]).unwrap();
    let id = database.last_insert_rowid();
    let mut changed = draft.clone();
    changed["world"]["background"] = json!("异".repeat(padding));
    assert!(prepare_worldbook_payload_for_creation(
        &database,
        creation_input(&changed, Some(id), "AI_REVIEWED_JSON"),
        "悬疑"
    )
    .is_err());

    let payload = prepare_worldbook_payload_for_creation(
        &database,
        creation_input(&draft, Some(id), "AI_REVIEWED_JSON"),
        "悬疑",
    )
    .unwrap();
    let version_id = create_worldbook_in_connection(&mut database, payload, "悬疑").unwrap();
    let stored: String = database
        .query_row(
            "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
            [version_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), draft);
    assert_eq!(
        database
            .query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn a_rejected_wording_is_repaired_in_place_and_approved_without_the_author() {
    // 风脊站：核验指出具体原文后，只改那段再核验，不让作者整份重写
    let mut database = crate::db::open_ephemeral_database().unwrap();
    let draft = super::worldbuilding_dialogue_tests::authored_world();
    // 模拟核验挑的是第一处 /resolution 原文
    fn first_resolution(value: &Value) -> Option<String> {
        match value {
            Value::Object(map) => map.get("resolution").and_then(Value::as_str).map(str::to_string)
                .or_else(|| map.values().find_map(first_resolution)),
            Value::Array(items) => items.iter().find_map(first_resolution),
            _ => None,
        }
    }
    let resolution = first_resolution(&draft).unwrap();
    let raw = json!({"assistantReply":"世界草案已整理。","readyToCreate":true,"missingFields":[],"worldDraft":draft}).to_string();
    let edits = json!({"edits":[{"quote":resolution,"replacement":format!("{resolution}具体经过还说不准。")}]}).to_string();
    let (url, worker) = worldbuilding_sequence_server(vec![
        MockReply::Content(raw, false),
        MockReply::Review(ReviewReply::Reject),
        MockReply::Content(edits, false),
        MockReply::Review(ReviewReply::Approve),
    ]);
    let model = ResolvedModelConfig {
        network_mode: Some("DIRECT".into()),
        name: "author-review-loopback".into(),
        provider: Some("local-test".into()),
        api_url: url,
        api_key: None,
        protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (turn, _) = runtime
        .block_on(execute_worldbuilding_dialogue_audited(
            &mut database,
            model,
            vec![json!({"role":"user","content":"只为隔离测试整理完整世界。"})],
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
        ))
        .unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    assert!(turn.authoring_review_id.is_some());
    assert!(first_resolution(&turn.world_draft).unwrap().ends_with("具体经过还说不准。"));
    assert!(turn.assistant_reply.contains("1 处措辞已自动改好"));
    // 修订请求只带核验的发现与草案，不带规则；核验通过的就是改过的这一份
    let repair: Value = serde_json::from_str(requests[2]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap_or_else(|| panic!("{}", requests[2]))).unwrap();
    assert_eq!(repair["findings"][0]["quote"], resolution);
    assert!(repair["draft"].get("actionTemplates").is_none());
    let reviewed: Value = serde_json::from_str(requests[3]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap()).unwrap();
    assert_eq!(reviewed["plan"], turn.world_draft);
    // 复核只看改动过的字段及其所在章节，并注明依据的完整核验
    let first: Value = serde_json::from_str(requests[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap()).unwrap();
    assert!(reviewed["recheck"]["basedOnReviewCallId"].as_i64().is_some());
    let scoped = reviewed["requiredPaths"].as_array().unwrap().len();
    assert!(scoped > 0 && scoped < first["requiredPaths"].as_array().unwrap().len(), "{scoped}");
    let id = turn.authoring_review_id.unwrap();
    assert!(prepare_worldbook_payload_for_creation(&database,
        creation_input(&turn.world_draft, Some(id), "AI_REVIEWED_JSON"), "悬疑").is_ok());
    // 复核范围外的字段被改过，就不能沿用完整核验的结论
    let mut outside = turn.world_draft.clone();
    outside["world"]["summary"] = json!("复核之后才改的简介。");
    assert!(prepare_worldbook_payload_for_creation(&database,
        creation_input(&outside, Some(id), "AI_REVIEWED_JSON"), "悬疑").is_err());
}

#[test]
fn a_player_fix_round_reviews_only_what_changed_since_the_rejected_review() {
    let mut database = crate::db::open_ephemeral_database().unwrap();
    let draft = super::worldbuilding_dialogue_tests::authored_world();
    fn first_resolution(value: &Value) -> Option<String> {
        match value {
            Value::Object(map) => map.get("resolution").and_then(Value::as_str).map(str::to_string)
                .or_else(|| map.values().find_map(first_resolution)),
            Value::Array(items) => items.iter().find_map(first_resolution),
            _ => None,
        }
    }
    let model = |url: String| ResolvedModelConfig {
        network_mode: Some("DIRECT".into()), name: "author-review-loopback".into(),
        provider: Some("local-test".into()), api_url: url, api_key: None, protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    // 第一轮：完整核验被拒；自动修订给的原文不在草案里，改不了，交给玩家
    let raw = json!({"assistantReply":"世界草案已整理。","readyToCreate":true,"missingFields":[],"worldDraft":draft}).to_string();
    let (url, worker) = worldbuilding_sequence_server(vec![
        MockReply::Content(raw, false),
        MockReply::Review(ReviewReply::Reject),
        MockReply::Content(json!({"edits":[{"quote":"草案里没有这句","replacement":"x"}]}).to_string(), false),
    ]);
    let (first, _) = runtime.block_on(execute_worldbuilding_dialogue_audited(&mut database, model(url),
        vec![json!({"role":"user","content":"整理世界"})], None, Path::new("unused"), json!({}), None, None::<fn(String)>)).unwrap();
    worker.join().unwrap();
    assert!(!first.ready_to_create);
    let rejected_id: i64 = database.query_row("SELECT MAX(id) FROM LlmCallLog WHERE skillKey='story.authoring_evidence_review'", [], |r| r.get(0)).unwrap();
    // 作者修订提示能找回被拒的具体原文
    assert!(!super::previous_review_findings(&database, Some(&first.world_draft)).is_empty());

    // 第二轮：玩家按「修正」，作者改了被指出的阶段归纳；核验只看改动处及其章节
    let mut fixed = first.world_draft.clone();
    let resolution = first_resolution(&fixed).unwrap();
    let text = fixed.to_string().replacen(&resolution, &format!("{resolution}具体经过还说不准。"), 1);
    fixed = serde_json::from_str(&text).unwrap();
    let raw = json!({"assistantReply":"改好了。","readyToCreate":true,"missingFields":[],"worldDraft":fixed}).to_string();
    let (url, worker) = worldbuilding_sequence_server(vec![
        MockReply::Content(raw, false),
        MockReply::Review(ReviewReply::Approve),
    ]);
    let (second, _) = runtime.block_on(execute_worldbuilding_dialogue_audited(&mut database, model(url),
        vec![json!({"role":"user","content":"请只修正草案中的这些问题，其余设定保持不变"})], None, Path::new("unused"),
        json!({}), Some(first.world_draft.clone()), None::<fn(String)>)).unwrap();
    let requests = worker.join().unwrap();
    assert!(second.ready_to_create, "{:?}", second.missing_fields);
    let reviewed: Value = serde_json::from_str(requests[1]["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap()).unwrap();
    assert_eq!(reviewed["recheck"]["basedOnReviewCallId"], json!(rejected_id));
    assert!(reviewed["requiredPaths"].as_array().unwrap().len() < reviewed["claims"].as_array().unwrap().len());
    let id = second.authoring_review_id.unwrap();
    assert!(prepare_worldbook_payload_for_creation(&database,
        creation_input(&second.world_draft, Some(id), "AI_REVIEWED_JSON"), "悬疑").is_ok());
}
