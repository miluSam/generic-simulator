use super::*;

fn fixture() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    db.execute_batch(
        r#"
        INSERT INTO Worldbook(id,name,genre,sourceType,summary,regions,factions,rawDefinition,activeBranchId,publishedVersionId)
        VALUES(1,'全局新名称','全局新题材','TEMPLATE_JSON','全局新摘要','["全局新地区"]','["全局新组织"]','{"worldBackground":"全局新背景"}',20,2),
              (2,'另一个世界','另一题材','TEMPLATE_JSON',NULL,NULL,NULL,'{}',NULL,3);
        INSERT INTO NarrativeBranch(id,worldbookId,key,name)
        VALUES(10,1,'saved-old','旧分支'),(20,1,'current','新分支'),(30,1,'legacy','无版本旧分支');
        INSERT INTO WorldbookVersion(id,worldbookId,version,name,sourceType,summary,regions,factions,rawDefinition)
        VALUES(1,1,1,'旧版本名称','TEMPLATE_JSON','旧摘要：尚不能确认。','[{"name":"旧地区","description":"仍待调查"}]','[{"name":"旧组织","description":"旧立场"}]','{}'),
              (2,1,2,'新版本名称','TEMPLATE_JSON','新摘要','["新地区"]','["新组织"]','{}'),
              (3,2,1,'他世界版本','TEMPLATE_JSON',NULL,NULL,NULL,'{}');
        INSERT INTO SimulationState(worldbookId,branchId,worldbookVersionId,currentScene,currentTask,currentTime,globalState,resourceState)
        VALUES(1,10,1,'旧分支实际地点','旧分支实际任务','旧分支实际时间','{"worldTone":"分支当前基调"}','{}'),
              (1,20,2,'新分支实际地点','新分支实际任务','新分支实际时间','{}','{}'),
              (1,30,NULL,'旧格式地点','旧格式任务','旧格式时间','{}','{}');
        "#,
    ).unwrap();
    for (id, raw) in [
        (1, old_draft()),
        (
            2,
            json!({"meta":{"genre":"新版本题材"},"worldBackground":"新版本背景"}),
        ),
    ] {
        db.execute(
            "UPDATE WorldbookVersion SET rawDefinition=?2 WHERE id=?1",
            params![id, raw.to_string()],
        )
        .unwrap();
    }
    db
}

fn old_draft() -> Value {
    json!({
        "meta":{"genre":"旧版本题材","custom":"完整作者字段"},
        "worldBackground":"  旧背景完整原句；不能把未记载当作不存在。  ",
        "world":{"geography":[{"name":"旧地区","custom":{"keep":false}}],
            "worldSecrets":["原稿私有字段只在内部保存，未在此投影公开"]},
        "initialState":{"scene":"过期初始地点","currentTask":"过期初始任务"},
        "custom":{"zero":0,"flag":false,"text":"完整保留"}
    })
}

fn branch_context(db: &Connection, branch_id: i64) -> (WorldContext, NarrativeContext) {
    let state = load_latest_state(db, 1, branch_id, false).unwrap().unwrap();
    let world = load_world_context(db, 1, state.worldbook_version_id).unwrap();
    let wb = WorldbookContext {
        name: world.name.clone(),
        genre: world.genre.clone(),
        default_mode: "MIXED".into(),
    };
    let actor = ActorContext {
        id: 1,
        name: "玩家".into(),
        role: None,
        biography: None,
        profile: json!({}),
    };
    let context = build_narrative_context(&wb, &world, &actor, &state);
    (world, context)
}

#[test]
fn pinned_world_context_keeps_two_branches_on_their_complete_saved_versions() {
    let db = fixture();
    let before_reads = db.total_changes();
    let (old, old_context) = branch_context(&db, 10);
    let (new, new_context) = branch_context(&db, 20);
    assert_eq!(old.worldbook_id, 1);
    assert_eq!(old.raw_definition, old_draft());
    assert_eq!(
        old.regions,
        Some(json!([{"name":"旧地区","description":"仍待调查"}]))
    );
    assert_eq!(
        old.factions,
        Some(json!([{"name":"旧组织","description":"旧立场"}]))
    );
    assert_eq!(old_context.worldbook_name, "旧版本名称");
    assert_eq!(old_context.world_name, "旧版本名称");
    assert_eq!(old_context.genre, "旧版本题材");
    assert_eq!(old_context.world_summary, "旧摘要：尚不能确认。");
    assert_eq!(
        old_context.world_background.as_deref(),
        old_draft()["worldBackground"].as_str()
    );
    assert_eq!(old_context.regions, vec!["旧地区"]);
    assert_eq!(old_context.factions, vec!["旧组织"]);
    assert_eq!(old_context.current_scene, "旧分支实际地点");
    assert_eq!(old_context.current_task, "旧分支实际任务");
    assert_eq!(old_context.current_time, "旧分支实际时间");
    assert_eq!(old_context.world_tone.as_deref(), Some("分支当前基调"));
    assert_eq!(new.name, "新版本名称");
    assert_eq!(new_context.genre, "新版本题材");
    assert_eq!(new_context.world_summary, "新摘要");
    assert_eq!(new_context.world_background.as_deref(), Some("新版本背景"));
    assert_eq!(new_context.regions, vec!["新地区"]);
    assert_eq!(new_context.factions, vec!["新组织"]);
    assert_eq!(db.total_changes(), before_reads);

    // Neither a global edit nor publication/active-branch changes can redirect
    // a specifically requested old branch's narrative context.
    db.execute_batch("UPDATE Worldbook SET name='第三版全局名',genre='第三版全局题材',summary='第三版全局摘要',regions='[]',factions='[]',rawDefinition='not-json',publishedVersionId=3,activeBranchId=30 WHERE id=1;").unwrap();
    let (still_old, still_old_context) = branch_context(&db, 10);
    assert_eq!(still_old.raw_definition, old.raw_definition);
    assert_eq!(still_old_context.worldbook_name, old_context.worldbook_name);
    assert_eq!(still_old_context.genre, old_context.genre);
    assert_eq!(still_old_context.world_summary, old_context.world_summary);
    assert_eq!(
        still_old_context.world_background,
        old_context.world_background
    );
    assert_eq!(still_old_context.regions, old_context.regions);
    assert_eq!(still_old_context.factions, old_context.factions);
}

#[test]
fn pinned_world_context_rejects_missing_foreign_and_malformed_versions_without_fallback() {
    let db = fixture();
    for id in [0, 3, 999] {
        assert!(load_world_context(&db, 1, Some(id)).is_err());
    }
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition='broken' WHERE id=1",
        [],
    )
    .unwrap();
    assert!(load_world_context(&db, 1, Some(1)).is_err());
    assert_eq!(load_world_context(&db, 1, None).unwrap().name, "全局新名称");
}

#[test]
fn pinned_world_context_uses_original_genre_or_unknown_without_global_backfill() {
    let db = fixture();
    db.execute(
        "UPDATE WorldbookVersion SET rawDefinition='{\"genre\":\"旧顶层题材\"}' WHERE id=1",
        [],
    )
    .unwrap();
    assert_eq!(
        load_world_context(&db, 1, Some(1)).unwrap().genre,
        "旧顶层题材"
    );
    db.execute("UPDATE WorldbookVersion SET rawDefinition='{}',summary=NULL,regions=NULL,factions=NULL WHERE id=1", []).unwrap();
    let world = load_world_context(&db, 1, Some(1)).unwrap();
    assert_eq!(world.genre, "");
    assert!(world.summary.is_none());
    assert!(world.regions.is_none());
    assert!(world.factions.is_none());
    assert_eq!(world.raw_definition, json!({}));
}

#[test]
fn unversioned_legacy_world_context_retains_its_existing_global_fallback() {
    let db = fixture();
    let (world, context) = branch_context(&db, 30);
    assert_eq!(world.name, "全局新名称");
    assert_eq!(context.genre, "全局新题材");
    assert_eq!(context.world_summary, "全局新摘要");
    assert_eq!(context.regions, vec!["全局新地区"]);
    assert_eq!(context.factions, vec!["全局新组织"]);
    assert_eq!(context.world_background.as_deref(), Some("全局新背景"));
    assert_eq!(context.current_scene, "旧格式地点");
    db.execute(
        "UPDATE Worldbook SET rawDefinition='old non-json text' WHERE id=1",
        [],
    )
    .unwrap();
    assert_eq!(
        load_world_context(&db, 1, None).unwrap().raw_definition,
        json!({})
    );
}
