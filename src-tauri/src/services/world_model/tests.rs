use super::*;
use serde_json::json;

/// 小灯塔：工具间—灯室相通，储藏室的门锁着，钥匙在工具间抽屉里；点灯要灯油，透镜擦净后点灯才看得到光柱。
pub(crate) fn lighthouse() -> WorldDef {
    serde_json::from_value(json!({
        "player": "chao",
        "entities": [
            {"key": "chao", "kind": "ACTOR", "name": "阿潮", "location": "toolroom"},
            {"key": "lubo", "kind": "ACTOR", "name": "鲁伯", "location": "toolroom"},
            {"key": "toolroom", "kind": "LOCATION", "name": "工具间"},
            {"key": "lamproom", "kind": "LOCATION", "name": "灯室"},
            {"key": "storeroom", "kind": "LOCATION", "name": "储藏室"},
            {"key": "lamp", "kind": "FIXTURE", "name": "灯座", "location": "lamproom",
             "slots": {"lit": {"values": ["熄", "亮"], "initial": "熄", "visibility": "VISIBLE"}}},
            {"key": "lens", "kind": "FIXTURE", "name": "透镜", "location": "lamproom",
             "slots": {"surface": {"values": ["蒙油雾", "擦净"], "initial": "蒙油雾", "visibility": "VISIBLE"}}},
            {"key": "tank", "kind": "FIXTURE", "name": "油槽", "location": "lamproom",
             "slots": {"level": {"values": ["空", "有油"], "initial": "有油", "visibility": "ON_LOOK"}}},
            {"key": "drawer", "kind": "FIXTURE", "name": "工作台抽屉", "location": "toolroom"},
            {"key": "box", "kind": "FIXTURE", "name": "木箱", "location": "storeroom",
             "slots": {"under": {"values": ["压着纸", "空"], "initial": "压着纸", "visibility": "HIDDEN"}}},
            {"key": "cloth", "kind": "ITEM", "name": "擦镜布"},
            {"key": "key", "kind": "ITEM", "name": "储藏室钥匙"}
        ],
        "routes": [
            {"from": "toolroom", "to": "lamproom"}, {"from": "lamproom", "to": "toolroom"},
            {"from": "toolroom", "to": "storeroom", "locked": true}, {"from": "storeroom", "to": "toolroom"}
        ],
        "actions": [
            {"id": "go-lamp", "verb": "GO", "target": "lamproom", "label": "前往灯室"},
            {"id": "go-tool", "verb": "GO", "target": "toolroom", "label": "前往工具间"},
            {"id": "go-store", "verb": "GO", "target": "storeroom", "label": "前往储藏室"},
            {"id": "light", "verb": "OPERATE", "target": "lamp", "label": "点灯",
             "preconditions": [{"type": "SLOT", "entity": "lamp", "slot": "lit", "value": "熄"},
                               {"type": "RESOURCE", "resource": "灯油", "atLeast": 1}],
             "effects": [{"type": "SET_SLOT", "entity": "lamp", "slot": "lit", "value": "亮"},
                         {"type": "CONSUME_RESOURCE", "resource": "灯油", "amount": 1},
                         {"type": "REVEAL", "material": "beam", "when": [{"type": "SLOT", "entity": "lens", "slot": "surface", "value": "擦净"}]}]},
            {"id": "wipe", "verb": "USE", "target": "cloth", "object": "lens", "label": "擦镜",
             "preconditions": [{"type": "AT", "location": "lamproom"}],
             "effects": [{"type": "SET_SLOT", "entity": "lens", "slot": "surface", "value": "擦净"}]},
            {"id": "look-tank", "verb": "LOOK", "target": "tank", "label": "看看油槽"},
            {"id": "search-drawer", "verb": "SEARCH", "target": "drawer", "label": "翻翻抽屉"},
            {"id": "take-key", "verb": "TAKE", "target": "key", "label": "拿起钥匙",
             "effects": [{"type": "MOVE_ITEM", "item": "key", "to": {"type": "HELD_BY", "key": "chao"}}]},
            {"id": "unlock-store", "verb": "USE", "target": "key", "label": "用钥匙开储藏室的门",
             "preconditions": [{"type": "HOLDS", "item": "key"}, {"type": "AT", "location": "toolroom"}],
             "effects": [{"type": "UNLOCK", "location": "storeroom"}]},
            {"id": "search-box", "verb": "SEARCH", "target": "box", "label": "翻翻木箱底下",
             "effects": [{"type": "REVEAL", "material": "stub-note"}]}
        ],
        "materials": [
            {"id": "beam", "title": "光柱", "content": "灯点亮后，擦净的透镜把光聚成一道扫过海面的光柱。", "holder": "lamp"},
            {"id": "stub-note", "title": "箱底的纸角", "content": "纸角上能认出「三月十七」。", "holder": "box"}
        ],
        "statements": [{"id": "lu-rule", "actor": "lubo", "text": "先擦净透镜，再点灯。"}],
        "initial": {"location": "toolroom", "resources": {"灯油": 1},
            "items": {"cloth": {"type": "HELD_BY", "key": "chao"}, "key": {"type": "IN", "key": "drawer"}}}
    }))
    .unwrap()
}

/// 依次执行动作并应用事件，返回全部事件与最终状态
fn play(world: &WorldDef, actions: &[&str]) -> (Vec<Event>, WorldState) {
    let mut state = WorldState::initial(world);
    let mut all = Vec::new();
    for id in actions {
        let events = execute(world, &state, id).unwrap_or_else(|error| panic!("{id}: {error}"));
        for event in &events {
            state.apply(event);
        }
        all.extend(events);
    }
    (all, state)
}

#[test]
fn the_fixture_world_is_valid_and_broken_definitions_say_what_is_wrong() {
    let world = lighthouse();
    world.validate().unwrap();
    let broken = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut value = serde_json::to_value(lighthouse()).unwrap();
        edit(&mut value);
        serde_json::from_value::<WorldDef>(value).unwrap().validate().unwrap_err()
    };
    assert!(broken(&|v| { v["initial"]["items"].as_object_mut().unwrap().remove("key"); }).contains("储藏室钥匙」缺少初始位置"));
    assert!(broken(&|v| v["entities"][5]["slots"]["lit"]["initial"] = json!("半亮")).contains("初始值「半亮」"));
    assert!(broken(&|v| v["actions"][3]["target"] = json!("lubo")).contains("目标类型与动词不符"));
    assert!(broken(&|v| v["actions"][3]["effects"][0]["value"] = json!("闪")).contains("没有取值「闪」"));
    assert!(broken(&|v| v["entities"][10]["location"] = json!("toolroom")).contains("只写在 initial.items"));
    assert!(broken(&|v| v["entities"][7]["location"] = json!("cloth")).contains("不是地点"));
}

#[test]
fn preconditions_decide_availability_and_explain_why_not() {
    let world = lighthouse();
    let state = WorldState::initial(&world);
    // 灯座不在工具间
    assert_eq!(execute(&world, &state, "light").unwrap_err(), "灯座不在这里");
    // 擦镜布在身上，但要在灯室才能擦
    assert_eq!(execute(&world, &state, "wipe").unwrap_err(), "要先到灯室");
    // 储藏室的门锁着
    assert_eq!(execute(&world, &state, "go-store").unwrap_err(), "从这里去不了储藏室");
    let (_, lit) = play(&world, &["go-lamp", "light"]);
    // 灯已经亮了，而且灯油用完了
    assert_eq!(execute(&world, &lit, "light").unwrap_err(), "灯座的lit还不是「熄」");
    assert_eq!(lit.resources["灯油"], 0);
}

#[test]
fn effects_run_in_order_and_conditional_effects_see_earlier_changes() {
    let world = lighthouse();
    // 透镜没擦就点灯：灯亮了，但看不到光柱
    let (events, state) = play(&world, &["go-lamp", "light"]);
    assert_eq!(state.slot("lamp", "lit"), Some("亮"));
    assert!(!state.revealed.contains("beam"));
    assert!(events.contains(&Event::ResourceChanged { resource: "灯油".into(), delta: -1, value: 0 }));
    // 先擦镜再点灯：光柱取得
    let (events, state) = play(&world, &["go-lamp", "wipe", "light"]);
    assert!(state.revealed.contains("beam"));
    let kinds = events.iter().map(|event| serde_json::to_value(event).unwrap()["kind"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(kinds, ["ACTION_PERFORMED", "ARRIVED", "ACTION_PERFORMED", "SLOT_CHANGED", "ACTION_PERFORMED",
        "SLOT_CHANGED", "RESOURCE_CHANGED", "MATERIAL_REVEALED"]);
    // 状态就是初始状态加事件重放
    assert_eq!(WorldState::replay(&world, &events), state);
}

#[test]
fn an_item_has_exactly_one_place_and_moves_only_through_effects() {
    let world = lighthouse();
    let state = WorldState::initial(&world);
    assert_eq!(state.items["key"], Place::In("drawer".into()));
    let (events, state) = play(&world, &["search-drawer", "take-key", "unlock-store", "go-store", "search-box"]);
    assert_eq!(state.items["key"], Place::HeldBy("chao".into()));
    assert!(events.contains(&Event::ContentsSeen { container: "drawer".into(), items: vec!["key".into()] }));
    assert!(events.contains(&Event::ItemMoved { item: "key".into(), from: Place::In("drawer".into()), to: Place::HeldBy("chao".into()) }));
    assert_eq!(state.location, "storeroom");
    assert!(state.revealed.contains("stub-note"));
    // 钥匙已经在身上，不能再拿一次
    assert_eq!(execute(&world, &state, "take-key").unwrap_err(), "储藏室钥匙已经在身上");
}

#[test]
fn the_player_knows_only_what_was_seen_heard_or_done() {
    let world = lighthouse();
    let slot = |entity: &str, slot: &str| (entity.to_string(), slot.to_string());
    // 开场在工具间：灯室的灯还没看到
    let known = known_facts(&world, &[]);
    assert_eq!(known.visited, ["toolroom".to_string()].into());
    assert!(!known.slots.contains_key(&slot("lamp", "lit")));
    assert!(!known.items.contains_key("key"), "钥匙在抽屉里，没翻过不知道");
    assert_eq!(known.items["cloth"], Place::HeldBy("chao".into()));
    // 到灯室：灯座、透镜看得到；油槽要看过才知道
    let (events, _) = play(&world, &["go-lamp"]);
    let known = known_facts(&world, &events);
    assert_eq!(known.slots[&slot("lamp", "lit")], "熄");
    assert_eq!(known.slots[&slot("lens", "surface")], "蒙油雾");
    assert!(!known.slots.contains_key(&slot("tank", "level")));
    let (events, _) = play(&world, &["go-lamp", "look-tank", "go-tool"]);
    let known = known_facts(&world, &events);
    assert_eq!(known.slots[&slot("tank", "level")], "有油");
    // 离开后记着最后看到的样子
    assert_eq!(known.slots[&slot("lamp", "lit")], "熄");
    // 翻过抽屉才知道钥匙在里面；木箱底下的状态只能经材料得知
    let (events, _) = play(&world, &["search-drawer", "take-key", "unlock-store", "go-store", "search-box"]);
    let known = known_facts(&world, &events);
    assert_eq!(known.items["key"], Place::HeldBy("chao".into()));
    assert!(known.revealed.contains("stub-note"));
    assert!(!known.slots.contains_key(&slot("box", "under")));
    assert!(known.heard.is_empty());
}

#[test]
fn events_persist_per_branch_and_a_restored_branch_stays_independent() {
    let world = lighthouse();
    let db = crate::db::open_ephemeral_database().unwrap();
    let (events, state) = play(&world, &["go-lamp", "wipe"]);
    store::append_events(&db, 1, 10, Some(5), &events).unwrap();
    assert_eq!(store::load_events(&db, 1, 10).unwrap(), events);
    assert_eq!(WorldState::replay(&world, &store::load_events(&db, 1, 10).unwrap()), state);
    // 从快照派生出分支 11，之后两边各走各的
    let snapshot = store::snapshot_events(&db, 1, 10).unwrap();
    store::restore_events(&db, 1, 11, Some(&snapshot)).unwrap();
    let more = execute(&world, &state, "light").unwrap();
    store::append_events(&db, 1, 10, Some(6), &more).unwrap();
    let forked = store::load_events(&db, 1, 11).unwrap();
    assert_eq!(forked, events);
    assert_eq!(WorldState::replay(&world, &forked).slot("lamp", "lit"), Some("熄"));
    assert_eq!(WorldState::replay(&world, &store::load_events(&db, 1, 10).unwrap()).slot("lamp", "lit"), Some("亮"));
    // 派生分支接着追加，序号接在快照之后
    store::append_events(&db, 1, 11, Some(7), &execute(&world, &WorldState::replay(&world, &forked), "light").unwrap()).unwrap();
    assert_eq!(store::load_events(&db, 1, 11).unwrap().len(), events.len() + more.len());
}
