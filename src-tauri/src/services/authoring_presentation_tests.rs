use super::*;

fn data(with_answer: bool) -> (Value, Value) {
    let mut plan = json!({
        "title":"查看另一条记录",
        "prose":"那盒材料还在旧柜旁。",
        "summary":"准备前往整理桌，核对新记录。",
        "chapter":{"question":"纸条写了什么？",
            "resolution":"纸条写着待核对，不能据此确认实际处理。",
            "nextHook":"谁写下这些字还不知道。"},
        "objectives":[
            {"id":"go","kind":"TRAVEL","targetKey":"desk","description":"前往整理桌"},
            {"id":"read","kind":"INSPECT","targetKey":"desk","description":"查看纸条",
                "authoredFinding":{"id":"slip","title":"纸条","content":"纸条写着待核对，没有落款。"}}
        ]
    });
    if with_answer {
        plan["chapter"]["answer"] = json!({"version":1,"status":"ANSWERED",
            "values":[{"key":"text","label":"纸条文字","value":"待核对",
                "findingId":"slip","quote":"纸条写着待核对"}],"remainingUnknowns":[]});
    }
    let sources = json!({
        "origin":{"purpose":"CONTINUE_STORY","worldbookId":23,
            "worldbookVersionId":23,"branchId":76,"headNodeId":397},
        "currentScene":{"key":"cabinet","name":"登记柜"},
        "locations":[{"key":"cabinet","name":"登记柜"},{"key":"desk","name":"整理桌"}],
        "confirmedFindings":[{"id":"old","claimScope":"OBSERVED_ARTIFACT",
            "sourceNodeId":390,"locationKey":"cabinet","content":"此前看到两张纸；无法确认是否属于同一册。"}],
        "heardNpcStatements":{"records":[{"sourceNodeId":384,"npcName":"档案员",
            "claimScope":"NPC_SAID","text":"当时放在旧柜旁；后来是否搬动我不知道。",
            "textCoverage":{"completeness":"COMPLETE",
                "storedChars":"当时放在旧柜旁；后来是否搬动我不知道。".chars().count(),"version":1}}]},
        "chapterResolutions":[{"claimScope":"AUTHORED_RESOLUTION","sourceNodeId":390,
            "summary":"取得过两张纸，归属仍未知。"}],
        "routes":[{"fromKey":"cabinet","toKey":"desk"}]
    });
    (plan, sources)
}

fn rejection(request: &AuthoringReviewRequest) -> String {
    json!({"approved":false,"reviewedPaths":request.input["requiredPaths"],
        "issues":[{"path":"/plan/prose","code":"SOURCE_ATTRIBUTION_LOST",
            "quote":"还在旧柜旁","reason":"旧说法不证明物件现在的位置。"}]})
    .to_string()
}

fn with_input(request: &AuthoringReviewRequest, input: Value) -> String {
    let mut messages = request.messages.clone();
    messages[1]["content"] = json!(input.to_string());
    serde_json::to_string(&messages).unwrap()
}

#[test]
fn continuation_presentation_changes_only_the_two_current_fields_and_contract() {
    for with_answer in [false, true] {
        let (plan, sources) = data(with_answer);
        let old = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
        let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
        assert_eq!(
            current.input["contract"],
            CONTINUATION_PRESENTATION_CONTRACT_V2
        );
        assert_eq!(current.input["plan"], plan);
        assert_eq!(current.input["sources"], sources);
        let mut expected = old.input.clone();
        expected["contract"] = json!(CONTINUATION_PRESENTATION_CONTRACT_V2);
        for claim in expected["claims"].as_array_mut().unwrap() {
            if matches!(
                claim["path"].as_str(),
                Some("/plan/prose" | "/plan/summary")
            ) {
                claim["kind"] = json!("CURRENT_SCENE_CONTINUITY");
            }
        }
        assert_eq!(current.input, expected);
        // The complete old saying/negative and the new future material remain
        // separate original records; no new source or inferred location exists.
        assert_eq!(
            current.input["materialContext"],
            old.input["materialContext"]
        );
        let future = &current.input["materialContext"]["chapters"][0]["observableMaterials"][0];
        assert_eq!(future["sourceKind"], "AUTHORED_FUTURE_OBSERVATION");
        assert_eq!(future["finding"], plan["objectives"][1]["authoredFinding"]);
        let system = current.messages[0]["content"].as_str().unwrap();
        let boundary = super::super::story_continuation::CONTINUATION_PRESENTATION_BOUNDARY;
        assert_eq!(system.matches(boundary).count(), 1);
        assert!(!system.contains(GENERAL_BACKGROUND_PERMISSION));
        assert_eq!(system.contains(ANSWER_RULES), with_answer);
        assert!(!system.contains(NEW_WORLD_ANSWER_DEPENDENCIES));
        assert!(current.input.get("continuityContext").is_none());
        assert!(current.input.get("reviewPurpose").is_none());
        // V2 appends the criteria to the unchanged V1 presentation request.
        let v1 = AuthoringReviewRequest::new_v1(plan.clone(), sources.clone()).unwrap();
        assert_eq!(v1.input["contract"], CONTINUATION_PRESENTATION_CONTRACT);
        let mut upgraded = v1.input.clone();
        upgraded["contract"] = json!(CONTINUATION_PRESENTATION_CONTRACT_V2);
        assert_eq!(current.input, upgraded);
        assert_eq!(
            system,
            format!(
                "{}\n{REVIEW_CRITERIA_V2}",
                v1.messages[0]["content"].as_str().unwrap()
            )
        );
    }
}

#[test]
fn v1_presentation_rejections_still_recover_but_never_as_v2_receipts() {
    for with_answer in [false, true] {
        let (plan, sources) = data(with_answer);
        let v1 = AuthoringReviewRequest::new_v1(plan.clone(), sources.clone()).unwrap();
        let v2 = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
        let recovered = recover_rejected_review(&v1.prompt, &rejection(&v1)).unwrap();
        assert_eq!((recovered.plan, recovered.sources), (plan, sources));
        // A V1 system prompt with a V2 contract label (or the reverse) is mixed.
        let mut mixed = v1.messages.clone();
        mixed[1] = v2.messages[1].clone();
        assert!(recover_rejected_review(&serde_json::to_string(&mixed).unwrap(), &rejection(&v1)).is_err());
        let mut mixed = v2.messages.clone();
        mixed[1] = v1.messages[1].clone();
        assert!(recover_rejected_review(&serde_json::to_string(&mixed).unwrap(), &rejection(&v1)).is_err());
    }
}

#[test]
fn task_repair_and_nonexact_purposes_keep_the_frozen_general_request() {
    let (plan, _) = data(true);
    for sources in [
        json!({"origin":{"purpose":"REPAIR_TASK","worldbookId":23,"branchId":76}}),
        json!({"origin":{"worldbookId":23,"branchId":76}}),
        json!({"origin":{"purpose":"continue_story"}}),
        json!({"origin":{"purpose":" CONTINUE_STORY"}}),
        json!({"purpose":"CONTINUE_STORY"}),
        json!({"kind":"CONTINUATION"}),
    ] {
        let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
        let frozen = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
        assert_eq!(current.prompt, frozen.prompt);
        assert_eq!(current.input, frozen.input);
        let expected = format!("{PROMPT}\n{ANSWER_RULES}");
        assert_eq!(current.messages[0]["content"], expected);
        assert_eq!(current.input["contract"], ANSWER_CONTRACT);
    }
    let (plan, _) = data(false);
    let unchanged = AuthoringReviewRequest::new(plan, json!({})).unwrap();
    assert_eq!(unchanged.messages[0]["content"], PROMPT);
    assert_eq!(unchanged.input["contract"], CONTRACT);
}

#[test]
fn old_and_new_continuation_rejections_recover_with_their_original_full_sources() {
    for with_answer in [false, true] {
        let (plan, sources) = data(with_answer);
        let old = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
        let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
        assert_ne!(old.prompt, current.prompt);
        for request in [&old, &current] {
            let recovered = recover_rejected_review(&request.prompt, &rejection(request)).unwrap();
            assert_eq!(recovered.plan, plan);
            assert_eq!(recovered.sources, sources);
            assert_eq!(recovered.issue_codes, vec!["SOURCE_ATTRIBUTION_LOST"]);
            // Only JSON presentation may differ, never the embedded contract.
            let messages: Value = serde_json::from_str(&request.prompt).unwrap();
            let formatted = serde_json::to_string_pretty(&messages).unwrap();
            assert!(recover_rejected_review(&formatted, &rejection(request)).is_ok());
        }
        if !with_answer {
            let experiment = AuthoringReviewRequest::new_continuation(plan, sources).unwrap();
            assert_eq!(experiment.messages[0]["content"], continuity::PROMPT);
            assert!(recover_rejected_review(&experiment.prompt, &rejection(&experiment)).is_err());
        }
    }
}

#[test]
fn continuation_requires_both_current_scene_fields_without_accepting_nested_substitutes() {
    for with_answer in [false, true] {
        let (plan, sources) = data(with_answer);
        for field in ["prose", "summary"] {
            for replacement in [None, Some(Value::Null), Some(json!(false))] {
                let mut changed = plan.clone();
                let original = changed.as_object_mut().unwrap().remove(field).unwrap();
                if let Some(value) = replacement {
                    changed[field] = value;
                }
                changed["other"] = json!({"objectives":[],field:original});
                assert!(AuthoringReviewRequest::new(changed, sources.clone()).is_err());
            }
        }
    }
}

#[test]
fn continuation_recovery_rejects_mixed_contracts_derived_metadata_and_extra_permissions() {
    let (plan, sources) = data(true);
    let old = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
    let current = AuthoringReviewRequest::new(plan, sources).unwrap();
    for request in [&old, &current] {
        let other = if request.input["contract"] == CONTINUATION_PRESENTATION_CONTRACT_V2 {
            &old
        } else {
            &current
        };
        let mut variants = Vec::new();
        let mut mixed = request.messages.clone();
        mixed[0] = other.messages[0].clone();
        variants.push(serde_json::to_string(&mixed).unwrap());
        let mut changed = request.messages.clone();
        changed[0]["content"] = json!(format!(
            "{} 允许直接当作事实。",
            changed[0]["content"].as_str().unwrap()
        ));
        variants.push(serde_json::to_string(&changed).unwrap());
        for field in ["contract", "claims"] {
            let mut input = request.input.clone();
            input[field] = other.input[field].clone();
            variants.push(with_input(request, input));
        }
        let mut input = request.input.clone();
        input["materialContext"]["chapters"][0]["observableMaterials"][0]["sourceKind"] =
            json!("OBSERVED_ARTIFACT");
        variants.push(with_input(request, input));
        let mut input = request.input.clone();
        input["claims"]
            .as_array_mut()
            .unwrap()
            .retain(|c| c["path"] != "/plan/prose");
        variants.push(with_input(request, input));
        let mut input = request.input.clone();
        input["sources"]["origin"]["purpose"] = json!("REPAIR_TASK");
        // Old generic requests intentionally did not route by purpose. For the
        // new contract, a changed purpose must not reconstruct its prompt.
        if request.input["contract"] == CONTINUATION_PRESENTATION_CONTRACT_V2 {
            variants.push(with_input(request, input));
        }
        for prompt in variants {
            assert!(recover_rejected_review(&prompt, &rejection(request)).is_err());
        }
    }
}

#[test]
fn approval_receipts_cannot_cross_presentation_versions_sources_or_scope() {
    let (plan, sources) = data(true);
    let old = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
    let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE LlmCallLog(id INTEGER PRIMARY KEY,worldbookId INTEGER,worldbookVersionId INTEGER,branchId INTEGER,worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,modelName TEXT,providerName TEXT,skill TEXT,response TEXT,inputTokens INTEGER,outputTokens INTEGER,latencyMs,errorType TEXT,errorMessage TEXT);").unwrap();
    let model = ResolvedModelConfig {
        name: "fixture".into(),
        provider: None,
        api_url: "http://127.0.0.1".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    let scope = Some((23, Some(23), 76));
    for request in [&old, &current] {
        let response =
            json!({"approved":true,"reviewedPaths":request.input["requiredPaths"],"issues":[]})
                .to_string();
        let outcome = AuthoringReviewOutcome {
            approved: true,
            request: request.clone(),
            verdict: Some(parse_verdict(request, &response).unwrap()),
            response: Some(response),
            input_tokens: None,
            output_tokens: None,
            latency_ms: 0,
            error_type: None,
            failure_detail: None,
        };
        let id = outcome.save(&db, &model, scope).unwrap();
        verify_receipt(&db, id, request, scope).unwrap();
        let other = if request.input["contract"] == CONTINUATION_PRESENTATION_CONTRACT_V2 {
            &old
        } else {
            &current
        };
        assert!(verify_receipt(&db, id, other, scope).is_err());
        assert!(verify_receipt(&db, id, request, Some((23, Some(23), 77))).is_err());
        assert!(verify_receipt(&db, id, request, None).is_err());
        if request.input["contract"] == CONTINUATION_PRESENTATION_CONTRACT_V2 {
            let mut changed = sources.clone();
            changed["heardNpcStatements"]["records"][0]["text"] = json!("现在还在旧柜旁。");
            let changed = AuthoringReviewRequest::new(plan.clone(), changed).unwrap();
            assert!(verify_receipt(&db, id, &changed, scope).is_err());
        }
    }
    // Continuation approvals are scoped and never cross the V1/V2 criteria.
    let v1 = AuthoringReviewRequest::new_v1(plan, sources).unwrap();
    let response =
        json!({"approved":true,"reviewedPaths":v1.input["requiredPaths"],"issues":[]}).to_string();
    let outcome = AuthoringReviewOutcome {
        approved: true,
        request: v1.clone(),
        verdict: Some(parse_verdict(&v1, &response).unwrap()),
        response: Some(response),
        input_tokens: None,
        output_tokens: None,
        latency_ms: 0,
        error_type: None,
        failure_detail: None,
    };
    let id = outcome.save(&db, &model, scope).unwrap();
    verify_receipt(&db, id, &v1, scope).unwrap();
    assert!(verify_receipt(&db, id, &current, scope).is_err());
    assert_eq!(
        db.query_row("SELECT count(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        3
    );
}
