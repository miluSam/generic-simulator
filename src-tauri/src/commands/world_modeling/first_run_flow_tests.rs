//! One command-helper integration, without a desktop, real credentials or public network.
use super::*;
use crate::{
    app_state::AppPaths,
    commands::{
        narrative::generation::run_narrative_turn_audited_for_test,
        skill::model::save_model_record_for_test,
    },
    services::narrative_call_audit::NarrativeCallAudit,
};

struct TemporaryApp(AppPaths);

impl TemporaryApp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "first-run-flow-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let paths = AppPaths {
            app_data_dir: dir.clone(),
            database_path: dir.join("test.sqlite"),
            vector_dir: dir.join("unused-vector"),
            vector_model_dir: dir.join("unused-model"),
            log_dir: dir.join("unused-log"),
            settings_path: dir.join("unused-settings"),
            clean_uninstall_script_path: dir.join("unused-script"),
            encryption_key_path: dir.join("no-credentials-created"),
            legacy_database_path: None,
        };
        crate::db::bootstrap_database(&paths.database_path).unwrap();
        Self(paths)
    }
}

impl Drop for TemporaryApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0.app_data_dir);
    }
}

fn rows(db: &Connection, table: &str) -> Vec<String> {
    let mut statement = db
        .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
        .unwrap();
    let columns = statement.column_count();
    let result = statement
        .query_map([], |row| {
            Ok((0..columns)
                .map(|i| Ok(format!("{:?}", row.get_ref(i)?)))
                .collect::<Result<Vec<_>, rusqlite::Error>>()?
                .join("|"))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    result
}

#[test]
fn first_chat_to_blueprint_reviewed_world_to_author_opening_uses_only_three_remote_calls() {
    let fixture = TemporaryApp::new();
    let paths = &fixture.0;
    let mut db = Connection::open(&paths.database_path).unwrap();
    assert!(rows(&db, "ModelConfig").is_empty());
    assert!(load_default_chat_model(&db).unwrap().is_none());
    assert!(load_world_generation_skill(&db)
        .unwrap()
        .unwrap()
        .model
        .is_none());

    let (blueprint, mut draft) = super::super::world_gameplay_design_tests::blueprint_world();
    let raw = json!({"assistantReply":"世界草案已整理。","readyToCreate":true,
        "missingFields":[],"worldDraft":draft})
    .to_string();
    let (url, server) = blueprint_author_review_server(
        blueprint.to_string(),
        Some(Ok(raw.clone())),
        false,
        Some(ReviewReply::Approve),
    );
    let model = save_model_record_for_test(
        &mut db,
        serde_json::from_value(json!({
            "name":"first-chat-loopback", "provider":"localhost-test", "apiUrl":url,
            "callMethod":"openai-chat", "networkMode":"DIRECT", "modelType":"CHAT", "isActive":true
        }))
        .unwrap(),
        &paths.encryption_key_path,
    )
    .unwrap();
    assert!(model.is_default_chat);
    assert!(!model.has_api_key);
    assert!(!paths.encryption_key_path.exists());

    // The seeded skill is unbound: the real resolver uses the freshly saved default.
    let skill = load_world_generation_skill(&db).unwrap().unwrap();
    assert!(skill.model.is_none());
    let resolved = load_default_chat_model(&db).unwrap().unwrap();
    assert_eq!(resolved.name, model.name);
    let brief = "建立可与老板交谈、前往药铺调查的桂雨镇。";
    let system = build_worldbuilding_dialogue_system_prompt(
        skill.system_prompt.as_deref(),
        skill.user_prompt.as_str(),
    );
    let user = build_worldbuilding_dialogue_user_prompt("桂雨镇", "悬疑", None, &[], brief);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (turn, _) = runtime
        .block_on(execute_world_design_audited(
            &mut db,
            resolved,
            vec![
                json!({"role":"system","content":system}),
                json!({"role":"user","content":user}),
            ],
            build_blueprint_dialogue(&[], brief),
            skill.params,
            &paths.encryption_key_path,
            build_worldbook_draft_template("桂雨镇", "悬疑", brief),
            None,
            None::<fn(String)>,
            None,
        ))
        .unwrap();
    let requests = server.join().unwrap(); // Closes after blueprint + author + review; opening cannot call it.
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| r["model"] == model.name));
    let blueprint_input: Value =
        serde_json::from_str(requests[0]["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        blueprint_input["purpose"],
        "DESIGN_WORLD_GAMEPLAY_BEFORE_AUTHORING"
    );
    assert!(blueprint_input["dialogue"].to_string().contains(brief));
    assert!(
        requests[1]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains(&blueprint.to_string())
    );
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    draft["worldSkillBlueprint"] = blueprint.clone();
    assert_eq!(turn.world_draft, draft);
    let review_id = turn.authoring_review_id.unwrap();
    let review_request: Value = serde_json::from_str(
        requests[2]["messages"].as_array().unwrap().last().unwrap()["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(review_request["plan"], draft);
    assert_eq!(review_request["sources"], json!({"kind":"NEW_WORLD"}));
    assert_eq!(rows(&db, "LlmCallLog").len(), 3);
    assert!(rows(&db, "Worldbook").is_empty());
    assert_eq!(
        db.query_row(
            "SELECT response FROM LlmCallLog WHERE skillKey='world_generation_dialogue'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        raw
    );

    // Exercise the same receipt validation and transaction as create_worldbook.
    let mut altered = turn.world_draft.clone();
    altered["initialState"]["taskContext"] = json!("不属于此收据的新开场");
    assert!(prepare_worldbook_payload_for_creation(
        &db,
        creation_input(&altered, Some(review_id), "AI_REVIEWED_JSON"),
        "悬疑"
    )
    .is_err());
    let mut altered_blueprint = turn.world_draft.clone();
    altered_blueprint["worldSkillBlueprint"]["narrativeGuidance"] = json!(["收据之后的新指导"]);
    assert!(prepare_worldbook_payload_for_creation(
        &db,
        creation_input(&altered_blueprint, Some(review_id), "AI_REVIEWED_JSON"),
        "悬疑"
    )
    .is_err());
    let payload = prepare_worldbook_payload_for_creation(
        &db,
        creation_input(&turn.world_draft, Some(review_id), "AI_REVIEWED_JSON"),
        "悬疑",
    )
    .unwrap();
    let version_id = create_worldbook_in_connection(&mut db, payload, "悬疑").unwrap();
    let created = get_worldbook_version_summary(&db, version_id).unwrap();
    assert_eq!(
        created.module_count, 0,
        "optional runtime modules must not be generated"
    );
    let (branch_id, head): (i64, Option<i64>) = db.query_row(
        "SELECT b.id,b.headNodeId FROM Worldbook w JOIN NarrativeBranch b ON b.id=w.activeBranchId WHERE w.id=?1",
        [created.worldbook_id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(head.is_none());
    assert!(rows(&db, "NarrativeNode").is_empty());
    assert_eq!(rows(&db, "LlmCallLog").len(), 3);
    let saved_raw: String = db
        .query_row(
            "SELECT rawDefinition FROM WorldbookVersion WHERE id=?1",
            [version_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&saved_raw).unwrap()["worldSkillBlueprint"],
        blueprint
    );
    let saved_schema =
        crate::commands::state_machine::schema::get_world_state_schema(&db, version_id).unwrap();
    assert_eq!(
        json!(saved_schema.transition_rules.action_templates),
        blueprint["actionTemplates"]
    );
    let initial_states = rows(&db, "SimulationState");
    assert_eq!(initial_states.len(), 1);
    let unchanged_tables = [
        "SimulationEntity",
        "SimulationRelation",
        "SimulationEntityState",
        "Actor",
        "ModelConfig",
    ];
    let before = unchanged_tables.map(|t| rows(&db, t));
    let mut audit = NarrativeCallAudit::default();
    let opening = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({"worldbookId":created.worldbook_id,
            "branchId":branch_id,"mode":"DIALOGUE","openingMode":"AUTHOR"}))
            .unwrap(),
            true,
            &mut audit,
        ))
        .unwrap();
    assert_eq!(audit.observed_calls(), json!([]));
    assert_eq!(opening.model_name, "local-initial-public-setup");
    assert_eq!(serde_json::to_value(opening.outcome).unwrap(), "COMPLETED");
    assert_eq!(
        opening.prose,
        draft["initialState"]["taskContext"].as_str().unwrap()
    );
    assert!(opening.task_ids.is_empty());
    assert!(opening.error_type.is_none());
    assert_eq!(
        opening.progress.unwrap().changes[0].kind,
        "INITIAL_PUBLIC_SETUP_READY"
    );
    assert_eq!(unchanged_tables.map(|t| rows(&db, t)), before);
    // Saving a node appends a state snapshot; it must neither edit the old row
    // nor change any scoped scene/task/time/global/resource value.
    let saved_states = rows(&db, "SimulationState");
    assert_eq!(saved_states.len(), 2);
    assert_eq!(&saved_states[..1], initial_states.as_slice());
    assert_eq!(db.query_row(
        "SELECT COUNT(DISTINCT json_array(worldbookId,worldbookVersionId,branchId,currentScene,currentTask,currentTime,globalState,resourceState)) FROM SimulationState",
        [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    let (node_type, planning): (String, String) = db
        .query_row(
            "SELECT nodeType,planningData FROM NarrativeNode WHERE id=?1",
            [opening.node_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(node_type, "START");
    let planning: Value = serde_json::from_str(&planning).unwrap();
    assert_eq!(
        planning["initialPublicSetup"]["text"],
        draft["initialState"]["taskContext"]
    );
    assert_eq!(
        planning["initialPublicSetup"]["source"]["worldbookVersionId"],
        version_id
    );
    assert_eq!(
        planning["initialPublicSetup"]["source"]["branchId"],
        branch_id
    );
    assert_eq!(planning["actionEffects"], json!([]));
    assert_eq!(planning["objectiveEvidence"], json!([]));
    assert!(rows(&db, "AsyncTask").is_empty());
    assert_eq!(rows(&db, "LlmCallLog").len(), 4);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE providerName='local' AND inputTokens=0 AND outputTokens=0 AND errorType IS NULL",
        [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert!(!paths.encryption_key_path.exists());
}

enum GeminiStep {
    SyncJson {
        expected_max_tokens: Option<u64>,
        build_reply: Box<dyn FnOnce(&Value) -> Value + Send>,
    },
    StreamJson {
        expected_max_tokens: Option<u64>,
        build_reply: Box<dyn FnOnce(&Value) -> Value + Send>,
    },
}

fn spawn_gemini_native_pipeline_server(
    expected_model: &'static str,
    expected_api_key: &'static str,
    steps: Vec<GeminiStep>,
) -> (String, std::thread::JoinHandle<Vec<(String, Value)>>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut observed = Vec::new();
        for (idx, step) in steps.into_iter().enumerate() {
            let deadline = Instant::now() + Duration::from_secs(15);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("gemini pipeline mock step {idx} accept failed: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut received = Vec::new();
            let (request_line, headers_lower, body_json) = loop {
                let mut buffer = [0; 8192];
                let count = socket.read(&mut buffer).unwrap();
                assert!(count > 0, "gemini pipeline mock step {idx} closed early");
                received.extend_from_slice(&buffer[..count]);
                if let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&received[..end]).to_string();
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if received.len() >= end + 4 + length {
                        let req_line = headers.lines().next().unwrap().to_string();
                        let parsed: Value =
                            serde_json::from_slice(&received[end + 4..end + 4 + length]).unwrap();
                        break (req_line, headers.to_ascii_lowercase(), parsed);
                    }
                }
            };
            assert!(
                headers_lower.contains(&format!(
                    "x-goog-api-key: {}",
                    expected_api_key.to_ascii_lowercase()
                )),
                "step {idx} missing x-goog-api-key header"
            );
            assert!(
                !request_line.contains(expected_api_key),
                "step {idx} leaked key into request URI"
            );

            match step {
                GeminiStep::SyncJson {
                    expected_max_tokens,
                    build_reply,
                } => {
                    assert_eq!(
                        request_line,
                        format!("POST /v1beta/models/{expected_model}:generateContent HTTP/1.1"),
                        "step {idx}"
                    );
                    if let Some(tokens) = expected_max_tokens {
                        assert_eq!(
                            body_json["generationConfig"]["maxOutputTokens"],
                            json!(tokens),
                            "step {idx} maxOutputTokens"
                        );
                    }
                    assert!(
                        body_json.get("thinking").is_none()
                            && body_json.get("reasoning_effort").is_none(),
                        "step {idx} must not receive DeepSeek/OpenAI top-level reasoning fields"
                    );
                    let reply_text = build_reply(&body_json).to_string();
                    let wire = json!({
                        "candidates": [{
                            "content": {
                                "parts": [
                                    {"text": format!("NEVER_LOG_GEMINI_THOUGHT_STEP_{idx}"), "thought": true},
                                    {"text": reply_text}
                                ]
                            },
                            "finishReason": "STOP"
                        }],
                        "usageMetadata": {
                            "promptTokenCount": 100 + idx as i64,
                            "candidatesTokenCount": 20 + idx as i64,
                            "thoughtsTokenCount": 50 + idx as i64
                        }
                    })
                    .to_string();
                    write!(
                        socket,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        wire.len(),
                        wire
                    )
                    .unwrap();
                }
                GeminiStep::StreamJson {
                    expected_max_tokens,
                    build_reply,
                } => {
                    assert_eq!(
                        request_line,
                        format!(
                            "POST /v1beta/models/{expected_model}:streamGenerateContent?alt=sse HTTP/1.1"
                        ),
                        "step {idx}"
                    );
                    if let Some(tokens) = expected_max_tokens {
                        assert_eq!(
                            body_json["generationConfig"]["maxOutputTokens"],
                            json!(tokens),
                            "step {idx} stream maxOutputTokens"
                        );
                    }
                    let reply_text = build_reply(&body_json).to_string();
                    let mid = reply_text
                        .char_indices()
                        .nth(reply_text.chars().count() / 2)
                        .map(|(byte_idx, _)| byte_idx)
                        .unwrap_or(reply_text.len());
                    let (first_half, second_half) = reply_text.split_at(mid);
                    let sse = format!(
                        "data: {}\n\ndata: {}\n\n",
                        json!({
                            "candidates": [{
                                "content": {
                                    "parts": [
                                        {"text": format!("NEVER_LOG_GEMINI_THOUGHT_STREAM_{idx}"), "thought": true},
                                        {"text": first_half}
                                    ]
                                }
                            }]
                        }),
                        json!({
                            "candidates": [{
                                "content": {
                                    "parts": [{"text": second_half}]
                                },
                                "finishReason": "STOP"
                            }],
                            "usageMetadata": {
                                "promptTokenCount": 120 + idx as i64,
                                "candidatesTokenCount": 30 + idx as i64,
                                "thoughtsTokenCount": 60 + idx as i64
                            }
                        })
                    );
                    write!(
                        socket,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        sse.len(),
                        sse
                    )
                    .unwrap();
                }
            }
            observed.push((request_line, body_json));
        }
        observed
    });
    (format!("http://{address}"), handle)
}

#[test]
fn gemini_native_default_model_runs_end_to_end_pipeline_without_truncation_or_leaks() {
    use crate::commands::state_machine::{
        action_match::match_current_action_for_test,
        interaction::build_scene_interactions,
        memory::process_pending_async_tasks_internal,
    };
    use crate::models::MatchCurrentActionInput;

    const SECRET_API_KEY: &str = "AIzaSyTestIsolatedNeverLogKey123456";
    const GEMINI_MODEL_ID: &str = "gemini-2.5-flash";

    let fixture = TemporaryApp::new();
    let paths = &fixture.0;
    let mut db = Connection::open(&paths.database_path).unwrap();

    let (blueprint, mut draft) = super::super::world_gameplay_design_tests::blueprint_world();
    let author_payload = json!({
        "assistantReply": "桂雨镇草案已按玩法蓝图整理完毕。",
        "readyToCreate": true,
        "missingFields": [],
        "worldDraft": draft
    });

    let blueprint_for_server = blueprint.clone();
    let steps = vec![
        // 0. Blueprint design (sync generateContent)
        GeminiStep::SyncJson {
            expected_max_tokens: None,
            build_reply: Box::new(move |_| blueprint_for_server),
        },
        // 1. World author (streaming streamGenerateContent?alt=sse)
        GeminiStep::StreamJson {
            expected_max_tokens: None,
            build_reply: Box::new(move |_| author_payload),
        },
        // 2. World authoring review (sync generateContent, 32768 budget)
        GeminiStep::SyncJson {
            expected_max_tokens: Some(32768),
            build_reply: Box::new(|req| {
                let user_text = req["contents"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()["parts"][0]["text"]
                    .as_str()
                    .unwrap();
                let review_input: Value = serde_json::from_str(user_text).unwrap();
                json!({
                    "approved": true,
                    "reviewedPaths": review_input["requiredPaths"],
                    "issues": []
                })
            }),
        },
        // 3. NPC stimulus classifier (sync generateContent)
        GeminiStep::SyncJson {
            expected_max_tokens: None,
            build_reply: Box::new(|_| {
                json!({
                    "kind": "NEUTRAL",
                    "confidence": 0.95,
                    "evidence": ""
                })
            }),
        },
        // 4. NPC dialogue writer (streaming streamGenerateContent?alt=sse)
        GeminiStep::StreamJson {
            expected_max_tokens: None,
            build_reply: Box::new(|_| {
                json!({
                    "prose": "老陈擦了擦茶碗说：「你的故友昨天在药铺留下了包裹，你可以去那边看看。」",
                    "summary": "老陈告知故友在药铺留下了包裹。"
                })
            }),
        },
        // 5. NPC self-claim review (sync generateContent)
        GeminiStep::SyncJson {
            expected_max_tokens: None,
            build_reply: Box::new(|_| json!({"unsupported": []})),
        },
        // 6. Action match (sync generateContent, 8192 budget)
        GeminiStep::SyncJson {
            expected_max_tokens: Some(8192),
            build_reply: Box::new(|req| {
                let user_text = req["contents"][0]["parts"][0]["text"].as_str().unwrap();
                let match_req: Value = serde_json::from_str(user_text).unwrap();
                let travel_candidate = match_req["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["intent"] == "travel")
                    .unwrap();
                json!({
                    "status": "MATCHED",
                    "selection": {
                        "actionId": travel_candidate["actionId"],
                        "kind": travel_candidate["kind"],
                        "targetEntityType": travel_candidate["targetEntityType"],
                        "targetEntityKey": travel_candidate["targetEntityKey"]
                    },
                    "coversWholeInput": true,
                    "constraintsSatisfied": true
                })
            }),
        },
        // 7. Ordinary free-input narrator (streaming streamGenerateContent?alt=sse)
        GeminiStep::StreamJson {
            expected_max_tokens: None,
            build_reply: Box::new(|_| {
                json!({
                    "prose": "你在药铺门檐下停步片刻，听着细密的雨声落在青石板上，随后收回目光。",
                    "summary": "在药铺门檐下停步听雨。",
                    "currentScene": "药铺",
                    "currentTask": "观察药铺",
                    "currentTime": "按小时推进",
                    "choiceSet": [],
                    "stateProposal": {"entities": [], "relations": []}
                })
            }),
        },
        // 8. Mechanical review for ordinary prose (sync generateContent, 8192 budget)
        GeminiStep::SyncJson {
            expected_max_tokens: Some(8192),
            build_reply: Box::new(|_| {
                json!({
                    "consistent": true,
                    "confidence": 0.97,
                    "violations": []
                })
            }),
        },
        // 9. Story continuation author (sync generateContent)
        GeminiStep::SyncJson {
            expected_max_tokens: None,
            build_reply: Box::new(|req| {
                let user_text = req["contents"][0]["parts"][0]["text"].as_str().unwrap();
                let cont_req: Value = serde_json::from_str(user_text).unwrap();
                let pharmacy_key = cont_req["continuationContext"]["currentScene"]["key"]
                    .as_str()
                    .unwrap()
                    .to_string();
                json!({
                    "title": "核对药铺柜台便条",
                    "prose": "药铺屋檐下雨水未歇，柜台一角压着一张待查看的便条。",
                    "summary": "查看药铺柜台上的便条记载。",
                    "chapter": {
                        "question": "药铺柜台便条上记着什么交接说明？",
                        "resolution": "便条记载代收包裹的木箱暂存于茶馆后架，尚不能据此确认经手时间。",
                        "nextHook": "可回茶馆核对后架木箱。",
                        "answer": {
                            "version": 1,
                            "status": "ANSWERED",
                            "values": [{
                                "key": "storagePlace",
                                "label": "便条记载存放处",
                                "value": "茶馆后架",
                                "findingId": "counter-slip",
                                "quote": "代收包裹的木箱暂存于茶馆后架"
                            }],
                            "remainingUnknowns": []
                        }
                    },
                    "objectives": [{
                        "id": "inspect-counter-slip",
                        "kind": "INSPECT",
                        "targetKey": pharmacy_key,
                        "description": "查看药铺柜台便条",
                        "authoredFinding": {
                            "id": "counter-slip",
                            "title": "柜台便条",
                            "content": "便条写着：代收包裹的木箱暂存于茶馆后架，未签日期。"
                        }
                    }]
                })
            }),
        },
        // 10. Story continuation authoring review (sync generateContent, 32768 budget)
        GeminiStep::SyncJson {
            expected_max_tokens: Some(32768),
            build_reply: Box::new(|req| {
                let user_text = req["contents"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()["parts"][0]["text"]
                    .as_str()
                    .unwrap();
                let review_input: Value = serde_json::from_str(user_text).unwrap();
                json!({
                    "approved": true,
                    "reviewedPaths": review_input["requiredPaths"],
                    "issues": []
                })
            }),
        },
        // 11. Async memory compression (sync generateContent)
        GeminiStep::SyncJson {
            expected_max_tokens: None,
            build_reply: Box::new(|_| {
                json!({
                    "summary": "林舟在桂雨茶馆听老陈提及故友在药铺留下包裹，随后前往药铺查见包裹纸签并留意柜台便条。",
                    "keyFacts": [{
                        "fact": "老陈称故友在药铺留下了包裹",
                        "category": "人物说法",
                        "attribution": "老陈",
                        "uncertainty": "仅人物口述"
                    }]
                })
            }),
        },
    ];

    let (url, server) = spawn_gemini_native_pipeline_server(GEMINI_MODEL_ID, SECRET_API_KEY, steps);

    let saved_model = save_model_record_for_test(
        &mut db,
        serde_json::from_value(json!({
            "name": GEMINI_MODEL_ID,
            "provider": "gemini",
            "apiUrl": url,
            "apiKey": SECRET_API_KEY,
            "callMethod": "gemini-native",
            "networkMode": "DIRECT",
            "modelType": "CHAT",
            "isActive": true
        }))
        .unwrap(),
        &paths.encryption_key_path,
    )
    .unwrap();
    assert!(saved_model.is_default_chat);
    assert!(saved_model.has_api_key);
    assert!(paths.encryption_key_path.exists());

    let skill = load_world_generation_skill(&db).unwrap().unwrap();
    let resolved = load_default_chat_model(&db).unwrap().unwrap();
    assert_eq!(resolved.name, GEMINI_MODEL_ID);
    assert_eq!(resolved.provider.as_deref(), Some("gemini"));

    let brief = "建立可与老板交谈、前往药铺调查的桂雨镇。";
    let system = build_worldbuilding_dialogue_system_prompt(
        skill.system_prompt.as_deref(),
        skill.user_prompt.as_str(),
    );
    let user = build_worldbuilding_dialogue_user_prompt("桂雨镇", "悬疑", None, &[], brief);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let mut author_chunks = Vec::new();
    let (turn, _) = runtime
        .block_on(execute_world_design_audited(
            &mut db,
            resolved,
            vec![
                json!({"role": "system", "content": system}),
                json!({"role": "user", "content": user}),
            ],
            build_blueprint_dialogue(&[], brief),
            skill.params,
            &paths.encryption_key_path,
            build_worldbook_draft_template("桂雨镇", "悬疑", brief),
            None,
            Some(|chunk: String| author_chunks.push(chunk)),
            None,
        ))
        .unwrap();
    assert!(turn.ready_to_create, "{:?}", turn.missing_fields);
    assert!(!author_chunks.concat().contains("NEVER_LOG_GEMINI_THOUGHT"));
    draft["worldSkillBlueprint"] = blueprint;
    assert_eq!(turn.world_draft, draft);

    let review_id = turn.authoring_review_id.unwrap();
    let payload = prepare_worldbook_payload_for_creation(
        &db,
        creation_input(&turn.world_draft, Some(review_id), "AI_REVIEWED_JSON"),
        "悬疑",
    )
    .unwrap();
    let version_id = create_worldbook_in_connection(&mut db, payload, "悬疑").unwrap();
    let created = get_worldbook_version_summary(&db, version_id).unwrap();
    let branch_id: i64 = db
        .query_row(
            "SELECT activeBranchId FROM Worldbook WHERE id=?1",
            [created.worldbook_id],
            |r| r.get(0),
        )
        .unwrap();
    drop(db);

    // Author opening (0 remote calls)
    let mut audit = NarrativeCallAudit::default();
    let opening = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "DIALOGUE",
                "openingMode": "AUTHOR"
            }))
            .unwrap(),
            true,
            &mut audit,
        ))
        .unwrap();
    assert_eq!(serde_json::to_value(opening.outcome).unwrap(), "COMPLETED");

    // NPC dialogue turn -> advances Quest 1 ("与老板交谈")
    let db = Connection::open(&paths.database_path).unwrap();
    let scene = build_scene_interactions(&db, created.worldbook_id, Some(branch_id)).unwrap();
    let (talk_target_key, talk_action_id) = scene
        .action_groups
        .iter()
        .filter(|g| g.target_type == "ACTOR" && g.target_name == "老陈")
        .find_map(|g| {
            g.actions
                .iter()
                .find(|a| a.intent == "talk" && a.available)
                .map(|a| (g.target_key.clone(), a.id.clone()))
        })
        .unwrap();
    drop(db);

    let mut npc_audit = NarrativeCallAudit::default();
    let npc_turn = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "DIALOGUE",
                "actionId": talk_action_id,
                "targetEntityType": "ACTOR",
                "targetEntityKey": talk_target_key,
                "customInput": "请问我的故友去了哪里？"
            }))
            .unwrap(),
            true,
            &mut npc_audit,
        ))
        .unwrap();
    npc_audit
        .flush(paths, created.worldbook_id, branch_id, true)
        .unwrap();
    assert_eq!(serde_json::to_value(npc_turn.outcome).unwrap(), "COMPLETED");
    assert!(npc_turn.prose.contains("药铺"));
    assert!(!npc_turn.prose.contains("NEVER_LOG_GEMINI_THOUGHT"));

    // Local travel to "药铺" -> advances Quest 2 ("前往药铺")
    let db = Connection::open(&paths.database_path).unwrap();
    let scene = build_scene_interactions(&db, created.worldbook_id, Some(branch_id)).unwrap();
    let (travel_target_key, travel_action_id) = scene
        .action_groups
        .iter()
        .filter(|g| g.target_type == "LOCATION" && g.target_name == "药铺")
        .find_map(|g| {
            g.actions
                .iter()
                .find(|a| a.intent == "travel" && a.available)
                .map(|a| (g.target_key.clone(), a.id.clone()))
        })
        .unwrap();
    drop(db);

    let mut travel_audit = NarrativeCallAudit::default();
    let travel_turn = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "CHOICE",
                "actionId": travel_action_id,
                "targetEntityType": "LOCATION",
                "targetEntityKey": travel_target_key
            }))
            .unwrap(),
            false,
            &mut travel_audit,
        ))
        .unwrap();
    assert_eq!(serde_json::to_value(travel_turn.outcome).unwrap(), "COMPLETED");

    // Local inspect at "药铺" -> completes Quest 3 ("观察药铺")
    let db = Connection::open(&paths.database_path).unwrap();
    let scene = build_scene_interactions(&db, created.worldbook_id, Some(branch_id)).unwrap();
    let (inspect_target_key, inspect_action_id) = scene
        .action_groups
        .iter()
        .filter(|g| g.target_type == "LOCATION" && g.target_name == "药铺")
        .find_map(|g| {
            g.actions
                .iter()
                .find(|a| matches!(a.intent.as_str(), "inspect" | "inspect_location") && a.available)
                .map(|a| (g.target_key.clone(), a.id.clone()))
        })
        .unwrap();
    drop(db);

    let mut inspect_audit = NarrativeCallAudit::default();
    let inspect_turn = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "CHOICE",
                "actionId": inspect_action_id,
                "targetEntityType": "LOCATION",
                "targetEntityKey": inspect_target_key
            }))
            .unwrap(),
            false,
            &mut inspect_audit,
        ))
        .unwrap();
    assert_eq!(serde_json::to_value(inspect_turn.outcome).unwrap(), "COMPLETED");
    assert!(inspect_turn.prose.contains("包裹纸签"));

    // Action match with gemini-native (8192 budget)
    let matched = runtime
        .block_on(match_current_action_for_test(
            paths,
            MatchCurrentActionInput {
                worldbook_id: created.worldbook_id,
                branch_id,
                expected_head_node_id: inspect_turn.node_id,
                input_text: "我想沿着街道返回桂雨茶馆看看情况。".into(),
            },
        ))
        .unwrap();
    assert_eq!(matched.status, "MATCHED");

    // Ordinary free-input narration + mechanical review (8192 budget)
    let db = Connection::open(&paths.database_path).unwrap();
    let scene = build_scene_interactions(&db, created.worldbook_id, Some(branch_id)).unwrap();
    let free_action_id = scene
        .action_groups
        .iter()
        .flat_map(|g| g.actions.iter())
        .find(|a| a.kind == "SELF" && a.intent == "dialogue" && a.available)
        .unwrap()
        .id
        .clone();
    drop(db);

    let mut free_audit = NarrativeCallAudit::default();
    let free_turn = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "DIALOGUE",
                "actionId": free_action_id,
                "customInput": "我在药铺门檐下停步听听雨声。"
            }))
            .unwrap(),
            true,
            &mut free_audit,
        ))
        .unwrap();
    free_audit
        .flush(paths, created.worldbook_id, branch_id, true)
        .unwrap();
    assert_eq!(serde_json::to_value(free_turn.outcome).unwrap(), "COMPLETED");
    assert!(!free_turn.prose.contains("NEVER_LOG_GEMINI_THOUGHT"));

    // Story continuation + continuation authoring review (32768 budget)
    let mut cont_audit = NarrativeCallAudit::default();
    let cont_turn = runtime
        .block_on(run_narrative_turn_audited_for_test(
            paths,
            serde_json::from_value(json!({
                "worldbookId": created.worldbook_id,
                "branchId": branch_id,
                "mode": "CONTINUE_STORY",
                "customInput": "核对药铺柜台上的便条线索"
            }))
            .unwrap(),
            false,
            &mut cont_audit,
        ))
        .unwrap();
    cont_audit
        .flush(paths, created.worldbook_id, branch_id, true)
        .unwrap();
    assert_eq!(serde_json::to_value(cont_turn.outcome).unwrap(), "COMPLETED");
    assert_eq!(cont_turn.current_task, "核对药铺柜台便条");

    // Async memory compression task
    let compressed_count = runtime
        .block_on(process_pending_async_tasks_internal(paths, 10))
        .unwrap();
    assert_eq!(compressed_count, 1);

    let observed_requests = server.join().unwrap();
    assert_eq!(observed_requests.len(), 12);

    let db = Connection::open(&paths.database_path).unwrap();
    let gemini_logs: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM LlmCallLog WHERE providerName='gemini' AND modelName='gemini-2.5-flash' AND errorType IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(gemini_logs, 12);

    let summary_memories: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM MemoryEntry WHERE worldbookId=?1 AND branchId=?2 AND type='SUMMARY_MEMORY'",
            params![created.worldbook_id, branch_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(summary_memories, 1);

    for table in [
        "ModelConfig",
        "LlmCallLog",
        "Worldbook",
        "WorldbookVersion",
        "NarrativeNode",
        "NarrativeSegment",
        "MemoryEntry",
        "SimulationEntity",
        "SimulationState",
        "AsyncTask",
    ] {
        let joined = rows(&db, table).join("\n");
        assert!(
            !joined.contains(SECRET_API_KEY),
            "secret key leaked into {table}"
        );
        assert!(
            !joined.contains("NEVER_LOG_GEMINI_THOUGHT"),
            "thought leaked into {table}"
        );
    }
}
