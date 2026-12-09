//! Real localhost transport plus SQLite persistence for optional classifier failure.
use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

fn paths() -> AppPaths {
    AppPaths {
        app_data_dir: "unused".into(),
        database_path: "unused".into(),
        vector_dir: "unused".into(),
        vector_model_dir: "unused".into(),
        log_dir: "unused".into(),
        settings_path: "unused".into(),
        clean_uninstall_script_path: "unused".into(),
        encryption_key_path: "unused".into(),
        legacy_database_path: None,
    }
}

fn mock(status: &str, body: &str) -> (ResolvedModelConfig, thread::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let status = status.to_string();
    let body = body.to_string();
    let worker = thread::spawn(move || {
        let mut count = 0;
        let mut deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let (mut socket, _) = match listener.accept() {
                Ok(socket) => socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("{error}"),
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = socket.read(&mut chunk).unwrap();
                assert!(read > 0);
                bytes.extend_from_slice(&chunk[..read]);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&bytes[..end]);
                    let length = header
                        .lines()
                        .find_map(|line| {
                            let (key, value) = line.split_once(':')?;
                            (key.eq_ignore_ascii_case("content-length"))
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if bytes.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            count += 1;
            assert!(count <= 3, "Unexpected retry loop");
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            socket.flush().unwrap();
            deadline = Instant::now() + Duration::from_millis(300);
        }
        count
    });
    (
        ResolvedModelConfig {
            name: "classifier-test".into(),
            provider: Some("LOCAL_HTTP_TEST".into()),
            api_url: url,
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
fn optional_classifier_failure_keeps_dialogue_and_memory_without_retry_or_state_changes() {
    use super::super::npc_runtime::{commit_npc_turn, NpcTurnCommit};
    for (jev, content, expected_failure) in [
        (true, "", Some("PROVIDER_CALL_FAILED")),
        (false, "not JSON", Some("MODEL_JSON_INVALID")),
        (
            false,
            "{\"kind\":\"APOLOGY\",\"confidence\":1,\"evidence\":\"不存在于原话\"}",
            None,
        ),
    ] {
        let body = if jev {
            "{\"error\":\"PRIVATE_PROVIDER_BODY_SENTINEL\"}".to_string()
        } else {
            json!({"choices":[{"message":{"content":content},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":3}}).to_string()
        };
        let (mut model, server) = mock(
            if jev {
                "503 Service Unavailable"
            } else {
                "200 OK"
            },
            &body,
        );
        let mut plan = super::tests::plan();
        plan.expected_head_node_id = Some(9);
        plan.classifier.world_skill_module_key = "NPC_STIMULUS".into();
        plan.classifier.skill_key = "npc.npc_stimulus".into();
        plan.classifier.selected_model = Some(model.clone());
        if jev {
            model.protocol = Some("jev-systemone".into());
            plan.decision_model = Some(model);
        }
        plan.disclosable_fact = Some("登记簿只是记录了收件日期，不能证明送件人。".into());
        let original = plan.dialogue.clone();
        let mut audit = crate::services::narrative_call_audit::NarrativeCallAudit::default();
        let (dialogue, turn) = tauri::async_runtime::block_on(prepare_npc_dialogue(
            &paths(),
            original,
            Some(plan),
            &mut audit,
        ))
        .unwrap();
        assert_eq!(
            server.join().unwrap(),
            1,
            "Only the configured classifier may be called"
        );
        let turn = turn.unwrap();
        let calls = audit.observed_calls();
        assert_eq!(calls.as_array().unwrap().len(), 1);
        assert_eq!(calls[0]["failure"].as_str(), expected_failure);
        assert!(!calls.to_string().contains("PRIVATE_PROVIDER_BODY_SENTINEL"));
        assert_eq!(
            turn.plan.decision_model.is_some(),
            jev,
            "Keep independent clue verification enabled"
        );
        assert_eq!(turn.transition.state, turn.transition.previous_state);
        assert_eq!(
            turn.transition.relationship,
            turn.transition.previous_relationship
        );
        assert_eq!(
            turn.transition.stimulus.kind(),
            crate::services::npc_state::NpcStimulusKind::Unknown
        );
        let context: Value = serde_json::from_str(dialogue.rendered_user_prompt.trim()).unwrap();
        assert_eq!(context["stimulus"]["kind"], "UNKNOWN");
        assert_eq!(context["candidateState"]["anger"], 24.0);
        assert_eq!(context["npcToPlayerRelationship"]["trust"], 38.0);
        assert!(context["disclosableFact"]
            .as_str()
            .unwrap()
            .contains("不能证明"));
        assert!(turn
            .decision_notice
            .as_ref()
            .unwrap()
            .contains("任务线索仍独立核验"));
        if jev {
            assert_eq!(turn.classification.model_name, "local-npc-state-preserve");
            assert!(turn.classification.input_tokens.is_none());
        }

        let mut db = super::super::npc_runtime::tests::fixture();
        db.execute(
            "UPDATE SimulationEntity SET payload=?1 WHERE id=2",
            [turn.plan.actor_payload.to_string()],
        )
        .unwrap();
        db.execute(
            "UPDATE SimulationRelation SET payload=?1 WHERE id=1",
            [turn.plan.relationship_payload.to_string()],
        )
        .unwrap();
        let tx = db.transaction().unwrap();
        tx.execute("INSERT INTO NarrativeNode VALUES(10,1,1)", [])
            .unwrap();
        assert!(commit_npc_turn(
            &tx,
            NpcTurnCommit {
                worldbook_id: 1,
                branch_id: 1,
                node_id: 10,
                expected_head_node_id: Some(9),
                expected_active_branch_id: Some(1),
                npc_entity_key: "chen",
                player_entity_key: "player",
                action_text: &turn.plan.action_text,
                npc_reply: "登记簿写着这个日期，不过送件人尚不清楚。",
                expected_actor_payload: &turn.plan.actor_payload,
                expected_relationship_payload: &turn.plan.relationship_payload,
                expected_npc_state: turn.plan.actor_payload.get("npcState"),
                expected_npc_relationship: turn.plan.relationship_payload.get("npcRelationship"),
                transition: &turn.transition
            }
        )
        .unwrap());
        tx.commit().unwrap();
        let payload: String = db
            .query_row(
                "SELECT payload FROM SimulationEntity WHERE id=2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&payload).unwrap(),
            turn.plan.actor_payload
        );
        let relationship: String = db
            .query_row(
                "SELECT payload FROM SimulationRelation WHERE id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&relationship).unwrap(),
            turn.plan.relationship_payload
        );
        let memory: String = db
            .query_row("SELECT content FROM MemoryEntry", [], |row| row.get(0))
            .unwrap();
        let memory: Value = serde_json::from_str(&memory).unwrap();
        assert_eq!(memory["sourceNodeId"], 10);
        assert_eq!(memory["transition"]["stimulus"]["kind"], "UNKNOWN");
        assert_eq!(
            memory["transition"]["stimulus"]["source"],
            if jev { "JEV" } else { "CHAT" }
        );
    }
}
