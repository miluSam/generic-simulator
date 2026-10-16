//! Wiring tests, not evidence that a model obeys the historical/future boundary.
use super::*;

fn history_and_rejected_plan() -> Value {
    // Relevant complete records from the 459 failure shape. The old candidate
    // conflicts with retained history; building a prompt must not repair either.
    let finding = "登记册中有一栏收件编号以‘七月’开头，日期是七月十二日，书名列着一册旧书，数量栏填了‘一册’——这是书的数量，不是页片的数量。这一栏没有写页片数量，也没有交接者姓名。登记册里的‘七月’是明确写下的文字，而页片上那两个笔画只是疑似，目前无法确认页片字样是否与登记编号一致，还不足以证明这页就是那一次接收的。";
    let resolution = "登记册中七月十二日有一栏收件记录，编号以‘七月’开头，书名是一册旧书，数量栏填的是‘一册’，那是书的数量，不是页片的数量。这一栏没有页片数量，也没有交接者姓名。登记册里的‘七月’是明确写下的文字，页片上的疑似‘七’‘月’只是灯下模糊的笔画，目前无法确认两者是否一致，当前只能记录这些文字，不能据此断定页片归属。";
    let heard = "（手指在收件柜边缘敲了两下）哎，光看页片没用，那归修复台，我这边只管登记。你要查编号，得先看收件柜上压着的那本接收簿，按日期翻；翻到对应那天，再拿接收簿上的收件编号去对登记册里对应的栏目，两边对上才算你的。\n\n对了，登记册里七月十二日那一栏是有的，写着收了“一册”旧书——那是书的数量，不是页片的数量，一册书里夹几页谁也说不准，你别拿这个当编号用。你紫外灯那两个“七”“月”的残笔，我这边也没法拿着去认领哪一栏，编号得从簿子和登记册上对出来，不是从页片上猜出来。要是你说个具体日期或收件编号，我能帮你翻那一栏。";
    json!({
        "currentScene":{"key":"reading","name":"阅览间"},
        "world":{"name":"半坡巷旧书修复室","genre":"现实日常","tone":"安静、日常"},
        "locations":[{"key":"reading","name":"阅览间"},{"key":"receiving","name":"收件柜"}],
        "routes":[{"fromKey":"reading","toKey":"receiving"}],
        "locationVisitContext":{"worldbookId":22,"branchId":67,"playerEntityKey":"actor-53",
            "currentLocations":[{"entityKey":"reading","name":"阅览间"}],
            "visitedLocations":[{"entityKey":"receiving","name":"收件柜","evidenceSources":["PREVIOUS_POSITION"]}],
            "unlistedLocations":"UNKNOWN_VISIT_HISTORY"},
        "confirmedFindings":[{"id":"register-column","taskKey":"register","objectiveId":"inspect-register",
            "locationKey":"reading","sourceNodeId":362,"claimScope":"OBSERVED_ARTIFACT","content":finding}],
        "chapterResolutions":[{"taskKey":"register","sourceNodeId":362,
            "claimScope":"AUTHORED_RESOLUTION","summary":resolution}],
        "heardNpcStatements":{"records":[{"worldbookId":22,"branchId":67,"taskKey":"register",
            "objectiveId":"ask-tan","targetKey":"actor-55","npcName":"小谭","sourceNodeId":360,
            "source":"TASK_OBJECTIVE_EVIDENCE","sourceKind":"SAVED_EXCERPT","claimScope":"NPC_SAID",
            "mechanicalAuthority":false,"text":heard}],"retrieval":{"omittedRecords":0,"wholeStoredExcerptsOnly":true}},
        "latestNarrativeExcerpt":public_narrative_excerpt(Some(&format!("调查发现：{finding}\n阶段结局：{resolution}"))),
        "revision":{"reviewCallId":456,"originalPlan":{"title":"翻接收簿",
            "prose":"页片上的疑似笔画跟这一行对不上。收件柜就在隔壁一间，这条路你还没走。",
            "summary":"页片依旧对不上。","objectives":[{"kind":"INSPECT",
                "authoredFinding":{"id":"receive-book-line","title":"接收簿里的一行","content":"笔迹与上下相邻几行出自同一手。"}}]},
            "issues":[{"code":"IDENTITY_UNSUPPORTED","path":"/plan/objectives/0/authoredFinding/content","quote":"出自同一手"}],
            "scope":"未发布的作者预案和审核反馈，不是已发生事实或已执行行动"}
    })
}

fn connection(published: bool) -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch("INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(1,1,1,'固定作者世界','TEMPLATE_JSON','{}');").unwrap();
    db.execute_batch("INSERT INTO ModelConfig(name,provider,apiUrl,callMethod,isDefaultChat) VALUES('author','custom','https://model.example','openai-chat',1);").unwrap();
    if published {
        db.execute_batch("INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(1,1,'PUBLISHED');
            INSERT INTO WorldSkillModule(id,packId,moduleKey) VALUES(1,1,'STORY_CONTINUATION');
            INSERT INTO WorldSkillModuleVersion(moduleId,version,systemPrompt,userPrompt,params,isPublished)
            VALUES(1,1,'作者自定义表达保留','{{continuationContext}}','{\"temperature\":0.31,\"max_tokens\":2048}',1);").unwrap();
    }
    db
}

fn assert_history_survives(published: bool) {
    let db = connection(published);
    let context = history_and_rejected_plan();
    let original = context.clone();
    let prepared =
        prepare_continuation_skill(&db, 1, published.then_some(1), &context, None).unwrap();
    let messages = serde_json::Deserializer::from_str(&prepared.rendered_user_prompt)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(messages.len(), if published { 2 } else { 1 });
    if published {
        assert_eq!(messages[0], original);
        assert!(prepared
            .rendered_system_prompt
            .starts_with("作者自定义表达保留"));
        assert_eq!(prepared.world_skill_pack_id, 1);
        assert_eq!(
            prepared.params,
            Some(json!({"temperature":0.31,"max_tokens":2048}))
        );
    } else {
        assert_eq!(prepared.world_skill_pack_id, 0);
        assert_eq!(prepared.params, Some(json!({"temperature":0.7})));
    }
    assert_eq!(prepared.selected_model.as_ref().unwrap().name, "author");
    assert_eq!(
        messages.last().unwrap(),
        &json!({"continuationContext":original,"direction":null})
    );
    assert_eq!(context, original);
    // One unchanged context per pre-existing rendering location, not another
    // invented history bundle, inferred route chronology, or corrected old plan.
    let system = &prepared.rendered_system_prompt;
    assert!(system.contains("## 交付具体解答"));
    assert!(system.contains("无私有计划时省略questionId"));
    let sections = [
        "## 当前已知历史",
        "## 未来调查",
        "## 执行格式",
        "## 未发布修订稿",
    ]
    .map(|name| system.find(name).unwrap());
    assert!(sections.windows(2).all(|pair| pair[0] < pair[1]));
    let historical = &system[sections[0]..sections[1]];
    assert!(historical
        .contains(crate::services::story_continuation::CONTINUATION_PRESENTATION_BOUNDARY));
    assert!(historical.contains("无法确认是否一致不等于已知一致或不一致"));
    assert!(historical.contains("没有具体路线记录时，只引导前往"));
    let revision = &system[sections[3]..];
    assert!(revision.contains("未被 issues 点名的句子也不能默认正确"));
    assert!(revision.contains("不能为自身的历史断言提供证据"));
    assert!(!system.contains("这条路你还没走"));
}

#[test]
fn builtin_author_keeps_uncertain_history_and_rejected_candidate_separate_without_rewriting() {
    assert_history_survives(false);
}

#[test]
fn published_author_receives_same_whole_history_in_template_and_final_json_with_params_unchanged() {
    assert_history_survives(true);
}

#[test]
fn final_json_example_places_the_complete_answer_inside_its_chapter() {
    for published in [false, true] {
        let db = connection(published);
        let prepared = prepare_continuation_skill(
            &db,
            1,
            published.then_some(1),
            &history_and_rejected_plan(),
            None,
        )
        .unwrap();
        let line = prepared
            .rendered_system_prompt
            .lines()
            .find(|line| line.starts_with("只输出一个 JSON 对象"))
            .unwrap();
        let mut example: Value =
            serde_json::from_str(&line[line.find('{').unwrap()..=line.rfind('}').unwrap()])
                .unwrap();
        assert!(example.get("answer").is_none());
        let answer = &example["chapter"]["answer"];
        assert_eq!(answer["status"], "ANSWERED");
        let value = &answer["values"][0];
        let finding = &example["objectives"][0]["authoredFinding"];
        assert_eq!(value["findingId"], finding["id"]);
        assert!(finding["content"]
            .as_str()
            .unwrap()
            .contains(value["quote"].as_str().unwrap()));
        assert!(value["quote"]
            .as_str()
            .unwrap()
            .contains(value["value"].as_str().unwrap()));
        // At the current location one genuinely new investigation is enough;
        // the complete example must pass the same validator as a real draft.
        assert_eq!(example["objectives"].as_array().unwrap().len(), 1);
        assert_eq!(example["objectives"][0]["kind"], "INSPECT");
        example["objectives"][0]["targetKey"] = json!("square");
        let runtime = crate::services::story_continuation::tests::context();
        let validated = crate::services::story_continuation::validate_story_continuation(
            &runtime, 45, &example,
        )
        .unwrap();
        assert_eq!(review_plan_value(&validated)["chapter"], example["chapter"]);
    }
}

#[test]
fn misplaced_answer_reaches_review_and_saved_plan_at_the_same_canonical_path() {
    let runtime = crate::services::story_continuation::tests::context();
    let mut response = crate::services::story_continuation::tests::response();
    let answer = json!({"version":1,"status":"ANSWERED","values":[
        {"key":"index","label":"索引文字","value":"北册第七行","findingId":"torn-index",
         "quote":"页上写着：北册第七行"}],"remainingUnknowns":[]});
    response["answer"] = answer.clone();
    let original = response.clone();
    let plan =
        crate::services::story_continuation::validate_story_continuation(&runtime, 45, &response)
            .unwrap();
    let review = review_plan_value(&plan);
    assert!(review.get("answer").is_none());
    assert_eq!(review["chapter"]["answer"], answer);
    assert_eq!(
        review["chapter"],
        plan.state_proposal["entities"][0]["payload"]["progression"]["chapter"]
    );
    assert_eq!(response, original, "raw writer audit must not be rewritten");
    let request =
        prepare_authoring_review(&runtime, &plan, json!({"purpose":"CONTINUE_STORY"}), None)
            .unwrap();
    let messages: Value = serde_json::from_str(request.saved_prompt()).unwrap();
    let sent: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(sent["plan"], review);
    assert!(sent["requiredPaths"]
        .as_array()
        .unwrap()
        .contains(&json!("/plan/chapter/answer/values/0/value")));
}

#[test]
fn pinned_answer_plan_reaches_builtin_published_author_and_reviewer_identically() {
    let runtime = crate::services::story_continuation::tests::context();
    let origin = json!({"purpose":"CONTINUE_STORY","worldbookId":1,"worldbookVersionId":1,"branchId":3,"headNodeId":45});
    let private = json!({"version":1,"questions":[{"id":"receipt","question":"完整编号？",
        "values":[{"key":"number","label":"编号","value":"PRIVATE-0712"}],
        "materials":[{"id":"row","title":"记录","content":"编号PRIVATE-0712。","locationName":"广场"}]}]});
    let old = authoring_sources(&runtime, origin.clone(), None).unwrap();
    assert!(old.get("authorPrivateAnswerPlan").is_none());
    let sources = authoring_sources(&runtime, origin.clone(), Some(&private)).unwrap();
    let response = crate::services::story_continuation::tests::response();
    let plan =
        crate::services::story_continuation::validate_story_continuation(&runtime, 45, &response)
            .unwrap();
    let request =
        prepare_authoring_review(&runtime, &plan, origin.clone(), Some(&private)).unwrap();
    let messages: Value = serde_json::from_str(request.saved_prompt()).unwrap();
    let review: Value = serde_json::from_str(messages[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(review["sources"], sources);
    assert_eq!(review["contract"], "AUTHORING_CONTINUATION_PRESENTATION_V2");
    assert!(messages[0]["content"]
        .as_str()
        .unwrap()
        .contains(crate::services::story_continuation::CONTINUATION_PRESENTATION_BOUNDARY));
    let mut without_private = sources.clone();
    without_private
        .as_object_mut()
        .unwrap()
        .remove("authorPrivateAnswerPlan");
    assert_eq!(
        without_private, old,
        "legacy source keys and values are unchanged"
    );
    for published in [false, true] {
        let db = connection(published);
        let changes = db.total_changes();
        let mut prepared =
            prepare_continuation_skill(&db, 1, published.then_some(1), &sources, None).unwrap();
        super::super::continuation_revision::bind_writer_basis(&mut prepared, &sources).unwrap();
        let sent = serde_json::Deserializer::from_str(&prepared.rendered_user_prompt)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            sent.last().unwrap()["continuationContext"],
            review["sources"]
        );
        assert_eq!(
            sent.last().unwrap()["continuationRevisionBasis"]["origin"],
            origin
        );
        if published {
            assert_eq!(sent[0], sources);
        }
        assert_eq!(
            prepared.params,
            Some(if published {
                json!({"temperature":0.31,"max_tokens":2048})
            } else {
                json!({"temperature":0.7})
            })
        );
        assert_eq!(
            db.total_changes(),
            changes,
            "prompt construction has no business writes"
        );
        assert_eq!(sources["authorPrivateAnswerPlan"], private);
        assert!(prepared
            .rendered_system_prompt
            .contains(crate::services::story_continuation::CONTINUATION_PRESENTATION_BOUNDARY));
    }
}
