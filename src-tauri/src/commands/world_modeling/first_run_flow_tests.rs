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
