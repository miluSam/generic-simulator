use serde_json::json;

use crate::commands::world_modeling::model_play::{
    load, toggle_field_lock_with_conn, view, ModelToggleFieldLockInput,
};
use crate::services::world_model::chapter::{self, Chapter};
use crate::services::world_model::continuation::check_chapter;
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::engine::{execute, WorldState};
use crate::services::world_model::known::known_facts;
use crate::services::world_model::modules::LockTarget;
use crate::services::world_model::play::{act, result_lines};
use crate::services::world_model::store;
use crate::services::world_model::{Condition, Event};

fn xianxia_draft() -> serde_json::Value {
    json!({
        "modelVersion": 2,
        "meta": { "genre": "凡人修仙", "language": "zh-CN" },
        "world": {
            "name": "太南谷散修",
            "summary": "散修韩舟在太南谷求得筑基丹、破境筑基。",
            "tone": "冷静克制",
            "background": "太南谷散修云集，唯有拿到筑基丹方可冲关筑基。"
        },
        "model": {
            "player": "hanzhou",
            "entities": [
                { "key": "valley", "kind": "LOCATION", "name": "太南小会", "description": "散修摆摊易物的青石长街。" },
                { "key": "cave", "kind": "LOCATION", "name": "清修洞府", "description": "聚灵阵环绕的简陋石室。" },
                {
                    "key": "hanzhou", "kind": "ACTOR", "name": "韩舟", "location": "valley",
                    "description": "炼气七层散修。",
                    "profile": { "role": "散修", "biography": "寒门出身，靠稳健行事踏入仙途。", "motivation": "冲关筑基" }
                },
                {
                    "key": "vendor", "kind": "ACTOR", "name": "万宝摊主", "location": "valley",
                    "description": "眼光毒辣的老散修。",
                    "profile": { "role": "摊主", "biography": "常年倒卖丹药灵草。" }
                },
                { "key": "zhuji_pill", "kind": "ITEM", "name": "筑基丹", "description": "碧玉瓶中温润的筑基灵丹。" }
            ],
            "routes": [
                { "from": "valley", "to": "cave" }
            ],
            "actions": [
                {
                    "id": "buy-pill", "verb": "TAKE", "target": "zhuji_pill", "label": "以灵石换取筑基丹",
                    "preconditions": [
                        { "type": "AT", "location": "valley" },
                        { "type": "RESOURCE", "resource": "lingshi", "atLeast": 10 }
                    ],
                    "effects": [
                        { "type": "CONSUME_RESOURCE", "resource": "lingshi", "amount": 10 },
                        { "type": "MOVE_ITEM", "item": "zhuji_pill", "to": { "type": "HELD_BY", "key": "hanzhou" } }
                    ]
                },
                {
                    "id": "breakthrough-zhuji", "verb": "REST", "label": "服丹冲关筑基",
                    "preconditions": [
                        { "type": "AT", "location": "cave" },
                        { "type": "HOLDS", "item": "zhuji_pill" }
                    ],
                    "effects": [
                        { "type": "ADVANCE_PROGRESSION", "to": "zhuji_1" },
                        { "type": "CONSUME_ITEM", "item": "zhuji_pill" },
                        { "type": "RESTORE_RESOURCE", "resource": "qi", "amount": 30 }
                    ]
                },
                {
                    "id": "trial-backlash", "verb": "WAIT", "label": "强行试剑受反噬",
                    "effects": [
                        { "type": "DAMAGE_VITAL", "vital": "hp", "amount": 40 }
                    ]
                }
            ],
            "materials": [],
            "statements": [
                { "id": "st-vendor", "actor": "vendor", "text": "十块下品灵石，这枚筑基丹便归道友。" }
            ],
            "initial": {
                "location": "valley",
                "resources": {},
                "items": {
                    "zhuji_pill": { "type": "HELD_BY", "key": "vendor" }
                }
            },
            "modules": {
                "attributes": {
                    "defs": [
                        { "key": "bone", "name": "根骨", "min": 1, "max": 10, "initial": 3 },
                        { "key": "spirit", "name": "神识", "min": 1, "max": 10, "initial": 4 }
                    ]
                },
                "vitals": {
                    "defs": [
                        {
                            "key": "hp", "label": "气血", "min": 0, "max": 30, "initial": 30, "style": "HEALTH",
                            "bands": [
                                { "id": "hale", "label": "气血充盈", "minInclusive": 16, "maxInclusive": 999, "checkModifier": 0 },
                                { "id": "wounded", "label": "经脉受创", "minInclusive": 6, "maxInclusive": 15, "checkModifier": -2 },
                                { "id": "dying", "label": "重伤濒危", "minInclusive": 0, "maxInclusive": 5, "checkModifier": -4 }
                            ]
                        },
                        {
                            "key": "qi", "label": "法力", "min": 0, "max": 20, "initial": 20, "style": "MANA",
                            "bands": [
                                { "id": "abundant", "label": "丹田充沛", "minInclusive": 6, "maxInclusive": 999, "checkModifier": 0 },
                                { "id": "depleted", "label": "灵力枯竭", "minInclusive": 0, "maxInclusive": 5, "checkModifier": -2 }
                            ]
                        }
                    ]
                },
                "progression": {
                    "label": "修真境界",
                    "initial": "lianqi_7",
                    "tiers": [
                        { "key": "lianqi_7", "name": "炼气七层", "rank": 7 },
                        {
                            "key": "zhuji_1", "name": "筑基初期", "rank": 10,
                            "breakthroughRequires": [{ "type": "HOLDS", "item": "zhuji_pill" }],
                            "attributeBonuses": { "spirit": 5, "bone": 3 },
                            "vitalMaxBonuses": { "qi": 20, "hp": 10 }
                        }
                    ]
                },
                "abilities": {
                    "label": "功法与法术",
                    "defs": [
                        {
                            "key": "changchun_gong", "name": "长春功", "category": "主修功法",
                            "description": "木属性基础养气口诀。", "initialLevel": 3, "maxLevel": 13,
                            "scalingAttribute": "bone", "checkBonus": 1
                        },
                        {
                            "key": "secret_sword", "name": "青竹蜂云剑诀", "category": "剑诀",
                            "description": "尚未习得的秘传剑诀。", "initialLevel": 0, "maxLevel": 3,
                            "cost": { "qi": 4 }, "scalingAttribute": "spirit", "checkBonus": 3
                        }
                    ]
                },
                "economy": {
                    "currencies": [
                        { "key": "lingshi", "name": "下品灵石", "initial": 12, "freeActionDeltaCap": 2 }
                    ]
                },
                "dice": { "system": "D20_MODIFIER", "modifierFormula": "DIRECT", "allowAdvantage": true },
                "sheets": {
                    "defs": [
                        {
                            "key": "sect_ledger",
                            "title": "宗门恩怨录",
                            "visibility": "VISIBLE",
                            "columns": [
                                { "key": "sect", "label": "宗门", "kind": "TEXT" },
                                { "key": "stance", "label": "立场", "kind": "ENUM", "options": ["友善", "中立", "敌对"] }
                            ],
                            "initialRows": [
                                { "id": "yellow_maple", "cells": { "sect": "黄枫谷", "stance": "中立" } }
                            ]
                        },
                        {
                            "key": "hidden_conspiracy",
                            "title": "魔道密档",
                            "visibility": "HIDDEN",
                            "columns": [
                                { "key": "agent", "label": "暗子", "kind": "TEXT" }
                            ],
                            "initialRows": [
                                { "id": "spy_1", "cells": { "agent": "黑煞教内应" } }
                            ]
                        }
                    ]
                }
            }
        },
        "chapter": {
            "id": "ch1",
            "title": "太南换丹",
            "opening": "太南小会青石长街人声鼎沸，你摸了摸腰间十二块下品灵石。",
            "steps": [
                { "id": "s1", "goal": { "type": "HOLDS", "item": "zhuji_pill" }, "description": "在太南小会换取筑基丹" },
                { "id": "s2", "goal": { "type": "PROGRESSION", "atLeast": "zhuji_1" }, "description": "回清修洞府冲关踏入筑基初期" }
            ],
            "resolution": "灵气倒灌丹田，你终于踏入筑基初期。"
        }
    })
}

fn eldritch_draft() -> serde_json::Value {
    json!({
        "modelVersion": 2,
        "meta": { "genre": "诡秘悬疑", "language": "zh-CN" },
        "world": {
            "name": "廷根夜巡",
            "summary": "蒸汽与机械时代的非凡调查。",
            "tone": "阴郁克制",
            "background": "廷根市夜雾弥漫，黑荆棘安保公司正在追查失踪笔记。"
        },
        "model": {
            "player": "klein",
            "entities": [
                { "key": "office", "kind": "LOCATION", "name": "黑荆棘安保公司", "description": "佐特兰街 36 号的气体灯走廊。" },
                { "key": "archive", "kind": "LOCATION", "name": "地下资料室", "description": "弥漫着羊皮纸与陈旧煤气味的石砌地窖。" },
                {
                    "key": "klein", "kind": "ACTOR", "name": "克莱恩", "location": "office",
                    "description": "值夜者文职成员。",
                    "profile": { "role": "占卜家", "biography": "霍伊大学历史系毕业生。", "motivation": "查明笔记下落" }
                },
                { "key": "desk", "kind": "FIXTURE", "name": "卷宗柜", "location": "archive" }
            ],
            "routes": [
                { "from": "office", "to": "archive" }
            ],
            "actions": [
                {
                    "id": "gaze-mirror", "verb": "LOOK", "target": "desk", "label": "以灵视凝望旧卷宗",
                    "effects": [
                        { "type": "DAMAGE_VITAL", "vital": "sanity", "amount": 35 },
                        { "type": "REVEAL", "material": "note_1" }
                    ]
                }
            ],
            "materials": [
                { "id": "note_1", "title": "安提哥努斯残页", "content": "残页记载着占卜家途径的低语警示。", "holder": "desk" }
            ],
            "statements": [],
            "initial": { "location": "office", "resources": {}, "items": {} },
            "modules": {
                "attributes": {
                    "defs": [
                        { "key": "inspiration", "name": "灵感", "min": 1, "max": 99, "initial": 65 },
                        { "key": "agility", "name": "敏捷", "min": 1, "max": 99, "initial": 50 }
                    ]
                },
                "vitals": {
                    "defs": [
                        {
                            "key": "sanity", "label": "理智", "min": 0, "max": 100, "initial": 82, "style": "SANITY",
                            "bands": [
                                { "id": "lucid", "label": "理智清醒", "minInclusive": 65, "maxInclusive": 100, "checkModifier": 0 },
                                { "id": "murmur", "label": "耳畔低语", "minInclusive": 30, "maxInclusive": 64, "checkModifier": -10 },
                                { "id": "verge", "label": "失控边缘", "minInclusive": 0, "maxInclusive": 29, "checkModifier": -25 }
                            ]
                        },
                        { "key": "spirituality", "label": "灵性", "min": 0, "max": 30, "initial": 30, "style": "MANA", "bands": [] }
                    ]
                },
                "progression": {
                    "label": "非凡途径·占卜家",
                    "initial": "seq9_seer",
                    "tiers": [
                        { "key": "seq9_seer", "name": "序列9·占卜家", "rank": 1 },
                        { "key": "seq8_clown", "name": "序列8·小丑", "rank": 2, "attributeBonuses": { "agility": 15 }, "vitalMaxBonuses": { "spirituality": 15 } }
                    ]
                },
                "abilities": {
                    "label": "非凡能力与仪式",
                    "defs": [
                        {
                            "key": "spirit_vision", "name": "灵视", "category": "非凡能力",
                            "description": "观察以太体与情绪气场颜色。", "initialLevel": 1, "maxLevel": 1,
                            "cost": { "spirituality": 2 }, "scalingAttribute": "inspiration", "checkBonus": 15
                        }
                    ]
                },
                "economy": {
                    "currencies": [
                        {
                            "key": "pence", "name": "鲁恩货币", "initial": 546, "freeActionDeltaCap": 24,
                            "denominations": [
                                { "unit": "金镑", "divisor": 240 },
                                { "unit": "苏勒", "divisor": 12 },
                                { "unit": "便士", "divisor": 1 }
                            ]
                        }
                    ]
                },
                "dice": { "system": "D100_PERCENTILE", "modifierFormula": "PERCENTILE_TARGET", "allowAdvantage": true },
                "sheets": {
                    "defs": [
                        {
                            "key": "sealed_artifacts",
                            "title": "封印物记录",
                            "visibility": "VISIBLE",
                            "columns": [
                                { "key": "code", "label": "编号", "kind": "TEXT" },
                                { "key": "risk", "label": "危险度", "kind": "TEXT" }
                            ],
                            "initialRows": [
                                { "id": "art_2_049", "cells": { "code": "2-049", "risk": "极高" } }
                            ]
                        },
                        {
                            "key": "red_chimney_secrets",
                            "title": "红烟囱秘密档案",
                            "visibility": "HIDDEN",
                            "columns": [{ "key": "note", "label": "密报", "kind": "TEXT" }],
                            "initialRows": [{ "id": "s1", "cells": { "note": "因斯·赞格威尔的羽毛笔" } }]
                        }
                    ]
                }
            }
        },
        "chapter": {
            "id": "ch1",
            "title": "绯红之月",
            "opening": "气体壁灯在黑荆棘安保公司的长廊里静静燃烧。",
            "steps": [
                { "id": "s0", "goal": { "type": "AT", "location": "archive" }, "description": "前往地下资料室" },
                { "id": "s1", "goal": { "type": "REVEALED", "material": "note_1" }, "description": "开启灵视查看旧卷宗" }
            ],
            "resolution": "你合上残页，耳畔仍残留着若有若无的低语。"
        }
    })
}

fn daily_slice_draft() -> serde_json::Value {
    json!({
        "modelVersion": 2,
        "meta": { "genre": "校园日常", "language": "zh-CN" },
        "world": {
            "name": "临溪天文社",
            "summary": "月食之夜的高中天台观测筹备。",
            "tone": "清澈温和",
            "background": "周五傍晚，天文社成员准备把器材搬上天台。"
        },
        "model": {
            "player": "lin_zhou",
            "entities": [
                { "key": "corridor", "kind": "LOCATION", "name": "教学楼走廊", "description": "晚霞透过玻璃窗落在地砖上。" },
                { "key": "classroom", "kind": "LOCATION", "name": "高二（3）班教室", "description": "晚自习后的空教室。" },
                {
                    "key": "lin_zhou", "kind": "ACTOR", "name": "林舟", "location": "corridor",
                    "description": "天文社副社长。",
                    "profile": { "role": "副社长", "biography": "热爱观星的高二学生。", "motivation": "集齐伙伴看月全食" }
                },
                {
                    "key": "wang_yue", "kind": "ACTOR", "name": "王悦", "location": "classroom",
                    "description": "刚入社的新社员。",
                    "profile": { "role": "新社员", "biography": "第一次参加月食观测。" }
                }
            ],
            "routes": [
                { "from": "corridor", "to": "classroom" }
            ],
            "actions": [],
            "materials": [],
            "statements": [
                { "id": "st-wy", "actor": "wang_yue", "text": "周五我一定准时到天台！" }
            ],
            "initial": { "location": "corridor", "resources": {}, "items": {} }
        },
        "chapter": {
            "id": "ch1",
            "title": "月食邀约",
            "opening": "夕阳斜照进教学楼走廊。",
            "steps": [
                { "id": "s0", "goal": { "type": "AT", "location": "classroom" }, "description": "走进高二（3）班教室" },
                { "id": "s1", "goal": { "type": "HEARD", "statement": "st-wy" }, "description": "和王悦确认周五观测安排" }
            ],
            "resolution": "王悦笑着答应准时赴约。"
        }
    })
}

#[test]
fn legacy_world_serialization_has_zero_byte_drift() {
    let lighthouse = crate::services::world_model::tests::lighthouse();
    assert!(lighthouse.modules.is_none());
    let serialized = serde_json::to_value(&lighthouse).unwrap();
    assert!(serialized.get("modules").is_none(), "未启用模块时序列化必须完全省略 modules 键");

    let old_cond_json = json!({"type": "RESOURCE", "resource": "灯油", "atLeast": 1});
    let parsed: Condition = serde_json::from_value(old_cond_json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), old_cond_json, "旧版 RESOURCE 条件往返序列化必须逐字节一致");
}

#[test]
fn three_genre_fixtures_validate_simulate_and_protect_hidden_sheets() {
    // 1. 校园日常（零模块）
    let daily = check_draft(&daily_slice_draft());
    assert!(daily.issues.is_empty(), "日常夹具检查失败: {:?}", daily.issues);
    assert!(daily.draft.as_ref().unwrap().model.modules.is_none());

    // 2. 凡人修仙（D20 六模块 + 宗门台账 + 突破作为 Step.goal 过 BFS 预演）
    let xianxia = check_draft(&xianxia_draft());
    assert!(xianxia.issues.is_empty(), "修仙夹具检查失败: {:?}", xianxia.issues);
    let draft = xianxia.draft.unwrap();
    let world = chapter::extended_world(&draft.model, &draft.chapter.additions);
    let mut state = WorldState::initial(&world);
    assert_eq!(state.resources.get("hp"), Some(&30));
    assert_eq!(state.resources.get("qi"), Some(&20));
    assert_eq!(state.resources.get("lingshi"), Some(&12));
    assert_eq!(state.effective_attribute(&world, "spirit"), 4);
    assert_eq!(state.vital_band(&world, "hp").map(|b| (b.id.as_str(), b.check_modifier)), Some(("hale", 0)));

    // 承受超额气血折损：钳制至 min=0 且不报错，区间变为 dying(-4)
    let damage_events = execute(&world, &state, "trial-backlash").unwrap();
    for ev in &damage_events {
        state.apply(ev);
    }
    assert_eq!(state.resources.get("hp"), Some(&0));
    assert_eq!(state.vital_band(&world, "hp").map(|b| (b.id.as_str(), b.check_modifier)), Some(("dying", -4)));

    // 换丹 -> 回洞府 -> 筑基突破：属性加成(+5 神识)与法力上限提升(20+20=40)实时生效
    for id in ["buy-pill", "go:cave", "breakthrough-zhuji"] {
        let evs = act(&world, &state, id).unwrap_or_else(|e| panic!("{id}: {e}"));
        for ev in &evs {
            state.apply(ev);
        }
    }
    assert_eq!(state.progression.as_deref(), Some("zhuji_1"));
    assert_eq!(state.effective_attribute(&world, "spirit"), 9, "基础 4 + 筑基加成 5 = 9");
    assert_eq!(state.effective_vital_max(&world, "qi"), Some(40), "基础上限 20 + 筑基加成 20 = 40");
    assert_eq!(state.resources.get("qi"), Some(&40), "恢复 30 法力后自动钳制到新上限 40");
    assert_eq!(state.resources.get("lingshi"), Some(&2));

    // 3. 诡秘悬疑（D100 理智区间 + 英制三进制货币 + 隐藏扩展表隔离）
    let eldritch = check_draft(&eldritch_draft());
    assert!(eldritch.issues.is_empty(), "诡秘夹具检查失败: {:?}", eldritch.issues);
    let edraft = eldritch.draft.unwrap();
    let eworld = chapter::extended_world(&edraft.model, &edraft.chapter.additions);
    let emod = eworld.modules.as_ref().unwrap();
    assert_eq!(emod.currency_def("pence").unwrap().format_amount(546), "2 金镑 5 苏勒 6 便士");
    assert_eq!(emod.currency_def("pence").unwrap().format_amount(0), "0 便士");

    let mut estate = WorldState::initial(&eworld);
    for id in ["go:archive", "gaze-mirror"] {
        let evs = execute(&eworld, &estate, id).unwrap();
        for ev in &evs {
            estate.apply(ev);
        }
    }
    assert_eq!(estate.resources.get("sanity"), Some(&47));
    assert_eq!(estate.vital_band(&eworld, "sanity").map(|b| (b.id.as_str(), b.check_modifier)), Some(("murmur", -10)));
    assert!(estate.holds_condition(&eworld, &Condition::Resource { resource: "sanity".into(), at_least: None, at_most: Some(50) }));
    assert!(estate.holds_condition(&eworld, &Condition::VitalBand { vital: "sanity".into(), band: "murmur".into() }));

    // HIDDEN 扩展表绝不进入 known.visible_sheets，也绝不从 result_lines 泄出
    let hidden_ev = Event::SheetRowUpserted {
        sheet: "red_chimney_secrets".into(),
        row_id: "s2".into(),
        cells: [("note".into(), "0-08 仍在书写".into())].into_iter().collect(),
    };
    let known = known_facts(&eworld, &[hidden_ev.clone()]);
    assert!(known.visible_sheets.contains("sealed_artifacts"));
    assert!(!known.visible_sheets.contains("red_chimney_secrets"));
    assert!(result_lines(&eworld, &[hidden_ev]).is_empty(), "HIDDEN 扩展表更新不得生成公开结果行");
}

#[test]
fn continuation_additions_can_grant_new_ability_and_pass_bfs_simulation() {
    let checked = check_draft(&xianxia_draft());
    let draft = checked.draft.unwrap();
    let ch1_world = chapter::merged(&draft.model, &draft.chapter.additions);
    let ch2_raw = json!({
        "chapter": {
            "id": "ch2",
            "title": "御剑初成",
            "opening": "你在洞府静坐，取出刚得来的御剑心得细细参悟。",
            "steps": [
                { "id": "s1", "goal": { "type": "HAS_ABILITY", "ability": "yu_jian_shu", "minLevel": 1 }, "description": "参悟玉简习得御剑术" }
            ],
            "additions": {
                "abilities": [
                    {
                        "key": "yu_jian_shu", "name": "御剑术", "category": "御器术法",
                        "description": "以神识御使飞剑破空。", "initialLevel": 0, "maxLevel": 3,
                        "cost": { "qi": 3 }, "scalingAttribute": "spirit", "checkBonus": 2
                    }
                ],
                "actions": [
                    {
                        "id": "learn-yujian", "verb": "REST", "label": "参悟御剑玉简",
                        "effects": [{ "type": "GRANT_ABILITY", "ability": "yu_jian_shu", "level": 1 }]
                    }
                ]
            },
            "resolution": "一道青光绕室游走，你已初步掌握御剑术。"
        }
    });
    let ch2 = check_chapter(&ch1_world, &[], &[], &ch2_raw);
    assert!(ch2.issues.is_empty(), "续章新增功法预演失败: {:?}", ch2.issues);
    let chapter: Chapter = ch2.chapter.unwrap();
    let combined = chapter::extended_world(&ch1_world, &chapter.additions);
    assert!(combined.modules.as_ref().and_then(|m| m.ability_def("yu_jian_shu")).is_some());
}

#[test]
fn view_projection_field_lock_and_branch_snapshot_isolation() {
    let mut db = crate::db::open_ephemeral_database().unwrap();
    let draft = check_draft(&xianxia_draft()).draft.unwrap();
    db.execute(
        "INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'太南谷散修','WORLD_MODEL','{}',1)",
        [],
    )
    .unwrap();
    let definition = json!({ "world": draft.world, "model": draft.model });
    store::save_definition(&db, 1, &definition, None).unwrap();
    store::append_chapter(&db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();

    // 1. 初始视图：modules 完整投影，managed resources 自动去重隐藏，未习得功法与 HIDDEN 扩展表绝不泄露
    let initial_view = view(&db, 1, &load(&db, 1).unwrap()).unwrap();
    assert_eq!(initial_view["resources"], json!({}), "被 vitals/economy 接管的资源键应从普通 resources 去重隐藏");
    assert_eq!(initial_view["modules"]["progression"]["currentName"], "炼气七层");
    assert_eq!(initial_view["modules"]["economy"]["currencies"][0]["formatted"], "12 下品灵石");
    let ability_keys = initial_view["modules"]["abilities"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ability_keys, vec!["changchun_gong"], "未习得功法(level=0)不得剧透显示");
    let sheet_keys = initial_view["modules"]["sheets"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(sheet_keys, vec!["sect_ledger"], "HIDDEN 扩展表不得进入前端视图");

    // 2. 玩家锁定属性与可见扩展表单元格；尝试锁定 HIDDEN 扩展表被拒止
    let locked_view = toggle_field_lock_with_conn(
        &mut db,
        &ModelToggleFieldLockInput {
            worldbook_id: 1,
            target: LockTarget::Attribute { key: "spirit".into() },
            locked: true,
        },
    )
    .unwrap();
    let spirit_attr = locked_view["modules"]["attributes"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "spirit")
        .unwrap();
    assert_eq!(spirit_attr["locked"], true);

    let cell_locked_view = toggle_field_lock_with_conn(
        &mut db,
        &ModelToggleFieldLockInput {
            worldbook_id: 1,
            target: LockTarget::SheetCell {
                sheet: "sect_ledger".into(),
                row_id: "yellow_maple".into(),
                column: "stance".into(),
            },
            locked: true,
        },
    )
    .unwrap();
    assert_eq!(
        cell_locked_view["modules"]["sheets"]["items"][0]["rows"][0]["lockedColumns"],
        json!(["stance"])
    );

    assert!(
        toggle_field_lock_with_conn(
            &mut db,
            &ModelToggleFieldLockInput {
                worldbook_id: 1,
                target: LockTarget::SheetRow { sheet: "hidden_conspiracy".into(), row_id: "spy_1".into() },
                locked: true,
            },
        )
        .is_err(),
        "不得锁定未可见的 HIDDEN 扩展表"
    );

    // 3. 分支快照派生隔离：快照复制事件到分支 2 后，在分支 1 晋升筑基与改属性，分支 2 完全独立不受影响
    let snap = store::snapshot_events(&db, 1, 1).unwrap();
    store::restore_events(&db, 1, 2, Some(&snap)).unwrap();
    store::append_chapter(&db, 1, 2, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();

    // 在分支 1 执行换丹 + 进洞府 + 筑基
    let loaded_b1 = load(&db, 1).unwrap();
    let mut b1_state = loaded_b1.state.clone();
    let mut b1_new_events = Vec::new();
    for id in ["buy-pill", "go:cave", "breakthrough-zhuji"] {
        let evs = act(&loaded_b1.world, &b1_state, id).unwrap();
        for ev in &evs {
            b1_state.apply(ev);
        }
        b1_new_events.extend(evs);
    }
    store::append_events(&db, 1, 1, None, &b1_new_events).unwrap();

    let b1_replayed = WorldState::replay(&loaded_b1.world, &store::load_events(&db, 1, 1).unwrap());
    let b2_replayed = WorldState::replay(&loaded_b1.world, &store::load_events(&db, 1, 2).unwrap());
    assert_eq!(b1_replayed.progression.as_deref(), Some("zhuji_1"));
    assert_eq!(b1_replayed.resources.get("lingshi"), Some(&2));
    assert_eq!(b2_replayed.progression.as_deref(), Some("lianqi_7"), "分支 2 仍停留在快照时的炼气七层");
    assert_eq!(b2_replayed.resources.get("lingshi"), Some(&12), "分支 2 灵石独立不受分支 1 消耗影响");
    assert!(b2_replayed.is_locked(&LockTarget::Attribute { key: "spirit".into() }), "分支 2 无损继承快照前的锁状态");
}
