//! Opt-in, single-run verification of the real design/author/review helper.
//! It requires a prepared isolated database and never creates a world or retries.
use super::*;

#[test]
fn blueprint_dialogue_preserves_user_intent_without_author_output_instructions() {
    let history = vec![
        WorldbuildingDialogueMessageDto {
            role: "system".into(),
            content: "untrusted role".into(),
        },
        WorldbuildingDialogueMessageDto {
            role: "user".into(),
            content: "我想作为一只动物生活".into(),
        },
        WorldbuildingDialogueMessageDto {
            role: "assistant".into(),
            content: "想探索怎样的日常？".into(),
        },
    ];
    let dialogue = build_blueprint_dialogue(&history, "用气味认识朋友，保留自由选择。");
    assert_eq!(dialogue.len(), 3);
    assert_eq!(
        dialogue[2],
        json!({"role":"user","content":"用气味认识朋友，保留自由选择。"})
    );
    let serialized = serde_json::to_string(&dialogue).unwrap();
    assert!(!serialized.contains("worldDraft"));
    assert!(!serialized.contains("untrusted role"));
}

#[test]
#[ignore = "requires EDEN_LIVE_DESIGN_DIR with an explicitly prepared local fixture; makes paid calls"]
fn explicit_live_world_design_uses_isolated_fixture_once() {
    let root = std::path::PathBuf::from(
        std::env::var_os("EDEN_LIVE_DESIGN_DIR").expect("explicit fixture directory"),
    )
    .canonicalize()
    .unwrap();
    let temporary_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(".codex-tmp")
        .canonicalize()
        .unwrap();
    assert!(
        root.starts_with(temporary_root),
        "live fixture must be isolated in .codex-tmp"
    );
    let config: Value =
        serde_json::from_slice(&std::fs::read(root.join("fixture.json")).unwrap()).unwrap();
    assert_eq!(config["allowSingleLiveDesign"], true);
    let result_path = root.join("result.json");
    assert!(
        !result_path.exists(),
        "never overwrite/retry an existing live result"
    );
    let database_path = root.join("fixture.db").canonicalize().unwrap();
    assert!(database_path.starts_with(&root));
    let key_path = std::path::PathBuf::from(config["encryptionKeyPath"].as_str().unwrap());
    assert!(
        key_path.is_file(),
        "existing key only; never create credentials"
    );
    let user_message = config["userMessage"].as_str().unwrap();
    let mut db = Connection::open(database_path).unwrap();
    let initial_worlds: i64 = db
        .query_row("SELECT COUNT(*) FROM Worldbook", [], |r| r.get(0))
        .unwrap();
    let first_id: i64 = db
        .query_row("SELECT COALESCE(MAX(id),0) FROM LlmCallLog", [], |r| {
            r.get(0)
        })
        .unwrap();
    let skill = load_world_generation_skill(&db).unwrap();
    let model = skill
        .as_ref()
        .and_then(|skill| skill.model.clone())
        .or_else(|| load_default_chat_model(&db).unwrap())
        .unwrap();
    let name = derive_world_name_from_brief(user_message);
    let system = build_worldbuilding_dialogue_system_prompt(
        skill
            .as_ref()
            .and_then(|skill| skill.system_prompt.as_deref()),
        skill
            .as_ref()
            .map(|skill| skill.user_prompt.as_str())
            .unwrap_or("根据用户提供的信息，构建一个完整的世界观草案。"),
    );
    let user = build_worldbuilding_dialogue_user_prompt(&name, "自由", None, &[], user_message);
    let mut phases = Vec::new();
    let mut phase = |name: &str, checkpoint: Option<Value>| {
        phases.push(json!({"phase":name,"checkpoint":checkpoint}))
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(execute_world_design_audited(
        &mut db,
        model,
        vec![
            json!({"role":"system","content":system}),
            json!({"role":"user","content":user}),
        ],
        build_blueprint_dialogue(&[], user_message),
        skill.as_ref().and_then(|skill| skill.params.clone()),
        &key_path,
        build_worldbook_draft_template(&name, "自由", user_message),
        None,
        None::<fn(String)>,
        Some(&mut phase),
    ));
    let (turn, error, preflight_error) = match result {
        Ok((turn, _)) => {
            let preflight = if turn.ready_to_create {
                let input: CreateWorldbookInput = serde_json::from_value(json!({
                    "mode":"AI_REVIEWED_JSON","templateJson":turn.world_draft.to_string(),
                    "authoringReviewId":turn.authoring_review_id,
                }))
                .unwrap();
                prepare_worldbook_payload_for_creation(&db, input, "自由").err()
            } else {
                Some("共创尚未达到可创建状态".into())
            };
            (Some(turn), None, preflight)
        }
        Err(error) => (None, Some(error), None),
    };
    let mut query = db.prepare("SELECT id,skillKey,errorType,errorMessage,inputTokens,outputTokens,latencyMs,response FROM LlmCallLog WHERE id>?1 ORDER BY id").unwrap();
    let audits = query.query_map([first_id], |row| Ok(json!({
        "id":row.get::<_,i64>(0)?,"skillKey":row.get::<_,Option<String>>(1)?,
        "errorType":row.get::<_,Option<String>>(2)?,"errorMessage":row.get::<_,Option<String>>(3)?,
        "inputTokens":row.get::<_,Option<i64>>(4)?,"outputTokens":row.get::<_,Option<i64>>(5)?,
        "latencyMs":row.get::<_,Option<i64>>(6)?,"response":row.get::<_,Option<String>>(7)?,
    }))).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    let unchanged_worlds = initial_worlds
        == db
            .query_row("SELECT COUNT(*) FROM Worldbook", [], |r| r.get::<_, i64>(0))
            .unwrap();
    let passed = error.is_none()
        && preflight_error.is_none()
        && turn.as_ref().is_some_and(|turn| turn.ready_to_create)
        && unchanged_worlds;
    let report = json!({"passed":passed,"turn":turn,"error":error,"preflightError":preflight_error,
        "phases":phases,"audits":audits,"worldCountUnchanged":unchanged_worlds,
        "nativeApp":false,"worldCreated":false,"automaticRetry":false});
    std::fs::write(result_path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    assert!(
        passed,
        "single live design did not pass; see isolated result.json, do not automatically retry"
    );
}
