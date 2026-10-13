use super::*;

fn fixture() -> (AuthoringReviewRequest, Value) {
    let request = AuthoringReviewRequest::new(
        json!({
            "title":"核对登记", "prose":"仍在阅览间。", "summary":"准备核对材料。",
            "chapter":{"question":"是否同一人书写？","resolution":"两栏出自同一人。","nextHook":"继续核对。"},
            "objectives":[{"id":"read","kind":"INSPECT","targetKey":"reading-room",
                "description":"查看登记栏，不取走材料。",
                "authoredFinding":{"id":"ink","title":"笔迹","content":"两栏笔迹的末笔相似，不能确认书写者。"}}],
        }),
        json!({
            "origin":{"worldbookId":22,"worldbookVersionId":22,"branchId":67,"headNodeId":372},
            "confirmedFindings":[{"content":"曾看见相似笔迹；当时不能确认，之后未复查。"}],
            "heardNpcStatements":[{"sourceNodeId":360,"text":"我可能记错了，不保证是同一人。"}],
        }),
    )
    .unwrap();
    let response = json!({"approved":false,"reviewedPaths":request.input["requiredPaths"],
        "issues":[{"path":"/plan/chapter/resolution","code":"IDENTITY_UNSUPPORTED",
            "quote":"出自同一人","reason":"相似笔迹不足以确认书写者身份。"}]});
    (request, response)
}

fn prompt_with_input(request: &AuthoringReviewRequest, input: &Value) -> String {
    let mut messages = request.messages.clone();
    messages[1]["content"] = json!(input.to_string());
    serde_json::to_string(&messages).unwrap()
}

#[test]
fn recovery_preserves_the_complete_rejected_plan_sources_and_issues() {
    let (request, mut response) = fixture();
    let duplicate_code = response["issues"][0].clone();
    response["issues"]
        .as_array_mut()
        .unwrap()
        .push(duplicate_code);
    let prompt_before = request.prompt.clone();
    let response_before = response.to_string();
    let recovered = recover_rejected_review(&request.prompt, &response_before).unwrap();
    assert_eq!(recovered.plan, request.input["plan"]);
    assert_eq!(recovered.sources, request.input["sources"]);
    assert_eq!(recovered.issues, response["issues"]);
    assert_eq!(recovered.issue_codes, vec!["IDENTITY_UNSUPPORTED"]);
    assert_eq!(request.prompt, prompt_before);
    assert_eq!(response.to_string(), response_before);
    assert!(recovered.sources["confirmedFindings"][0]["content"]
        .as_str()
        .unwrap()
        .contains("之后未复查"));
}

#[test]
fn recovery_allows_json_formatting_and_embedded_input_key_order_only() {
    let (request, response) = fixture();
    let input = &request.input;
    let reordered = format!(
        "{{\n\"sources\":{},\"plan\":{},\"requiredPaths\":{},\"materialContext\":{},\"claims\":{},\"contract\":{}\n}}",
        input["sources"],input["plan"],input["requiredPaths"],input["materialContext"],input["claims"],input["contract"],
    );
    let mut messages = request.messages.clone();
    messages[1]["content"] = json!(reordered);
    let recovered = recover_rejected_review(
        &serde_json::to_string_pretty(&messages).unwrap(),
        &serde_json::to_string_pretty(&response).unwrap(),
    )
    .unwrap();
    assert_eq!(recovered.plan, input["plan"]);
    assert_eq!(recovered.sources, input["sources"]);
}

#[test]
fn recovery_rejects_message_shape_changes_and_noncurrent_system_contracts() {
    let (request, response) = fixture();
    let mut variants = Vec::new();
    let mut extra = request.messages.clone();
    extra.push(json!({"role":"assistant","content":"already rejected"}));
    variants.push(extra);
    variants.push(vec![request.messages[0].clone()]);
    let mut wrong_system = request.messages.clone();
    wrong_system[0]["content"] = json!(format!("{}\n追加许可", PROMPT));
    variants.push(wrong_system);
    let mut wrong_role = request.messages.clone();
    wrong_role[1]["role"] = json!("assistant");
    variants.push(wrong_role);
    let mut extra_key = request.messages.clone();
    extra_key[1]["name"] = json!("author");
    variants.push(extra_key);
    let mut missing = request.messages.clone();
    missing[1].as_object_mut().unwrap().remove("content");
    variants.push(missing);
    for messages in variants {
        assert!(
            recover_rejected_review(&json!(messages).to_string(), &response.to_string()).is_err()
        );
    }
    for old in [
        AuthoringReviewRequest::new_legacy(
            request.input["plan"].clone(),
            request.input["sources"].clone(),
        )
        .unwrap(),
        AuthoringReviewRequest::new_goal_scope(
            request.input["plan"].clone(),
            request.input["sources"].clone(),
        )
        .unwrap(),
    ] {
        assert!(recover_rejected_review(&old.prompt, &response.to_string()).is_err());
    }
}

#[test]
fn recovery_rebuilds_every_derived_input_field_and_rejects_missing_or_extra_fields() {
    let (request, response) = fixture();
    let mut variants = Vec::new();
    for field in [
        "contract",
        "plan",
        "sources",
        "claims",
        "requiredPaths",
        "materialContext",
    ] {
        let mut missing = request.input.clone();
        missing.as_object_mut().unwrap().remove(field);
        variants.push(missing);
    }
    let mut extra = request.input.clone();
    extra["approved"] = json!(false);
    variants.push(extra);
    let mut wrong_contract = request.input.clone();
    wrong_contract["contract"] = json!("AUTHORING_EVIDENCE_V0");
    variants.push(wrong_contract);
    let mut changed_claim = request.input.clone();
    changed_claim["claims"][0]["text"] = json!("篡改索引");
    variants.push(changed_claim);
    let mut changed_paths = request.input.clone();
    changed_paths["requiredPaths"].as_array_mut().unwrap().pop();
    variants.push(changed_paths);
    let mut changed_material = request.input.clone();
    changed_material["materialContext"]["chapters"][0]["observableMaterials"][0]["finding"]
        ["content"] = json!("索引伪造同一人。");
    variants.push(changed_material);
    let mut changed_plan = request.input.clone();
    changed_plan["plan"]["chapter"]["resolution"] = json!("已确认身份。");
    variants.push(changed_plan);
    for input in variants {
        assert!(recover_rejected_review(
            &prompt_with_input(&request, &input),
            &response.to_string()
        )
        .is_err());
    }
}

#[test]
fn recovery_reuses_verdict_path_quote_code_and_rejection_validation() {
    let (request, response) = fixture();
    let mut variants = Vec::new();
    let mut approved = response.clone();
    approved["approved"] = json!(true);
    approved["issues"] = json!([]);
    variants.push(approved);
    for (field, value) in [
        ("path", json!("/sources/heardNpcStatements/0/text")),
        ("quote", json!("不存在的原句")),
        ("quote", json!("")),
        ("reason", json!("")),
        ("code", json!("UNKNOWN_REASON")),
    ] {
        let mut invalid = response.clone();
        invalid["issues"][0][field] = value;
        variants.push(invalid);
    }
    let mut unchecked = response.clone();
    unchecked["reviewedPaths"].as_array_mut().unwrap().pop();
    variants.push(unchecked);
    let mut repeated_path = response.clone();
    let path = repeated_path["reviewedPaths"][0].clone();
    repeated_path["reviewedPaths"]
        .as_array_mut()
        .unwrap()
        .push(path);
    variants.push(repeated_path);
    let mut no_issue = response.clone();
    no_issue["issues"] = json!([]);
    variants.push(no_issue);
    let mut missing = response.clone();
    missing.as_object_mut().unwrap().remove("approved");
    variants.push(missing);
    let mut extra = response.clone();
    extra["approvedBecause"] = json!("模型另加字段");
    variants.push(extra);
    for invalid in variants {
        assert!(recover_rejected_review(&request.prompt, &invalid.to_string()).is_err());
    }
}

#[test]
fn recovery_never_salvages_truncated_or_multiple_response_documents() {
    let (request, response) = fixture();
    let response = response.to_string();
    let mut truncated = response.clone();
    truncated.pop();
    for invalid in [
        truncated,
        format!("{response}\n[审计内容已截断]"),
        format!("{response}\n{{\"extra\":true}}"),
        format!("```json\n{response}\n```"),
        "x".repeat(MAX_RESPONSE_CHARS + 1),
    ] {
        assert!(recover_rejected_review(&request.prompt, &invalid).is_err());
    }
    let mut truncated_prompt = request.prompt.clone();
    truncated_prompt.pop();
    assert!(recover_rejected_review(&truncated_prompt, &response).is_err());
    assert!(recover_rejected_review(&format!("{} {{}}", request.prompt), &response).is_err());
    assert!(recover_rejected_review(&"x".repeat(MAX_PROMPT_CHARS + 1), &response).is_err());
}

#[test]
fn recovery_rejects_duplicate_contract_message_and_verdict_fields() {
    let (request, response) = fixture();
    let duplicated_message = request.prompt.replacen(
        "\"role\":\"system\"",
        "\"role\":\"system\",\"role\":\"system\"",
        1,
    );
    assert_ne!(duplicated_message, request.prompt);
    assert!(recover_rejected_review(&duplicated_message, &response.to_string()).is_err());
    let mut messages = request.messages.clone();
    let user = request.input.to_string();
    messages[1]["content"] = json!(format!("{{\"contract\":\"{CONTRACT}\",{}", &user[1..]));
    assert!(recover_rejected_review(&json!(messages).to_string(), &response.to_string()).is_err());
    let duplicate_verdict = response.to_string().replacen(
        "\"approved\":false",
        "\"approved\":true,\"approved\":false",
        1,
    );
    assert!(recover_rejected_review(&request.prompt, &duplicate_verdict).is_err());
}

#[test]
fn recovery_keeps_old_and_continuation_rejections_separate_without_rewriting_sources() {
    let (old, response) = fixture();
    let new = AuthoringReviewRequest::new_continuation(
        old.input["plan"].clone(),
        old.input["sources"].clone(),
    )
    .unwrap();
    assert!(recover_rejected_review(&new.prompt, &response.to_string()).is_err());
    assert!(recover_rejected_review(&old.prompt, &response.to_string()).is_ok());
    for request in [&old, &new] {
        let input = &request.input;
        let mut messages = request.messages.clone();
        // Embedded formatting and key order are not part of the contract.
        let reordered = input
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(key, value)| format!("{}:{}", json!(key), value))
            .collect::<Vec<_>>()
            .join(",\n");
        messages[1]["content"] = json!(format!("{{\n{reordered}\n}}"));
        let recovered =
            recover_test_rejected_review(&json!(messages).to_string(), &response.to_string())
                .unwrap();
        assert_eq!(recovered.plan, old.input["plan"]);
        assert_eq!(recovered.sources, old.input["sources"]);
        assert_eq!(recovered.issues, response["issues"]);
        assert_eq!(recovered.issue_codes, vec!["IDENTITY_UNSUPPORTED"]);
    }
    for (request, wrong_system) in [(&old, continuity::PROMPT), (&new, PROMPT)] {
        let mut messages = request.messages.clone();
        messages[0]["content"] = json!(wrong_system);
        assert!(
            recover_test_rejected_review(&json!(messages).to_string(), &response.to_string())
                .is_err()
        );
    }
}

#[test]
fn recovery_rebuilds_continuation_phases_roles_and_purpose_exactly() {
    let (old, response) = fixture();
    let request = AuthoringReviewRequest::new_continuation(
        old.input["plan"].clone(),
        old.input["sources"].clone(),
    )
    .unwrap();
    let mut variants = Vec::new();
    for field in [
        "reviewPurpose",
        "continuityContext",
        "materialContext",
        "claims",
    ] {
        let mut input = request.input.clone();
        input.as_object_mut().unwrap().remove(field);
        variants.push(input);
    }
    for (path, value) in [
        ("/contract", json!(CONTRACT)),
        ("/reviewPurpose", json!("WORLD_CREATION")),
        ("/claims/0/phase", json!("AFTER_CHAPTER")),
        (
            "/continuityContext/futureMaterialsSupportBeforeAction",
            json!(true),
        ),
        (
            "/continuityContext/sourceRoles/0/role",
            json!("WORLD_TRUTH"),
        ),
    ] {
        let mut input = request.input.clone();
        *input.pointer_mut(path).unwrap() = value;
        assert_ne!(input, request.input, "{path}");
        variants.push(input);
    }
    let mut extra = request.input.clone();
    extra["otherPublicText"] = json!("未经审核的额外内容");
    variants.push(extra);
    for input in variants {
        assert!(recover_test_rejected_review(
            &prompt_with_input(&request, &input),
            &response.to_string()
        )
        .is_err());
    }
    let mut messages = request.messages.clone();
    let input = request.input.to_string();
    messages[1]["content"] = json!(format!(
        "{{\"reviewPurpose\":\"CONTINUE_STORY\",{}",
        &input[1..]
    ));
    assert!(
        recover_test_rejected_review(&json!(messages).to_string(), &response.to_string()).is_err()
    );
    let approved =
        json!({"approved":true,"reviewedPaths":request.input["requiredPaths"],"issues":[]});
    assert!(recover_test_rejected_review(&request.prompt, &approved.to_string()).is_err());
    let mut invalid_quote = response.clone();
    invalid_quote["issues"][0]["quote"] = json!("未在原稿出现的指控");
    assert!(recover_test_rejected_review(&request.prompt, &invalid_quote.to_string()).is_err());
}
