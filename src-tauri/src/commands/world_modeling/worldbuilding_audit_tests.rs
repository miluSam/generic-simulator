use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
    time::Duration,
};

fn mock_response(
    status: &str,
    body: String,
    streaming: bool,
) -> (String, thread::JoinHandle<Value>) {
    mock_response_parts(status, vec![body.into_bytes()], streaming, None)
}

fn mock_response_parts(
    status: &str,
    parts: Vec<Vec<u8>>,
    streaming: bool,
    first_chunk_received: Option<mpsc::Receiver<()>>,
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
        let length: usize = parts.iter().map(Vec::len).sum();
        write!(socket,"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
        for (index, part) in parts.into_iter().enumerate() {
            socket.write_all(&part).unwrap();
            socket.flush().unwrap();
            if index == 0 {
                if let Some(received) = first_chunk_received.as_ref() {
                    received.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            }
        }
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
        json!({"role":"user","content":build_worldbuilding_dialogue_user_prompt("雨巷书店","日常",Some(&json!({"world":{"name":"已有草案"}})),&[],"保留人物设定，先整理地点")}),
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
    invoke_mock_server(db, url, worker, streaming, None)
}

fn invoke_mock_server(
    db: &mut Connection,
    url: String,
    worker: thread::JoinHandle<Value>,
    streaming: bool,
    mut chunk_received: Option<mpsc::Sender<()>>,
) -> (
    Result<(WorldbuildingDialogueTurnDto, String), String>,
    Value,
    String,
) {
    let model = ResolvedModelConfig {
        network_mode: None,
        name: "co-creation-mock".into(),
        provider: Some("local-test".into()),
        api_url: url,
        api_key: Some("HEADER_SECRET_SENTINEL".into()),
        protocol: Some("openai-chat".into()),
        max_tokens: None,
        thinking_mode: None,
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
            Some(|chunk: String| {
                chunks.push_str(&chunk);
                if let Some(sent) = chunk_received.take() {
                    sent.send(()).unwrap();
                }
            }),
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
    assert!(result
        .unwrap_err()
        .contains("流式响应意外结束，未收到结束标记"));
    assert_eq!(chunks, partial);
    let log = receipt(&db);
    assert_audit_only(&db, &log, &request);
    assert_eq!(log["response"], partial);
    assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
    assert!(log["input"].is_null() && log["output"].is_null());
}

#[test]
fn fixed_stream_failures_are_distinct_and_preserve_already_delivered_body() {
    let partial = "这是共创模型已经发送并由调用方实际收到的部分正文，后续错误不能抹掉它。";
    let first = format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":{"content":partial}}]})
    )
    .into_bytes();
    let finish = |reason: &str| {
        format!(
            "data: {}\n\n",
            json!({"choices":[{"delta":{},"finish_reason":reason}]})
        )
        .into_bytes()
    };
    let cases = [
        (finish("length"), "输出达到长度上限"),
        (finish("content_filter"), "正文被内容过滤终止"),
        (finish("tool_calls"), "服务返回工具调用，文字回答未完成"),
        (finish("BODY_SECRET_SENTINEL"), "服务返回未识别的结束原因"),
        (
            b"data: {BODY_SECRET_SENTINEL}\n\n".to_vec(),
            "流式事件不是有效 JSON",
        ),
        (
            b"data: \xffBODY_SECRET_SENTINEL\n\n".to_vec(),
            "流式响应包含无效 UTF-8 字节",
        ),
        (
            b"data: {\"error\":{\"message\":\"BODY_SECRET_SENTINEL\"}}\n\n".to_vec(),
            "服务端返回流式错误事件",
        ),
        (Vec::new(), "流式响应意外结束，未收到结束标记"),
    ];
    for (ending, detail) in cases {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        // The callback acknowledges the first HTTP part. This exercises real
        // delivered evidence, without assuming OS/network packet boundaries.
        let (sent, received) = mpsc::channel();
        let (url, worker) =
            mock_response_parts("200 OK", vec![first.clone(), ending], true, Some(received));
        let (result, request, chunks) = invoke_mock_server(&mut db, url, worker, true, Some(sent));
        let error = result.unwrap_err();
        assert!(error.contains(detail), "{error}");
        assert!(!error.contains("SECRET_SENTINEL"));
        assert_eq!(chunks, partial);
        assert_eq!(request["stream"], true);
        let log = receipt(&db);
        assert_audit_only(&db, &log, &request);
        assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
        assert_eq!(log["errorMessage"], error);
        assert_eq!(log["response"], partial);
        assert!(log["input"].is_null() && log["output"].is_null());
    }
}

#[test]
fn empty_body_and_sync_finish_reasons_are_reported_precisely() {
    for streaming in [false, true] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let (result, request, chunks) = invoke_mock(
            &mut db,
            "200 OK",
            provider_body("", streaming, true),
            streaming,
        );
        assert!(result.unwrap_err().contains("模型返回空正文"));
        assert!(chunks.is_empty());
        let log = receipt(&db);
        assert_audit_only(&db, &log, &request);
        assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
        if streaming {
            // The stream adapter exposes no measured usage on failure.
            assert!(log["response"].is_null() && log["input"].is_null() && log["output"].is_null());
        } else {
            // A complete HTTP response is observable even when content is empty.
            assert_eq!(log["response"], "");
            assert_eq!(log["input"], 27);
            assert_eq!(log["output"], 0);
        }
    }
    for (reason, detail) in [
        ("length", "输出达到长度上限"),
        ("content_filter", "正文被内容过滤终止"),
        ("tool_calls", "服务返回工具调用，文字回答未完成"),
        ("function_call", "服务返回工具调用，文字回答未完成"),
        (
            "https://private.invalid/?key=SECRET_SENTINEL",
            "服务返回未识别的结束原因",
        ),
    ] {
        let mut db = crate::db::open_ephemeral_database().unwrap();
        let body = json!({"choices":[{"message":{"content":"unfinished world draft","reasoning_content":"PRIVATE_REASONING_SENTINEL"},"finish_reason":reason}],"usage":{"prompt_tokens":42,"completion_tokens":81}}).to_string();
        let (result, request, _) = invoke_mock(&mut db, "200 OK", body, false);
        let error = result.unwrap_err();
        assert!(error.contains(detail), "{error}");
        assert!(!error.contains("SECRET_SENTINEL") && !error.contains("private.invalid"));
        assert_eq!(request["stream"], false);
        let log = receipt(&db);
        assert_audit_only(&db, &log, &request);
        assert_eq!(log["errorType"], "PROVIDER_CALL_FAILED");
        assert_eq!(log["errorMessage"], error);
        assert_eq!(log["response"], "unfinished world draft");
        assert_eq!(log["input"], 42);
        assert_eq!(log["output"], 81);
        assert!(!log.to_string().contains("PRIVATE_REASONING_SENTINEL"));
    }
}

#[test]
fn provider_diagnostic_allowlist_does_not_echo_or_classify_unknown_text() {
    for known in [
        "模型正文未正常完成（finish_reason=length），本轮结果无效",
        "模型正文未正常完成（finish_reason=content_filter），本轮结果无效",
        "模型正文未正常完成（finish_reason=tool_calls），本轮结果无效",
        "模型正文未正常完成（finish_reason=unknown），本轮结果无效",
        "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效",
        "模型流式响应未正常完成（finish_reason=length），本轮结果无效",
        "模型返回空正文，未收到有效的 delta.content",
        "模型流式响应意外结束，未收到结束标记，本轮结果无效",
        "解析模型流式事件失败：服务返回无效 JSON",
        "模型流式响应包含无效 UTF-8 字节",
        "模型流式调用失败：服务端返回错误事件，本轮结果无效",
        "模型请求超时（120秒），请稍后重试或检查模型响应速度",
        "无法连接到模型服务，请检查 API 地址与网络",
        "模型调用失败：401 认证失败或无模型访问权限，请检查 API Key",
    ] {
        assert!(!safe_worldbuilding_provider_error(known).contains("请求或响应协议未成功"));
        let unknown = format!("{known} https://example.invalid/?key=SECRET_SENTINEL");
        let safe = safe_worldbuilding_provider_error(&unknown);
        assert!(safe.contains("请求或响应协议未成功"));
        assert!(!safe.contains("SECRET_SENTINEL") && !safe.contains("example.invalid"));
    }
    let safe = safe_worldbuilding_provider_error(
        "服务说超时或无法连接 https://example.invalid/SECRET_SENTINEL",
    );
    assert!(safe.contains("请求或响应协议未成功"));
    assert!(!safe.contains("SECRET_SENTINEL"));

    // Persisted legacy diagnostics contain no exact finish reason. Keep that
    // uncertainty instead of retroactively assigning a cause to old failures.
    let legacy = safe_worldbuilding_provider_error(
        "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效",
    );
    assert!(legacy.contains("可能为长度限制、工具调用或内容过滤，当前响应无法区分"));
    for specific in [
        "输出达到长度上限",
        "正文被内容过滤终止",
        "服务返回工具调用",
        "未识别的结束原因",
    ] {
        assert!(!legacy.contains(specific));
    }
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
