//! Exercise the adapter -> audit boundary, including a delivered stream prefix.
use super::{tests::*, *};
use crate::services::world_runtime::{
    execute_prepared_world_runtime_skill_audited,
    execute_prepared_world_runtime_skill_streaming_audited,
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    thread,
};

fn logged(connection: &Connection) -> Value {
    connection
        .query_row(
            "SELECT errorType,errorMessage,response,inputTokens,outputTokens FROM LlmCallLog",
            [],
            |row| {
                Ok(json!({
                    "type":row.get::<_,String>(0)?, "message":row.get::<_,String>(1)?,
                    "response":row.get::<_,Option<String>>(2)?,
                    "input":row.get::<_,Option<i64>>(3)?, "output":row.get::<_,Option<i64>>(4)?,
                }))
            },
        )
        .unwrap()
}

#[test]
fn categories_require_complete_host_errors_and_do_not_guess_mixed_completion() {
    for (error, code) in [
        (
            "模型请求超时（120秒），请稍后重试或检查模型响应速度",
            "REQUEST_TIMEOUT",
        ),
        (
            "Jev 判定请求超时（最长等待 30 秒），请稍后重试或检查网络。",
            "REQUEST_TIMEOUT",
        ),
        (
            "无法连接到模型服务，请检查 API 地址与网络",
            "CONNECTION_FAILED",
        ),
        (
            "模型 HTTP 请求或响应读取失败，请检查协议与服务状态",
            "HTTP_TRANSPORT_FAILED",
        ),
        (
            "模型正文未正常完成（长度限制、工具调用或内容过滤），本轮结果无效",
            "COMPLETION_INCOMPLETE",
        ),
        (
            "Claude 输出达到长度限制，本轮结果无效，请提高输出上限",
            "OUTPUT_LIMIT",
        ),
        ("Gemini 返回空正文", "EMPTY_CONTENT"),
        ("Ollama 流意外结束，未收到 done 标记", "STREAM_INCOMPLETE"),
        ("模型流式响应包含无效 UTF-8 字节", "STREAM_UTF8_INVALID"),
        ("Claude 流式事件 JSON 无效", "STREAM_JSON_INVALID"),
        ("Gemini 流返回错误事件，本轮结果无效", "STREAM_ERROR_EVENT"),
        (
            "Ollama 服务端返回错误，本轮结果无效",
            "PROVIDER_ERROR_RESPONSE",
        ),
        ("Jev 响应不是有效 JSON", "RESPONSE_JSON_INVALID"),
        (
            "模型调用失败：402 账户余额或计费额度不足，请检查服务商账户，或切换可用模型",
            "HTTP_STATUS",
        ),
        ("Jev 判定服务返回 HTTP 429", "HTTP_STATUS"),
    ] {
        assert!(safe_provider_failure_detail(error)
            .unwrap()
            .starts_with(&format!("[{code}]")));
    }
    for error in [
        "NEVER_LOG_URL?key=secret 超时，无法连接，响应 JSON 无效",
        "模型调用失败：401 NEVER_LOG_PROVIDER_BODY",
        "Jev 判定服务返回 HTTP 429 NEVER_LOG_PROVIDER_BODY",
        "模型返回空正文，未收到有效的 message.content NEVER_LOG_PROVIDER_BODY",
        "模型请求超时（120秒），请稍后重试或检查模型响应速度 https://NEVER_LOG_URL",
        "unexpected adapter error NEVER_LOG_KEY",
    ] {
        assert_eq!(safe_provider_failure_detail(error), None);
        let mut audit = NarrativeCallAudit::default();
        let id = audit.begin(metadata());
        audit.provider_failure(id, error);
        let observed = audit.observed_calls();
        assert_eq!(observed[0]["failureDetail"], Value::Null);
        assert!(!observed.to_string().contains("NEVER_LOG"));
        let mut db = database();
        audit.flush_to_connection(&mut db, 1, 2, false).unwrap();
        assert_eq!(
            logged(&db)["message"],
            "提供方调用未成功；正文和用量仅记录实际可得值，未自动重试。"
        );
    }
}

#[test]
fn actual_sync_adapter_errors_retain_distinct_safe_categories_in_sqlite() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut cases = vec![
        (json!({"choices":[{"message":{"content":null,"reasoning_content":"NEVER_LOG_REASONING"},"finish_reason":"stop"}]}).to_string(), "EMPTY_CONTENT"),
        ("{NEVER_LOG_BAD_JSON".into(), "RESPONSE_JSON_INVALID"),
    ];
    for (reason, code) in [
        ("length", "OUTPUT_LIMIT"),
        ("content_filter", "CONTENT_FILTERED"),
        ("tool_calls", "TOOL_CALL_RETURNED"),
        ("function_call", "TOOL_CALL_RETURNED"),
        ("NEVER_LOG_UNKNOWN_REASON", "COMPLETION_INCOMPLETE"),
    ] {
        cases.push((
            json!({"choices":[{"message":{"content":"未完成正文"},"finish_reason":reason}]})
                .to_string(),
            code,
        ));
    }
    for (body, category) in cases {
        let (url, worker) = local_response("200 OK", "application/json", body);
        let mut audit = NarrativeCallAudit::default();
        assert!(runtime
            .block_on(execute_prepared_world_runtime_skill_audited(
                &paths(),
                prepared(url),
                &mut audit,
            ))
            .is_err());
        let request = worker.join().unwrap();
        assert_eq!(request["body"]["stream"], false);
        assert_eq!(audit.observed_calls().as_array().unwrap().len(), 1);
        let mut db = database();
        assert_eq!(audit.flush_to_connection(&mut db, 1, 2, false).unwrap(), 1);
        let row = logged(&db);
        assert_eq!(row["type"], "PROVIDER_CALL_FAILED");
        assert!(
            row["message"]
                .as_str()
                .unwrap()
                .contains(&format!("[{category}]")),
            "{row}"
        );
        assert_eq!(
            (row["input"].clone(), row["output"].clone()),
            (Value::Null, Value::Null)
        );
        assert!(!row.to_string().contains("NEVER_LOG"));
        assert_eq!(audit.flush_to_connection(&mut db, 1, 2, false).unwrap(), 0);
    }
}

/// Wait for the real runtime callback before sending the failing tail; network
/// coalescing cannot make a supposedly "delivered" prefix disappear from this test.
/// This complete prefix exceeds the production 24-character emission threshold;
/// a short prefix alone cannot trigger the callback until another delta arrives.
const DELIVERED_PREFIX: &str = "已收到的未完成片段，只用于确认真实回调派发后发生协议失败。";

fn partial_stream(tail: &'static [u8]) -> (String, mpsc::Sender<()>, thread::JoinHandle<()>) {
    assert!(DELIVERED_PREFIX.chars().count() >= 24);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let (delivered, received) = mpsc::channel();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => panic!("local stream mock accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        loop {
            let mut buffer = [0; 2048];
            let count = socket.read(&mut buffer).unwrap();
            assert!(count > 0);
            request.extend_from_slice(&buffer[..count]);
            if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                            .map(|(_, value)| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
        let prefix = format!(
            "data: {}\n\n",
            json!({"choices":[{"delta":{"content":DELIVERED_PREFIX}}]})
        );
        write!(socket, "{:x}\r\n{}\r\n", prefix.len(), prefix).unwrap();
        socket.flush().unwrap();
        received
            .recv_timeout(Duration::from_secs(5))
            .expect("runtime must deliver prefix before failure");
        if !tail.is_empty() {
            write!(socket, "{:x}\r\n", tail.len()).unwrap();
            socket.write_all(tail).unwrap();
            socket.write_all(b"\r\n").unwrap();
        }
        socket.write_all(b"0\r\n\r\n").unwrap();
        socket.flush().unwrap();
        drop(socket);
        thread::sleep(Duration::from_millis(100));
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "failure must not retry the HTTP request"
        );
    });
    (format!("http://{address}/v1"), delivered, worker)
}

#[test]
fn stream_failure_preserves_delivered_prefix_and_unknown_usage_without_retry() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (tail, code) in [
        (&b""[..], "STREAM_INCOMPLETE"),
        (
            &b"data: {broken NEVER_LOG_BODY}\n\n"[..],
            "STREAM_JSON_INVALID",
        ),
        (&b"data: \xff\n\n"[..], "STREAM_UTF8_INVALID"),
        (
            &b"data: {\"error\":{\"message\":\"NEVER_LOG_BODY\"}}\n\n"[..],
            "STREAM_ERROR_EVENT",
        ),
    ] {
        let (url, delivered, worker) = partial_stream(tail);
        let mut audit = NarrativeCallAudit::default();
        assert!(runtime
            .block_on(execute_prepared_world_runtime_skill_streaming_audited(
                &paths(),
                prepared(url),
                |_| {
                    delivered.send(()).unwrap();
                },
                &mut audit,
            ))
            .is_err());
        worker.join().unwrap();
        let mut db = database();
        assert_eq!(audit.flush_to_connection(&mut db, 1, 2, false).unwrap(), 1);
        let row = logged(&db);
        assert_eq!(row["response"], DELIVERED_PREFIX);
        assert!(row["message"]
            .as_str()
            .unwrap()
            .contains(&format!("[{code}]")));
        assert_eq!(
            (row["input"].clone(), row["output"].clone()),
            (Value::Null, Value::Null)
        );
        assert!(!row.to_string().contains("NEVER_LOG"));
        assert_eq!(
            db.query_row("SELECT value FROM BusinessState", [], |row| row
                .get::<_, String>(0))
                .unwrap(),
            "unchanged"
        );
    }
}

#[test]
fn provider_classification_keeps_already_observed_response_and_usage() {
    let mut audit = NarrativeCallAudit::default();
    let id = audit.begin(metadata());
    audit.response(id, "实际获得但未完成的正文", Some(25), Some(7), None);
    audit.provider_failure(
        id,
        "模型正文未正常完成（finish_reason=length），本轮结果无效",
    );
    let observed = audit.observed_calls();
    assert_eq!(observed[0]["failure"], "PROVIDER_CALL_FAILED");
    assert_eq!(
        observed[0]["failureDetail"],
        "[OUTPUT_LIMIT] 输出达到长度上限"
    );
    assert!(!observed.to_string().contains("NEVER_LOG"));
    let mut db = database();
    audit.flush_to_connection(&mut db, 1, 2, false).unwrap();
    let row = logged(&db);
    assert_eq!(row["response"], observed[0]["response"]);
    assert_eq!(
        (row["input"].clone(), row["output"].clone()),
        (json!(25), json!(7))
    );
}
