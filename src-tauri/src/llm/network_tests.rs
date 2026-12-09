//! Real adapter routing against two loopback servers. Proxy variables belong to
//! a dedicated test child, never to the parallel parent test process. No model,
//! database, encryption key file, public host, or platform proxy is consulted.
use super::{call_openai_compatible_model, stream_openai_compatible_model, ResolvedModelConfig};
use crate::app_state::AppPaths;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const WORKER: &str = "llm::network_tests::network_route_child";
const CHILD_ENV: &str = "YIDIAN_TEST_NETWORK_ROUTE_CHILD";
const DUMMY_KEY: &str = "dummy-loopback-network-key";
const ALL_CASES: &[(&str, bool)] = &[
    ("openai", false),
    ("openai", true),
    ("anthropic", false),
    ("anthropic", true),
    ("gemini", false),
    ("gemini", true),
    ("ollama", false),
    ("ollama", true),
    ("jev", false),
];
const FAILURE_CASES: &[(&str, bool)] = &[("openai", false), ("openai", true), ("jev", false)];

#[derive(Debug)]
struct Request {
    target: String,
    headers: BTreeMap<String, String>,
    body: Value,
}

fn read_request(socket: &mut TcpStream) -> Result<Request, String> {
    // The listener is nonblocking only so fixture shutdown can be polled.
    // Accepted Winsock sockets can inherit that mode; a concurrent adapter may
    // not have sent its headers yet. Reset the connection itself to bounded
    // blocking I/O instead of mistaking WouldBlock for a transport failure.
    socket
        .set_nonblocking(false)
        .map_err(|_| "cannot configure loopback connection blocking mode")?;
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let size = socket.read(&mut buffer).map_err(|error| {
            format!(
                "loopback request read failed ({:?}, {} bytes received)",
                error.kind(),
                bytes.len()
            )
        })?;
        if size == 0 {
            return Err("loopback request ended early".into());
        }
        bytes.extend_from_slice(&buffer[..size]);
        if bytes.len() > 64_000 {
            return Err("unexpectedly large loopback request".into());
        }
        let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") else {
            continue;
        };
        let head = std::str::from_utf8(&bytes[..end]).map_err(|_| "invalid request headers")?;
        let first = head.lines().next().ok_or("missing request line")?;
        let mut parts = first.split_whitespace();
        if parts.next() != Some("POST") {
            return Err("adapter did not POST".into());
        }
        let target = parts.next().ok_or("missing target")?.to_string();
        let headers: BTreeMap<String, String> = head
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| (key.to_ascii_lowercase(), value.trim().to_string()))
            .collect();
        let length = headers
            .get("content-length")
            .ok_or("missing content length")?
            .parse::<usize>()
            .map_err(|_| "invalid content length")?;
        if bytes.len() < end + 4 + length {
            continue;
        }
        let body = serde_json::from_slice(&bytes[end + 4..end + 4 + length])
            .map_err(|_| "invalid request JSON")?;
        return Ok(Request {
            target,
            headers,
            body,
        });
    }
}

#[test]
fn accepted_nonblocking_socket_waits_for_delayed_request_bytes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut accepted, _) = listener.accept().unwrap();
    // Winsock accepts may inherit the listener's nonblocking mode. Force it
    // explicitly so this regression also exercises the same case elsewhere.
    accepted.set_nonblocking(true).unwrap();
    let sender = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        client
            .write_all(b"POST /openai/v1/chat/completions HTTP/1.1\r\nContent-Length: 2\r\n\r\n")
            .unwrap();
        thread::sleep(Duration::from_millis(30));
        client.write_all(b"{}").unwrap();
    });
    let request = read_request(&mut accepted);
    sender.join().unwrap();
    let request = request.expect("a delayed header or body is not a failed request");
    assert_eq!(request.target, "/openai/v1/chat/completions");
    assert_eq!(request.body, json!({}));
}

fn case(request: &Request) -> (&'static str, bool) {
    let family = ["openai", "anthropic", "gemini", "ollama", "jev"]
        .into_iter()
        .find(|family| request.target.contains(&format!("/{family}/")))
        .expect("known test endpoint");
    let streaming =
        request.body["stream"] == true || request.target.contains(":streamGenerateContent");
    (family, streaming)
}

fn response(request: &Request, route: &str) -> (&'static str, String) {
    let text = format!("route:{route}");
    let (family, streaming) = case(request);
    let data = match family {
        "openai" if streaming => {
            return (
                "text/event-stream",
                format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]})
                ),
            )
        }
        "openai" => {
            json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1}})
        }
        "anthropic" if streaming => {
            return (
                "text/event-stream",
                format!(
                    "data: {}\n\ndata: {}\n\ndata: {}\n\n",
                    json!({"type":"content_block_delta","delta":{"type":"text_delta","text":text}}),
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
                    json!({"type":"message_stop"})
                ),
            )
        }
        "anthropic" => {
            json!({"content":[{"type":"text","text":text}],"stop_reason":"end_turn","usage":{"input_tokens":2,"output_tokens":1}})
        }
        "gemini" => {
            let data = json!({"candidates":[{"content":{"parts":[{"text":text}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":2,"candidatesTokenCount":1}});
            if streaming {
                return ("text/event-stream", format!("data: {data}\n\n"));
            }
            data
        }
        "ollama" => {
            let data = json!({"message":{"content":text},"done":true,"done_reason":"stop","prompt_eval_count":2,"eval_count":1});
            if streaming {
                return ("application/x-ndjson", format!("{data}\n"));
            }
            data
        }
        "jev" => {
            json!({"model":format!("route-{route}"),"answers":{"route":{"type":"noul","noul":0.99}},"usage":{"input_tokens":2,"output_tokens":1}})
        }
        _ => unreachable!(),
    };
    ("application/json", data.to_string())
}

struct Server {
    url: String,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<Request>>>,
    worker: Option<thread::JoinHandle<Result<(), String>>>,
}

impl Server {
    fn start(route: &'static str, fail: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (stop_worker, collected) = (Arc::clone(&stop), Arc::clone(&requests));
        let worker = thread::spawn(move || {
            while !stop_worker.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        let request = read_request(&mut socket)?;
                        let (content_type, body) = if fail {
                            (
                                "application/json",
                                "{\"error\":\"MOCK_PRIVATE_BODY\"}".into(),
                            )
                        } else {
                            response(&request, route)
                        };
                        collected.lock().unwrap().push(request);
                        socket
                            .set_write_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let status = if fail {
                            "503 Service Unavailable"
                        } else {
                            "200 OK"
                        };
                        // Send headers and body together: an HTTP error client
                        // may close as soon as it sees the status/header block.
                        let wire = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                        socket
                            .write_all(wire.as_bytes())
                            .map_err(|_| "loopback response write failed")?;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(_) => return Err("loopback accept failed".into()),
                }
            }
            Ok(())
        });
        Self {
            url,
            stop,
            requests,
            worker: Some(worker),
        }
    }

    fn finish(mut self) -> Result<Vec<Request>, String> {
        self.stop.store(true, Ordering::SeqCst);
        self.worker
            .take()
            .unwrap()
            .join()
            .map_err(|_| "loopback worker panicked")??;
        Ok(std::mem::take(&mut *self.requests.lock().unwrap()))
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn isolated_case(mode: Option<&str>, fail: bool) {
    let origin = Server::start("origin", fail);
    let proxy = Server::start("proxy", fail);
    let expected_route = if mode == Some("DIRECT") {
        "origin"
    } else {
        "proxy"
    };
    let spec = json!({"origin":origin.url,"mode":mode,"fail":fail,"expectedRoute":expected_route});
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            WORKER,
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CHILD_ENV, spec.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Never mutate the parent process environment, even when these tests run
    // alongside other live/mock adapters. Every proxy route remains loopback.
    for key in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        command.env(key, &proxy.url);
    }
    for key in ["NO_PROXY", "no_proxy", "REQUEST_METHOD"] {
        command.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated loopback adapter test timed out; no second attempt");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let origin_requests = origin.finish();
    let proxy_requests = proxy.finish();
    assert!(
        output.status.success(),
        "isolated worker failed (mode={mode:?}, fail={fail}); origin fixture={:?}; proxy fixture={:?}: {} {}",
        origin_requests.as_ref().map(|requests| requests.len()),
        proxy_requests.as_ref().map(|requests| requests.len()),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let origin_requests = origin_requests.expect("origin fixture failed");
    let proxy_requests = proxy_requests.expect("proxy fixture failed");
    let (chosen, other) = if expected_route == "origin" {
        (&origin_requests, &proxy_requests)
    } else {
        (&proxy_requests, &origin_requests)
    };
    assert!(
        other.is_empty(),
        "non-selected route received a connection or credentials"
    );
    let expected = if fail { FAILURE_CASES } else { ALL_CASES };
    assert_eq!(
        chosen.len(),
        expected.len(),
        "each adapter must make exactly one request, without retry"
    );
    assert_eq!(chosen.iter().map(case).collect::<Vec<_>>(), expected);
    for request in chosen {
        assert_eq!(
            request.target.starts_with("http://127.0.0.1:"),
            expected_route == "proxy"
        );
        let (family, _) = case(request);
        let (header, value) = match family {
            "anthropic" => ("x-api-key", DUMMY_KEY.to_string()),
            "gemini" => ("x-goog-api-key", DUMMY_KEY.to_string()),
            _ => ("authorization", format!("Bearer {DUMMY_KEY}")),
        };
        assert_eq!(request.headers.get(header), Some(&value));
        assert!(!request.headers.contains_key("proxy-authorization"));
        assert!(!request.target.contains(DUMMY_KEY));
    }
}

#[test]
fn every_text_transport_and_jev_obey_default_or_direct_routing_in_child_processes() {
    for mode in [None, Some("DEFAULT"), Some("DIRECT")] {
        isolated_case(mode, false);
    }
}

#[test]
fn selected_route_failures_never_retry_or_fall_back_to_the_other_route() {
    for mode in [None, Some("DIRECT")] {
        isolated_case(mode, true);
    }
}

#[test]
#[ignore = "isolated worker: invoked only by the two parent loopback tests"]
fn network_route_child() {
    let spec: Value = serde_json::from_str(
        &std::env::var(CHILD_ENV).expect("only a parent routing test may invoke this worker"),
    )
    .unwrap();
    let origin = spec["origin"].as_str().unwrap();
    let url = reqwest::Url::parse(origin).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert!(url.port().is_some());
    let mode = spec["mode"].as_str().map(str::to_string);
    let fail = spec["fail"].as_bool().unwrap();
    let route = spec["expectedRoute"].as_str().unwrap();
    let unused = PathBuf::from("unused-network-test-key");
    let paths = AppPaths {
        app_data_dir: unused.clone(),
        database_path: unused.clone(),
        vector_dir: unused.clone(),
        vector_model_dir: unused.clone(),
        log_dir: unused.clone(),
        settings_path: unused.clone(),
        clean_uninstall_script_path: unused.clone(),
        encryption_key_path: unused.clone(),
        legacy_database_path: None,
    };
    for &(family, streaming) in if fail { FAILURE_CASES } else { ALL_CASES } {
        let protocol = match family {
            "openai" => "openai-chat",
            "anthropic" => "anthropic-messages",
            "gemini" => "gemini-native",
            "ollama" => "ollama-native",
            "jev" => "jev-systemone",
            _ => unreachable!(),
        };
        let model = ResolvedModelConfig {
            name: "loopback-model".into(),
            provider: Some("test-only".into()),
            api_url: format!("{origin}/{family}"),
            api_key: Some(DUMMY_KEY.into()),
            protocol: Some(protocol.into()),
            network_mode: mode.clone(),
            max_tokens: None,
            thinking_mode: None,
        };
        let messages = vec![json!({"role":"user","content":"loopback route check"})];
        let mut chunks = Vec::new();
        let result = tauri::async_runtime::block_on(async {
            if family == "jev" {
                super::jev::evaluate_jev(
                    &paths,
                    &model,
                    json!({"route":"loopback"}),
                    json!({"route":{"type":"noul","instructions":"synthetic routing only"}}),
                )
                .await
                .map(|response| {
                    assert_eq!(response.answers["route"]["noul"], 0.99);
                    assert_eq!(response.model, format!("route-{route}"));
                    format!("route:{route}")
                })
            } else if streaming {
                stream_openai_compatible_model(
                    &model,
                    messages,
                    Some(json!({"max_tokens":32})),
                    &unused,
                    |text| chunks.push(text),
                )
                .await
            } else {
                call_openai_compatible_model(
                    &model,
                    messages,
                    Some(json!({"max_tokens":32})),
                    &unused,
                )
                .await
                .map(|response| response.content)
            }
        });
        if fail {
            let error = result.expect_err("selected route failure must not become success");
            assert!(
                error.contains("503"),
                "{family} streaming={streaming} mode={mode:?}: {error}"
            );
            assert!(!error.contains(DUMMY_KEY) && !error.contains("MOCK_PRIVATE_BODY"));
            assert!(chunks.is_empty());
        } else {
            assert_eq!(
                result.unwrap_or_else(|error| {
                    panic!("{family} streaming={streaming} mode={mode:?}: {error}")
                }),
                format!("route:{route}"),
                "{family} streaming={streaming}"
            );
            if streaming {
                assert_eq!(chunks.concat(), format!("route:{route}"));
            }
        }
    }
    assert!(
        !unused.exists(),
        "plaintext dummy credentials must never create a key file"
    );
}
