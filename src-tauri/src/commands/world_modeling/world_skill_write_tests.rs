use super::*;

fn database() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch("INSERT INTO Worldbook(id,name,genre,sourceType,rawDefinition) VALUES(1,'世界','调查','CUSTOM','{}');
        INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,rawDefinition) VALUES(10,1,1,'旧版','CUSTOM','{}');
        INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(1,10,'PUBLISHED');
        INSERT INTO WorldSkillModule(id,packId,moduleKey,status,activeVersion,updatedAt) VALUES(1,1,'NARRATIVE_WRITER','DRAFT',1,'2000-01-01');
        INSERT INTO WorldSkillModuleVersion(id,moduleId,version,userPrompt,isPublished) VALUES(1,1,1,'old writer',1),(2,1,2,'unfinished writer',0);").unwrap();
    db
}

fn input(module_id: i64) -> CreateWorldSkillVersionInput {
    CreateWorldSkillVersionInput {
        module_id,
        selected_model_id: None,
        system_prompt: None,
        user_prompt: "new stage writer".into(),
        input_params: None,
        params: None,
        output_schema: None,
    }
}

/// 生成预留是进程级的、按（版本号，模块）区分；各测试的临时库都用版本 10，
/// 并行时会看到别的测试的预留而得到「正在生成」。测试内串行调用即可，不影响生产语义。
static GENERATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn generate(
    db: &mut Connection,
    version: i64,
    key: &str,
    force: bool,
) -> Result<WorldSkillModuleDetailDto, String> {
    let _serial = GENERATE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    generate_world_skill_module_in_database(
        db,
        GenerateWorldSkillInput {
            worldbook_version_id: version,
            module_key: key.into(),
            force,
        },
        std::path::Path::new("unused-test-key"),
    )
}

fn runtime(
    db: &Connection,
    version: i64,
    key: &str,
) -> Option<crate::services::world_runtime::PreparedWorldRuntimeSkill> {
    crate::services::world_runtime::prepare_world_runtime_skill(
        db,
        version,
        key,
        &std::collections::HashMap::new(),
    )
    .unwrap()
}

fn clone_draft(db: &mut Connection) -> world_runtime_versions::ClonedRuntimeDraft {
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let draft = world_runtime_versions::clone_runtime_draft(&tx, 1, 10).unwrap();
    tx.commit().unwrap();
    draft
}

#[test]
fn used_world_skill_writes_reject_state_node_and_frozen_snapshot_without_changes() {
    for reference in [
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
        "INSERT INTO NarrativeNode(worldbookId,worldbookVersionId,branchId,nodeType,mode,status) VALUES(1,10,99,'START','CHOICE','FAILED')",
        "INSERT INTO WorldbookSnapshot(worldbookId,branchId,title,stateSnapshot) VALUES(1,99,'旧存档','{\"worldbookVersionId\":10}')",
    ] {
        let mut db = database();
        db.execute(reference,[]).unwrap();
        let before = db.total_changes();
        for result in [
            create_world_skill_version_in_database(&mut db,input(1)),
            publish_world_skill_version_in_database(&mut db,1,2),
            generate(&mut db,10,"NARRATIVE_WRITER",true),
            generate(&mut db,10,"NPC_DIALOGUE",false),
        ] {
            let error = result.unwrap_err();
            assert!(error.contains("新的运行草稿"),"{error}");
        }
        assert_eq!(db.total_changes(),before);
        assert_eq!(runtime(&db,10,"NARRATIVE_WRITER").unwrap().world_skill_module_version_id,1);
        assert_eq!(db.query_row("SELECT COUNT(*) FROM LlmCallLog",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
}

#[test]
fn used_world_skill_reuse_is_read_only_and_missing_pack_never_created() {
    let mut db = database();
    db.execute(
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
        [],
    )
    .unwrap();
    let before = db.total_changes();
    let detail = generate(&mut db, 10, "NARRATIVE_WRITER", false).unwrap();
    assert_eq!(detail.id, 1);
    assert_eq!(db.total_changes(), before);
    db.execute_batch("DELETE FROM WorldSkillModuleVersion; DELETE FROM WorldSkillModule; DELETE FROM WorldSkillPack;").unwrap();
    let before = db.total_changes();
    assert!(generate(&mut db, 10, "NPC_DIALOGUE", false).is_err());
    assert_eq!(db.total_changes(), before);
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM WorldSkillPack", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn world_skill_generation_commit_rechecks_new_usage_before_any_write() {
    let mut db = database();
    let context = load_world_context(&db, 10).unwrap();
    assert!(
        prepare_world_skill_generation(&db, &context, "NPC_DIALOGUE", false)
            .unwrap()
            .is_none()
    );
    db.execute(
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
        [],
    )
    .unwrap();
    let before = db.total_changes();
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert!(prepare_world_skill_generation(&tx, &context, "NPC_DIALOGUE", false).is_err());
    drop(tx);
    assert_eq!(db.total_changes(), before);
}

#[test]
fn world_skill_draft_edits_refresh_publication_mapping_and_preserve_old_runtime() {
    let mut db = database();
    db.execute(
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,10,99)",
        [],
    )
    .unwrap();
    let draft = clone_draft(&mut db);
    let copied = runtime(&db, draft.version_id, "NARRATIVE_WRITER").unwrap();
    let module_id = db
        .query_row(
            "SELECT moduleId FROM WorldSkillModuleVersion WHERE id=?1",
            [copied.world_skill_module_version_id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap();
    let edited = create_world_skill_version_in_database(&mut db, input(module_id)).unwrap();
    let created = edited.versions.iter().find(|v| !v.is_published).unwrap().id;
    assert_eq!(
        runtime(&db, draft.version_id, "NARRATIVE_WRITER")
            .unwrap()
            .world_skill_module_version_id,
        copied.world_skill_module_version_id
    );
    publish_world_skill_version_in_database(&mut db, module_id, created).unwrap();
    assert_eq!(
        runtime(&db, draft.version_id, "NARRATIVE_WRITER")
            .unwrap()
            .world_skill_module_version_id,
        created
    );
    world_runtime_versions::validate_runtime_draft(&db, 1, draft.version_id).unwrap();
    let generated = generate(&mut db, draft.version_id, "NPC_DIALOGUE", false).unwrap();
    assert_eq!(
        runtime(&db, draft.version_id, "NPC_DIALOGUE")
            .unwrap()
            .world_skill_module_version_id,
        generated.versions[0].id
    );
    world_runtime_versions::validate_runtime_draft(&db, 1, draft.version_id).unwrap();
    assert_eq!(
        runtime(&db, 10, "NARRATIVE_WRITER")
            .unwrap()
            .world_skill_module_version_id,
        1
    );
    assert!(runtime(&db, 10, "NPC_DIALOGUE").is_none());
    db.execute(
        "INSERT INTO SimulationState(worldbookId,worldbookVersionId,branchId) VALUES(1,?1,99)",
        [draft.version_id],
    )
    .unwrap();
    let before = db.total_changes();
    assert!(create_world_skill_version_in_database(&mut db, input(module_id)).is_err());
    assert!(publish_world_skill_version_in_database(
        &mut db,
        module_id,
        copied.world_skill_module_version_id
    )
    .is_err());
    assert!(generate(&mut db, draft.version_id, "NPC_DIALOGUE", true).is_err());
    assert_eq!(db.total_changes(), before);
}

#[test]
fn world_skill_manifest_failure_rolls_back_module_edits_and_publication() {
    let mut db = database();
    let draft = clone_draft(&mut db);
    let copied = runtime(&db, draft.version_id, "NARRATIVE_WRITER").unwrap();
    let module_id = db
        .query_row(
            "SELECT moduleId FROM WorldSkillModuleVersion WHERE id=?1",
            [copied.world_skill_module_version_id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap();
    let edited = create_world_skill_version_in_database(&mut db, input(module_id)).unwrap();
    let created = edited.versions.iter().find(|v| !v.is_published).unwrap().id;
    let before =
        serde_json::to_value(load_world_skill_module_detail(&db, module_id).unwrap()).unwrap();
    db.execute_batch("CREATE TRIGGER reject_stage_refresh BEFORE UPDATE ON WorldbookVersion WHEN NEW.sourceType='RUNTIME_DRAFT' BEGIN SELECT RAISE(ABORT,'test refresh failure'); END;").unwrap();
    assert!(create_world_skill_version_in_database(&mut db, input(module_id)).is_err());
    assert!(publish_world_skill_version_in_database(&mut db, module_id, created).is_err());
    assert!(generate(&mut db, draft.version_id, "NPC_DIALOGUE", false).is_err());
    assert_eq!(
        serde_json::to_value(load_world_skill_module_detail(&db, module_id).unwrap()).unwrap(),
        before
    );
    assert!(runtime(&db, draft.version_id, "NPC_DIALOGUE").is_none());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM LlmCallLog", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn stage_runtime_pins_module_ids_and_builtin_absences() {
    let mut db = database();
    let draft = clone_draft(&mut db);
    let expected = runtime(&db, draft.version_id, "NARRATIVE_WRITER")
        .unwrap()
        .world_skill_module_version_id;
    // Simulate an out-of-band publication. It must not make a manifest select
    // newer content or replace the explicitly recorded builtin route.
    db.execute(
        "INSERT INTO WorldSkillPack(id,worldbookVersionId,status) VALUES(99,?1,'PUBLISHED')",
        [draft.version_id],
    )
    .unwrap();
    db.execute_batch("INSERT INTO WorldSkillModule(id,packId,moduleKey,status,updatedAt) VALUES(98,99,'NARRATIVE_WRITER','PUBLISHED','2099-01-01'),(99,99,'NPC_DIALOGUE','PUBLISHED','2099-01-01');
        INSERT INTO WorldSkillModuleVersion(moduleId,version,userPrompt,isPublished) VALUES(98,1,'unmapped writer',1),(99,1,'unmapped npc',1);").unwrap();
    assert_eq!(
        runtime(&db, draft.version_id, "NARRATIVE_WRITER")
            .unwrap()
            .world_skill_module_version_id,
        expected
    );
    assert!(runtime(&db, draft.version_id, "NPC_DIALOGUE").is_none());
    let before = db.total_changes();
    assert!(create_world_skill_version_in_database(&mut db, input(98)).is_err());
    assert_eq!(db.total_changes(), before);
}
