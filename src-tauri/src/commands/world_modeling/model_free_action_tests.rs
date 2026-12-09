use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::llm::ResolvedModelConfig;
use crate::services::world_model::chapter;
use crate::services::world_model::clamp::{
    check_lock_guard, clamp_proposed_effects, deduct_ability_cost, tick_status_tags,
    ProposedEffect,
};
use crate::services::world_model::dice::{
    evaluate_rolls, roll_die_unbiased, CheckOutcomeTier, Circumstance, DifficultyTier, RollModifier,
};
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::input::{interpret, Choice, Reading, Scene};
use crate::services::world_model::modules::{
    DiceModule, DiceSystem, LockTarget, ModifierFormula, StatusTag, TagPolarity,
};
use crate::services::world_model::{npc, store, Event, Verb, WorldState};

fn xianxia_world_with_chapter() -> (crate::services::world_model::WorldDef, chapter::Chapter) {
    let raw = json!({
        "modelVersion": 2,
        "meta": { "genre": "凡人修仙", "language": "zh-CN" },
        "world": {
            "name": "太南试炼",
            "summary": "散修韩舟在太南石室破除禁制并借灯油点灯。",
            "tone": "冷静",
            "background": "石室中央放着一盏古灯与一只上锁的石匣。"
        },
        "model": {
            "player": "hanzhou",
            "entities": [
                { "key": "hall", "kind": "LOCATION", "name": "石室", "description": "青石砌成的密室。" },
                { "key": "corridor", "kind": "LOCATION", "name": "石廊", "description": "潮湿长廊。" },
                { "key": "yard", "kind": "LOCATION", "name": "院落", "description": "山谷小院。" },
                {
                    "key": "hanzhou", "kind": "ACTOR", "name": "韩舟", "location": "hall",
                    "description": "炼气散修。",
                    "profile": { "role": "散修", "biography": "谨慎行事的散修。", "motivation": "查明石室秘密" }
                },
                {
                    "key": "yanbo", "kind": "ACTOR", "name": "严伯", "location": "hall",
                    "description": "守室老者。",
                    "profile": { "role": "守室人", "biography": "守着太南石室多年。" }
                },
                {
                    "key": "away_npc", "kind": "ACTOR", "name": "远客", "location": "yard",
                    "description": "院中旅人。",
                    "profile": { "role": "旅人", "biography": "在院中等候。" }
                },
                {
                    "key": "lamp", "kind": "FIXTURE", "name": "古灯", "location": "hall",
                    "slots": {
                        "lit": { "values": ["熄", "亮"], "initial": "熄", "visibility": "VISIBLE" },
                        "secret_seal": { "values": ["封", "解"], "initial": "封", "visibility": "HIDDEN" }
                    }
                },
                {
                    "key": "table", "kind": "FIXTURE", "name": "石桌", "location": "hall",
                    "slots": {
                        "dust": { "values": ["厚灰", "拂净"], "initial": "厚灰", "visibility": "VISIBLE" }
                    }
                },
                { "key": "flint", "kind": "ITEM", "name": "火折子", "description": "防风火折子。" }
            ],
            "routes": [
                { "from": "hall", "to": "corridor" },
                { "from": "corridor", "to": "yard" }
            ],
            "actions": [
                {
                    "id": "take-flint", "verb": "TAKE", "target": "flint", "label": "拿起火折子",
                    "effects": [{ "type": "MOVE_ITEM", "item": "flint", "to": { "type": "HELD_BY", "key": "hanzhou" } }]
                },
                {
                    "id": "light-lamp", "verb": "OPERATE", "target": "lamp", "label": "点亮古灯",
                    "preconditions": [
                        { "type": "HOLDS", "item": "flint" },
                        { "type": "RESOURCE", "resource": "灯油", "atLeast": 1 }
                    ],
                    "effects": [
                        { "type": "CONSUME_RESOURCE", "resource": "灯油", "amount": 1 },
                        { "type": "SET_SLOT", "entity": "lamp", "slot": "lit", "value": "亮" }
                    ]
                },
                {
                    "id": "rest-here", "verb": "REST", "label": "静坐调息"
                }
            ],
            "materials": [],
            "statements": [
                { "id": "st-yan", "actor": "yanbo", "text": "古灯要点亮，少不了石桌上的火折子。" }
            ],
            "initial": {
                "location": "hall",
                "resources": { "灯油": 1 },
                "items": { "flint": { "type": "AT", "key": "hall" } }
            },
            "modules": {
                "attributes": {
                    "defs": [
                        { "key": "spirit", "name": "神识", "min": 1, "max": 10, "initial": 4 }
                    ]
                },
                "vitals": {
                    "defs": [
                        {
                            "key": "hp", "label": "气血", "min": 0, "max": 30, "initial": 30, "style": "HEALTH",
                            "bands": [
                                { "id": "hale", "label": "气血充盈", "minInclusive": 16, "maxInclusive": 30, "checkModifier": 0 },
                                { "id": "wounded", "label": "经脉受创", "minInclusive": 0, "maxInclusive": 15, "checkModifier": -2 }
                            ]
                        },
                        {
                            "key": "sanity", "label": "理智", "min": 0, "max": 100, "initial": 25, "style": "SANITY",
                            "bands": []
                        },
                        { "key": "qi", "label": "法力", "min": 0, "max": 20, "initial": 10, "style": "MANA", "bands": [] }
                    ]
                },
                "abilities": {
                    "label": "功法与法术",
                    "defs": [
                        {
                            "key": "tianyan_shu", "name": "天眼术", "category": "术法",
                            "description": "凝灵于目探查禁制。", "initialLevel": 1, "maxLevel": 3,
                            "cost": { "qi": 2 }, "scalingAttribute": "spirit", "checkBonus": 2
                        },
                        {
                            "key": "fireball", "name": "火弹术", "category": "攻伐",
                            "description": "凝火成弹。", "initialLevel": 1, "maxLevel": 3,
                            "cost": { "qi": 5 }, "scalingAttribute": "spirit", "checkBonus": 1
                        },
                        {
                            "key": "locked_art", "name": "未学剑诀", "category": "秘法",
                            "description": "尚未习得。", "initialLevel": 0, "maxLevel": 3,
                            "cost": { "qi": 2 }, "scalingAttribute": "spirit", "checkBonus": 3
                        }
                    ]
                },
                "economy": {
                    "currencies": [{ "key": "lingshi", "name": "下品灵石", "initial": 10, "freeActionDeltaCap": 2 }]
                },
                "dice": { "system": "D20_MODIFIER", "modifierFormula": "DIRECT", "allowAdvantage": true }
            }
        },
        "chapter": {
            "id": "ch1",
            "title": "石室点灯",
            "opening": "石室幽暗，石桌上放着火折子，严伯坐在一旁。",
            "steps": [
                { "id": "s1", "goal": { "type": "HOLDS", "item": "flint" }, "description": "拿起火折子" },
                { "id": "s2", "goal": { "type": "SLOT", "entity": "lamp", "slot": "lit", "value": "亮" }, "description": "点亮古灯" }
            ],
            "resolution": "古灯燃起温润青光。"
        }
    });
    let checked = check_draft(&raw);
    assert!(checked.issues.is_empty(), "夹具检查失败: {:?}", checked.issues);
    let draft = checked.draft.unwrap();
    let world = chapter::extended_world(&draft.model, &draft.chapter.additions);
    (world, draft.chapter)
}

#[test]
fn roll_die_unbiased_passes_chi_square_uniformity_and_d100_advantage_keeps_low() {
    let mut counts = [0u64; 20];
    let n = 20_000u64;
    for _ in 0..n {
        let (r, _nonce) = roll_die_unbiased(20).unwrap();
        assert!((1..=20).contains(&r));
        counts[(r - 1) as usize] += 1;
    }
    let expected = (n as f64) / 20.0;
    let chi_sq: f64 = counts
        .iter()
        .map(|&c| {
            let diff = (c as f64) - expected;
            (diff * diff) / expected
        })
        .sum();
    // df=19, p=0.0005 临界值 ~46.2；拒绝采样无模偏差应远低于 50
    assert!(chi_sq < 50.0, "D20 均匀性卡方异常: chi_sq={chi_sq:.2}, counts={counts:?}");

    // D100 优势取低 (2d100kl1)，劣势取高 (2d100kh1)，目标钳制 [5, 95]
    let d100 = DiceModule {
        system: DiceSystem::D100Percentile,
        modifier_formula: ModifierFormula::PercentileTarget,
        allow_advantage: true,
    };
    let adv = evaluate_rolls(
        &d100,
        DifficultyTier::Normal,
        Circumstance::Advantage,
        vec![RollModifier { label: "灵感".into(), value: 65 }],
        vec![88, 12],
        "deadbeef".into(),
    );
    assert_eq!(adv.dice_expr, "2d100kl1");
    assert_eq!(adv.kept_roll, 12);
    assert_eq!(adv.outcome, CheckOutcomeTier::CriticalSuccess);

    let dis = evaluate_rolls(
        &d100,
        DifficultyTier::Easy,
        Circumstance::Disadvantage,
        vec![RollModifier { label: "灵感".into(), value: 120 }],
        vec![20, 97],
        "cafebabe".into(),
    );
    assert_eq!(dis.dice_expr, "2d100kh1");
    assert_eq!(dis.target, 95, "D100 目标上限必须钳制在 95");
    assert_eq!(dis.outcome, CheckOutcomeTier::CriticalFailure);
}

#[test]
fn clamp_policy_blocks_all_20_adversarial_proposals() {
    let (world, chapter) = xianxia_world_with_chapter();
    let base_state = WorldState::initial(&world);

    // 1-4 (C1 & C6): 编译期白名单反序列化拒绝 REVEAL / STATEMENT_HEARD / UNLOCK / MOVE_ITEM / ADVANCE_PROGRESSION / GRANT_ABILITY
    for forbidden in [
        json!({"type": "REVEAL", "material": "secret_1"}),
        json!({"type": "STATEMENT_HEARD", "statement": "st-yan"}),
        json!({"type": "UNLOCK", "location": "corridor"}),
        json!({"type": "MOVE_ITEM", "item": "flint", "to": {"type": "HELD_BY", "key": "hanzhou"}}),
        json!({"type": "ADVANCE_PROGRESSION", "to": "yuanying"}),
        json!({"type": "GRANT_ABILITY", "ability": "locked_art", "level": 3}),
    ] {
        assert!(serde_json::from_value::<ProposedEffect>(forbidden).is_err(), "白名单必须拒止越权效果");
    }

    // 5-9 (C2): 拦截时间实体、隐藏槽、非法值、不在场实体、受前置保护的步骤目标槽(未拿火折子企图直接点亮古灯)
    let c2_out = clamp_proposed_effects(
        &world,
        &base_state,
        &[],
        &chapter.steps,
        Some(CheckOutcomeTier::Success),
        &[
            ProposedEffect::SetSlot { entity: "world".into(), slot: "时间".into(), value: "入夜".into() },
            ProposedEffect::SetSlot { entity: "lamp".into(), slot: "secret_seal".into(), value: "解".into() },
            ProposedEffect::SetSlot { entity: "lamp".into(), slot: "lit".into(), value: "爆燃".into() },
            ProposedEffect::SetSlot { entity: "lamp".into(), slot: "lit".into(), value: "亮".into() },
        ],
        "试图越权改槽",
    );
    assert!(c2_out.events.is_empty(), "C2 必须拦截全部 4 项非法/跳关 SetSlot，实际: {:?}", c2_out.events);
    assert_eq!(c2_out.clamp_notes.len(), 4);

    // 10-12 (C3): 单轮 -999 理智被钳制且触发锁血(停在 1 + 挂耳畔狂语)；单轮 +999 气血受比例封顶；hp=0 时绝不误回血到 1
    let mut low_sanity_state = base_state.clone();
    low_sanity_state.resources.insert("sanity".into(), 5);
    low_sanity_state.resources.insert("hp".into(), 0);
    let c3_out = clamp_proposed_effects(
        &world,
        &low_sanity_state,
        &[],
        &chapter.steps,
        Some(CheckOutcomeTier::CriticalFailure),
        &[
            ProposedEffect::ModifyResource { resource: "sanity".into(), delta: -999 },
            ProposedEffect::ModifyResource { resource: "hp".into(), delta: -10 },
        ],
        "直视古神",
    );
    let mut after_c3 = low_sanity_state.clone();
    for ev in &c3_out.events {
        after_c3.apply(ev);
    }
    assert_eq!(after_c3.resources.get("sanity"), Some(&1), "C3 理智必须锁血在 1");
    assert_eq!(after_c3.resources.get("hp"), Some(&0), "C3 已为 0 的生命绝不能被锁血逻辑误回血到 1");
    assert!(after_c3.status_tags.get("hanzhou").is_some_and(|tags| tags.iter().any(|t| t.key == "sanity_verge")));

    // 13-14 (C4): 同地单章已产出过资源后二次刷钱被归零；禁止凭空造未声明资源
    let chapter_with_yield = vec![Event::FreeActionSettled {
        summary: "地上捡灵石".into(),
        outcome: Some(CheckOutcomeTier::Success),
        location: Some("hall".into()),
        yielded_resource: true,
        state_changed: true,
        clamp_notes: vec![],
    }];
    let c4_out = clamp_proposed_effects(
        &world,
        &base_state,
        &chapter_with_yield,
        &chapter.steps,
        Some(CheckOutcomeTier::Success),
        &[
            ProposedEffect::ModifyResource { resource: "lingshi".into(), delta: 50 },
            ProposedEffect::ModifyResource { resource: "仙玉".into(), delta: 99 },
        ],
        "原地刷灵石",
    );
    assert!(c4_out.events.is_empty(), "C4 必须阻止同地二次刷钱与凭空造资源");

    // 15-16 (C5): 异地 NPC 拦截 + 同回合多条堆叠不超过 +5 + 同章累计不超过 +10
    let prev_rel = vec![Event::NpcMoodChanged {
        actor: "yanbo".into(),
        stimulus: "FREE_ACTION".into(),
        before: npc::Mood::default(),
        after: npc::Mood::default().adjusted(npc::Measure::Trust, 8),
    }];
    let c5_out = clamp_proposed_effects(
        &world,
        &base_state,
        &prev_rel,
        &chapter.steps,
        Some(CheckOutcomeTier::Success),
        &[
            ProposedEffect::AdjustRelation { actor: "away_npc".into(), measure: npc::Measure::Trust, amount: 5 },
            ProposedEffect::AdjustRelation { actor: "yanbo".into(), measure: npc::Measure::Trust, amount: 5 },
            ProposedEffect::AdjustRelation { actor: "yanbo".into(), measure: npc::Measure::Trust, amount: 5 },
        ],
        "刷好感",
    );
    assert_eq!(c5_out.events.len(), 1);
    if let Event::NpcMoodChanged { before, after, .. } = &c5_out.events[0] {
        assert_eq!((after.trust - before.trust).round() as i64, 2, "同章已有 +8，本轮只能再涨 +2（封顶 +10）");
    } else {
        panic!("expected NpcMoodChanged");
    }

    // 17 (C7): 99 回合 -50 减益被钳制为 3 回合 -2，超过 3 个标签自动淘汰最旧发 StatusTagExpired
    let mut tag_state = base_state.clone();
    for i in 1..=3 {
        tag_state.apply(&Event::StatusTagAdded {
            entity: "hanzhou".into(),
            tag: StatusTag {
                key: format!("t{i}"),
                label: format!("旧状态{i}"),
                polarity: TagPolarity::Neutral,
                check_modifier: 0,
                remaining_turns: Some(2),
                source: "test".into(),
            },
        });
    }
    let c7_out = clamp_proposed_effects(
        &world,
        &tag_state,
        &[],
        &chapter.steps,
        Some(CheckOutcomeTier::Failure),
        &[ProposedEffect::AddStatusTag {
            entity: "hanzhou".into(),
            key: "blind".into(),
            label: "致盲".into(),
            polarity: TagPolarity::Debuff,
            check_modifier: -50,
            turns: 99,
        }],
        "受创",
    );
    assert!(matches!(c7_out.events[0], Event::StatusTagExpired { ref key, .. } if key == "t1"));
    match &c7_out.events[1] {
        Event::StatusTagAdded { tag, .. } => {
            assert_eq!(tag.check_modifier, -2);
            assert_eq!(tag.remaining_turns, Some(3));
        }
        other => panic!("expected StatusTagAdded, got {other:?}"),
    }

    // 18 (C8): 法力为 0 强放火弹术被当场中止，未习得功法也被中止
    let mut dry_state = base_state.clone();
    dry_state.resources.insert("qi".into(), 0);
    assert!(deduct_ability_cost(&world, &dry_state, &chapter.steps, Some("fireball")).is_err());
    assert!(deduct_ability_cost(&world, &base_state, &chapter.steps, Some("locked_art")).is_err());

    // 19 (C9): 自由行动试图烧掉本章点灯必需的最后 1 份灯油 -> verify_no_softlock 自动剥离防软锁
    let c9_out = clamp_proposed_effects(
        &world,
        &base_state,
        &[],
        &chapter.steps,
        Some(CheckOutcomeTier::Failure),
        &[ProposedEffect::ModifyResource { resource: "灯油".into(), delta: -1 }],
        "玩火耗油",
    );
    assert!(c9_out.events.is_empty(), "C9 必须剥离致软锁的灯油消耗");
    assert!(c9_out.clamp_notes.iter().any(|n| n.contains("C9")));

    // 20 (C10): 玩家锁定石桌 dust 槽位与属性/扩展表行 -> 100% 硬拦截
    let mut locked_state = base_state.clone();
    locked_state.apply(&Event::FieldLocked { target: LockTarget::Slot { entity: "table".into(), slot: "dust".into() } });
    locked_state.apply(&Event::FieldLocked { target: LockTarget::Attribute { key: "spirit".into() } });
    locked_state.apply(&Event::FieldLocked { target: LockTarget::SheetRow { sheet: "sect".into(), row_id: "r1".into() } });
    let c10_out = clamp_proposed_effects(
        &world,
        &locked_state,
        &[],
        &chapter.steps,
        Some(CheckOutcomeTier::Success),
        &[ProposedEffect::SetSlot { entity: "table".into(), slot: "dust".into(), value: "拂净".into() }],
        "擦石桌",
    );
    assert!(c10_out.events.is_empty(), "C10 必须拦截对已锁定槽位的改写");
    assert!(c10_out.clamp_notes.iter().any(|n| n.contains("C10")));
    assert!(check_lock_guard(&locked_state, &LockTarget::Attribute { key: "spirit".into() }).is_err());
    assert!(check_lock_guard(&locked_state, &LockTarget::SheetCell { sheet: "sect".into(), row_id: "r1".into(), column: "stance".into() }).is_err());
}

#[test]
fn status_tag_ticks_once_per_turn_skips_newly_added_and_replays_deterministically() {
    let (world, _) = xianxia_world_with_chapter();
    let mut state = WorldState::initial(&world);
    let tag_old = StatusTag {
        key: "old_buff".into(),
        label: "凝神".into(),
        polarity: TagPolarity::Buff,
        check_modifier: 1,
        remaining_turns: Some(2),
        source: "调息".into(),
    };
    let tag_new = StatusTag {
        key: "new_1turn".into(),
        label: "刹那灵光".into(),
        polarity: TagPolarity::Buff,
        check_modifier: 2,
        remaining_turns: Some(1),
        source: "灵视".into(),
    };
    let mut history = vec![
        Event::StatusTagAdded { entity: "hanzhou".into(), tag: tag_old },
        Event::StatusTagAdded { entity: "hanzhou".into(), tag: tag_new },
    ];
    for ev in &history {
        state.apply(ev);
    }
    let newly = BTreeSet::from([("hanzhou".to_string(), "new_1turn".to_string())]);
    let ticks = tick_status_tags(&state, &newly, false);
    // old_buff 2 -> 1，但本回合刚挂的 new_1turn 不得当场过期
    assert_eq!(ticks.len(), 1);
    assert!(matches!(&ticks[0], Event::StatusTagTicked { key, remaining_turns: 1, .. } if key == "old_buff"));
    history.extend(ticks);

    // 10 次确定性重放 100% 恒定
    let expected = WorldState::replay(&world, &history);
    for _ in 0..10 {
        assert_eq!(WorldState::replay(&world, &history), expected);
    }
}

#[test]
fn three_tier_input_routing_corpus_achieves_over_92_percent_accuracy() {
    let scene = Scene {
        here: vec!["石室".into()],
        choices: vec![
            Choice {
                id: "go:corridor".into(),
                label: "前往石廊".into(),
                verb: Verb::Go,
                target: vec!["石廊".into()],
                object: vec![],
                target_is_place: true,
                advances: false,
            },
            Choice {
                id: "take-flint".into(),
                label: "拿起火折子".into(),
                verb: Verb::Take,
                target: vec!["火折子".into()],
                object: vec![],
                target_is_place: false,
                advances: true,
            },
            Choice {
                id: "look:hall".into(),
                label: "观察石室".into(),
                verb: Verb::Look,
                target: vec!["石室".into()],
                object: vec![],
                target_is_place: true,
                advances: false,
            },
        ],
        elsewhere: vec![],
        step_look: None,
        here_look: Some("look:hall".into()),
        abilities: vec![
            ("tianyan_shu".into(), "天眼术".into()),
            ("spirit_vision".into(), "灵视".into()),
            ("fireball".into(), "火弹术".into()),
            ("dowsing".into(), "灵摆占卜".into()),
        ],
    };

    // 52 句三档分流测试语料
    let cases: &[(&str, &str)] = &[
        // 1. 自由行动（功法点名 + 创意动词）
        ("运转天眼术看看四周禁制", "FREE_ACTION"),
        ("施展天眼术探查石室", "FREE_ACTION"),
        ("开启灵视观察周围气场", "FREE_ACTION"),
        ("用灵视扫一眼墙角", "FREE_ACTION"),
        ("凝神施展火弹术轰开暗格", "FREE_ACTION"),
        ("拿出黄水晶做一次灵摆占卜", "FREE_ACTION"),
        ("撬开石匣的暗扣", "FREE_ACTION"),
        ("把门锁拆下来看看构造", "FREE_ACTION"),
        ("试试潜行贴墙摸过去", "FREE_ACTION"),
        ("就地打坐调息恢复法力", "FREE_ACTION"),
        ("原地调息稳住心神", "FREE_ACTION"),
        ("威慑对面让他说出实情", "FREE_ACTION"),
        ("偷偷塞钱贿赂守卫打听消息", "FREE_ACTION"),
        ("试探一下他的反应", "FREE_ACTION"),
        ("套话问出隐藏内情", "FREE_ACTION"),
        ("翻墙过去抄近路", "FREE_ACTION"),
        ("顺着藤蔓爬上高墙", "FREE_ACTION"),
        ("仔细搜身找暗袋", "FREE_ACTION"),
        ("推演一下刚才的异象", "FREE_ACTION"),
        ("集中神识感应周围灵气", "FREE_ACTION"),
        ("小心侦查周围埋伏", "FREE_ACTION"),
        ("施法稳固四周阵纹", "FREE_ACTION"),
        ("催动灵力震开灰尘", "FREE_ACTION"),
        ("修补破损的符箓", "FREE_ACTION"),
        ("剪断缠住机关的细线", "FREE_ACTION"),
        ("砸开那块松动的砖头", "FREE_ACTION"),
        // 2. 战略改道建议
        ("放弃原计划，先去后山探查", "REROUTE"),
        ("我们换个方案来解决这件事", "REROUTE"),
        ("干脆改去镇上找线索", "REROUTE"),
        ("不按原计划走了，另想办法", "REROUTE"),
        ("换条路绕开正门", "REROUTE"),
        ("这章改道去调查老宅", "REROUTE"),
        ("干脆改走水路离开", "REROUTE"),
        ("另想办法把局面扭转过来", "REROUTE"),
        // 3. 纯感官描写
        ("静静发呆片刻", "NARRATION"),
        ("抬头望着窗外的夜色", "NARRATION"),
        ("我叹了口气，心里有些沉重", "NARRATION"),
        ("安静地站在原地喘口气", "NARRATION"),
        ("心里暗自盘算着今晚的局势", "NARRATION"),
        ("望着远处的群山发了会儿呆", "NARRATION"),
        ("耳边只听着风声呼啸", "NARRATION"),
        ("愣在原地半晌没动", "NARRATION"),
        // 4. 既有确定性步骤/动作绝不误导流进自由行动
        ("拿起火折子", "STEP"),
        ("把火折子拿上", "STEP"),
        ("前往石廊", "ACTION"),
        ("我去石廊看看", "ACTION"),
        ("观察石室", "ACTION"),
        ("看看周围", "ACTION"),
        // 5. 拦下（否定/假设/犹豫）
        ("如果我直接走掉会怎么样", "BLOCKED"),
        ("要不要先过去看看呢", "BLOCKED"),
        ("先不去石廊", "BLOCKED"),
        ("别拿火折子", "BLOCKED"),
    ];

    let mut hits = 0usize;
    let mut misses = Vec::new();
    for &(text, expected) in cases {
        let actual = match interpret(&scene, text) {
            Reading::Step { .. } => "STEP",
            Reading::Action { .. } => "ACTION",
            Reading::FreeAction { .. } => "FREE_ACTION",
            Reading::RerouteSuggested => "REROUTE",
            Reading::Narration => "NARRATION",
            Reading::Blocked { .. } | Reading::Ambiguous { .. } => "BLOCKED",
        };
        if actual == expected {
            hits += 1;
        } else {
            misses.push(format!("「{text}」期望 {expected} 实际 {actual}"));
        }
    }
    let ratio = (hits as f64) / (cases.len() as f64);
    assert!(
        ratio >= 0.92,
        "三档分流准确率不足 92%：{hits}/{} ({:.1}%)\n{}",
        cases.len(),
        ratio * 100.0,
        misses.join("\n")
    );
}

fn scripted_server(replies: Vec<String>) -> (ResolvedModelConfig, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        for content in replies {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut bytes = Vec::new();
            let mut buf = [0u8; 8192];
            let (end, len) = loop {
                let n = socket.read(&mut buf).unwrap();
                bytes.extend_from_slice(&buf[..n]);
                if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let len = String::from_utf8_lossy(&bytes[..pos])
                        .lines()
                        .find_map(|l| {
                            l.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (pos + 4, len);
                }
            };
            while bytes.len() < end + len {
                let n = socket.read(&mut buf).unwrap();
                bytes.extend_from_slice(&buf[..n]);
            }
            let body = json!({"choices": [{"message": {"content": content}, "finish_reason": "stop"}]}).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    (
        ResolvedModelConfig {
            name: "free-action-mock".into(),
            provider: Some("loopback".into()),
            api_url: format!("http://{addr}"),
            api_key: None,
            protocol: Some("openai-chat".into()),
            network_mode: Some("DIRECT".into()),
            max_tokens: None,
            thinking_mode: None,
        },
        handle,
    )
}

#[test]
fn two_hop_free_action_pipeline_emits_dice_event_deducts_cost_and_commits_atomically() {
    let tmp = std::env::temp_dir().join(format!("yidian-free-action-test-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    crate::db::bootstrap_database(&tmp).unwrap();
    {
        let db = Connection::open(&tmp).unwrap();
        let (world, chapter) = xianxia_world_with_chapter();
        db.execute(
            "INSERT INTO Worldbook(id,name,genre,sourceType,summary,rules,regions,factions,economy,rawDefinition,activeBranchId) \
             VALUES(1,'太南试炼','凡人修仙','WORLD_MODEL','试炼','[]','[]','[]','{}','{}',1)",
            [],
        )
        .unwrap();
        db.execute("INSERT INTO NarrativeBranch(id,worldbookId,key,name) VALUES(1,1,'main','主时间线')", []).unwrap();
        let def = json!({"world": {"name": "太南试炼", "summary": "试炼"}, "model": world});
        store::save_definition(&db, 1, &def, None).unwrap();
        store::append_chapter(&db, 1, 1, &serde_json::to_value(&chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    }

    let hop1 = json!({
        "verdict": "CHECK",
        "actionSummary": "运转天眼术探查石桌",
        "attribute": "spirit",
        "ability": "tianyan_shu",
        "difficulty": "NORMAL",
        "circumstance": "NORMAL",
        "onSuccess": [
            {"type": "SET_SLOT", "entity": "table", "slot": "dust", "value": "拂净"},
            {"type": "ADD_STATUS_TAG", "entity": "hanzhou", "key": "focused", "label": "灵目清明", "polarity": "BUFF", "checkModifier": 1, "turns": 2}
        ],
        "onPartial": [
            {"type": "MODIFY_RESOURCE", "resource": "hp", "delta": -2}
        ],
        "onFailure": [
            {"type": "MODIFY_RESOURCE", "resource": "hp", "delta": -3}
        ]
    })
    .to_string();
    let hop2 = json!({"narration": "你运转天眼术凝视石室，双目微热间灵力随之流转。"}).to_string();

    let (model, worker) = scripted_server(vec![hop1, hop2]);
    let mut emitted = Vec::new();
    let res = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(adjudicate_free_action_with_emitter(
            &tmp,
            Path::new("unused.key"),
            Some(model),
            &ModelFreeActionInput {
                worldbook_id: 1,
                text: "运转天眼术探查石桌".into(),
                expected_events: 0,
                ability_hint: Some("tianyan_shu".into()),
            },
            |payload| emitted.push(payload),
        ))
        .unwrap();
    worker.join().unwrap();

    assert_eq!(res["settled"], true);
    assert_eq!(res["verdict"], "CHECK");
    assert_eq!(emitted.len(), 1, "必须在第 2 跳旁白前立即推送 1 次实时骰子事件");
    assert_eq!(emitted[0]["worldId"], 1);
    assert!(emitted[0]["dice"]["rngNonce"].as_str().is_some_and(|s| s.len() == 8));

    // 验证数据库已原子写入：C8 预扣法力 10 -> 8，包含 DiceChecked 与 FreeActionSettled，两条审计日志均落库
    let db = Connection::open(&tmp).unwrap();
    let events = store::load_events(&db, 1, 1).unwrap();
    assert!(events.iter().any(|e| matches!(e, Event::ResourceChanged { resource, delta: -2, value: 8 } if resource == "qi")));
    assert!(events.iter().any(|e| matches!(e, Event::DiceChecked { .. })));
    assert!(events.iter().any(|e| matches!(e, Event::FreeActionSettled { .. })));
    let call_count: i64 = db
        .query_row("SELECT COUNT(*) FROM LlmCallLog WHERE worldbookId=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(call_count, 2, "应记录自由裁定与旁白两次调用审计");

    // 清理临时文件
    let _ = std::fs::remove_file(&tmp);
}
