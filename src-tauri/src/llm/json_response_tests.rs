use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn local_body(
    body: &'static str,
    declared_length: usize,
    hold_open: Duration,
) -> (String, thread::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!("local JSON body mock failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut received = Vec::new();
        while !received.windows(4).any(|part| part == b"\r\n\r\n") {
            let mut buffer = [0u8; 1024];
            let count = socket.read(&mut buffer).unwrap();
            assert!(count > 0);
            received.extend_from_slice(&buffer[..count]);
        }
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {declared_length}\r\nConnection: close\r\n\r\n{body}").unwrap();
        socket.flush().unwrap();
        thread::sleep(hold_open);
        drop(socket);
        // No retry is part of reading a response or mapping its error.
        let mut requests = 1;
        while listener.accept().is_ok() {
            requests += 1;
        }
        requests
    });
    (
        format!("http://{address}/response?key=URL_SECRET_SENTINEL"),
        worker,
    )
}

fn read_local(
    body: &'static str,
    declared_length: usize,
    hold_open: Duration,
    timeout: Duration,
) -> Result<Value, String> {
    let (url, worker) = local_body(body, declared_length, hold_open);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        let response = Client::builder()
            .no_proxy()
            .timeout(timeout)
            .build()
            .unwrap()
            .get(url)
            .header("Authorization", "Bearer HEADER_SECRET_SENTINEL")
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16(),
            200,
            "failure must occur after headers, during body read"
        );
        read_response_json(response, "SAFE_JSON_DECODE_ERROR").await
    });
    assert_eq!(worker.join().unwrap(), 1);
    if let Err(error) = &result {
        for forbidden in ["SECRET_SENTINEL", "127.0.0.1", "http://", "Authorization"] {
            assert!(
                !error.contains(forbidden),
                "error must not reveal body, URL or headers"
            );
        }
    }
    result
}

#[test]
fn response_json_body_timeout_preserves_the_transport_category() {
    let error = read_local(
        "{",
        100,
        Duration::from_millis(350),
        Duration::from_millis(150),
    )
    .unwrap_err();
    assert!(error.contains("超时"));
    assert_ne!(error, "SAFE_JSON_DECODE_ERROR");
}

#[test]
fn response_json_incomplete_body_is_not_a_json_syntax_error() {
    let error =
        read_local("{\"partial\":", 100, Duration::ZERO, Duration::from_secs(2)).unwrap_err();
    assert!(error.contains("HTTP 请求或响应读取失败"));
    assert_ne!(error, "SAFE_JSON_DECODE_ERROR");
}

#[test]
fn response_json_actual_decode_failure_keeps_only_the_fixed_safe_message() {
    let invalid = "{BODY_SECRET_SENTINEL";
    let error = read_local(
        invalid,
        invalid.len(),
        Duration::ZERO,
        Duration::from_secs(2),
    )
    .unwrap_err();
    assert_eq!(error, "SAFE_JSON_DECODE_ERROR");
}

#[test]
fn response_json_valid_body_is_unchanged() {
    let valid = r#"{"content":"正文","usage":{"prompt_tokens":0}}"#;
    assert_eq!(
        read_local(valid, valid.len(), Duration::ZERO, Duration::from_secs(2)).unwrap(),
        json!({"content":"正文","usage":{"prompt_tokens":0}})
    );
}
