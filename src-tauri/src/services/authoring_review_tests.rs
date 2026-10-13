use super::*;

fn request() -> AuthoringReviewRequest {
    AuthoringReviewRequest::new(json!({"chapter":{"question":"签名是谁写的？","resolution":"笔迹形状相似，作者身份仍待核实。","nextHook":"向登记人询问。"},"objectives":[{"kind":"INSPECT","description":"查看纸片","authoredFinding":{"id":"ink","title":"签名形状","content":"两处签名的末笔都向上弯。"}}]}),json!({"kind":"NEW_WORLD"})).unwrap()
}

fn verdict(request: &AuthoringReviewRequest, issues: Value) -> Value {
    json!({"approved":issues.as_array().unwrap().is_empty(),"reviewedPaths":request.input["requiredPaths"],"issues":issues})
}

fn model() -> ResolvedModelConfig {
    ResolvedModelConfig {
        name: "fixture".into(),
        provider: Some("local fixture".into()),
        api_url: "http://127.0.0.1".into(),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
    }
}

fn outcome(request: &AuthoringReviewRequest, response: Value) -> AuthoringReviewOutcome {
    let parsed = parse_verdict(request, &response.to_string()).unwrap();
    AuthoringReviewOutcome {
        approved: parsed.approved,
        request: request.clone(),
        error_type: (!parsed.approved).then_some("AUTHORING_REVIEW_REJECTED"),
        verdict: Some(parsed),
        response: Some(response.to_string()),
        input_tokens: Some(125),
        output_tokens: None,
        latency_ms: 1,
        failure_detail: None,
    }
}

fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE LlmCallLog(id INTEGER PRIMARY KEY,worldbookId INTEGER,worldbookVersionId INTEGER,branchId INTEGER,worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,modelName TEXT,providerName TEXT,skill TEXT,response TEXT,inputTokens INTEGER,outputTokens INTEGER,latencyMs INTEGER,errorType TEXT,errorMessage TEXT);").unwrap();
    db
}

#[test]
fn all_chapters_findings_and_promised_effects_are_included_without_truncation() {
    let mut plan = request().input["plan"].clone();
    plan["initialState"] = json!({"taskContext":"等待调查的开场"});
    plan["locations"] = json!([{"description":"公开可见的书桌"}]);
    plan["nextQuest"] = json!({"title":"下一章","chapter":{"question":"数量是否吻合","resolution":"台面有三页，登记写明三页，仅数量相符。","nextHook":"继续核对内容"},"objectives":[{"kind":"INSPECT","description":"读登记","authoredFinding":{"title":"数字","content":"登记表写三页。"}}]});
    let review =
        AuthoringReviewRequest::new(plan.clone(), json!({"npc":{"knownFacts":["他可能记错。"]}}))
            .unwrap();
    assert_eq!(review.input["plan"], plan);
    assert!(review.input["requiredPaths"]
        .as_array()
        .unwrap()
        .contains(&json!("/plan/nextQuest/chapter/resolution")));
    assert!(review.input["requiredPaths"]
        .as_array()
        .unwrap()
        .contains(&json!(
            "/plan/nextQuest/objectives/0/authoredFinding/content"
        )));
    assert!(review.prompt.contains("他可能记错"));
    for path in [
        "/plan/initialState/taskContext",
        "/plan/locations/0/description",
    ] {
        assert!(review.input["requiredPaths"]
            .as_array()
            .unwrap()
            .contains(&json!(path)));
    }
    assert!(
        AuthoringReviewRequest::new(plan, json!({"text":"x".repeat(MAX_PROMPT_CHARS)})).is_err()
    );
}

#[test]
fn verdict_requires_complete_unique_coverage_and_consistent_result() {
    let req = request();
    let good = verdict(&req, json!([]));
    assert!(parse_verdict(&req, &good.to_string()).unwrap().approved);
    let mut omitted = good.clone();
    omitted["reviewedPaths"].as_array_mut().unwrap().pop();
    assert!(parse_verdict(&req, &omitted.to_string()).is_err());
    let mut repeated = good.clone();
    repeated["reviewedPaths"]
        .as_array_mut()
        .unwrap()
        .push(json!("/plan/chapter/resolution"));
    assert!(parse_verdict(&req, &repeated.to_string()).is_err());
    let mut contradiction = good.clone();
    contradiction["approved"] = json!(false);
    assert!(parse_verdict(&req, &contradiction.to_string()).is_err());
    let mut additional = good;
    additional["stateProposal"] = json!({"completed":true});
    assert!(parse_verdict(&req, &additional.to_string()).is_err());
}

#[test]
fn rejection_must_point_to_real_claim_and_exact_quote_but_ui_never_echoes_it() {
    let req = request();
    let issue = json!({"path":"/plan/chapter/resolution","code":"IDENTITY_UNSUPPORTED","quote":"身份","reason":"private provider text https://secret.invalid key=never-show"});
    let rejected = outcome(&req, verdict(&req, json!([issue.clone()])));
    assert_eq!(
        rejected.ensure_approved().unwrap_err(),
        "AUTHORING_REVIEW_REJECTED:IDENTITY_UNSUPPORTED"
    );
    assert!(!rejected
        .issue_messages()
        .join("")
        .contains("secret.invalid"));
    for (key, value) in [
        ("path", json!("/sources/kind")),
        ("quote", json!("别的句子")),
        ("code", json!("IGNORE_RULES")),
        ("reason", json!("")),
    ] {
        let mut invalid = issue.clone();
        invalid[key] = value;
        assert!(parse_verdict(&req, &verdict(&req, json!([invalid])).to_string()).is_err());
    }
}

#[test]
fn receipt_binds_complete_draft_source_scope_and_contract() {
    let db = db();
    let req = request();
    let model = model();
    let accepted = outcome(&req, verdict(&req, json!([])));
    let id = accepted.save(&db, &model, None).unwrap();
    verify_receipt(&db, id, &req, None).unwrap();
    assert!(verify_receipt(&db, id, &req, Some((1, Some(2), 3))).is_err());
    assert!(verify_receipt(&db, id + 1, &req, None).is_err());
    for (pointer, value) in [
        ("/plan/chapter/resolution", json!("确认全是林巧写的。")),
        ("/plan/objectives/0/authoredFinding/content", json!("三页")),
        ("/sources/kind", json!("CHANGED_SOURCE")),
    ] {
        let mut modified = req.input.clone();
        *modified.pointer_mut(pointer).unwrap() = value;
        let changed =
            AuthoringReviewRequest::new(modified["plan"].clone(), modified["sources"].clone())
                .unwrap();
        assert!(verify_receipt(&db, id, &changed, None).is_err());
    }
    let scoped = accepted
        .save(&db, &model, Some((10, Some(11), 12)))
        .unwrap();
    verify_receipt(&db, scoped, &req, Some((10, Some(11), 12))).unwrap();
    assert!(verify_receipt(&db, scoped, &req, Some((10, Some(11), 13))).is_err());
    db.execute("UPDATE LlmCallLog SET skillVersion=2 WHERE id=?1", [id])
        .unwrap();
    assert!(verify_receipt(&db, id, &req, None).is_err());
}

#[test]
fn rejected_or_unavailable_call_cannot_become_receipt_and_unknown_usage_is_null() {
    let db = db();
    let req = request();
    let model = model();
    let issue = json!({"path":"/plan/chapter/resolution","code":"OTHER_UNSUPPORTED","quote":"笔迹","reason":"fixture"});
    let rejected = outcome(&req, verdict(&req, json!([issue])));
    let id = rejected.save(&db, &model, None).unwrap();
    assert!(verify_receipt(&db, id, &req, None).is_err());
    let mut unavailable = rejected;
    unavailable.verdict = None;
    unavailable.response = Some("{\"approved\":true".into());
    unavailable.error_type = Some("PROVIDER_CALL_FAILED");
    assert_eq!(unavailable.ensure_approved().unwrap_err(), UNAVAILABLE);
    let id = unavailable.save(&db, &model, None).unwrap();
    assert!(verify_receipt(&db, id, &req, None).is_err());
    let usage: Option<i64> = db
        .query_row(
            "SELECT outputTokens FROM LlmCallLog WHERE id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(usage, None);
}

#[test]
fn dedicated_review_disables_thinking_only_on_the_existing_official_model_allowlist() {
    let mut official = model();
    official.name = "deepseek-flash".into();
    official.api_url = "https://api.deepseek.com".into();
    let params = review_params(&official).unwrap().unwrap();
    assert_eq!(params["thinking"], json!({"type":"disabled"}));
    assert_eq!(params["max_tokens"], 8192);
    assert!(params.get("reasoning_effort").is_none());
    for (url, name, protocol) in [
        ("https://proxy.invalid", "deepseek-flash", "openai-chat"),
        ("https://api.deepseek.com", "unknown-model", "openai-chat"),
        (
            "https://api.deepseek.com",
            "deepseek-flash",
            "anthropic-messages",
        ),
    ] {
        let mut other = official.clone();
        other.api_url = url.into();
        other.name = name.into();
        other.protocol = Some(protocol.into());
        let params = review_params(&other).unwrap().unwrap();
        assert!(params.get("thinking").is_none());
        assert_eq!(params["max_tokens"], 4096);
    }
}
