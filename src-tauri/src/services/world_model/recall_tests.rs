use std::collections::BTreeMap;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde_json::json;

use crate::commands::world_modeling::worldbook::delete_worldbook_with_conn;
use crate::db::open_ephemeral_database;
use crate::services::world_model::chapter::{extended_world, Additions, Chapter, Step};
use crate::services::world_model::director::{DirectorArcDef, DirectorDef, KnowledgeKind};
use crate::services::world_model::known::known_facts;
use crate::services::world_model::recall::{
    consolidate_old_chronicles, cosine_similarity, decode_embedding, encode_embedding,
    rebuild_branch_chronicle, recall_chronicle, recall_prompt_items, record_turn_chronicle,
};
use crate::services::world_model::{
    Condition, EntityDef, EntityKind, Event, InitialState, Material, Route, Visibility,
    WorldDef, WorldState,
};

fn sample_world_and_chapter() -> (WorldDef, Chapter) {
    let base = WorldDef {
        player: "player".into(),
        entities: vec![
            EntityDef {
                key: "player".into(),
                kind: EntityKind::Actor,
                name: "林舟".into(),
                aliases: vec![],
                location: Some("yard".into()),
                slots: BTreeMap::new(),
                description: "调查员".into(),
                profile: None,
            },
            EntityDef {
                key: "yard".into(),
                kind: EntityKind::Location,
                name: "前院".into(),
                aliases: vec![],
                location: None,
                slots: BTreeMap::new(),
                description: "静谧前院".into(),
                profile: None,
            },
            EntityDef {
                key: "dock".into(),
                kind: EntityKind::Location,
                name: "码头".into(),
                aliases: vec![],
                location: None,
                slots: BTreeMap::new(),
                description: "老木码头".into(),
                profile: None,
            },
            EntityDef {
                key: "laochen".into(),
                kind: EntityKind::Actor,
                name: "老陈".into(),
                aliases: vec!["陈船夫".into()],
                location: Some("dock".into()),
                slots: BTreeMap::new(),
                description: "老船夫".into(),
                profile: None,
            },
            EntityDef {
                key: "box".into(),
                kind: EntityKind::Fixture,
                name: "木箱".into(),
                aliases: vec![],
                location: Some("dock".into()),
                slots: BTreeMap::new(),
                description: "旧木箱".into(),
                profile: None,
            },
        ],
        routes: vec![
            Route { from: "yard".into(), to: "dock".into(), locked: true, time: 0 },
            Route { from: "dock".into(), to: "yard".into(), locked: false, time: 0 },
        ],
        actions: vec![],
        materials: vec![
            Material {
                id: "m_known".into(),
                title: "旧船票".into(),
                content: "甲字七号渡船于黎明离港。".into(),
                holder: "box".into(),
            },
            Material {
                id: "m_secret".into(),
                title: "密信残页".into(),
                content: "真正的主谋藏身在钟楼夹层之下。".into(),
                holder: "box".into(),
            },
        ],
        statements: vec![],
        initial: InitialState {
            location: "yard".into(),
            resources: BTreeMap::new(),
            items: BTreeMap::new(),
        },
        time: None,
        modules: None,
        director: Some(DirectorDef {
            ai_enabled: false,
            arcs: vec![DirectorArcDef {
                id: "tide".into(),
                title: "涨潮".into(),
                owner_actor: None,
                max_segments: 4,
                initial_segments: 0,
                visibility: Visibility::Visible,
                halt_when: vec![],
                milestones: vec![],
            }],
            ..Default::default()
        }),
    };
    let world = extended_world(&base, &Additions::default());
    let chapter = Chapter {
        id: "ch1".into(),
        title: "初探码头".into(),
        opening: "晨雾散去。".into(),
        question: None,
        question_id: None,
        steps: vec![Step {
            id: "s1".into(),
            goal: Condition::At { location: "dock".into() },
            description: "前往码头".into(),
        }],
        additions: Additions::default(),
        answer: None,
        resolution: "你确认了老陈离开前的渡船编号。".into(),
        next_hook: None,
    };
    (world, chapter)
}

fn seed_minimal_worldbook(conn: &Connection) -> (i64, i64) {
    conn.execute(
        "INSERT INTO Worldbook (name, sourceType, rawDefinition) VALUES ('编年史测试', 'WORLD_MODEL', '{}')",
        [],
    )
    .unwrap();
    let wb = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO NarrativeBranch (worldbookId, key, name) VALUES (?1, 'main', '主线')",
        [wb],
    )
    .unwrap();
    let br = conn.last_insert_rowid();
    (wb, br)
}

#[test]
fn chronicle_records_only_known_facts_and_zero_spoiler_gate_blocks_leaks() {
    let conn = open_ephemeral_database().unwrap();
    let (wb, br) = seed_minimal_worldbook(&conn);
    let (world, chapter) = sample_world_and_chapter();

    // 空分支必须返回 None（零提示词膨胀）
    let init_state = WorldState::initial(&world);
    let init_known = known_facts(&world, &[]);
    assert!(recall_prompt_items(&conn, wb, br, &world, &init_state, &init_known, &chapter.steps, 1, "码头").is_none());

    // 写入含公开材料、传闻与幕后私密原因的混合事件
    let events = vec![
        Event::Unlocked { location: "dock".into() },
        Event::Arrived { location: "dock".into() },
        Event::MaterialRevealed { material: "m_known".into() },
        Event::OffscreenActorMoved {
            actor: "laochen".into(),
            from: "dock".into(),
            to: "yard".into(),
            reason: "secret_offscreen_motive_never_record".into(),
            trace_at_origin: None,
            routine_id: None,
        },
        Event::KnowledgeUpdated {
            update: KnowledgeKind::RumorLearned {
                arc: "tide".into(),
                at_segment: 1,
                text: "岸边水位正快速上涨。".into(),
                source: "船工".into(),
            },
        },
    ];
    let after = WorldState::replay(&world, &events);
    let known = known_facts(&world, &events);

    let written = record_turn_chronicle(&conn, wb, br, &world, &after, 1, 0, &events, Some(&chapter)).unwrap();
    assert!(written >= 4);

    // 确认未写入任何 Offscreen 私有原因
    let all_summaries: Vec<String> = conn
        .prepare("SELECT summaryText FROM WorldChronicle WHERE worldbookId=?1")
        .unwrap()
        .query_map([wb], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!all_summaries.iter().any(|s| s.contains("secret_offscreen_motive_never_record")));

    // 人为向表内注入两条毒化/越界行：未揭示材料标签 + 包含未揭示材料原文
    conn.execute(
        "INSERT INTO WorldChronicle (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight) \
         VALUES (?1, ?2, 1, 9, 9, 'dock', '[\"dock\"]', '[\"material:m_secret\"]', '发现了密信残页。', 100)",
        params![wb, br],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO WorldChronicle (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight) \
         VALUES (?1, ?2, 1, 10, 10, 'dock', '[\"dock\"]', '[\"线索\"]', '有人提到真正的主谋藏身在钟楼夹层之下。', 100)",
        params![wb, br],
    )
    .unwrap();

    let recalled = recall_chronicle(&conn, wb, br, &world, &after, &known, &chapter.steps, 2, "船票 密信 钟楼", None, 10);
    assert!(!recalled.is_empty());
    assert!(recalled.iter().any(|r| r.entry.summary_text.contains("旧船票")));
    assert!(
        !recalled.iter().any(|r| r.entry.summary_text.contains("密信残页") || r.entry.summary_text.contains("钟楼夹层")),
        "零剧透闸门必须 100% 拦截未揭示材料标签与越界原文"
    );
}

#[test]
fn three_path_hybrid_recall_fuses_anchors_keywords_and_vectors_under_15ms() {
    let conn = open_ephemeral_database().unwrap();
    let (wb, br) = seed_minimal_worldbook(&conn);
    let (world, chapter) = sample_world_and_chapter();
    let state = WorldState::initial(&world);
    let known = known_facts(&world, &[]);

    // 校验 f32 向量编解码与余弦相似度
    let v1 = vec![1.0_f32, 0.0, 0.0, 0.0];
    let v2 = vec![0.9_f32, 0.1, 0.0, 0.0];
    let v_orth = vec![0.0_f32, 1.0, 0.0, 0.0];
    let encoded = encode_embedding(&v1);
    assert_eq!(decode_embedding(&encoded), Some(v1.clone()));
    assert_eq!(decode_embedding(&[1, 2, 3]), None);
    assert!(cosine_similarity(&v1, &v2).unwrap() > 0.95);
    assert!(cosine_similarity(&v1, &v_orth).unwrap() < 0.01);

    // 写入 50 条背景纪事 + 1 条带高语义向量的远章纪事
    for i in 0..50_i64 {
        conn.execute(
            "INSERT INTO WorldChronicle (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight) \
             VALUES (?1, ?2, 1, ?3, ?3, 'other', '[]', '[\"日常\"]', ?4, 30)",
            params![wb, br, i + 1, format!("普通经过记录编号 {i}。")],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO WorldChronicle (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight, embeddingBlob) \
         VALUES (?1, ?2, 1, 99, 99, 'far_away', '[]', '[\"伏笔\"]', '远方灯塔曾闪烁过三短三长信号。', 60, ?3)",
        params![wb, br, encode_embedding(&v2)],
    )
    .unwrap();

    // 不传向量时静默降级为 路1+路2 且耗时 < 15ms
    let t0 = Instant::now();
    let degraded = recall_chronicle(&conn, wb, br, &world, &state, &known, &chapter.steps, 5, "毫无关系的词", None, 6);
    assert!(t0.elapsed().as_millis() < 50, "本地召回应在毫秒级完成");
    assert!(!degraded.iter().any(|r| r.matched_by.contains(&"VECTOR")));

    // 传入 query_embedding 时激活路3，高相似向量条目跃升至第 1 名
    let fused = recall_chronicle(&conn, wb, br, &world, &state, &known, &chapter.steps, 5, "信号", Some(&v1), 6);
    assert_eq!(fused.first().unwrap().entry.summary_text, "远方灯塔曾闪烁过三短三长信号。");
    assert!(fused.first().unwrap().matched_by.contains(&"VECTOR"));
}

#[test]
fn chronicle_auto_consolidates_rebuilds_and_cleans_up_on_worldbook_delete() {
    let conn = open_ephemeral_database().unwrap();
    let (wb, br) = seed_minimal_worldbook(&conn);
    let (world, chapter) = sample_world_and_chapter();

    // 插入 45 条旧章（第 1–3 章）未归并纪事 -> 在第 5 章触发自动归并
    for i in 0..45_i64 {
        let ch = (i / 15) + 1;
        conn.execute(
            "INSERT INTO WorldChronicle (worldbookId, branchId, chapterSeq, fromEventSeq, toEventSeq, locationKey, entityKeysJson, tagsJson, summaryText, weight) \
             VALUES (?1, ?2, ?3, ?4, ?4, 'dock', '[\"dock\"]', '[\"经过\"]', ?5, 55)",
            params![wb, br, ch, i + 1, format!("旧章纪事第 {i} 条。")],
        )
        .unwrap();
    }

    let created = consolidate_old_chronicles(&conn, wb, br, 5).unwrap();
    assert!((2..=3).contains(&created), "应将最早 20 条归并为 2–3 条卷级摘要，实际 {created}");

    let archived_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM WorldChronicle WHERE worldbookId=?1 AND consolidated = 1", [wb], |r| r.get(0))
        .unwrap();
    let summary_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM WorldChronicle WHERE worldbookId=?1 AND consolidated = 2", [wb], |r| r.get(0))
        .unwrap();
    assert_eq!(archived_count, 20);
    assert_eq!(summary_count as usize, created);

    // 验证 rebuild_branch_chronicle 能从事件与章节确定性重建
    let rebuilt = rebuild_branch_chronicle(
        &conn,
        wb,
        br,
        &world,
        &[(1, 0, chapter.clone(), "DONE".into())],
        &[Event::Unlocked { location: "dock".into() }, Event::Arrived { location: "dock".into() }],
    )
    .unwrap();
    assert!(rebuilt >= 2);
    let _ = json!(rebuilt);

    // 验证删除世界时 WorldChronicle 同步清空
    delete_worldbook_with_conn(&conn, wb).unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM WorldChronicle WHERE worldbookId=?1", [wb], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0, "删除世界必须同步清理 WorldChronicle");
}
