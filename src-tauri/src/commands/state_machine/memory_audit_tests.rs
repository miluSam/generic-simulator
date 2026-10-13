//! End-to-end compression worker checks with the real migration schema and a
//! single localhost response. No user database, configured model or key is read.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    directory: PathBuf,
    paths: AppPaths,
}

impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "yidian-memory-audit-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        let database_path = directory.join("test.sqlite");
        let db = crate::db::open_ephemeral_database().unwrap();
        // Export the actual ephemeral schema, rather than hand-making audit
        // tables. The worker and its independent audit connection reopen it.
        db.execute("VACUUM INTO ?1", [database_path.to_str().unwrap()])
            .unwrap();
        let paths = AppPaths {
            app_data_dir: directory.clone(),
            database_path,
            vector_dir: directory.join("unused-vectors"),
            vector_model_dir: directory.join("unused-models"),
            log_dir: directory.join("unused-logs"),
            settings_path: directory.join("unused-settings"),
            clean_uninstall_script_path: directory.join("unused-cleanup"),
            encryption_key_path: directory.join("unused-key"),
            legacy_database_path: None,
        };
        let fixture = Self { directory, paths };
        let db = fixture.db();
        for node in 1..=5 {
            db.execute("INSERT INTO MemoryEntry(worldbookId,branchId,actorId,nodeId,type,memoryKey,content) VALUES(1,2,3,?1,'RECENT_CONTEXT',?2,?3)",
                params![node,format!("branch-2-node-{node}"),json!({"summary":format!("节点{node}的说法仍待核实")}).to_string()]).unwrap();
        }
        db.execute("INSERT INTO AsyncTask(id,taskType,status,worldbookId,branchId,actorId,worldbookVersionId,dedupeKey,payload) VALUES(1,'memory_compression','PENDING',1,2,3,7,'memory-audit-fixture',?1)",
            [json!({"worldbookId":1,"branchId":2,"actorId":3,"worldbookVersionId":7,"branchKey":"test"}).to_string()]).unwrap();
        fixture
    }

    fn db(&self) -> Connection {
        Connection::open(&self.paths.database_path).unwrap()
    }

    fn model(&self, url: &str) {
        let db = self.db();
        db.execute("UPDATE ModelConfig SET isDefaultChat=0", [])
            .unwrap();
        db.execute("INSERT INTO ModelConfig(name,provider,apiUrl,modelType,isActive,isDefaultChat,callMethod) VALUES('audit-compression-model','local-test',?1,'CHAT',1,1,'openai-chat')",[url]).unwrap();
    }

    fn process(&self) -> i64 {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(process_pending_async_tasks_internal(&self.paths, 1))
            .unwrap()
    }

    fn failed_audit(&self, expected: &str) -> Value {
        let db = self.db();
        let task: (String, i64) = db
            .query_row(
                "SELECT status,retryCount FROM AsyncTask WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(task, ("FAILED".into(), 1));
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM MemoryEntry WHERE type='SUMMARY_MEMORY' OR isCompressed=1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM NarrativeNode", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let row = db.query_row("SELECT worldbookId,branchId,worldbookVersionId,worldSkillModuleKey,skillKey,modelName,providerName,response,inputTokens,outputTokens,errorType,errorMessage,skill,latencyMs FROM LlmCallLog",[],|r|Ok(json!({
            "world":r.get::<_,i64>(0)?,"branch":r.get::<_,i64>(1)?,"version":r.get::<_,i64>(2)?,
            "module":r.get::<_,String>(3)?,"skillKey":r.get::<_,String>(4)?,"model":r.get::<_,String>(5)?,"provider":r.get::<_,String>(6)?,
            "response":r.get::<_,Option<String>>(7)?,"input":r.get::<_,Option<i64>>(8)?,"output":r.get::<_,Option<i64>>(9)?,
            "errorType":r.get::<_,String>(10)?,"errorMessage":r.get::<_,String>(11)?,"prompt":r.get::<_,String>(12)?,"latency":r.get::<_,i64>(13)?
        }))).unwrap();
        assert_eq!(
            (
                row["world"].as_i64(),
                row["branch"].as_i64(),
                row["version"].as_i64()
            ),
            (Some(1), Some(2), Some(7))
        );
        assert_eq!(row["module"], "MEMORY_COMPRESSOR");
        assert_eq!(row["skillKey"], "memory.compression.builtin_default");
        assert_eq!(row["model"], "audit-compression-model");
        assert_eq!(row["provider"], "local-test");
        assert_eq!(row["errorType"], expected);
        assert!(row["latency"].as_i64().unwrap() >= 0);
        for forbidden in [
            "127.0.0.1",
            "URL_SECRET_SENTINEL",
            "PROVIDER_BODY_SENTINEL",
            "HEADER_SECRET_SENTINEL",
        ] {
            assert!(!row.to_string().contains(forbidden));
        }
        row
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Only remove this test-created direct child, never a configured path.
        if self.directory.parent() == Some(std::env::temp_dir().as_path())
            && self
                .directory
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("yidian-memory-audit-"))
        {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }
}

fn mock_response<F>(
    status: &str,
    body: String,
    before_response: F,
) -> (String, thread::JoinHandle<()>)
where
    F: FnOnce() + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let status = status.to_string();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let retry = |error: &std::io::Error| {
            matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::Interrupted
            ) && Instant::now() < deadline
        };
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if retry(&error) => thread::sleep(Duration::from_millis(5)),
                Err(error) => panic!("compression mock accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request = Vec::new();
        loop {
            let mut chunk = [0u8; 4096];
            match socket.read(&mut chunk) {
                Ok(0) => panic!("compression mock request ended early"),
                Ok(n) => request.extend_from_slice(&chunk[..n]),
                Err(error) if retry(&error) => continue,
                Err(error) => panic!("compression mock read failed: {error}"),
            }
            if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]);
                let len = headers
                    .lines()
                    .find_map(|line| {
                        line.split_once(':')
                            .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                            .map(|(_, n)| n.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if request.len() >= end + 4 + len {
                    break;
                }
            }
        }
        before_response();
        write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nX-Test: HEADER_SECRET_SENTINEL\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    (
        format!("http://{address}/v1?token=URL_SECRET_SENTINEL"),
        worker,
    )
}

fn response(content: &str) -> String {
    json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],"usage":{"prompt_tokens":21,"completion_tokens":8}}).to_string()
}

fn valid_output() -> String {
    json!({"summary":"此前说法仍待核实。","keyFacts":[{"fact":"人物提出建议，尚未验证。","importance":"high","category":"character"}]}).to_string()
}

#[test]
fn compression_provider_failure_has_one_safe_audit_without_fabricated_usage_or_retry() {
    let fixture = Fixture::new();
    let (url, worker) = mock_response(
        "401 Unauthorized",
        "{\"error\":\"PROVIDER_BODY_SENTINEL\"}".into(),
        || {},
    );
    fixture.model(&url);
    assert_eq!(fixture.process(), 0);
    worker.join().unwrap();
    let row = fixture.failed_audit("PROVIDER_CALL_FAILED");
    assert!(row["response"].is_null());
    assert!(row["input"].is_null() && row["output"].is_null());
    assert!(row["errorMessage"].as_str().unwrap().contains("401"));
    // Failed tasks are not silently retried by another queue pass.
    assert_eq!(fixture.process(), 0);
    fixture.failed_audit("PROVIDER_CALL_FAILED");
}

#[test]
fn compression_invalid_json_preserves_actual_response_and_tokens_independently() {
    let fixture = Fixture::new();
    let (url, worker) = mock_response("200 OK", response("不是 JSON，但已产生调用用量。"), || {});
    fixture.model(&url);
    assert_eq!(fixture.process(), 0);
    worker.join().unwrap();
    let row = fixture.failed_audit("MODEL_JSON_INVALID");
    assert_eq!(row["response"], "不是 JSON，但已产生调用用量。");
    assert_eq!(
        (row["input"].as_i64(), row["output"].as_i64()),
        (Some(21), Some(8))
    );
}

#[test]
fn compression_output_contract_failure_preserves_paid_response_without_compressing_sources() {
    let fixture = Fixture::new();
    let raw = json!({"summary":" ","keyFacts":[]}).to_string();
    let (url, worker) = mock_response("200 OK", response(&raw), || {});
    fixture.model(&url);
    assert_eq!(fixture.process(), 0);
    worker.join().unwrap();
    let row = fixture.failed_audit("NARRATIVE_OUTPUT_REJECTED");
    assert_eq!(row["response"], raw);
    assert_eq!(
        (row["input"].as_i64(), row["output"].as_i64()),
        (Some(21), Some(8))
    );
}

#[test]
fn compression_source_cas_failure_keeps_response_after_business_rollback() {
    let fixture = Fixture::new();
    let path = fixture.paths.database_path.clone();
    let raw = valid_output();
    let (url, worker) = mock_response("200 OK", response(&raw), move || {
        Connection::open(path).unwrap().execute("UPDATE MemoryEntry SET content='{\"summary\":\"edited while in flight\"}' WHERE nodeId=2",[]).unwrap();
    });
    fixture.model(&url);
    assert_eq!(fixture.process(), 0);
    worker.join().unwrap();
    let row = fixture.failed_audit("NARRATIVE_CAS_REJECTED");
    assert_eq!(row["response"], raw);
    assert_eq!(row["output"], 8);
    // The first source update precedes the stale second source, but rolls back.
    assert_eq!(
        fixture
            .db()
            .query_row(
                "SELECT isCompressed FROM MemoryEntry WHERE nodeId=1",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn compression_commit_failure_rolls_back_success_log_before_independent_failure_audit() {
    let fixture = Fixture::new();
    fixture.db().execute_batch("CREATE TRIGGER fail_compression_completion BEFORE UPDATE OF status ON AsyncTask WHEN NEW.status='COMPLETED' BEGIN SELECT RAISE(ABORT,'TEST_COMMIT_STAGE_FAILURE'); END;").unwrap();
    let raw = valid_output();
    let (url, worker) = mock_response("200 OK", response(&raw), || {});
    fixture.model(&url);
    assert_eq!(fixture.process(), 0);
    worker.join().unwrap();
    let row = fixture.failed_audit("NARRATIVE_COMMIT_FAILED");
    assert_eq!(row["response"], raw);
    assert_eq!(row["input"], 21);
}

#[test]
fn compression_success_keeps_one_original_log_and_no_failure_receipt() {
    let fixture = Fixture::new();
    let raw = valid_output();
    let (url, worker) = mock_response("200 OK", response(&raw), || {});
    fixture.model(&url);
    assert_eq!(fixture.process(), 1);
    worker.join().unwrap();
    let db = fixture.db();
    assert_eq!(
        db.query_row("SELECT status FROM AsyncTask WHERE id=1", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "COMPLETED"
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM MemoryEntry WHERE isCompressed=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM MemoryEntry WHERE type='SUMMARY_MEMORY'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    let log: (String, Option<String>) = db
        .query_row("SELECT response,errorType FROM LlmCallLog", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(log, (raw, None));
    assert_eq!(fixture.process(), 0);
}

#[test]
fn compression_preparation_without_a_provider_call_does_not_invent_an_audit() {
    let fixture = Fixture::new();
    assert_eq!(fixture.process(), 0); // No configured test model.
    let db = fixture.db();
    assert_eq!(
        db.query_row("SELECT status FROM AsyncTask WHERE id=1", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "FAILED"
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM MemoryEntry WHERE isCompressed=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}
