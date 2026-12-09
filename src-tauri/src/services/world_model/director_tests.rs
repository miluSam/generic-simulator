use std::collections::BTreeMap;
use std::time::Instant;

use rusqlite::Connection;
use serde_json::{json, Value};

use crate::commands::world_modeling::model_play::{
    commit_turn, load, prepare_turn, read_input, view, ModelPlayTurnInput, NarrationOutcome,
};
use crate::db::bootstrap_database;
use crate::services::world_model::chapter::{extended_world, Additions, Chapter, Step};
use crate::services::world_model::checkpoint;
use crate::services::world_model::director::{
    insert_audit_logs, tick, ArcMilestoneDef, DirectorArcDef, DirectorCadence, DirectorDecision,
    DirectorDef, KnowledgeKind, NpcRoutineDef, RumorPropagation,
};
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::known::{detect_missing_actors, known_facts};
use crate::services::world_model::modules::LockTarget;
use crate::services::world_model::play::{known_context, result_lines};
use crate::services::world_model::{
    store, ActionDef, Condition, Effect, EffectKind, EntityDef, EntityKind, Event, InitialState,
    Material, Place, Route, SlotDef, Statement, Verb, Visibility, WorldDef, WorldState,
};

fn make_director_world(director: Option<DirectorDef>) -> (WorldDef, Chapter) {
    let mut lamp_slots = BTreeMap::new();
    lamp_slots.insert(
        "状态".into(),
        SlotDef {
            values: vec!["熄灭".into(), "点亮".into()],
            initial: "熄灭".into(),
            visibility: Visibility::Visible,
        },
    );
    let mut gate_slots = BTreeMap::new();
    gate_slots.insert(
        "警戒".into(),
        SlotDef {
            values: vec!["松懈".into(), "戒严".into()],
            initial: "松懈".into(),
            visibility: Visibility::Hidden,
        },
    );
    let mut lever_slots = BTreeMap::new();
    lever_slots.insert(
        "位置".into(),
        SlotDef {
            values: vec!["关闭".into(), "开启".into()],
            initial: "关闭".into(),
            visibility: Visibility::OnLook,
        },
    );

    let entities = vec![
        EntityDef {
            key: "player".into(),
            kind: EntityKind::Actor,
            name: "顾沉".into(),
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
            description: "雨后的石板前院。".into(),
            profile: None,
        },
        EntityDef {
            key: "dock".into(),
            kind: EntityKind::Location,
            name: "码头".into(),
            aliases: vec![],
            location: None,
            slots: BTreeMap::new(),
            description: "雾气弥漫的旧木码头。".into(),
            profile: None,
        },
        EntityDef {
            key: "tavern".into(),
            kind: EntityKind::Location,
            name: "酒馆".into(),
            aliases: vec![],
            location: None,
            slots: BTreeMap::new(),
            description: "温暖喧闹的码头小酒馆。".into(),
            profile: None,
        },
        EntityDef {
            key: "vault".into(),
            kind: EntityKind::Location,
            name: "密室".into(),
            aliases: vec![],
            location: None,
            slots: BTreeMap::new(),
            description: "铁门紧锁的地下密室。".into(),
            profile: None,
        },
        EntityDef {
            key: "laochen".into(),
            kind: EntityKind::Actor,
            name: "老陈".into(),
            aliases: vec!["陈船夫".into()],
            location: Some("dock".into()),
            slots: BTreeMap::new(),
            description: "守在码头的老船夫。".into(),
            profile: None,
        },
        EntityDef {
            key: "stranger".into(),
            kind: EntityKind::Actor,
            name: "黑衣人".into(),
            aliases: vec![],
            location: Some("tavern".into()),
            slots: BTreeMap::new(),
            description: "行踪诡秘的陌生客。".into(),
            profile: None,
        },
        EntityDef {
            key: "lamp".into(),
            kind: EntityKind::Fixture,
            name: "信号灯".into(),
            aliases: vec![],
            location: Some("yard".into()),
            slots: lamp_slots,
            description: "院角的铜制信号灯。".into(),
            profile: None,
        },
        EntityDef {
            key: "gate".into(),
            kind: EntityKind::Fixture,
            name: "铁闸".into(),
            aliases: vec![],
            location: Some("dock".into()),
            slots: gate_slots,
            description: "生锈的码头铁闸。".into(),
            profile: None,
        },
        EntityDef {
            key: "lever".into(),
            kind: EntityKind::Fixture,
            name: "拉杆".into(),
            aliases: vec![],
            location: Some("dock".into()),
            slots: lever_slots,
            description: "控制闸门的旧拉杆。".into(),
            profile: None,
        },
        EntityDef {
            key: "token".into(),
            kind: EntityKind::Item,
            name: "铜牌".into(),
            aliases: vec![],
            location: None,
            slots: BTreeMap::new(),
            description: "刻着编号的铜牌。".into(),
            profile: None,
        },
        EntityDef {
            key: "coin".into(),
            kind: EntityKind::Item,
            name: "旧银币".into(),
            aliases: vec![],
            location: None,
            slots: BTreeMap::new(),
            description: "落满灰尘的银币。".into(),
            profile: None,
        },
    ];

    let routes = vec![
        Route { from: "yard".into(), to: "dock".into(), locked: false, time: 0 },
        Route { from: "dock".into(), to: "yard".into(), locked: false, time: 0 },
        Route { from: "dock".into(), to: "tavern".into(), locked: false, time: 0 },
        Route { from: "tavern".into(), to: "dock".into(), locked: false, time: 0 },
        Route { from: "yard".into(), to: "tavern".into(), locked: false, time: 0 },
        Route { from: "tavern".into(), to: "yard".into(), locked: false, time: 0 },
        // 密室上锁且没有任何解锁动作：一旦把关键人物移进密室必然软锁
        Route { from: "dock".into(), to: "vault".into(), locked: true, time: 0 },
        Route { from: "vault".into(), to: "dock".into(), locked: false, time: 0 },
    ];

    let actions = vec![
        ActionDef {
            id: "light_lamp".into(),
            verb: Verb::Operate,
            target: Some("lamp".into()),
            object: None,
            label: "点亮信号灯".into(),
            preconditions: vec![],
            effects: vec![Effect {
                kind: EffectKind::SetSlot {
                    entity: "lamp".into(),
                    slot: "状态".into(),
                    value: "点亮".into(),
                },
                when: vec![],
            }],
        },
        ActionDef {
            id: "take_token".into(),
            verb: Verb::Take,
            target: Some("token".into()),
            object: None,
            label: "拾起铜牌".into(),
            preconditions: vec![Condition::Slot {
                entity: "lever".into(),
                slot: "位置".into(),
                value: "关闭".into(),
            }],
            effects: vec![Effect {
                kind: EffectKind::MoveItem {
                    item: "token".into(),
                    to: Place::HeldBy("player".into()),
                },
                when: vec![],
            }],
        },
        ActionDef {
            id: "read_log".into(),
            verb: Verb::Read,
            target: Some("gate".into()),
            object: None,
            label: "查看铁闸铭牌".into(),
            preconditions: vec![],
            effects: vec![Effect {
                kind: EffectKind::Reveal { material: "log_m".into() },
                when: vec![],
            }],
        },
    ];

    let materials = vec![Material {
        id: "log_m".into(),
        title: "铁闸铭牌".into(),
        content: "编号七号闸口，午夜落锁。".into(),
        holder: "gate".into(),
    }];

    let statements = vec![Statement {
        id: "laochen_clue".into(),
        actor: "laochen".into(),
        text: "昨晚有人把货箱抬往酒馆后门了。".into(),
        when: vec![Condition::Holds { item: "token".into() }],
    }];

    let mut items = BTreeMap::new();
    items.insert("token".into(), Place::At("dock".into()));
    items.insert("coin".into(), Place::At("yard".into()));

    let base = WorldDef {
        player: "player".into(),
        entities,
        routes,
        actions,
        materials,
        statements,
        initial: InitialState {
            location: "yard".into(),
            resources: BTreeMap::new(),
            items,
        },
        time: None,
        modules: None,
        director,
    };
    let world = extended_world(&base, &Additions::default());
    world.validate().expect("test director world must be valid");

    let chapter = Chapter {
        id: "ch1".into(),
        title: "雾夜码头".into(),
        opening: "雨停之后，码头响起了零碎的脚步声。".into(),
        question: None,
        question_id: None,
        steps: vec![
            Step {
                id: "s1".into(),
                goal: Condition::Slot {
                    entity: "lamp".into(),
                    slot: "状态".into(),
                    value: "点亮".into(),
                },
                description: "点亮信号灯".into(),
            },
            Step {
                id: "s2".into(),
                goal: Condition::Heard {
                    statement: "laochen_clue".into(),
                },
                description: "拿着铜牌向老陈打听消息".into(),
            },
        ],
        additions: Additions::default(),
        answer: None,
        resolution: "你掌握了货箱的去向。".into(),
        next_hook: None,
    };
    (world, chapter)
}

fn seed_db_world(conn: &Connection, world: &WorldDef, chapter: &Chapter) -> (i64, i64) {
    conn.execute(
        "INSERT INTO Worldbook (name, genre, summary, sourceType, rawDefinition) VALUES ('雾夜码头', '悬疑', '测试世界', 'WORLD_MODEL', '{}')",
        [],
    )
    .unwrap();
    let wb_id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO NarrativeBranch (worldbookId, key, name) VALUES (?1, 'main', '主线')",
        [wb_id],
    )
    .unwrap();
    let branch_id = conn.last_insert_rowid();
    conn.execute(
        "UPDATE Worldbook SET activeBranchId=?2 WHERE id=?1",
        [wb_id, branch_id],
    )
    .unwrap();
    let def = json!({
        "modelVersion": 2,
        "world": { "name": "雾夜码头", "summary": "测试世界" },
        "model": world,
        "chapter": chapter,
    });
    store::save_definition(conn, wb_id, &def, None).unwrap();
    store::append_chapter(conn, wb_id, branch_id, &serde_json::to_value(chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    (wb_id, branch_id)
}

#[test]
fn cognitive_fog_bidirectional_zero_spoiler_and_trace_discovery() {
    // 场景：老陈在码头（玩家先去码头见过老陈，再回前院），随后老陈幕后移至酒馆并留痕；
    // 黑衣人原本在酒馆，幕后移至玩家曾到过的码头（玩家从未见过黑衣人）；旧银币从码头地上被幕后移走。
    let director = DirectorDef {
        ai_enabled: false,
        cadence: DirectorCadence {
            on_time_advance: true,
            on_chapter_transition: false,
            substantial_beats_per_tick: 1,
        },
        arcs: vec![
            DirectorArcDef {
                id: "secret_conspiracy".into(),
                title: "暗线阴谋".into(),
                owner_actor: Some("stranger".into()),
                max_segments: 4,
                initial_segments: 0,
                visibility: Visibility::Hidden,
                halt_when: vec![],
                milestones: vec![ArcMilestoneDef {
                    at_segment: 1,
                    rumor_text: "酒馆后巷昨晚搬进了一口铁箱。".into(),
                    propagation: RumorPropagation::AtLocation { location: "tavern".into() },
                    effects: vec![],
                }],
            },
            DirectorArcDef {
                id: "public_tide".into(),
                title: "涨潮倒计时".into(),
                owner_actor: None,
                max_segments: 4,
                initial_segments: 0,
                visibility: Visibility::Visible,
                halt_when: vec![],
                milestones: vec![],
            },
        ],
        routines: vec![
            NpcRoutineDef {
                id: "laochen_to_tavern".into(),
                actor: "laochen".into(),
                when: vec![Condition::At { location: "yard".into() }],
                move_to: Some("tavern".into()),
                leave_trace: Some("长凳上留着一杯还温热的浓茶和一顶湿草帽。".into()),
                set_slot: None,
                advance_arc: None,
                once: true,
            },
            NpcRoutineDef {
                id: "stranger_to_dock".into(),
                actor: "stranger".into(),
                when: vec![Condition::At { location: "yard".into() }],
                move_to: Some("dock".into()),
                leave_trace: None,
                set_slot: None,
                advance_arc: None,
                once: true,
            },
        ],
        max_ops_per_tick: 4,
    };

    let (world, chapter) = make_director_world(Some(director));
    let tmp = std::env::temp_dir().join(format!("yidian-dir-fog-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    bootstrap_database(&tmp).unwrap();
    let mut conn = Connection::open(&tmp).unwrap();
    let (wb_id, _branch_id) = seed_db_world(&conn, &world, &chapter);

    // 第 1 回合：玩家前往码头 -> 亲眼见到老陈（actor_intel[laochen] = Seen(dock)）
    let input1 = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: 0,
        action_id: Some("go:dock".into()),
        text: None,
    };
    let prep1 = prepare_turn(&conn, &input1, None).unwrap();
    commit_turn(&mut conn, &input1, prep1, NarrationOutcome { narration: Some("你来到码头。".into()), note: None, calls: vec![] }).unwrap();

    // 确认未曾谋面的黑衣人不会出现在 npcs，且「去找黑衣人」绝不 GPS 导流
    let loaded1 = load(&conn, wb_id).unwrap();
    let view1 = view(&conn, wb_id, &loaded1).unwrap();
    let npcs1 = view1["npcs"].as_array().unwrap();
    assert!(npcs1.iter().any(|n| n["key"] == "laochen"), "见过老陈应在列表");
    assert!(!npcs1.iter().any(|n| n["key"] == "stranger"), "未见黑衣人绝不能透出");
    let reading_stranger = read_input(&loaded1, "去找黑衣人");
    assert_ne!(reading_stranger["kind"], "ACTION", "启用导演迷雾时未见过的 NPC 绝不 GPS 导流");

    // 第 2 回合：玩家返回前院 -> 触发导演 tick，老陈幕后移至酒馆，黑衣人幕后移至码头（玩家刚离开的已访地点），暗线钟与公开钟均推进
    let input2 = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: loaded1.events.len(),
        action_id: Some("go:yard".into()),
        text: None,
    };
    let prep2 = prepare_turn(&conn, &input2, None).unwrap();
    let view2 = commit_turn(&mut conn, &input2, prep2, NarrationOutcome { narration: Some("你回到前院。".into()), note: None, calls: vec![] }).unwrap();
    let loaded2 = load(&conn, wb_id).unwrap();

    // 真相上老陈已在 tavern、黑衣人已在 dock
    assert_eq!(loaded2.state.location_of(&loaded2.world, "laochen").as_deref(), Some("tavern"));
    assert_eq!(loaded2.state.location_of(&loaded2.world, "stranger").as_deref(), Some("dock"));

    // 认知迷雾零穿帮校验：
    // (1) 黑衣人虽然移到了玩家曾去过的 dock，但玩家从未见过他 -> npcs 里仍绝对不存在！
    let npcs2 = view2["npcs"].as_array().unwrap();
    assert!(!npcs2.iter().any(|n| n["key"] == "stranger"), "幕后移入已访房间的未识 NPC 绝不能泄露");
    // (2) 老陈虽然真相已在酒馆，但玩家卡片仍记「码头」，goActionId 仍指向 go:dock，绝不泄露酒馆！
    let laochen_card = npcs2.iter().find(|n| n["key"] == "laochen").unwrap();
    assert_eq!(laochen_card["locationName"], "码头");
    assert_eq!(laochen_card["goActionId"], "go:dock");
    assert_eq!(laochen_card["intelCertainty"], "SEEN");
    // (3) 输入「去找老陈」只能导向玩家以为的 go:dock，绝不能透视成 go:tavern！
    let find_laochen = read_input(&loaded2, "去找老陈");
    assert_eq!(find_laochen["action"]["id"], "go:dock", "输入寻路必须服从认知迷雾，绝不透视幕后新位置");
    // (4) 公开局势钟可见（经 2 次节拍推进至 2/4），暗线局势钟绝不可见！
    let clocks2 = view2["directorClocks"].as_array().unwrap();
    assert!(clocks2.iter().any(|c| c["id"] == "public_tide" && c["current"] == 2));
    assert!(!clocks2.iter().any(|c| c["id"] == "secret_conspiracy"), "HIDDEN 局势钟未听闻传闻前绝不透出");

    // 第 3 回合：玩家再次回到码头 -> 亲临扑空，触发 ActorMissingFrom + 现场留痕！同时撞见了在码头的黑衣人（Seen）
    let input3 = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: loaded2.events.len(),
        action_id: Some("go:dock".into()),
        text: None,
    };
    let prep3 = prepare_turn(&conn, &input3, None).unwrap();
    let view3 = commit_turn(&mut conn, &input3, prep3, NarrationOutcome { narration: Some("码头空无老陈踪影。".into()), note: None, calls: vec![] }).unwrap();
    let loaded3 = load(&conn, wb_id).unwrap();

    // 验证扑空事件落库且结果卡带出痕迹
    assert!(loaded3.events.iter().any(|ev| matches!(
        ev,
        Event::KnowledgeUpdated { update: KnowledgeKind::ActorMissingFrom { actor, expected_location, trace: Some(_) } }
        if actor == "laochen" && expected_location == "dock"
    )), "到达旧地扑空必须发射带痕迹的 ActorMissingFrom");
    let laochen_missing = view3["npcs"].as_array().unwrap().iter().find(|n| n["key"] == "laochen").unwrap();
    assert_eq!(laochen_missing["intelCertainty"], "MISSING");
    assert!(laochen_missing["goActionId"].is_null(), "扑空后去向待查，不得再提供 GPS 按钮");
    assert!(laochen_missing["missingTrace"].as_str().unwrap_or("").contains("温热的浓茶"));
    assert!(view3["sceneDetail"]["locationTraces"].as_array().unwrap().iter().any(|t| t.as_str().unwrap().contains("温热的浓茶")));

    // 扑空后再次输入「去找老陈」不应再自动导航到码头或酒馆
    let find_after_missing = read_input(&loaded3, "去找老陈");
    assert_ne!(find_after_missing["action"]["id"], "go:tavern");
    assert_ne!(find_after_missing["action"]["id"], "go:dock");

    // 双向地面物品清理：前院原本放着 coin（玩家初始见过），若幕后被移走，玩家在码头时仍记着 coin 在 yard；
    // 回到 yard 后 look_around 自动清理陈旧记忆且旁白上下文中不再出现 coin
    let mut events_item = vec![Event::Arrived { location: "dock".into() }];
    let known_away = known_facts(&world, &events_item);
    assert_eq!(known_away.items.get("coin"), Some(&Place::At("yard".into())));
    events_item.push(Event::OffscreenItemMoved {
        item: "coin".into(),
        from: Place::At("yard".into()),
        to: Place::At("tavern".into()),
        actor: Some("stranger".into()),
        reason: "test".into(),
    });
    let known_still_away = known_facts(&world, &events_item);
    assert_eq!(known_still_away.items.get("coin"), Some(&Place::At("yard".into())), "异地物品被移走前绝不提前泄密");
    events_item.push(Event::Arrived { location: "yard".into() });
    let state_back = WorldState::replay(&world, &events_item);
    let known_back = known_facts(&world, &events_item);
    assert_eq!(known_back.items.get("coin"), None, "重返前院后 look_around 必须清理已移走的地面物品");
    let ctx_back = known_context(&world, &known_back, &state_back);
    assert!(!ctx_back["items"].to_string().contains("旧银币"), "旁白上下文绝不能再称旧银币仍在地上");

    // 校验检查点 v2 尾部增量重放与 #0 全量重放 100% 字节一致
    let (cp_state, cp_known, _) = checkpoint::load_state_and_known(&conn, wb_id, loaded3.branch_id, &loaded3.world, &loaded3.events);
    assert_eq!(cp_state, WorldState::replay(&loaded3.world, &loaded3.events));
    assert_eq!(cp_known, known_facts(&loaded3.world, &loaded3.events));

    // 校验在场目击离开（ActorLeft）与在场目击到来（ActorSpotted）的 result_lines 与零目的地泄密
    let witness_lines = result_lines(
        &world,
        &[
            Event::OffscreenActorMoved {
                actor: "laochen".into(),
                from: "dock".into(),
                to: "tavern".into(),
                reason: "secret_reason_must_never_leak".into(),
                trace_at_origin: None,
                routine_id: None,
            },
            Event::KnowledgeUpdated {
                update: KnowledgeKind::ActorLeft {
                    actor: "laochen".into(),
                    from: "dock".into(),
                    to_hint: None,
                },
            },
        ],
    );
    let rendered = serde_json::to_string(&witness_lines).unwrap();
    assert!(!rendered.contains("secret_reason_must_never_leak"));
    assert!(!rendered.contains("酒馆"), "ActorLeft 绝不泄露幕后目的地");
    assert!(rendered.contains("老陈离开了码头"));

    // 校验 detect_missing_actors 独立调用
    let missing_evs = detect_missing_actors(&world, &loaded2.state, &loaded2.known, "dock");
    assert_eq!(missing_evs.len(), 1);

    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn anti_softlock_sandbox_vetoes_all_12_hazards_and_runs_fast_on_cyclic_graph() {
    // 构造涵盖 12 类软锁/锁格/越界危害的导演配置，验证 100% 一票否决与审计日志精确分类
    let director = DirectorDef {
        ai_enabled: false,
        cadence: DirectorCadence {
            on_time_advance: true,
            on_chapter_transition: false,
            substantial_beats_per_tick: 1,
        },
        arcs: vec![
            // 危害 8：里程碑试图改写 C10 玩家锁定的状态槽
            DirectorArcDef {
                id: "arc_locked_slot".into(),
                title: "锁格冲突钟".into(),
                owner_actor: None,
                max_segments: 3,
                initial_segments: 0,
                visibility: Visibility::Visible,
                halt_when: vec![],
                milestones: vec![ArcMilestoneDef {
                    at_segment: 1,
                    rumor_text: "闸口异动".into(),
                    propagation: RumorPropagation::Public,
                    effects: vec![Effect {
                        kind: EffectKind::SetSlot {
                            entity: "gate".into(),
                            slot: "警戒".into(),
                            value: "戒严".into(),
                        },
                        when: vec![],
                    }],
                }],
            },
            // 危害 9：里程碑试图从玩家身上抢夺随身物品
            DirectorArcDef {
                id: "arc_steal_player".into(),
                title: "偷窃钟".into(),
                owner_actor: Some("stranger".into()),
                max_segments: 3,
                initial_segments: 0,
                visibility: Visibility::Hidden,
                halt_when: vec![],
                milestones: vec![ArcMilestoneDef {
                    at_segment: 1,
                    rumor_text: "失窃传闻".into(),
                    propagation: RumorPropagation::Public,
                    effects: vec![Effect {
                        kind: EffectKind::MoveItem {
                            item: "coin".into(),
                            to: Place::At("tavern".into()),
                        },
                        when: vec![],
                    }],
                }],
            },
            // 危害 10：里程碑试图幕后移走受保护的关键物品 token
            DirectorArcDef {
                id: "arc_move_key_item".into(),
                title: "藏匿关键物钟".into(),
                owner_actor: Some("stranger".into()),
                max_segments: 3,
                initial_segments: 0,
                visibility: Visibility::Hidden,
                halt_when: vec![],
                milestones: vec![ArcMilestoneDef {
                    at_segment: 1,
                    rumor_text: "铜牌失踪".into(),
                    propagation: RumorPropagation::Public,
                    effects: vec![Effect {
                        kind: EffectKind::MoveItem {
                            item: "token".into(),
                            to: Place::At("vault".into()),
                        },
                        when: vec![],
                    }],
                }],
            },
            // 危害 11：里程碑试图执行前台专属 Reveal 效果
            DirectorArcDef {
                id: "arc_invalid_reveal".into(),
                title: "非法前台效果钟".into(),
                owner_actor: None,
                max_segments: 3,
                initial_segments: 0,
                visibility: Visibility::Hidden,
                halt_when: vec![],
                milestones: vec![ArcMilestoneDef {
                    at_segment: 1,
                    rumor_text: "非法揭示".into(),
                    propagation: RumorPropagation::Public,
                    effects: vec![Effect {
                        kind: EffectKind::Reveal { material: "log_m".into() },
                        when: vec![],
                    }],
                }],
            },
            // 危害 12：halt_when 已成立的局势钟必须冻结不推进
            DirectorArcDef {
                id: "arc_halted".into(),
                title: "已阻止的阴谋".into(),
                owner_actor: None,
                max_segments: 3,
                initial_segments: 0,
                visibility: Visibility::Visible,
                halt_when: vec![Condition::Slot {
                    entity: "lamp".into(),
                    slot: "状态".into(),
                    value: "点亮".into(),
                }],
                milestones: vec![],
            },
        ],
        routines: vec![
            // 危害 1：把关键证人老陈移进无解锁路线的密室 vault
            NpcRoutineDef {
                id: "r1_witness_locked_room".into(),
                actor: "laochen".into(),
                when: vec![],
                move_to: Some("vault".into()),
                leave_trace: Some("地上有脚印".into()),
                set_slot: None,
                advance_arc: None,
                once: true,
            },
            // 危害 2：移动核心线索人物老陈到可达地点但缺少 Layer 3 强制留痕 trace_at_origin
            NpcRoutineDef {
                id: "r2_critical_missing_trace".into(),
                actor: "laochen".into(),
                when: vec![],
                move_to: Some("tavern".into()),
                leave_trace: None,
                set_slot: None,
                advance_arc: None,
                once: true,
            },
            // 危害 3：回退已完成步骤 s1 的灯座状态槽（点亮 -> 熄灭）
            NpcRoutineDef {
                id: "r3_revert_completed_slot".into(),
                actor: "stranger".into(),
                when: vec![],
                move_to: None,
                leave_trace: None,
                set_slot: Some(("lamp".into(), "状态".into(), "熄灭".into())),
                advance_arc: None,
                once: true,
            },
            // 危害 4：破坏未完成步骤的前置条件状态槽（lever 开启后无法拾取 token，且无动作能关回）
            NpcRoutineDef {
                id: "r4_break_precondition_slot".into(),
                actor: "stranger".into(),
                when: vec![],
                move_to: None,
                leave_trace: None,
                set_slot: Some(("lever".into(), "位置".into(), "开启".into())),
                advance_arc: None,
                once: true,
            },
            // 危害 5：改写被玩家 C10 锁定的状态槽 gate.警戒
            NpcRoutineDef {
                id: "r5_c10_locked_slot".into(),
                actor: "stranger".into(),
                when: vec![],
                move_to: None,
                leave_trace: None,
                set_slot: Some(("gate".into(), "警戒".into(), "戒严".into())),
                advance_arc: None,
                once: true,
            },
            // 合法操作：带留痕把老陈移至可达酒馆（验证沙箱放行合法操作且记录 APPLIED）
            NpcRoutineDef {
                id: "r6_valid_with_trace".into(),
                actor: "laochen".into(),
                when: vec![],
                move_to: Some("tavern".into()),
                leave_trace: Some("码头木桩系着一条新绳结，指向酒馆方向。".into()),
                set_slot: None,
                advance_arc: None,
                once: true,
            },
        ],
        max_ops_per_tick: 8,
    };

    let (world, chapter) = make_director_world(Some(director));
    let mut state = WorldState::initial(&world);
    // 模拟已完成第 1 步（lamp=点亮），玩家随身拿着 coin，且 C10 锁定了 gate.警戒，累计 1 实质节拍
    state.apply(&Event::SlotChanged {
        entity: "lamp".into(),
        slot: "状态".into(),
        from: "熄灭".into(),
        to: "点亮".into(),
    });
    state.apply(&Event::ItemMoved {
        item: "coin".into(),
        from: Place::At("yard".into()),
        to: Place::HeldBy("player".into()),
    });
    state.apply(&Event::FieldLocked {
        target: LockTarget::Slot {
            entity: "gate".into(),
            slot: "警戒".into(),
        },
    });
    state.apply(&Event::ActionPerformed {
        action: "light_lamp".into(),
        verb: Verb::Operate,
        target: Some("lamp".into()),
    });

    let known = known_facts(&world, &[]);
    let started = Instant::now();
    let outcome = tick(
        &world,
        &state,
        &known,
        &chapter.steps[..1],
        &chapter.steps[1..],
        None,
        false,
        false,
    );
    let elapsed_ms = started.elapsed().as_millis();
    assert!(outcome.ticked);
    assert!(elapsed_ms < 200, "多条复杂沙箱校验应在毫秒级完成，实际 {elapsed_ms}ms");

    let by_op = |needle: &str| {
        outcome
            .audits
            .iter()
            .find(|a| a.op_json.contains(needle))
            .unwrap_or_else(|| panic!("missing audit for {needle}, got: {:?}", outcome.audits))
    };

    assert_eq!(by_op("r1_witness_locked_room").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("r2_critical_missing_trace").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("r3_revert_completed_slot").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("r4_break_precondition_slot").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("r5_c10_locked_slot").decision, DirectorDecision::RejectedLocked);
    assert_eq!(by_op("r6_valid_with_trace").decision, DirectorDecision::Applied);
    assert_eq!(by_op("arc_locked_slot").decision, DirectorDecision::RejectedLocked);
    assert_eq!(by_op("arc_steal_player").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("arc_move_key_item").decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(by_op("arc_invalid_reveal").decision, DirectorDecision::RejectedInvalid);
    assert!(!outcome.events.iter().any(|ev| matches!(ev, Event::DirectorArcAdvanced { arc, .. } if arc == "arc_halted")), "halt_when 成立的局势钟绝不可推进");

    // 额外验证 13：交谈保护（protected_talk_actor = Some("laochen") 时绝不在同回合移走老陈）
    let talk_guarded = tick(
        &world,
        &state,
        &known,
        &chapter.steps[..1],
        &chapter.steps[1..],
        Some("laochen"),
        false,
        false,
    );
    assert!(!talk_guarded.events.iter().any(|ev| matches!(ev, Event::OffscreenActorMoved { actor, .. } if actor == "laochen")), "正在交谈的 NPC 绝不能在同一回合被移走");

    // 验证 DirectorAuditLog 落库与 delete_worldbook 联动清理
    let tmp = std::env::temp_dir().join(format!("yidian-dir-audit-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    bootstrap_database(&tmp).unwrap();
    let conn = Connection::open(&tmp).unwrap();
    let (wb_id, branch_id) = seed_db_world(&conn, &world, &chapter);
    insert_audit_logs(&conn, wb_id, branch_id, None, &outcome.audits).unwrap();
    let audit_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM DirectorAuditLog WHERE worldbookId=?1", [wb_id], |r| r.get(0))
        .unwrap();
    assert_eq!(audit_count as usize, outcome.audits.len());
    crate::commands::world_modeling::worldbook::delete_worldbook_with_conn(&conn, wb_id).unwrap();
    let after_del: i64 = conn
        .query_row("SELECT COUNT(*) FROM DirectorAuditLog WHERE worldbookId=?1", [wb_id], |r| r.get(0))
        .unwrap();
    assert_eq!(after_del, 0, "删除世界必须同步清理 DirectorAuditLog");
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn zero_beat_whitelist_and_disabled_director_never_misfire() {
    // 1. 启用导演但执行 20 次面板读取 + NARRATION + FAILED + Look/Read => director_beats == 0，0 触发
    let director = DirectorDef {
        ai_enabled: false,
        cadence: DirectorCadence {
            on_time_advance: true,
            on_chapter_transition: false,
            substantial_beats_per_tick: 1,
        },
        arcs: vec![DirectorArcDef {
            id: "tide".into(),
            title: "潮汐".into(),
            owner_actor: None,
            max_segments: 4,
            initial_segments: 0,
            visibility: Visibility::Visible,
            halt_when: vec![],
            milestones: vec![],
        }],
        routines: vec![],
        max_ops_per_tick: 2,
    };
    let (world, chapter) = make_director_world(Some(director));
    let tmp = std::env::temp_dir().join(format!("yidian-dir-zero-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    bootstrap_database(&tmp).unwrap();
    let mut conn = Connection::open(&tmp).unwrap();
    let (wb_id, _) = seed_db_world(&conn, &world, &chapter);

    // 20 次读取状态视图
    for _ in 0..20 {
        let loaded = load(&conn, wb_id).unwrap();
        let _ = view(&conn, wb_id, &loaded).unwrap();
    }
    // NARRATION 回合
    let narr_in = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: 0,
        action_id: None,
        text: Some("我静静听着雨声".into()),
    };
    let prep_n = prepare_turn(&conn, &narr_in, None).unwrap();
    commit_turn(&mut conn, &narr_in, prep_n, NarrationOutcome { narration: Some("雨声淅沥。".into()), note: None, calls: vec![] }).unwrap();

    // FAILED 动作（在前院尝试拾取码头的铜牌）
    let fail_in = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: 0,
        action_id: Some("take_token".into()),
        text: None,
    };
    let prep_f = prepare_turn(&conn, &fail_in, None).unwrap();
    commit_turn(&mut conn, &fail_in, prep_f, NarrationOutcome { narration: None, note: None, calls: vec![] }).unwrap();

    // Look 动作（纯查看白名单，0 节拍）
    let look_in = ModelPlayTurnInput {
        worldbook_id: wb_id,
        expected_events: 0,
        action_id: Some("look:yard".into()),
        text: None,
    };
    let prep_l = prepare_turn(&conn, &look_in, None).unwrap();
    commit_turn(&mut conn, &look_in, prep_l, NarrationOutcome { narration: Some("你环顾前院。".into()), note: None, calls: vec![] }).unwrap();

    let loaded_after = load(&conn, wb_id).unwrap();
    assert_eq!(loaded_after.state.director_beats, 0, "纯查看/描写/失败/读视图全部必须计 0 节拍");
    assert!(!loaded_after.events.iter().any(|e| matches!(e, Event::DirectorTicked { .. })));
    let audit_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM DirectorAuditLog WHERE worldbookId=?1", [wb_id], |r| r.get(0))
        .unwrap();
    assert_eq!(audit_count, 0);

    // 2. 未启用导演的经典世界（director: None）：即使执行实质 Go/Operate，也保持 director_beats == 0 且视图无 directorClocks 键
    let (legacy_world, legacy_chapter) = make_director_world(None);
    let (legacy_wb, _) = seed_db_world(&conn, &legacy_world, &legacy_chapter);
    let go_in = ModelPlayTurnInput {
        worldbook_id: legacy_wb,
        expected_events: 0,
        action_id: Some("go:dock".into()),
        text: None,
    };
    let prep_g = prepare_turn(&conn, &go_in, None).unwrap();
    let legacy_view = commit_turn(&mut conn, &go_in, prep_g, NarrationOutcome { narration: Some("来到码头。".into()), note: None, calls: vec![] }).unwrap();
    let legacy_loaded = load(&conn, legacy_wb).unwrap();
    assert_eq!(legacy_loaded.state.director_beats, 0);
    assert!(legacy_view.get("directorClocks").is_none(), "未启用导演世界视图绝不输出 directorClocks 键");
    assert!(legacy_view.get("rumors").is_none());

    // 3. 验证 draft::check_draft 拒绝以 ArcAt / ActorAt 作为 Step.goal
    let mut bad_draft: Value = serde_json::from_str(include_str!("examples/mill.json")).unwrap();
    bad_draft["model"]["director"] = json!({
        "aiEnabled": false,
        "arcs": [{
            "id": "storm",
            "title": "暴雨将至",
            "maxSegments": 3,
            "visibility": "VISIBLE"
        }]
    });
    bad_draft["chapter"]["steps"][0]["goal"] = json!({
        "type": "ARC_AT",
        "arc": "storm",
        "atLeast": 2
    });
    let checked = check_draft(&bad_draft);
    assert!(
        checked.issues.iter().any(|i| i.message.contains("局势钟")),
        "chapter::impossible 必须拦截以 ArcAt 为 Step.goal 的草案，实际: {:?}",
        checked.issues
    );

    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn layer2_ai_director_sandbox_autofills_trace_and_blocks_spoilers_and_softlocks() {
    use crate::services::world_model::continuation::director_status;
    use crate::services::world_model::director::{apply_layer2_ops, DirectorAiOp};

    let director = DirectorDef {
        ai_enabled: true,
        cadence: DirectorCadence::default(),
        arcs: vec![
            DirectorArcDef {
                id: "public_tide".into(),
                title: "涨潮".into(),
                owner_actor: None,
                max_segments: 4,
                initial_segments: 1,
                visibility: Visibility::Visible,
                halt_when: vec![],
                milestones: vec![],
            },
            DirectorArcDef {
                id: "secret_plot".into(),
                title: "暗流".into(),
                owner_actor: Some("stranger".into()),
                max_segments: 4,
                initial_segments: 0,
                visibility: Visibility::Hidden,
                halt_when: vec![],
                milestones: vec![],
            },
        ],
        routines: vec![],
        max_ops_per_tick: 6,
    };
    let (world, chapter) = make_director_world(Some(director));
    let mut state = WorldState::initial(&world);
    state.apply(&Event::FieldLocked {
        target: LockTarget::Slot { entity: "gate".into(), slot: "警戒".into() },
    });
    let known = known_facts(&world, &[]);

    let ops = vec![
        DirectorAiOp::MoveActor {
            actor: "laochen".into(),
            to: "vault".into(),
            reason: "躲藏".into(),
            trace_at_origin: Some("脚印".into()),
        },
        DirectorAiOp::MoveActor {
            actor: "laochen".into(),
            to: "tavern".into(),
            reason: "避雨".into(),
            trace_at_origin: None,
        },
        DirectorAiOp::SetSlot {
            entity: "gate".into(),
            slot: "警戒".into(),
            value: "戒严".into(),
            actor: Some("stranger".into()),
            reason: "加强守备".into(),
        },
        DirectorAiOp::SetSlot {
            entity: "lamp".into(),
            slot: "状态".into(),
            value: "点亮".into(),
            actor: None,
            reason: "自动点亮".into(),
        },
        DirectorAiOp::EmitRumor {
            arc: "public_tide".into(),
            text: "听说编号七号闸口，午夜落锁。".into(),
            source: Some("路人".into()),
        },
        DirectorAiOp::EmitRumor {
            arc: "public_tide".into(),
            text: "码头的江水已经漫上第二级石阶。".into(),
            source: Some("渔民".into()),
        },
    ];

    let (events, audits) = apply_layer2_ops(
        &world,
        &state,
        &known,
        &[],
        &chapter.steps,
        None,
        "BEATS",
        6,
        &ops,
    );

    assert_eq!(audits[0].decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(audits[1].decision, DirectorDecision::Applied);
    assert_eq!(audits[2].decision, DirectorDecision::RejectedLocked);
    assert_eq!(audits[3].decision, DirectorDecision::RejectedSoftlock);
    assert_eq!(audits[4].decision, DirectorDecision::RejectedInvalid);
    assert_eq!(audits[5].decision, DirectorDecision::Applied);

    let moved_ev = events.iter().find_map(|ev| match ev {
        Event::OffscreenActorMoved { actor, trace_at_origin, .. } if actor == "laochen" => trace_at_origin.clone(),
        _ => None,
    });
    assert!(
        moved_ev.as_deref().is_some_and(|t| t.contains("酒馆")),
        "Layer 2 漏填关键人物留痕时必须由宿主自动补齐目的地线索，实际: {:?}",
        moved_ev
    );

    let status = director_status(&world, &state, &known, &events).unwrap();
    let arcs = status["arcs"].as_array().unwrap();
    assert_eq!(arcs.iter().find(|a| a["id"] == "public_tide").unwrap()["authorOnly"], false);
    assert_eq!(arcs.iter().find(|a| a["id"] == "secret_plot").unwrap()["authorOnly"], true);
    let (legacy_world, _) = make_director_world(None);
    assert!(director_status(&legacy_world, &WorldState::initial(&legacy_world), &known_facts(&legacy_world, &[]), &[]).is_none());
}

#[test]
fn layer2_ai_director_timeout_and_malformed_json_degrade_silently() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::Duration;

    use crate::llm::ResolvedModelConfig;
    use crate::services::world_model::director::run_layer2_ai_director_with_timeout;

    let director = DirectorDef {
        ai_enabled: true,
        cadence: DirectorCadence::default(),
        arcs: vec![DirectorArcDef {
            id: "public_tide".into(),
            title: "涨潮".into(),
            owner_actor: None,
            max_segments: 4,
            initial_segments: 0,
            visibility: Visibility::Visible,
            halt_when: vec![],
            milestones: vec![],
        }],
        routines: vec![],
        max_ops_per_tick: 2,
    };
    let (world, chapter) = make_director_world(Some(director));
    let state = WorldState::initial(&world);
    let known = known_facts(&world, &[]);

    let spawn_mock = |delay_ms: u64, body: &'static str| -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let _ = stream.read(&mut buf);
                if delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (format!("http://127.0.0.1:{}/v1", addr.port()), handle)
    };

    let mock_model = |endpoint: String| ResolvedModelConfig {
        name: "mock-director".into(),
        provider: Some("loopback".into()),
        api_url: endpoint,
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    // 1. 模拟模型卡死 3s，使用 2.5s 硬超时 -> <= 2.75s 静默降级为 TIMEOUT_SKIPPED，不阻断主回合
    let (slow_url, _slow_h) = spawn_mock(3_000, r#"{"choices":[{"message":{"content":"{\"ops\":[]}"}}]}"#);
    let t0 = Instant::now();
    let timeout_out = rt.block_on(run_layer2_ai_director_with_timeout(
        &mock_model(slow_url),
        Path::new("unused.key"),
        &world,
        &state,
        &known,
        &[],
        &chapter.steps,
        None,
        "BEATS",
        0,
        2_500,
    ));
    let waited = t0.elapsed().as_millis();
    assert!(waited <= 2_750, "2.5s 硬超时必须在 <=2.75s 内返回，实际 {waited}ms");
    assert!(timeout_out.events.is_empty());
    assert_eq!(timeout_out.audits.first().map(|a| a.decision), Some(DirectorDecision::TimeoutSkipped));

    // 2. 模拟返回畸形非 JSON 响应 -> 静默降级为 REJECTED_INVALID，0 报错
    let (bad_url, bad_h) = spawn_mock(0, r#"{"choices":[{"message":{"content":"这根本不是 JSON {{{{"}}]}"#);
    let bad_out = rt.block_on(run_layer2_ai_director_with_timeout(
        &mock_model(bad_url),
        Path::new("unused.key"),
        &world,
        &state,
        &known,
        &[],
        &chapter.steps,
        None,
        "BEATS",
        0,
        2_500,
    ));
    let _ = bad_h.join();
    assert!(bad_out.events.is_empty());
    assert_eq!(bad_out.audits.first().map(|a| a.decision), Some(DirectorDecision::RejectedInvalid));

    // 3. 模拟返回合法提案 -> 正常经沙箱通过并产出 DirectorArcAdvanced
    let (ok_url, ok_h) = spawn_mock(
        0,
        r#"{"choices":[{"message":{"content":"{\"ops\":[{\"type\":\"ADVANCE_ARC\",\"arc\":\"public_tide\",\"delta\":1,\"reason\":\"涨潮加快\"}]}"}}]}"#,
    );
    let ok_out = rt.block_on(run_layer2_ai_director_with_timeout(
        &mock_model(ok_url),
        Path::new("unused.key"),
        &world,
        &state,
        &known,
        &[],
        &chapter.steps,
        None,
        "BEATS",
        0,
        2_500,
    ));
    let _ = ok_h.join();
    assert!(ok_out.events.iter().any(|ev| matches!(ev, Event::DirectorArcAdvanced { arc, to: 1, .. } if arc == "public_tide")));
    assert_eq!(ok_out.audits.first().map(|a| a.decision), Some(DirectorDecision::Applied));
}
