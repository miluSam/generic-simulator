use super::*;

fn data() -> (Value, Value) {
    let plan = json!({"title":"回看登记","prose":"可以回到收件柜继续查看；两处字样目前不能确认是否一致。",
        "summary":"准备核对，是否一致仍未知。","chapter":{"question":"记录能否对应？",
        "resolution":"材料写有两个编号，尚不能判断归属。","nextHook":"另有记录吗？"},
        "objectives":[{"id":"go","kind":"TRAVEL","targetKey":"counter","description":"回到收件柜"},
            {"id":"read","kind":"INSPECT","targetKey":"counter","description":"查看登记，不取走物品。",
            "authoredFinding":{"id":"ink","title":"登记字样","content":"栏内写着两个编号，其中一字模糊，不能确认是否相同。"}}]});
    let sources = json!({"origin":{"purpose":"CONTINUE_STORY","worldbookId":22,"branchId":67,"headNodeId":372},
        "currentScene":{"key":"reading-room","name":"阅览间"},
        "confirmedFindings":[{"sourceNodeId":362,"claimScope":"OBSERVED_ARTIFACT","content":"目前无法确认是否一致。"}],
        "chapterResolutions":[{"sourceNodeId":362,"claimScope":"AUTHORED_RESOLUTION","summary":"归属未知。"}],
        "heardNpcStatements":{"records":[{"sourceNodeId":360,"claimScope":"NPC_SAID","text":"我可能记错，先看接收簿。"}]},
        "locationVisitContext":{"worldbookId":22,"branchId":67,"unlistedLocations":"UNKNOWN_VISIT_HISTORY",
            "visitedLocations":[{"entityKey":"counter","evidenceSources":["PREVIOUS_POSITION"]}]},
        "routes":[{"fromKey":"reading-room","toKey":"counter"}],
        "npcs":[{"key":"npc","knownFacts":["我可能记错，先看接收簿。"]}],"toolActions":[]});
    (plan, sources)
}

#[test]
fn continuation_phases_preserve_every_field_and_general_contract() {
    let (plan, sources) = data();
    let general = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
    let continuation =
        AuthoringReviewRequest::new_continuation(plan.clone(), sources.clone()).unwrap();
    assert_eq!(continuation.input["plan"], plan);
    assert_eq!(continuation.input["sources"], sources);
    assert_eq!(
        continuation.input["requiredPaths"],
        general.input["requiredPaths"]
    );
    assert_eq!(
        continuation.input["materialContext"],
        general.input["materialContext"]
    );
    assert_eq!(general.messages[0]["content"], PROMPT);
    assert_eq!(general.input["contract"], CONTRACT);
    assert!(general.input.get("reviewPurpose").is_none());
    assert_eq!(continuation.input["contract"], continuity::CONTRACT);
    assert_eq!(continuation.input["reviewPurpose"], "CONTINUE_STORY");
    let mut stripped = continuation.input["claims"].clone();
    for claim in stripped.as_array_mut().unwrap() {
        let path = claim["path"].as_str().unwrap();
        let phase = match path {
            "/plan/prose" | "/plan/summary" => "BEFORE_ACTION_CONTINUITY",
            "/plan/chapter/question" | "/plan/chapter/nextHook" => "UNVERIFIED_LEAD",
            "/plan/chapter/resolution" => "AFTER_CHAPTER",
            _ if path.contains("/authoredFinding/") => "AFTER_OBJECTIVE_OBSERVATION",
            _ => "PROSPECTIVE_ACTION",
        };
        assert_eq!(claim["phase"], phase, "{path}");
        claim.as_object_mut().unwrap().remove("phase");
    }
    assert_eq!(stripped, general.input["claims"]);
    assert_eq!(
        review_test_request(plan, sources, Some("CONTINUATION"))
            .unwrap()
            .prompt,
        continuation.prompt
    );
}

#[test]
fn every_authoring_json_constructor_sends_an_explicit_json_instruction() {
    let (plan, sources) = data();
    for context in ["DEFAULT", "CONTINUATION", "LEGACY", "GOAL_SCOPE"] {
        let request = review_test_request(plan.clone(), sources.clone(), Some(context)).unwrap();
        // Inspect exactly the final stored/sent messages. Neither source data
        // nor a field name should accidentally supply a JSON-mode prerequisite.
        let sent: Vec<Value> = serde_json::from_str(&request.prompt).unwrap();
        assert_eq!(sent, request.messages);
        assert_eq!(sent[0]["role"], "system");
        assert!(
            sent[0]["content"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("json"),
            "{context}"
        );
        let sent_input: Value = serde_json::from_str(sent[1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(sent_input["plan"], plan);
        assert_eq!(sent_input["sources"], sources);
    }
}

#[test]
fn continuity_index_references_full_original_sources_without_future_or_npc_promotion() {
    let (plan, sources) = data();
    let request = AuthoringReviewRequest::new_continuation(plan, sources.clone()).unwrap();
    let context = &request.input["continuityContext"];
    assert_eq!(context["futureMaterialsSupportBeforeAction"], false);
    assert_eq!(context["unlistedHistory"], "UNKNOWN_NOT_ABSENCE");
    for entry in context["sourceRoles"].as_array().unwrap() {
        let path = entry["path"].as_str().unwrap();
        assert!(path.starts_with("/sources/"));
        assert_eq!(
            request.input.pointer(path),
            sources.pointer(path.strip_prefix("/sources").unwrap())
        );
    }
    let role = |path: &str| {
        context["sourceRoles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == path)
            .unwrap()["role"]
            .as_str()
            .unwrap()
    };
    assert_eq!(
        role("/sources/heardNpcStatements"),
        "ATTRIBUTED_NPC_SAYINGS_NOT_WORLD_TRUTH"
    );
    assert_eq!(
        role("/sources/npcs"),
        "NPC_OWN_KNOWLEDGE_NOT_ALREADY_HEARD_BY_PLAYER"
    );
    assert_eq!(role("/sources/routes"), "REACHABILITY_NOT_TRAVEL_HISTORY");
    assert_eq!(
        request.input["sources"]["confirmedFindings"][0]["content"],
        "目前无法确认是否一致。"
    );
    assert_eq!(
        request.input["sources"]["heardNpcStatements"]["records"][0]["text"],
        "我可能记错，先看接收簿。"
    );
    assert!(!context.to_string().contains("栏内写着两个编号"));
    assert!(request.messages[0]["content"]
        .as_str()
        .unwrap()
        .contains("完整复核所有requiredPaths"));
}

#[test]
fn continuation_rejects_unmapped_public_fields_and_malformed_known_fields() {
    let (plan, sources) = data();
    for (pointer, value) in [
        ("/epilogue", json!("另一个未核验公开结论")),
        ("/chapter/description", json!("遗漏的结论")),
        ("/objectives/0/summary", json!("遗漏的步骤结果")),
        (
            "/objectives/1/authoredFinding/interpretation",
            json!("就是同一人"),
        ),
        ("/prose", json!({"text":"结构不对的开场"})),
        ("/summary", json!("")),
        ("/objectives/0/kind", json!("FREE_INPUT")),
        ("/objectives/0/id", json!({"description":"不能藏在id里"})),
    ] {
        let mut changed = plan.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        changed
            .pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(key.into(), value);
        assert!(
            AuthoringReviewRequest::new_continuation(changed, sources.clone()).is_err(),
            "{pointer}"
        );
    }
    let mut omitted = plan;
    omitted.as_object_mut().unwrap().remove("summary");
    assert!(AuthoringReviewRequest::new_continuation(omitted, sources).is_err());
}

#[test]
fn continuation_phase_mapping_cannot_silently_skip_or_accept_extra_claims() {
    let (plan, sources) = data();
    let request = AuthoringReviewRequest::new_general(plan, sources).unwrap();
    let mut missing = request.input.clone();
    missing["claims"].as_array_mut().unwrap().pop();
    assert!(continuity::apply(&mut missing).is_err());
    for extra in [
        request.input["claims"][0].clone(),
        json!({"path":"/plan/unknown","text":"x"}),
    ] {
        let mut input = request.input.clone();
        input["claims"].as_array_mut().unwrap().push(extra);
        assert!(continuity::apply(&mut input).is_err());
    }
}

#[test]
fn continuation_approval_cannot_replace_general_or_cross_scope_receipt() {
    let (plan, sources) = data();
    let general = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
    let continuation = AuthoringReviewRequest::new_continuation(plan, sources).unwrap();
    let db = crate::db::open_ephemeral_database().unwrap();
    let model = ResolvedModelConfig {
        name: "fixture".into(),
        provider: Some("local fixture".into()),
        api_url: "http://127.0.0.1".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    let save_approval = |request: &AuthoringReviewRequest| {
        let response =
            json!({"approved":true,"reviewedPaths":request.input["requiredPaths"],"issues":[]})
                .to_string();
        AuthoringReviewOutcome {
            approved: true,
            request: request.clone(),
            verdict: Some(parse_verdict(request, &response).unwrap()),
            response: Some(response),
            input_tokens: None,
            output_tokens: None,
            latency_ms: 0,
            error_type: None,
            failure_detail: None,
        }
        .save(&db, &model, None)
        .unwrap()
    };
    let old = save_approval(&general);
    verify_receipt(&db, old, &general, None).unwrap();
    assert!(verify_receipt(&db, old, &continuation, None).is_err());
    let new = save_approval(&continuation);
    verify_receipt(&db, new, &continuation, None).unwrap();
    assert!(verify_receipt(&db, new, &general, None).is_err());
    assert!(verify_receipt(&db, new, &continuation, Some((22, Some(22), 67))).is_err());
}
