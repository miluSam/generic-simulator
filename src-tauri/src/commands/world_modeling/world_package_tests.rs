use std::io::{Cursor, Write};

use rusqlite::{params, Connection};
use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::*;
use crate::commands::world_modeling::model_play::{load, view};
use crate::commands::world_modeling::worldbook::model_continuation::system_prompt_for_mask;
use crate::commands::world_modeling::worldbook::model_worldbuilding::{build_contract, system_prompt, system_prompt_with_modules, CONTRACT};
use crate::services::world_model::checkpoint::{
    self, CheckpointLoadStatus, SchemaMigrationPreflight, CHECKPOINT_SCHEMA_VERSION,
};
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::modules::{
    EnabledModulesMask, SheetColumnDef, SheetColumnKind, SheetDef,
};
use crate::services::world_model::{store, Event, Visibility};

fn seed_mill_world(db: &mut Connection) -> (i64, i64) {
    let raw_str = include_str!("../../services/world_model/examples/mill.json");
    let raw: Value = serde_json::from_str(raw_str).unwrap();
    let draft = check_draft(&raw).draft.unwrap();
    db.execute(
        "INSERT INTO Worldbook(id,name,genre,sourceType,summary,rules,regions,factions,economy,rawDefinition,activeBranchId) \
         VALUES(1,'河湾磨坊','日常修复','WORLD_MODEL','修好磨坊水轮','[]','[]','[]','{}',?1,1)",
        [raw_str],
    )
    .unwrap();
    db.execute(
        "INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(1,1,'main','主时间线')",
        [],
    )
    .unwrap();
    let definition = json!({
        "meta": draft.meta,
        "world": draft.world,
        "model": draft.model,
        "answerPlan": draft.answer_plan,
    });
    store::save_definition(db, 1, &definition, None).unwrap();
    store::append_chapter(db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    (1, 1)
}

#[test]
fn zero_prompt_bloat_for_daily_slice_and_dynamic_expansion_for_genres() {
    let daily = EnabledModulesMask::default();
    assert_eq!(build_contract(&daily), CONTRACT, "日常 0 模块合同必须与基线逐字节一致");
    assert_eq!(
        system_prompt(Some("base"), "task"),
        system_prompt_with_modules(Some("base"), "task", &daily),
        "日常 0 模块共创 System Prompt 增长必须为 0 字节"
    );
    let cont_daily = system_prompt_for_mask(&daily);
    assert!(!cont_daily.contains("model.modules"));
    assert!(!cont_daily.contains("additions.abilities"));

    let xianxia = EnabledModulesMask::xianxia_preset();
    let xianxia_contract = build_contract(&xianxia);
    assert!(xianxia_contract.contains("ADVANCE_PROGRESSION"));
    assert!(xianxia_contract.contains("DAMAGE_VITAL"));
    assert!(xianxia_contract.contains("GRANT_ABILITY"));
    assert!(!xianxia_contract.contains("- sheets:"), "未勾选 sheets 时不拼入扩展表说明");

    let eldritch = EnabledModulesMask::eldritch_preset();
    let cont_eldritch = system_prompt_for_mask(&eldritch);
    assert!(cont_eldritch.contains("additions.abilities"));
    assert!(cont_eldritch.contains("additions.sheets"));
}

#[test]
fn checkpoint_accelerates_tail_replay_and_recovers_from_corruption() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (wb_id, branch_id) = seed_mill_world(&mut db);
    let loaded = load(&db, wb_id).unwrap();

    // 生成 120 条事件并在第 100 条处保存检查点
    let mut events = Vec::new();
    for i in 0..120 {
        events.push(Event::Arrived {
            location: if i % 2 == 0 { "millroom".into() } else { "yard".into() },
        });
    }
    store::append_events(&db, wb_id, branch_id, None, &events).unwrap();

    let state_100 = WorldState::replay(&loaded.world, &events[..100]);
    let known_100 = known_facts(&loaded.world, &events[..100]);
    checkpoint::save_checkpoint(&db, wb_id, branch_id, &loaded.world, &state_100, &known_100, 100).unwrap();

    // 命中检查点并只增量重放尾部 20 条，结果与 #0 全量重放 100% 相等
    let (state_hit, known_hit, status) =
        checkpoint::load_state_and_known(&db, wb_id, branch_id, &loaded.world, &events);
    assert_eq!(status, CheckpointLoadStatus::Hit { at_event_seq: 100, tail_replayed: 20 });
    assert_eq!(state_hit, WorldState::replay(&loaded.world, &events));
    assert_eq!(known_hit, known_facts(&loaded.world, &events));

    // 人为篡改 stateJson：绝不返回空状态，报警并自动回退 #0 全量重放且清除坏行
    db.execute(
        "UPDATE WorldStateCheckpoint SET stateJson='{\"corrupted\":true}' WHERE worldbookId=?1 AND branchId=?2",
        params![wb_id, branch_id],
    )
    .unwrap();
    let (state_rec, known_rec, status_rec) =
        checkpoint::load_state_and_known(&db, wb_id, branch_id, &loaded.world, &events);
    assert!(matches!(status_rec, CheckpointLoadStatus::RecoveredFromCorruption { .. }));
    assert_eq!(state_rec, WorldState::replay(&loaded.world, &events));
    assert_eq!(known_rec, known_facts(&loaded.world, &events));
    let remaining: i64 = db
        .query_row("SELECT COUNT(*) FROM WorldStateCheckpoint", [], |r| r.get(0))
        .unwrap();
    assert_eq!(remaining, 0, "损坏检查点行应已自动清理");

    // SchemaMigrationPreflight：版本号过旧与删除扩展表列必须被拦截
    assert!(!SchemaMigrationPreflight::check_checkpoint_version(CHECKPOINT_SCHEMA_VERSION + 1).ok);
    let old_sheet = SheetDef {
        key: "s".into(),
        title: "台账".into(),
        visibility: Visibility::Visible,
        columns: vec![SheetColumnDef { key: "c1".into(), label: "列1".into(), kind: SheetColumnKind::Text, options: vec![] }],
        initial_rows: vec![],
    };
    let mut new_sheet_add = old_sheet.clone();
    new_sheet_add.columns.push(SheetColumnDef { key: "c2".into(), label: "列2".into(), kind: SheetColumnKind::Number, options: vec![] });
    assert!(SchemaMigrationPreflight::check_sheet_evolution(&old_sheet, &new_sheet_add).ok);

    let mut new_sheet_drop = old_sheet.clone();
    new_sheet_drop.columns.clear();
    assert!(!SchemaMigrationPreflight::check_sheet_evolution(&old_sheet, &new_sheet_drop).ok);
}

#[test]
fn world_seed_export_restores_original_chapter1_even_after_reroute_and_save_archive_roundtrips() {
    let mut src_db = crate::db::open_ephemeral_database().unwrap();
    let (wb_id, branch_id) = seed_mill_world(&mut src_db);

    // 写入测试密钥与 LlmCallLog，验证导出包 0 泄密
    src_db
        .execute(
            "INSERT INTO ModelConfig(name,provider,apiUrl,apiKey,modelVersion,isActive) \
             VALUES('test','gemini','https://example.com','AIzaSyDummyKeyForLeakAudit1234567890','gemini-3.8-flash',1)",
            [],
        )
        .unwrap();
    src_db
        .execute(
            "INSERT INTO LlmCallLog(worldbookId,skillKey,modelName,skill,response) \
             VALUES(1,'world_model.narration','gemini','world_model.narration','secret prompt AIzaSyDummyKeyForLeakAudit1234567890')",
            [],
        )
        .unwrap();

    // 模拟游玩 2 回合并对第 1 章执行原位改道（把 WorldChapter seq=1 的 startEvent 推进到 2 并写入 reviewCallId）
    let turn1_events = vec![Event::Arrived { location: "millroom".into() }];
    store::append_turn(
        &src_db,
        wb_id,
        branch_id,
        Some("去磨房"),
        Some("go:millroom"),
        Some("你走进磨房。"),
        &json!([{"kind": "ARRIVED", "text": "来到磨房"}]),
        &turn1_events,
    )
    .unwrap();
    let turn2_events = vec![Event::StatementHeard { actor: "zhoubo".into(), statement: "zhou-blocked".into() }];
    store::append_turn(
        &src_db,
        wb_id,
        branch_id,
        Some("问周伯"),
        Some("talk:zhoubo"),
        Some("周伯说起闸口。"),
        &json!([{"kind": "STATEMENT", "speaker": "周伯", "text": "闸口被树枝堵住了"}]),
        &turn2_events,
    )
    .unwrap();
    // 再追加一条无 nodeId 的锁定事件（验证 turnSeq = None 的往返无损）
    let mut rerouted_ch = store::load_chapters(&src_db, wb_id, branch_id).unwrap()[0].chapter.clone();
    rerouted_ch["title"] = json!("中途改道后的新走向");
    rerouted_ch["reviewCallId"] = json!(9999);
    store::replace_active_chapter(&src_db, wb_id, branch_id, &rerouted_ch, (2, 2)).unwrap();

    // 1. 导出 WORLD_SEED（.yidian.json）：必须从 rawDefinition["chapter"] 还原原始首章，而非被改道后的第 1 章
    let seed_export = export_world_package_with_conn(
        &src_db,
        &ExportWorldPackageInput {
            worldbook_id: wb_id,
            package_kind: PackageKind::WorldSeed,
            file_format: PackageFileFormat::Json,
            author_note: Some("标准测试种子".into()),
        },
    )
    .unwrap();
    let seed_json_text = String::from_utf8(decode_base64(&seed_export.content_base64).unwrap()).unwrap();
    assert!(!seed_json_text.contains("AIzaSyDummyKeyForLeakAudit1234567890"), "严禁泄露库内 API Key");
    assert!(!seed_json_text.contains("reviewCallId"), "严禁导出本地 reviewCallId");
    assert!(!seed_json_text.contains("中途改道后的新走向"), "WORLD_SEED 应还原原始冻结首章");

    // 2. 导出 SAVE_ARCHIVE（.yidian.zip）并导入到全新空白内存数据库
    let save_export = export_world_package_with_conn(
        &src_db,
        &ExportWorldPackageInput {
            worldbook_id: wb_id,
            package_kind: PackageKind::SaveArchive,
            file_format: PackageFileFormat::Zip,
            author_note: None,
        },
    )
    .unwrap();
    assert!(save_export.file_name.ends_with(".yidian.zip"));

    let mut dst_db = crate::db::open_ephemeral_database().unwrap();
    let payload = WorldPackagePayloadInput {
        file_name: save_export.file_name.clone(),
        content_base64: save_export.content_base64.clone(),
    };
    let preview = preview_world_package_with_conn(&dst_db, &payload).unwrap();
    assert!(preview.valid, "预检失败: {:?}", preview.errors);
    assert_eq!(preview.turn_count, 2);
    assert_eq!(preview.event_count, 2);

    let imported = import_world_package_with_conn(&mut dst_db, &payload).unwrap();
    let src_loaded = load(&src_db, wb_id).unwrap();
    let dst_loaded = load(&dst_db, imported.worldbook_id).unwrap();
    assert_eq!(dst_loaded.state, src_loaded.state, "导入后 WorldState 必须 100% 深度相等");
    assert_eq!(dst_loaded.known, src_loaded.known, "导入后 Known 必须 100% 深度相等");
    assert_eq!(
        store::load_turns(&dst_db, imported.worldbook_id, imported.branch_id).unwrap().len(),
        2
    );
    // 验证 SimulationEvent.nodeId 准确绑定到新插入的 WorldTurn.id（而非旧 ID 或被循环覆写）
    let mapped_pairs: Vec<(i64, Option<i64>)> = {
        let mut s = dst_db
            .prepare("SELECT e.seq, t.seq FROM SimulationEvent e LEFT JOIN WorldTurn t ON e.nodeId = t.id WHERE e.worldbookId=?1 ORDER BY e.seq")
            .unwrap();
        s.query_map([imported.worldbook_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(mapped_pairs, vec![(1, Some(1)), (2, Some(2))]);
    assert!(view(&dst_db, imported.worldbook_id, &dst_loaded).is_ok());

    // 3. 再次导入同名世界包：自动重命名为「河湾磨坊（导入 #2）」，不覆盖原世界
    let imported2 = import_world_package_with_conn(&mut dst_db, &payload).unwrap();
    assert_eq!(imported2.title, "河湾磨坊（导入 #2）");
}

#[test]
fn security_redlines_block_secrets_tampering_and_zip_slip() {
    // 1. 合法剧情字段 world.secrets 允许通过，但凭证键名与密钥格式 100% 拦截
    let clean = json!({"world": {"name": "测试", "secrets": ["凶手在阁楼"]}});
    assert!(assert_no_secrets_in_package(&clean).is_ok());

    let leaked_key = json!({"world": {"name": "测试"}, "apiKey": "anything"});
    assert!(assert_no_secrets_in_package(&leaked_key).is_err());

    let leaked_token = json!({"manifest": {"authorNote": "my key is AIzaSyDummyKeyForLeakAudit1234567890"}});
    assert!(assert_no_secrets_in_package(&leaked_token).is_err());

    let leaked_home = json!({"manifest": {"authorNote": "C:\\Users\\alice\\secret.db"}});
    assert!(assert_no_secrets_in_package(&leaked_home).is_err());

    // 2. 篡改 1 字节包内容导致 contentSha256 失配被拒止
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (wb_id, _) = seed_mill_world(&mut db);
    let exported = export_world_package_with_conn(
        &db,
        &ExportWorldPackageInput {
            worldbook_id: wb_id,
            package_kind: PackageKind::WorldSeed,
            file_format: PackageFileFormat::Json,
            author_note: None,
        },
    )
    .unwrap();
    let mut tampered = String::from_utf8(decode_base64(&exported.content_base64).unwrap()).unwrap();
    tampered = tampered.replacen("河湾磨坊", "篡改磨坊", 1);
    let bad_preview = preview_world_package_with_conn(
        &db,
        &WorldPackagePayloadInput {
            file_name: exported.file_name,
            content_base64: encode_base64(tampered.as_bytes()),
        },
    )
    .unwrap();
    assert!(!bad_preview.valid);
    assert!(bad_preview.errors.iter().any(|e| e.contains("contentSha256")));

    // 3. 构造含 ../evil.txt 的恶意 Zip Slip 压缩包：100% 拒止
    let mut buf = Cursor::new(Vec::new());
    {
        let mut w = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        w.start_file("../evil.txt", opts).unwrap();
        w.write_all(b"pwned").unwrap();
        w.finish().unwrap();
    }
    let zip_slip_preview = preview_world_package_with_conn(
        &db,
        &WorldPackagePayloadInput {
            file_name: "evil.yidian.zip".into(),
            content_base64: encode_base64(&buf.into_inner()),
        },
    )
    .unwrap();
    assert!(!zip_slip_preview.valid);
    assert!(zip_slip_preview.errors.iter().any(|e| e.contains("路径穿越")));
}

fn resign_package_json(mut pkg: YidianWorldPackage) -> WorldPackagePayloadInput {
    pkg.content_sha256 = compute_package_content_sha256(&pkg).unwrap();
    let bytes = serde_json::to_vec(&pkg).unwrap();
    WorldPackagePayloadInput {
        file_name: "tampered-archive.yidian.json".into(),
        content_base64: encode_base64(&bytes),
    }
}

#[test]
fn save_archive_import_blocks_zero_step_non_monotonic_and_pre_satisfied_active_chapters() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let (wb_id, _) = seed_mill_world(&mut db);
    let exported = export_world_package_with_conn(
        &db,
        &ExportWorldPackageInput {
            worldbook_id: wb_id,
            package_kind: PackageKind::SaveArchive,
            file_format: PackageFileFormat::Json,
            author_note: None,
        },
    )
    .unwrap();
    let base_pkg: YidianWorldPackage =
        serde_json::from_slice(&decode_base64(&exported.content_base64).unwrap()).unwrap();

    // 1. 零步章节被 BLOCKING 拦截
    let mut zero_step_pkg = base_pkg.clone();
    zero_step_pkg.archive.as_mut().unwrap().chapters[0].chapter["steps"] = json!([]);
    let zero_preview = preview_world_package_with_conn(&db, &resign_package_json(zero_step_pkg)).unwrap();
    assert!(!zero_preview.valid);
    assert!(
        zero_preview.errors.iter().any(|e| e.contains("steps 不能为空")),
        "{:?}",
        zero_preview.errors
    );

    // 2. 章节序号/起点非单调递增被 BLOCKING 拦截
    let mut bad_order_pkg = base_pkg.clone();
    let first_ch = bad_order_pkg.archive.as_ref().unwrap().chapters[0].clone();
    let mut second_ch = first_ch.clone();
    second_ch.seq = first_ch.seq;
    bad_order_pkg.archive.as_mut().unwrap().chapters.push(second_ch);
    let order_preview = preview_world_package_with_conn(&db, &resign_package_json(bad_order_pkg)).unwrap();
    assert!(!order_preview.valid);
    assert!(
        order_preview.errors.iter().any(|e| e.contains("单调递增")),
        "{:?}",
        order_preview.errors
    );

    // 3. 激活章在开局（0 个本章事件）即已满足全部步骤被 BLOCKING 拦截
    let mut pre_satisfied_pkg = base_pkg;
    let ch = &mut pre_satisfied_pkg.archive.as_mut().unwrap().chapters[0];
    ch.chapter["steps"] = json!([{
        "id": "already-at-yard",
        "goal": { "type": "AT", "location": "yard" },
        "description": "留在院子里"
    }]);
    let pre_preview = preview_world_package_with_conn(&db, &resign_package_json(pre_satisfied_pkg)).unwrap();
    assert!(!pre_preview.valid);
    assert!(
        pre_preview.errors.iter().any(|e| e.contains("开局（0 个本章事件）即已满足全部步骤")),
        "{:?}",
        pre_preview.errors
    );
}

#[test]
fn save_archive_roundtrip_rebuilds_chronicle_preserves_locks_dice_and_director_without_spoilers() {
    use crate::services::world_model::dice::{CheckOutcomeTier, DifficultyTier};
    use crate::services::world_model::director::{DirectorArcDef, DirectorDef, KnowledgeKind};
    use crate::services::world_model::modules::{
        AttributeDef, AttributesModule, DiceModule, DiceSystem, LockTarget, ModifierFormula,
        WorldModules,
    };

    let mut db = crate::db::open_ephemeral_database().unwrap();
    let mut raw: Value = serde_json::from_str(include_str!("../../services/world_model/examples/mill.json")).unwrap();
    raw["model"]["modules"] = serde_json::to_value(WorldModules {
        attributes: Some(AttributesModule {
            defs: vec![AttributeDef {
                key: "wits".into(),
                name: "机敏".into(),
                description: "观察与应变".into(),
                initial: 5,
                min: 0,
                max: 20,
            }],
        }),
        dice: Some(DiceModule {
            system: DiceSystem::D20Modifier,
            modifier_formula: ModifierFormula::Direct,
            allow_advantage: true,
        }),
        ..Default::default()
    })
    .unwrap();
    raw["model"]["director"] = serde_json::to_value(DirectorDef {
        ai_enabled: false,
        cadence: Default::default(),
        max_ops_per_tick: 2,
        routines: Vec::new(),
        arcs: vec![DirectorArcDef {
            id: "rain_flood".into(),
            title: "山洪逼近".into(),
            owner_actor: None,
            initial_segments: 0,
            max_segments: 4,
            visibility: Visibility::Visible,
            milestones: Vec::new(),
            halt_when: Vec::new(),
        }],
    })
    .unwrap();

    let draft = check_draft(&raw).draft.unwrap();
    let raw_str = serde_json::to_string(&raw).unwrap();
    db.execute(
        "INSERT INTO Worldbook(id,name,genre,sourceType,summary,rules,regions,factions,economy,rawDefinition,activeBranchId) \
         VALUES(1,'河湾磨坊','日常修复','WORLD_MODEL','修好磨坊水轮','[]','[]','[]','{}',?1,1)",
        [&raw_str],
    )
    .unwrap();
    db.execute(
        "INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(1,1,'main','主时间线')",
        [],
    )
    .unwrap();
    let definition = json!({
        "meta": draft.meta,
        "world": draft.world,
        "model": draft.model,
        "answerPlan": draft.answer_plan,
    });
    store::save_definition(&db, 1, &definition, None).unwrap();
    store::append_chapter(&db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();

    // 写入跨四维事件：字段锁 + 真随机骰子 + 公开局势钟推进 + 传闻（应被重建入 WorldChronicle）
    let seeded_events = vec![
        Event::FieldLocked {
            target: LockTarget::Attribute { key: "wits".into() },
        },
        Event::DiceChecked {
            action_summary: "稳住水轮轴楔".into(),
            system: DiceSystem::D20Modifier,
            dice_expr: "1d20".into(),
            rng_nonce: "abc123".into(),
            raw_rolls: vec![16],
            kept_roll: 16,
            modifiers: vec![],
            total: 16,
            target: 14,
            difficulty: DifficultyTier::Normal,
            outcome: CheckOutcomeTier::Success,
        },
        Event::DirectorArcAdvanced {
            arc: "rain_flood".into(),
            from: 0,
            to: 1,
            reason: "上游暴雨持续".into(),
            routine_id: None,
        },
        Event::KnowledgeUpdated {
            update: KnowledgeKind::RumorLearned {
                arc: "rain_flood".into(),
                at_segment: 1,
                text: "渡口老张说上游水位涨了半尺".into(),
                source: "渡口老张".into(),
            },
        },
    ];
    store::append_events(&db, 1, 1, None, &seeded_events).unwrap();

    // 导出 .yidian.zip 存档包并重新导入为新世界
    let exported = export_world_package_with_conn(
        &db,
        &ExportWorldPackageInput {
            worldbook_id: 1,
            package_kind: PackageKind::SaveArchive,
            file_format: PackageFileFormat::Zip,
            author_note: Some("四维联调存档".into()),
        },
    )
    .unwrap();
    let imported = import_world_package_with_conn(
        &mut db,
        &WorldPackagePayloadInput {
            file_name: exported.file_name,
            content_base64: exported.content_base64,
        },
    )
    .unwrap();

    // 1. 验证 WorldChronicle 已被自动重建（包含传闻与检定/局势记录）
    let chronicle_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM WorldChronicle WHERE worldbookId=?1 AND branchId=?2",
            params![imported.worldbook_id, imported.branch_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(chronicle_count >= 1, "导入 SAVE_ARCHIVE 后应自动重建 WorldChronicle");

    // 2. 验证 model_play::load & view 完整恢复字段锁、局势钟与已知传闻
    let loaded = load(&db, imported.worldbook_id).unwrap();
    assert!(loaded.state.is_locked(&LockTarget::Attribute { key: "wits".into() }));
    assert_eq!(loaded.state.arcs.get("rain_flood").copied(), Some(1));
    assert_eq!(loaded.known.learned_rumors.len(), 1);
    let view_val = view(&db, imported.worldbook_id, &loaded).unwrap();
    assert_eq!(view_val["directorClocks"].as_array().unwrap().len(), 1);
    assert_eq!(view_val["rumors"].as_array().unwrap().len(), 1);
}
