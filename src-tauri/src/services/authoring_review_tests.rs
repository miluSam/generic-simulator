use super::*;

fn request() -> AuthoringReviewRequest {
    AuthoringReviewRequest::new(json!({"chapter":{"question":"签名是谁写的？","resolution":"笔迹形状相似，作者身份仍待核实。","nextHook":"向登记人询问。"},"objectives":[{"kind":"INSPECT","description":"查看纸片","authoredFinding":{"id":"ink","title":"签名形状","content":"两处签名的末笔都向上弯。"}}]}),json!({"kind":"FIXED_GENERAL_TEST"})).unwrap()
}

fn cumulative_world_plan() -> Value {
    serde_json::from_str(include_str!(
        "../commands/world_modeling/worldbuilding_two_chapter_fixture.json"
    ))
    .unwrap()
}

#[test]
fn new_world_answers_explain_earlier_dependencies_without_marking_them_earned() {
    let plan = cumulative_world_plan();
    let sources = json!({"kind":"NEW_WORLD"});
    let request = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
    assert_eq!(request.input["plan"], plan);
    assert_eq!(request.input["sources"], sources);
    assert!(request.input["sources"].get("confirmedFindings").is_none());
    assert_eq!(request.input["contract"], NEW_WORLD_SETUP_CONTRACT_V2);
    assert_eq!(
        request.messages[0]["content"],
        format!(
            "{PROMPT}\n{ANSWER_RULES}\n{NEW_WORLD_ANSWER_DEPENDENCIES}\n{NEW_WORLD_SETUP_RULES}\n{REVIEW_CRITERIA_V2}"
        )
    );
    // V2 only appends criteria; the V1 projection is otherwise unchanged.
    let v1 = AuthoringReviewRequest::new_v1(plan.clone(), sources.clone()).unwrap();
    assert_eq!(v1.input["contract"], NEW_WORLD_SETUP_CONTRACT);
    let mut upgraded = v1.input.clone();
    upgraded["contract"] = json!(NEW_WORLD_SETUP_CONTRACT_V2);
    assert_eq!(request.input, upgraded);
    let chapters = request.input["materialContext"]["chapters"]
        .as_array()
        .unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0]["previousChapterIndexes"], json!([]));
    assert_eq!(chapters[1]["previousChapterIndexes"], json!([0]));
    for chapter in chapters {
        for material in chapter["observableMaterials"].as_array().unwrap() {
            assert_eq!(material["sourceKind"], "AUTHORED_FUTURE_OBSERVATION");
            assert_eq!(
                request.input.pointer(material["path"].as_str().unwrap()),
                Some(&material["finding"])
            );
            assert!(material.get("sourceNodeId").is_none());
        }
    }
}

#[test]
fn new_world_setup_projects_original_locations_inventory_and_attributed_statements_only() {
    let mut plan = cumulative_world_plan();
    plan["initialState"]["taskContext"] =
        json!("眼前有一盒待查材料；桌旁另有一盒示例，不是本次对象。");
    plan["playableActor"]["initialResources"] = json!([{
        "key":"lamp","name":"检验灯","quantity":1,"description":"你随身携带的检验灯。"
    }]);
    let frozen =
        AuthoringReviewRequest::new_general(plan.clone(), json!({"kind":"NEW_WORLD"})).unwrap();
    let current = AuthoringReviewRequest::new(plan.clone(), json!({"kind":"NEW_WORLD"})).unwrap();
    assert_eq!(current.input["plan"], plan);
    assert_eq!(current.input["sources"], frozen.input["sources"]);
    assert_eq!(
        current.input["materialContext"],
        frozen.input["materialContext"]
    );
    let claims = current.input["claims"].as_array().unwrap();
    let paths = claims
        .iter()
        .map(|claim| claim["path"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(paths.len(), claims.len());
    assert!(paths.contains("/plan/initialState/location"));
    assert!(paths.contains("/plan/playableActor/initialResources/0/description"));
    assert!(claims
        .iter()
        .any(|claim| claim["kind"] == "PLANNED_INVESTIGATION_LOCATION"));
    assert!(claims
        .iter()
        .any(|claim| claim["kind"] == "NPC_AUTHORED_STATEMENT_NOT_WORLD_FACT"));
    for claim in claims {
        assert_eq!(
            current.input.pointer(claim["path"].as_str().unwrap()),
            Some(&claim["text"])
        );
    }
    for old_claim in frozen.input["claims"].as_array().unwrap() {
        assert!(
            claims.contains(old_claim),
            "existing evidence and answer claims remain exact"
        );
    }
    // Neither common props nor ambiguous deictic wording is deterministically
    // declared contradictory. The semantic review keeps their full context.
    let system = current.messages[0]["content"].as_str().unwrap();
    assert!(system.contains("仅凭“眼前/那盒”或未明说视线关系不能认定矛盾"));
    assert!(system.contains("不要求向玩家提前揭穿秘密"));
    assert!(system.contains("不要求每件环境物都有实体、坐标或归属表"));
}

#[test]
fn new_world_creation_accepts_exact_frozen_receipts_but_not_changed_drafts_or_experiments() {
    for plan in [request().input["plan"].clone(), cumulative_world_plan()] {
        let sources = json!({"kind":"NEW_WORLD"});
        let frozen = AuthoringReviewRequest::new_general(plan.clone(), sources.clone()).unwrap();
        let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
        let db = db();
        let old_id = outcome(&frozen, verdict(&frozen, json!([])))
            .save(&db, &model(), None)
            .unwrap();
        verify_receipt(&db, old_id, &current, None).unwrap();
        verify_new_world_receipt(&db, old_id, &plan).unwrap();
        assert!(verify_receipt(&db, old_id, &current, Some((1, Some(1), 1))).is_err());
        let new_id = outcome(&current, verdict(&current, json!([])))
            .save(&db, &model(), None)
            .unwrap();
        verify_receipt(&db, new_id, &current, None).unwrap();
        verify_new_world_receipt(&db, new_id, &plan).unwrap();
        assert!(verify_receipt(&db, new_id, &frozen, None).is_err());

        let mut changed = plan.clone();
        changed["initialState"] =
            json!({"location":"另一地点","taskContext":"审核后移动了同一盒材料。"});
        let changed = AuthoringReviewRequest::new(changed, sources.clone()).unwrap();
        assert!(verify_receipt(&db, old_id, &changed, None).is_err());
        let changed_sources = AuthoringReviewRequest::new(
            plan.clone(),
            json!({"kind":"NEW_WORLD","extra":"not reviewed"}),
        )
        .unwrap();
        assert!(verify_receipt(&db, old_id, &changed_sources, None).is_err());
        let scoped_id = outcome(&frozen, verdict(&frozen, json!([])))
            .save(&db, &model(), Some((1, Some(1), 1)))
            .unwrap();
        assert!(verify_new_world_receipt(&db, scoped_id, &plan).is_err());
        let other_sources_id = outcome(&changed_sources, verdict(&changed_sources, json!([])))
            .save(&db, &model(), None)
            .unwrap();
        assert!(verify_new_world_receipt(&db, other_sources_id, &plan).is_err());
        for experiment in [
            AuthoringReviewRequest::new_legacy(plan.clone(), sources.clone()).unwrap(),
            AuthoringReviewRequest::new_goal_scope(plan.clone(), sources.clone()).unwrap(),
        ] {
            let id = outcome(&experiment, verdict(&experiment, json!([])))
                .save(&db, &model(), None)
                .unwrap();
            assert!(verify_receipt(&db, id, &current, None).is_err());
            assert!(verify_new_world_receipt(&db, id, &plan).is_err());
        }
        // Each rejection is recovered under its original paths and prompt,
        // never reinterpreted as having passed the newer spatial check.
        for reviewed in [&frozen, &current] {
            let issue = json!({"path":reviewed.input["claims"][0]["path"],
                "quote":reviewed.input["claims"][0]["text"],"code":"OTHER_UNSUPPORTED",
                "reason":"固定本地夹具，不代替模型语义判定。"});
            let recovered = recover_rejected_review(
                &reviewed.prompt,
                &verdict(reviewed, json!([issue])).to_string(),
            )
            .unwrap();
            assert_eq!(recovered.plan, plan);
            assert_eq!(recovered.sources, sources);
        }
    }
}

#[test]
fn frozen_receipt_at_claim_limit_does_not_require_constructing_the_new_projection() {
    let plan = json!({"initialState":{"location":"样本台"},
        "objectives":(0..128).map(|i| json!({"kind":"INSPECT","description":format!("原目标{i}")})).collect::<Vec<_>>()});
    let frozen =
        AuthoringReviewRequest::new_general(plan.clone(), json!({"kind":"NEW_WORLD"})).unwrap();
    assert_eq!(frozen.input["claims"].as_array().unwrap().len(), 128);
    assert!(AuthoringReviewRequest::new(plan.clone(), json!({"kind":"NEW_WORLD"})).is_err());
    let db = db();
    let id = outcome(&frozen, verdict(&frozen, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    verify_new_world_receipt(&db, id, &plan).unwrap();
    let mut changed = plan;
    changed["initialState"]["location"] = json!("异地");
    assert!(verify_new_world_receipt(&db, id, &changed).is_err());
}

#[test]
#[ignore = "explicit read-only local report proof; no provider or application database writes"]
fn saved_472_receipt_keeps_the_exact_frozen_prompt_and_new_world_creation_eligibility() {
    let path =
        std::env::var("YIDIAN_AUTHORING_OLD_RECEIPT_REPORT").expect("explicit saved report path");
    let report: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let log = report["steps"]["draft"]["logs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|call| call["id"] == 472)
        .expect("original approved 472");
    assert!(
        log["worldbookId"].is_null() && log["branchId"].is_null() && log["errorType"].is_null()
    );
    assert_eq!(log["skillKey"], SKILL);
    assert_eq!(log["worldSkillModuleKey"], "AUTHORING_REVIEW");
    let plan = report["steps"]["draft"]["result"]["worldDraft"].clone();
    let frozen =
        AuthoringReviewRequest::new_general(plan.clone(), json!({"kind":"NEW_WORLD"})).unwrap();
    assert_eq!(log["skill"].as_str().unwrap(), frozen.prompt);
    let raw = log["response"].as_str().unwrap();
    assert!(parse_verdict(&frozen, raw).unwrap().approved);
    let db = db();
    db.execute("INSERT INTO LlmCallLog(id,worldSkillModuleKey,skillKey,skillVersion,skill,response) VALUES(472,'AUTHORING_REVIEW',?1,1,?2,?3)",
        params![SKILL,log["skill"].as_str().unwrap(),raw]).unwrap();
    let current = AuthoringReviewRequest::new(plan, json!({"kind":"NEW_WORLD"})).unwrap();
    verify_receipt(&db, 472, &current, None).unwrap();
    verify_new_world_receipt(&db, 472, &current.input["plan"]).unwrap();
}

#[test]
fn legacy_and_continuation_answer_prompts_and_receipts_keep_the_original_contract() {
    let legacy = request();
    assert_eq!(legacy.messages[0]["content"], PROMPT);
    let db = db();
    let id = outcome(&legacy, verdict(&legacy, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    verify_receipt(&db, id, &legacy, None).unwrap();

    let plan = cumulative_world_plan()["initialQuest"].clone();
    for sources in [
        json!({}),
        json!({"origin":{"worldbookId":1,"worldbookVersionId":2,"branchId":3},
            "confirmedFindings":[{"id":"old","content":"有范围的既往材料。"}]}),
        json!({"kind":"CONTINUATION"}),
        json!({"kind":"new_world"}),
    ] {
        let current = AuthoringReviewRequest::new(plan.clone(), sources).unwrap();
        assert_eq!(
            current.messages[0]["content"],
            format!("{PROMPT}\n{ANSWER_RULES}")
        );
        let id = outcome(&current, verdict(&current, json!([])))
            .save(&db, &model(), Some((1, Some(2), 3)))
            .unwrap();
        verify_receipt(&db, id, &current, Some((1, Some(2), 3))).unwrap();
        let path = current.input["claims"][0]["path"].clone();
        let quote = current.input["claims"][0]["text"].clone();
        let rejected = verdict(
            &current,
            json!([{"path":path,"quote":quote,
            "code":"OTHER_UNSUPPORTED","reason":"固定拒绝夹具，不作语义判断。"}]),
        );
        let recovered = recover_rejected_review(&current.prompt, &rejected.to_string()).unwrap();
        assert_eq!(recovered.plan, current.input["plan"]);
        assert_eq!(recovered.sources, current.input["sources"]);
    }
}

#[test]
fn new_world_answer_receipts_cannot_reuse_the_previous_dependency_prompt() {
    let current =
        AuthoringReviewRequest::new(cumulative_world_plan(), json!({"kind":"NEW_WORLD"})).unwrap();
    // Reconstruct the exact pre-change request: only the system instruction
    // differed; no source, claim or draft field may be silently reinterpreted.
    let mut previous = AuthoringReviewRequest::new_general(
        current.input["plan"].clone(),
        current.input["sources"].clone(),
    )
    .unwrap();
    previous.messages[0]["content"] = json!(format!("{PROMPT}\n{ANSWER_RULES}"));
    previous.prompt = serde_json::to_string(&previous.messages).unwrap();
    assert_eq!(previous.input["plan"], current.input["plan"]);
    assert_eq!(previous.input["sources"], current.input["sources"]);
    let db = db();
    let old_id = outcome(&previous, verdict(&previous, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    assert!(verify_receipt(&db, old_id, &current, None).is_err());
    let new_id = outcome(&current, verdict(&current, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    verify_receipt(&db, new_id, &current, None).unwrap();
    assert!(verify_receipt(&db, new_id, &previous, None).is_err());

    let rejected = verdict(
        &current,
        json!([{
            "path":current.input["claims"][0]["path"],
            "quote":current.input["claims"][0]["text"],
            "code":"OTHER_UNSUPPORTED","reason":"固定拒绝夹具，不作语义判断。"
        }]),
    );
    assert!(recover_rejected_review(&previous.prompt, &rejected.to_string()).is_err());
    assert!(recover_rejected_review(&current.prompt, &rejected.to_string()).is_ok());
}

#[test]
fn concrete_answers_use_a_separate_complete_review_contract_and_exact_recovery() {
    let mut plan = request().input["plan"].clone();
    plan["chapter"]["answer"] = json!({"version":1,"status":"PARTIAL","values":[{
        "key":"number","label":"收件编号","value":"2024-0712-06","findingId":"ink","quote":"编号2024-0712-06"}],
        "remainingUnknowns":["页片原属哪本书尚未确认"]});
    let review = AuthoringReviewRequest::new(plan.clone(), json!({})).unwrap();
    assert_eq!(review.input["contract"], ANSWER_CONTRACT);
    for path in [
        "/plan/chapter/answer/status",
        "/plan/chapter/answer/values/0/label",
        "/plan/chapter/answer/values/0/value",
        "/plan/chapter/answer/values/0/quote",
        "/plan/chapter/answer/remainingUnknowns/0",
    ] {
        assert!(review.input["requiredPaths"]
            .as_array()
            .unwrap()
            .contains(&json!(path)));
    }
    let response = verdict(
        &review,
        json!([{"path":"/plan/chapter/answer/values/0/value","code":"OTHER_UNSUPPORTED","quote":"2024-0712-06","reason":"对应材料没有该号码"}]),
    );
    let recovered = recover_rejected_review(&review.prompt, &response.to_string()).unwrap();
    assert_eq!(recovered.plan, plan);
    let mut downgraded = review.messages.clone();
    downgraded[0]["content"] = json!(PROMPT);
    assert!(recover_rejected_review(
        &serde_json::to_string(&downgraded).unwrap(),
        &response.to_string()
    )
    .is_err());
    let legacy = request();
    assert_eq!(legacy.input["contract"], CONTRACT);
    assert_eq!(legacy.messages[0]["content"], PROMPT);
}

#[test]
fn private_answer_sources_also_require_new_contract_without_becoming_observed_materials() {
    let legacy = request();
    let private = json!({"version":1,"questions":[{"id":"secret","materials":[{"content":"PRIVATE-UNREVEALED"}]}]});
    let review = AuthoringReviewRequest::new(
        legacy.input["plan"].clone(),
        json!({"authorPrivateAnswerPlan":private}),
    )
    .unwrap();
    assert_eq!(review.input["contract"], ANSWER_CONTRACT);
    assert_eq!(review.input["sources"]["authorPrivateAnswerPlan"], private);
    assert!(!review.input["materialContext"]
        .to_string()
        .contains("PRIVATE-UNREVEALED"));
    assert!(!review.input["claims"]
        .to_string()
        .contains("PRIVATE-UNREVEALED"));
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
        max_tokens: None,
        thinking_mode: None,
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
fn future_materials_keep_exact_observations_separate_from_matching_npc_statements() {
    let observed = "登记册日期栏写着七月十二日，数量是一册书；没有写页片数量，不能确认页片归属。";
    let plan = json!({"supportingActors":[{"name":"登记员","knownFacts":[
        "我记得接收簿在七月十二日记了一册书，但我可能记错了。"
    ]}],"initialQuest":{"chapter":{"resolution":"待查看材料。"},"objectives":[
        {"id":"ask","kind":"TALK","targetName":"登记员","requiredReplyText":"接收簿","description":"询问登记方法"},
        {"id":"read","kind":"INSPECT","targetName":"阅览间","description":"查看登记册",
            "authoredFinding":{"id":"entry","title":"日期栏","content":observed}}
    ]}});
    let req = AuthoringReviewRequest::new(plan.clone(), json!({"kind":"NEW_WORLD"})).unwrap();
    assert_eq!(req.input["plan"], plan);
    let chapter = &req.input["materialContext"]["chapters"][0];
    let material = &chapter["observableMaterials"][0];
    assert_eq!(material["sourceKind"], "AUTHORED_FUTURE_OBSERVATION");
    assert_eq!(material["objectiveIndex"], 1);
    assert_eq!(material["finding"]["content"], observed);
    assert_eq!(
        req.input
            .pointer(material["path"].as_str().unwrap())
            .unwrap(),
        &material["finding"]
    );
    let statement = &chapter["npcStatements"][0];
    assert_eq!(statement["sourceKind"], "NPC_STATEMENT_NOT_WORLD_FACT");
    assert_eq!(statement["objectiveIndex"], 0);
    assert_eq!(
        req.input
            .pointer(statement["factPath"].as_str().unwrap())
            .unwrap(),
        &statement["text"]
    );
    assert!(statement["text"].as_str().unwrap().contains("可能记错"));

    // New observable text need not originate in anybody's memories. Conversely,
    // an NPC mentioning it never creates an INSPECT result of its own.
    let mut no_npc_fact = plan.clone();
    no_npc_fact["supportingActors"][0]["knownFacts"] = json!([]);
    let independent = AuthoringReviewRequest::new(no_npc_fact, json!({})).unwrap();
    assert_eq!(
        independent.input["materialContext"]["chapters"][0]["observableMaterials"],
        chapter["observableMaterials"]
    );
    assert_eq!(
        independent.input["materialContext"]["chapters"][0]["npcStatements"],
        json!([])
    );
    plan_without_inspection_stays_npc_only(plan);
}

fn plan_without_inspection_stays_npc_only(mut plan: Value) {
    plan["initialQuest"]["objectives"]
        .as_array_mut()
        .unwrap()
        .pop();
    let req = AuthoringReviewRequest::new(plan, json!({})).unwrap();
    let chapter = &req.input["materialContext"]["chapters"][0];
    assert_eq!(chapter["observableMaterials"], json!([]));
    assert_eq!(chapter["npcStatements"].as_array().unwrap().len(), 1);
}

#[test]
fn material_order_never_promotes_future_or_nested_claims_to_prior_evidence() {
    let finding = |id: &str, content: &str| {
        json!({"kind":"INSPECT","description":"查看资料",
        "authoredFinding":{"id":id,"title":id,"content":content}})
    };
    let plan = json!({"initialQuest":{"chapter":{"resolution":"还不清楚。"},
        "objectives":[finding("first","只能看出疑似字符，不确定相同。")],
        "nextQuest":{"chapter":{"resolution":"继续核对。"},
            "objectives":[finding("second","笔迹像是同一人，所以此人就是唯一作者。")],
            "nextQuest":{"objectives":[finding("future","以后才读到的日期。")]}}},
        "supportingActors":[{"name":"伪嵌套","profile":{"objectives":[finding("private","私人笔记，不能变调查结果。")],"nextQuest":{"objectives":[finding("hidden","未来秘密。")]}}}]});
    let sources = json!({"confirmedFindings":[{"content":"旧纸张上写有人名，身份未经核实。"}],
        "chapterResolutions":[{"content":"旧总结不能自己证明结论。","authoredFinding":{"content":"不能作为新材料"}}]});
    let req = AuthoringReviewRequest::new(plan, sources.clone()).unwrap();
    assert_eq!(req.input["sources"], sources);
    let chapters = req.input["materialContext"]["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 3);
    for (index, chapter) in chapters.iter().enumerate() {
        assert_eq!(chapter["chapterIndex"], index);
        assert_eq!(
            chapter["previousChapterIndexes"],
            json!((0..index).collect::<Vec<_>>())
        );
        assert_eq!(chapter["observableMaterials"].as_array().unwrap().len(), 1);
    }
    assert!(!req.input["materialContext"]
        .to_string()
        .contains("私人笔记"));
    assert!(!req.input["materialContext"].to_string().contains("旧总结"));
    // The index does not bless explanations inside a finding or remove them
    // from the strict verdict's full review coverage.
    let path = "/plan/initialQuest/nextQuest/objectives/0/authoredFinding/content";
    let rejected = verdict(
        &req,
        json!([{"path":path,"code":"IDENTITY_UNSUPPORTED",
        "quote":"此人就是唯一作者","reason":"形状相似不足以确认唯一作者。"}]),
    );
    assert!(!parse_verdict(&req, &rejected.to_string()).unwrap().approved);
    assert_eq!(
        chapters[1]["observableMaterials"][0]["finding"]["content"],
        req.input.pointer(path).unwrap().clone()
    );
}

#[test]
fn continuation_statements_use_exact_filtered_entity_key_without_name_or_other_scope_fallback() {
    let plan = json!({"chapter":{"resolution":"人物说法仍待核实。"},"objectives":[
        {"kind":"TALK","targetKey":"keeper-b","targetName":"同名角色","requiredReplyText":"日期","description":"询问"},
        {"kind":"TALK","targetKey":"missing","targetName":"同名角色","requiredReplyText":"日期","description":"不应猜同名对象"}
    ]});
    let sources = json!({"origin":{"worldbookId":7,"branchId":8},"npcs":[
        {"key":"keeper-a","name":"同名角色","knownFacts":["日期是明天。"]},
        {"key":"keeper-b","name":"同名角色","knownFacts":["  日期可能是昨天，尚未核实。  "]}
    ],"unrelated":{"npcs":[{"key":"missing","knownFacts":["日期是其它分支的秘密。"]}]}});
    let req = AuthoringReviewRequest::new(plan, sources.clone()).unwrap();
    let chapter = &req.input["materialContext"]["chapters"][0];
    assert_eq!(chapter["taskPath"], "/plan");
    assert_eq!(chapter["previousChapterIndexes"], json!([]));
    assert_eq!(chapter["observableMaterials"], json!([]));
    assert_eq!(chapter["npcStatements"].as_array().unwrap().len(), 1);
    assert_eq!(
        chapter["npcStatements"][0]["factPath"],
        "/sources/npcs/1/knownFacts/0"
    );
    assert_eq!(
        chapter["npcStatements"][0]["text"],
        "  日期可能是昨天，尚未核实。  "
    );
    assert_eq!(req.input["sources"], sources);
}

#[test]
fn talk_public_promise_is_bound_to_the_whole_owned_fact_and_remains_a_reviewed_claim() {
    let goal = "向小谭问登记册平时的填写习惯，确认页片数量这类信息记在哪里。";
    let fact = "接收记录按日期填在登记册里，每册书有一个收件编号。";
    let plan = json!({"chapter":{"question":"页片数量是否另有记录？","resolution":"目前仍不能确认。","nextHook":"继续寻找材料。"},
        "objectives":[{"id":"ask","kind":"TALK","targetKey":"registrar","requiredReplyText":"接收记录按日期填在登记册里","description":goal}]});
    let sources = json!({"npcs":[{"key":"registrar","name":"小谭","knownFacts":[fact]},
        {"key":"other","name":"另一人","knownFacts":["页片数量记在另一份清单中。"]}]});
    let req = AuthoringReviewRequest::new_goal_scope(plan.clone(), sources.clone()).unwrap();
    let statement = &req.input["materialContext"]["chapters"][0]["npcStatements"][0];
    assert_eq!(statement["objectiveId"], "ask");
    assert_eq!(statement["npcName"], "小谭");
    assert_eq!(statement["text"], fact);
    assert_eq!(statement["publicGoal"], goal);
    assert_eq!(
        statement["publicGoalPath"],
        "/plan/objectives/0/description"
    );
    assert_eq!(
        req.input
            .pointer(statement["publicGoalPath"].as_str().unwrap()),
        Some(&statement["publicGoal"])
    );
    assert_eq!(
        req.input.pointer(statement["factPath"].as_str().unwrap()),
        Some(&statement["text"])
    );
    assert!(!statement.to_string().contains("另一份清单"));
    assert_eq!(req.input["plan"], plan);
    assert_eq!(req.input["sources"], sources);
    // Structural coverage permits the reviewer to reject this exact promise;
    // this test does not pretend a deterministic parser decides its semantics.
    let response = verdict(
        &req,
        json!([{"path":statement["publicGoalPath"],"code":"OTHER_UNSUPPORTED",
        "quote":"确认页片数量这类信息记在哪里","reason":"绑定的本人说法只涉及接收记录按日期登记和书的编号。"}]),
    );
    assert!(!parse_verdict(&req, &response.to_string()).unwrap().approved);
    let mut open_question = plan;
    open_question["objectives"][0]["description"] =
        json!("向小谭询问现有登记方式；页片数量是否另有记录仍待了解。");
    let allowed_request = AuthoringReviewRequest::new_goal_scope(open_question, sources).unwrap();
    assert_eq!(
        allowed_request.input["materialContext"]["chapters"][0]["npcStatements"][0]["text"],
        fact
    );
    assert!(GOAL_SCOPE_RULES.contains("不保证得到答案的提问"));
    assert!(GOAL_SCOPE_RULES.contains("短标签不能扩大其知识"));
}

#[test]
fn continuation_opening_checks_observation_conditions_without_promoting_future_findings() {
    let plan = json!({"prose":"普通光下什么也看不出来。","summary":"再次查看材料。",
        "chapter":{"resolution":"压痕仍不能证明归属。"},"objectives":[{"id":"look","kind":"INSPECT",
        "description":"用检验灯查看纸面","authoredFinding":{"id":"trace","title":"浅痕","content":"灯下可见两道浅痕。"}}]});
    let sources = json!({"confirmedFindings":[{"content":"紫外灯下有疑似字符，笔画不全。"}]});
    let req = AuthoringReviewRequest::new_goal_scope(plan.clone(), sources.clone()).unwrap();
    assert!(req.input["requiredPaths"]
        .as_array()
        .unwrap()
        .contains(&json!("/plan/prose")));
    assert_eq!(
        req.input["materialContext"]["chapters"][0]["observableMaterials"][0]["sourceKind"],
        "AUTHORED_FUTURE_OBSERVATION"
    );
    assert_eq!(req.input["plan"], plan);
    assert_eq!(req.input["sources"], sources);
    assert!(GOAL_SCOPE_RULES.contains("换一种未检查条件就看不到"));
    assert!(GOAL_SCOPE_RULES.contains("用人物姓名，不猜代词"));
    assert!(!LEGACY_PROMPT.contains("publicGoal"));
}

#[test]
fn goal_scope_experiment_is_explicit_and_cannot_authorize_production_creation() {
    let plan = json!({"chapter":{"resolution":"仍待核实。"},"objectives":[
        {"id":"ask","kind":"TALK","targetKey":"npc","requiredReplyText":"日期","description":"询问登记日期。"}
    ]});
    let sources = json!({"npcs":[{"key":"npc","name":"记录员","knownFacts":["日期可能是昨天。"]}]});
    let current = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
    let experimental =
        review_test_request(plan.clone(), sources.clone(), Some("GOAL_SCOPE")).unwrap();
    assert!(!PROMPT.contains("publicGoal"));
    assert!(!PROMPT.contains(GOAL_SCOPE_RULES));
    let statement = &current.input["materialContext"]["chapters"][0]["npcStatements"][0];
    for key in ["objectiveId", "publicGoalPath", "publicGoal", "npcName"] {
        assert!(
            statement.get(key).is_none(),
            "production index must not add {key}"
        );
    }
    assert_ne!(experimental.prompt, current.prompt);
    assert_eq!(
        review_test_request(plan, sources, None).unwrap().prompt,
        current.prompt
    );
    let db = db();
    let id = outcome(&experimental, verdict(&experimental, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    verify_receipt(&db, id, &experimental, None).unwrap();
    assert!(verify_receipt(&db, id, &current, None).is_err());
}

#[test]
fn material_index_remains_bound_to_complete_plan_sources_and_exact_receipt() {
    let baseline = request();
    let req = AuthoringReviewRequest::new(
        baseline.input["plan"].clone(),
        baseline.input["sources"].clone(),
    )
    .unwrap();
    let db = db();
    let id = outcome(&req, verdict(&req, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    let reconstructed =
        AuthoringReviewRequest::new(req.input["plan"].clone(), req.input["sources"].clone())
            .unwrap();
    assert_eq!(req.prompt, reconstructed.prompt);
    verify_receipt(&db, id, &reconstructed, None).unwrap();
    let mut plan = req.input["plan"].clone();
    plan["objectives"][0]["authoredFinding"]["content"] = json!("有三页，而不是两页。");
    let changed = AuthoringReviewRequest::new(plan, req.input["sources"].clone()).unwrap();
    assert_ne!(
        changed.input["materialContext"],
        req.input["materialContext"]
    );
    assert!(verify_receipt(&db, id, &changed, None).is_err());
    // Even changing data outside the convenience index must invalidate approval.
    let mut plan = req.input["plan"].clone();
    plan["worldSecrets"] = json!(["未经审核的新设定"]);
    let changed = AuthoringReviewRequest::new(plan, req.input["sources"].clone()).unwrap();
    assert_eq!(
        changed.input["materialContext"],
        req.input["materialContext"]
    );
    assert!(verify_receipt(&db, id, &changed, None).is_err());
}

#[test]
fn current_material_request_rejects_legacy_approval_and_keeps_strict_test_selection() {
    let current = request();
    let make = |context| {
        review_test_request(
            current.input["plan"].clone(),
            current.input["sources"].clone(),
            context,
        )
    };
    assert!(current.input.get("materialContext").is_some());
    assert_eq!(current.messages[0]["content"], PROMPT);
    for context in [None, Some("DEFAULT")] {
        assert_eq!(make(context).unwrap().prompt, current.prompt);
    }
    let legacy = make(Some("LEGACY")).unwrap();
    assert_eq!(legacy.messages[0]["content"], LEGACY_PROMPT);
    assert!(legacy.input.get("materialContext").is_none());
    let mut without_index = current.input.clone();
    without_index
        .as_object_mut()
        .unwrap()
        .remove("materialContext");
    assert_eq!(without_index, legacy.input);
    assert_ne!(legacy.prompt, current.prompt);
    for context in ["", "default", "MATERIAL", " LEGACY"] {
        assert!(make(Some(context)).is_err());
    }
    let db = db();
    let id = outcome(&legacy, verdict(&legacy, json!([])))
        .save(&db, &model(), None)
        .unwrap();
    verify_receipt(&db, id, &legacy, None).unwrap();
    assert!(verify_receipt(&db, id, &current, None).is_err());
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
fn dedicated_review_uses_reasoning_only_on_the_existing_official_model_allowlist() {
    let mut official = model();
    official.name = "deepseek-flash".into();
    official.api_url = "https://api.deepseek.com".into();
    let params = review_params(&official).unwrap().unwrap();
    assert_eq!(params["thinking"], json!({"type":"enabled"}));
    assert_eq!(params["max_tokens"], 32768);
    assert_eq!(params["reasoning_effort"], "low");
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
        assert_eq!(params["max_tokens"], 16384);
    }
    for (url, name, protocol, expected_tokens, json_pointer, json_value) in [
        (
            "https://generativelanguage.googleapis.com",
            "gemini-2.5-flash",
            "gemini-native",
            32768,
            "/generationConfig/responseMimeType",
            json!("application/json"),
        ),
        (
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-3.1-pro-preview",
            "gemini-native",
            32768,
            "/generationConfig/responseMimeType",
            json!("application/json"),
        ),
        (
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-2.5-pro",
            "openai-chat",
            32768,
            "/response_format/type",
            json!("json_object"),
        ),
        (
            "https://generativelanguage.googleapis.com",
            "gemini-2.0-flash",
            "gemini-native",
            8192,
            "/generationConfig/responseMimeType",
            json!("application/json"),
        ),
    ] {
        let mut gemini = official.clone();
        gemini.api_url = url.into();
        gemini.name = name.into();
        gemini.protocol = Some(protocol.into());
        let params = review_params(&gemini).unwrap().unwrap();
        assert!(params.get("thinking").is_none(), "{name} {url}");
        assert!(params.get("reasoning_effort").is_none(), "{name} {url}");
        assert_eq!(params["max_tokens"], expected_tokens, "{name} {url}");
        assert_eq!(params.pointer(json_pointer), Some(&json_value), "{name} {url}");
    }
}

#[test]
fn test_only_reasoning_mode_is_strict_and_cannot_change_production_defaults() {
    let mut official = model();
    official.name = "deepseek-flash".into();
    official.api_url = "https://api.deepseek.com".into();
    let production = review_params(&official).unwrap();
    assert_eq!(review_test_params(&official, None).unwrap(), production);
    assert_eq!(
        review_test_params(&official, Some("DEFAULT")).unwrap(),
        production
    );
    let low = review_test_params(&official, Some("LOW_16384"))
        .unwrap()
        .unwrap();
    assert_eq!(low["thinking"], json!({"type":"enabled"}));
    assert_eq!(low["reasoning_effort"], "low");
    assert_eq!(low["max_tokens"], 16384);
    assert_eq!(low["response_format"], json!({"type":"json_object"}));
    assert_eq!(review_params(&official).unwrap(), production);
    assert_eq!(production.unwrap()["thinking"]["type"], "enabled");
    let legacy = review_test_params(&official, Some("NON_THINKING_8192"))
        .unwrap()
        .unwrap();
    assert_eq!(legacy["thinking"]["type"], "disabled");
    assert_eq!(legacy["max_tokens"], 8192);
    assert!(legacy.get("reasoning_effort").is_none());

    // An invalid optional mode must fail rather than silently make another
    // request with the default parameters. No arbitrary JSON/number overrides.
    for mode in ["", "default", "LOW", "LOW_8192", " LOW_16384", "HIGH_16384"] {
        assert!(review_test_params(&official, Some(mode)).is_err());
    }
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
        assert!(review_test_params(&other, Some("LOW_16384")).is_err());
    }
}

#[test]
fn new_world_receipts_approved_under_v1_criteria_still_create_after_the_v2_upgrade() {
    let plan = cumulative_world_plan();
    let sources = json!({"kind":"NEW_WORLD"});
    let v1 = AuthoringReviewRequest::new_v1(plan.clone(), sources.clone()).unwrap();
    let v2 = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
    assert_ne!(v1.prompt, v2.prompt);
    let db = db();
    let approved_v1 = outcome(&v1, verdict(&v1, json!([]))).save(&db, &model(), None).unwrap();
    verify_new_world_receipt(&db, approved_v1, &plan).unwrap();
    verify_receipt(&db, approved_v1, &v2, None).unwrap();
    let approved_v2 = outcome(&v2, verdict(&v2, json!([]))).save(&db, &model(), None).unwrap();
    verify_new_world_receipt(&db, approved_v2, &plan).unwrap();
    // A changed draft or a scoped receipt never matches either version.
    let mut changed = plan.clone();
    changed["playableActor"]["name"] = json!("另一个主角");
    assert!(verify_new_world_receipt(&db, approved_v1, &changed).is_err());
    assert!(verify_receipt(&db, approved_v1, &v2, Some((1, Some(1), 1))).is_err());
    // A V1 rejection remains recoverable under its own exact contract.
    let rejected = verdict(&v1, json!([{"path":v1.input["requiredPaths"][0],"code":"OTHER_UNSUPPORTED",
        "quote":v1.input.pointer(v1.input["requiredPaths"][0].as_str().unwrap()).unwrap().as_str().unwrap(),
        "reason":"测试"}]));
    assert!(recover_rejected_review(&v1.prompt, &rejected.to_string()).is_ok());
}

#[test]
fn recheck_scope_is_the_changed_fields_plus_their_chapters() {
    let claims = [
        "/plan/world/summary",
        "/plan/initialQuest/chapter/resolution",
        "/plan/initialQuest/objectives/0/authoredFinding/content",
        "/plan/initialQuest/nextQuest/chapter/resolution",
        "/plan/initialQuest/nextQuest/objectives/0/description",
    ].map(String::from);
    let seeds = BTreeSet::from(["/plan/initialQuest/nextQuest/chapter/resolution".to_string()]);
    assert_eq!(recheck_paths(&claims, &seeds), vec![
        "/plan/initialQuest/nextQuest/chapter/resolution".to_string(),
        "/plan/initialQuest/nextQuest/objectives/0/description".to_string(),
    ]);
    // 章节外的字段只带它自己
    let seeds = BTreeSet::from(["/plan/world/summary".to_string()]);
    assert_eq!(recheck_paths(&claims, &seeds), vec!["/plan/world/summary".to_string()]);

    let before = json!({"world":{"summary":"甲","name":"站"},"list":[1,2]});
    let after = json!({"world":{"summary":"乙","name":"站"},"list":[1,2,3],"extra":true});
    assert_eq!(changed_plan_paths(&before, &after), vec!["/plan/extra", "/plan/list", "/plan/world/summary"]);
    assert!(changed_plan_paths(&before, &before).is_empty());
}

#[test]
fn answer_plan_copies_do_not_force_a_full_review() {
    assert!(recheck_exempt("/plan/world/answerPlan/questions/0/materials/0/content"));
    assert!(!recheck_exempt("/plan/world/summary"));
    assert!(!recheck_exempt("/plan/initialQuest/chapter/resolution"));
}

#[test]
fn new_world_reviews_answer_plan_materials_and_values_no_chapter_carries_yet() {
    // 只写第一章：第二章的材料与「已回答」的问题都只在解答计划里，将来续章必须逐字沿用
    let mut plan = cumulative_world_plan();
    plan["initialQuest"].as_object_mut().unwrap().remove("nextQuest");
    plan["initialQuest"]["chapter"].as_object_mut().unwrap().remove("answer");
    let sources = json!({"kind":"NEW_WORLD"});
    let request = AuthoringReviewRequest::new(plan.clone(), sources.clone()).unwrap();
    assert_eq!(request.input["contract"], NEW_WORLD_SETUP_CONTRACT_V3);
    assert!(request.messages[0]["content"].as_str().unwrap().ends_with(NEW_WORLD_ANSWER_PLAN_RULES));
    let claims = request.input["claims"].as_array().unwrap();
    let plan_claims = claims.iter()
        .filter(|claim| claim["path"].as_str().unwrap().starts_with("/plan/world/answerPlan/"))
        .map(|claim| (claim["path"].as_str().unwrap(), claim["kind"].as_str().unwrap()))
        .collect::<Vec<_>>();
    let root = "/plan/world/answerPlan/questions/0";
    assert_eq!(plan_claims, vec![
        (format!("{root}/materials/1/title").as_str(), "FUTURE_OBSERVABLE_MATERIAL"),
        (format!("{root}/materials/1/content").as_str(), "FUTURE_OBSERVABLE_MATERIAL"),
        (format!("{root}/question").as_str(), "FIXED_ANSWER_PLAN"),
        (format!("{root}/values/0/label").as_str(), "FIXED_ANSWER_PLAN"),
        (format!("{root}/values/0/value").as_str(), "FIXED_ANSWER_PLAN"),
        (format!("{root}/values/1/label").as_str(), "FIXED_ANSWER_PLAN"),
        (format!("{root}/values/1/value").as_str(), "FIXED_ANSWER_PLAN"),
    ]);
    for claim in claims {
        assert_eq!(request.input.pointer(claim["path"].as_str().unwrap()), Some(&claim["text"]));
    }
    assert_eq!(request.input["requiredPaths"].as_array().unwrap().len(), claims.len());
    // 其余与 V2 相同；被拒后能按原样找回
    let v2 = AuthoringReviewRequest::new_v2(plan, sources).unwrap();
    assert_eq!(request.input["materialContext"], v2.input["materialContext"]);
    assert_eq!(&claims[..v2.claim_paths().len()], v2.input["claims"].as_array().unwrap().as_slice());
    let rejected = json!({"approved":false,"reviewedPaths":request.input["requiredPaths"],"issues":[{
        "path":format!("{root}/values/1/label"),"code":"OTHER_UNSUPPORTED","quote":"栏目所记日期","reason":"示例"}]});
    assert!(recover_rejected_review(&request.prompt, &rejected.to_string()).is_ok());
}

#[test]
fn verdict_accepts_think_blocks_and_plan_prefix_omission_and_reports_diagnostic_reason() {
    let req = request();
    let mut stripped = verdict(&req, json!([]));
    for path in stripped["reviewedPaths"].as_array_mut().unwrap() {
        let s = path.as_str().unwrap().trim_start_matches("/plan").to_string();
        *path = json!(s);
    }
    let with_think = format!("<think>先检查 {{\"ignored\": true}} 路径</think>\n{stripped}");
    assert!(parse_verdict(&req, &with_think).unwrap().approved);

    let mut invalid_outcome = outcome(&req, verdict(&req, json!([])));
    invalid_outcome.verdict = None;
    invalid_outcome.error_type = Some("MODEL_OUTPUT_INVALID");
    assert!(invalid_outcome.unavailable_message().contains("格式或路径覆盖不完整"));

    invalid_outcome.error_type = Some("PROVIDER_CALL_FAILED");
    invalid_outcome.failure_detail = Some("模型正文未正常完成（finish_reason=length），本轮结果无效".into());
    assert!(invalid_outcome.unavailable_message().contains("finish_reason=length"));
}
