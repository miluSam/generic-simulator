use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn mock_response(
    status: &str,
    body: String,
    streaming: bool,
) -> (String, thread::JoinHandle<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let status = status.to_string();
    let worker = thread::spawn(move || {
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
                Err(error) => panic!("local co-creation mock accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut received = Vec::new();
        let request = loop {
            let mut buffer = [0u8; 4096];
            let count = socket.read(&mut buffer).unwrap();
            assert!(count > 0, "mock request ended before a complete body");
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
                    break serde_json::from_slice::<Value>(&received[end + 4..end + 4 + length])
                        .unwrap();
                }
            }
        };
        let content_type = if streaming {
            "text/event-stream"
        } else {
            "application/json"
        };
        write!(socket,"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        request
    });
    // These are fake sentinels, not credentials. They must never enter logs.
    (
        format!("http://{address}/v1?key=URL_SECRET_SENTINEL"),
        worker,
    )
}

fn messages() -> Vec<Value> {
    vec![
        json!({"role":"system","content":build_worldbuilding_dialogue_system_prompt(Some("自定义作者约束"),"构建完整草案")}),
        json!({"role":"assistant","content":"上一轮明确尚未确定年代。"}),
        json!({"role":"user","content":build_worldbuilding_dialogue_user_prompt("雨巷书店","日常",Some(&json!({"world":{"name":"已有草案"}})),"保留人物设定，先整理地点")}),
    ]
}

fn provider_body(content: &str, streaming: bool, with_usage: bool) -> String {
    let usage = json!({"prompt_tokens":27,"completion_tokens":0});
    if streaming {
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":content},"finish_reason":null}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":if with_usage{usage}else{Value::Null}})
        )
    } else {
        json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],
            "usage":if with_usage{usage}else{Value::Null}})
        .to_string()
    }
}

fn invoke_mock(
    db: &mut Connection,
    status: &str,
    body: String,
    streaming: bool,
) -> (
    Result<(WorldbuildingDialogueTurnDto, String), String>,
    Value,
    String,
) {
    let (url, worker) = mock_response(status, body, streaming);
    let model = ResolvedModelConfig {
        name: "co-creation-mock".into(),
        provider: Some("local-test".into()),
        api_url: url,
        api_key: Some("HEADER_SECRET_SENTINEL".into()),
        protocol: Some("openai-chat".into()),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut chunks = String::new();
    let result = if streaming {
        runtime.block_on(execute_worldbuilding_dialogue_audited(
            db,
            model,
            messages(),
            None,
            Path::new("unused"),
            json!({}),
            None,
            Some(|chunk: String| chunks.push_str(&chunk)),
        ))
    } else {
        runtime.block_on(execute_worldbuilding_dialogue_audited(
            db,
            model,
            messages(),
            None,
            Path::new("unused"),
            json!({}),
            None,
            None::<fn(String)>,
        ))
    };
    (result, worker.join().unwrap(), chunks)
}

fn receipt(db: &Connection) -> Value {
    let text: String = db.query_row("SELECT json_object('world',worldbookId,'version',worldbookVersionId,'branch',branchId,'skillKey',skillKey,'prompt',skill,'response',response,'input',inputTokens,'output',outputTokens,'cost',cost,'latency',latencyMs,'errorType',errorType,'errorMessage',errorMessage) FROM LlmCallLog",[],|row|row.get(0)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn assert_audit_only(db: &Connection, log: &Value, request: &Value) {
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    for table in [
        "Worldbook",
        "WorldbookVersion",
        "NarrativeNode",
        "SimulationState",
        "SimulationEntity",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    assert!(log["world"].is_null() && log["version"].is_null() && log["branch"].is_null());
    assert_eq!(log["skillKey"], "world_generation_dialogue");
    let sent: Value = serde_json::from_str(log["prompt"].as_str().unwrap()).unwrap();
    assert_eq!(
        sent, request["messages"],
        "audit must contain actual messages, not a summary"
    );
    assert!(log["latency"].as_i64().unwrap() >= 0);
    assert!(log["cost"].is_null());
    for secret in [
        "URL_SECRET_SENTINEL",
        "HEADER_SECRET_SENTINEL",
        "BODY_SECRET_SENTINEL",
        "127.0.0.1",
    ] {
        assert!(!log.to_string().contains(secret));
    }
}

#[test]
fn provider_failures_of_both_transports_have_one_safe_unscoped_receipt() {
    for streaming in [false, true] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (result, request, _) = invoke_mock(
            &mut db,
            "401 Unauthorized",
            r#"{"error":"BODY_SECRET_SENTINEL"}"#.into(),
            streaming,
        );
        let error = result.unwrap_err();
        assert!(error.contains("HTTP 401"));
        assert!(!error.contains("SECRET_SENTINEL"));
        let log = receipt(&db);
        assert_audit_only(&db, &log, &request);
        assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
        assert!(log["response"].is_null() && log["input"].is_null() && log["output"].is_null());
    }
}

#[test]
fn returned_json_and_draft_failures_keep_raw_text_and_only_known_usage() {
    for (content, kind) in [
        (
            "模型返回了尚未整理为JSON的共创正文，不应默默失去这次响应。",
            "MODEL_JSON_INVALID",
        ),
        (
            r#"{"assistantReply":"已完成","readyToCreate":true,"worldDraft":[]}"#,
            "MODEL_OUTPUT_INVALID",
        ),
        (
            r#"{"assistantReply":"已完成","readyToCreate":true,"worldDraft":{"world":{"name":"仍缺地点"}}}"#,
            "MODEL_OUTPUT_INVALID",
        ),
    ] {
        for streaming in [false, true] {
            let mut db = crate::db::open_ephemeral_database().unwrap();
            let (result, request, _) = invoke_mock(
                &mut db,
                "200 OK",
                provider_body(content, streaming, true),
                streaming,
            );
            let (turn, _) = result.unwrap();
            assert!(!turn.ready_to_create);
            let log = receipt(&db);
            assert_audit_only(&db, &log, &request);
            assert_eq!(log["response"], content);
            assert_eq!(log["errorType"], kind);
            assert_eq!(
                log["input"],
                if streaming { Value::Null } else { json!(27) }
            );
            assert_eq!(
                log["output"],
                if streaming { Value::Null } else { json!(0) }
            );
        }
    }
}

#[test]
fn intentional_partial_draft_is_not_a_failure_and_unknown_usage_stays_null() {
    let content = r#"{"assistantReply":"地点还需要补充。","readyToCreate":false,"worldDraft":{"world":{"name":"雨巷书店"}}}"#;
    for streaming in [false, true] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (result, request, _) = invoke_mock(
            &mut db,
            "200 OK",
            provider_body(content, streaming, false),
            streaming,
        );
        let (turn, serialized) = result.unwrap();
        assert!(!turn.ready_to_create);
        assert_eq!(turn.world_draft["world"]["name"], "雨巷书店");
        assert_ne!(
            serialized, content,
            "transformed DTO is not the raw provider response"
        );
        let log = receipt(&db);
        assert_audit_only(&db, &log, &request);
        assert!(log["errorType"].is_null() && log["input"].is_null() && log["output"].is_null());
        assert_eq!(log["response"], content);
    }
}

#[test]
fn interrupted_stream_keeps_received_chunks_without_fabricating_usage_or_retrying() {
    let partial = "共创模型已发送这一段可见正文，但之后中断，尚未获得完整的JSON草案。";
    let body = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":partial},"finish_reason":null}]})
    );
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (result, request, chunks) = invoke_mock(&mut db, "200 OK", body, true);
    assert!(result.is_err());
    assert_eq!(chunks, partial);
    let log = receipt(&db);
    assert_audit_only(&db, &log, &request);
    assert_eq!(log["response"], partial);
    assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
    assert!(log["input"].is_null() && log["output"].is_null());
}

#[test]
fn audit_write_failure_is_explicit_instead_of_silently_reporting_success() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    db.execute("DROP TABLE LlmCallLog", []).unwrap();
    let content = r#"{"assistantReply":"还需整理","readyToCreate":false,"worldDraft":{"world":{"name":"书店"}}}"#;
    let (result, _, _) = invoke_mock(
        &mut db,
        "200 OK",
        provider_body(content, false, false),
        false,
    );
    assert!(result.unwrap_err().contains("保存世界共创调用审计失败"));
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM Worldbook", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
