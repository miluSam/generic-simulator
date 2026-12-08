use super::*;
use crate::services::world_model::chapter::with_standard_actions;
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::{ActionDef, Effect, Material, TimeDef, TIME_ENTITY, TIME_SLOT};

fn mill() -> (WorldDef, Chapter) {
    let draft = check_draft(&serde_json::from_str(include_str!("examples/mill.json")).unwrap()).draft.unwrap();
    (with_standard_actions(&draft.model), draft.chapter)
}

fn run(world: &WorldDef, ids: &[&str]) -> (Vec<Event>, WorldState) {
    let mut state = WorldState::initial(world);
    let mut all = Vec::new();
    for id in ids {
        let events = act(world, &state, id).unwrap_or_else(|error| panic!("{id}: {error}"));
        for event in &events {
            state.apply(event);
        }
        all.extend(events);
    }
    (all, state)
}

#[test]
fn steps_complete_in_order_as_their_conditions_come_true() {
    let (world, chapter) = mill();
    let (events, _) = run(&world, &["go:millroom", "talk:zhoubo"]);
    assert_eq!(steps_done(&world, &events, 0, &chapter.steps), 1);
    // 先拿柴刀再问周伯也行：第二步的条件早已成立，问完一并算完成
    let (early, _) = run(&world, &["take-sickle", "go:millroom", "talk:zhoubo"]);
    assert_eq!(steps_done(&world, &early, 0, &chapter.steps), 2);
    let (all, _) = run(&world, &["go:millroom", "talk:zhoubo", "go:yard", "take-sickle", "go:sluice", "clear-branches", "raise-gate"]);
    let progress = chapter_progress(&world, &all, 0, &chapter);
    assert_eq!(progress["finished"], true);
    assert_eq!(progress["closing"]["resolution"], chapter.resolution);
}

#[test]
fn talking_hears_the_statements_and_results_quote_them() {
    let (world, _) = mill();
    let (events, state) = run(&world, &["go:millroom", "talk:zhoubo"]);
    assert!(state.heard.contains("zhoubo-sluice"));
    let lines = result_lines(&world, &events);
    assert_eq!(lines[0], json!({"kind": "ARRIVED", "text": "来到磨房"}));
    assert_eq!(lines.last().unwrap()["kind"], "STATEMENT");
    assert_eq!(lines.last().unwrap()["speaker"], "周伯");
    // 再聊一次不会重复听到
    assert!(act(&world, &state, "talk:zhoubo").unwrap().iter().all(|event| !matches!(event, Event::StatementHeard { .. })));
}

#[test]
fn buttons_show_what_is_here_with_reasons_for_what_cannot_be_done() {
    let (world, _) = mill();
    let state = WorldState::initial(&world);
    let actions = actions_here(&world, &state);
    let ids = actions.iter().map(|action| action["id"].as_str().unwrap()).collect::<Vec<_>>();
    assert!(ids.contains(&"take-sickle") && ids.contains(&"go:millroom") && ids.contains(&"look:yard"));
    // 柴刀就挂在身边的工具架上，也得先拿到手才能用
    let use_sickle = world.action("clear-branches").unwrap();
    assert_eq!(availability(&world, &state, use_sickle).unwrap_err(), "身上没有柴刀");
    // 闸口的动作不在院子里显示
    assert!(!ids.contains(&"raise-gate"));
    let (_, at_sluice) = run(&world, &["go:sluice"]);
    let clear = actions_here(&world, &at_sluice).into_iter().find(|action| action["id"] == "clear-branches");
    // 柴刀不在身上：显示但做不了
    assert_eq!(clear.unwrap()["available"], false);
    // 树枝已经砍开：再砍也不会改变什么，按钮不再出现；拉闸门还会改变状态，留着
    let (_, cleared) = run(&world, &["take-sickle", "go:sluice", "clear-branches"]);
    let ids = actions_here(&world, &cleared).into_iter().map(|action| action["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(!ids.contains(&"clear-branches".to_string()) && ids.contains(&"raise-gate".to_string()), "{ids:?}");
    // 拿着柴刀回到院子：砍闸口树枝的按钮不跟着柴刀走
    let (_, armed) = run(&world, &["take-sickle"]);
    assert!(actions_here(&world, &armed).iter().all(|action| action["id"] != "clear-branches"));
}

#[test]
fn the_narrator_only_sees_what_the_player_knows() {
    let (world, _) = mill();
    let (events, state) = run(&world, &["go:millroom"]);
    let context = known_context(&world, &known_now(&world, &events), &state);
    let text = context.to_string();
    assert!(text.contains("周伯") && text.contains("水轮") && text.contains("停着"));
    // 还没交谈：周伯的话不在上下文里
    assert!(!text.contains("工具架上有柴刀"));
    assert_eq!(context["heardStatements"], json!([]));
    // 状态变过的东西：作者描述只作为原来的样子交给旁白
    let (events, state) = run(&world, &["take-sickle", "go:sluice"]);
    let gate = |context: Value| context["present"].as_array().unwrap().iter().find(|e| e["name"] == "闸门").cloned().unwrap();
    assert!(gate(known_context(&world, &known_now(&world, &events), &state))["description"].is_string());
    let (events, state) = run(&world, &["take-sickle", "go:sluice", "clear-branches"]);
    let after = gate(known_context(&world, &known_now(&world, &events), &state));
    assert!(after["description"].is_null() && after["descriptionBeforeChanges"].is_string());
}

#[test]
fn narration_that_states_unrevealed_text_or_the_wrong_state_is_caught() {
    let (world, _) = mill();
    let (_, state) = run(&world, &["go:millroom"]);
    assert_eq!(narration_violations(&world, &state, "水轮停着，周伯在石磨边叹气。"), Vec::<String>::new());
    let wrong = narration_violations(&world, &state, "你推门进去，水轮转着，发出吱呀声。");
    assert!(wrong[0].contains("写成了「转着」"), "{wrong:?}");
    let leaked = narration_violations(&world, &state, "周伯说雨后上游闸口常被树枝堵住，你记下了。");
    assert!(leaked[0].contains("还没对玩家说过的话"), "{leaked:?}");
    // 听过之后再提就可以
    let (_, heard) = run(&world, &["go:millroom", "talk:zhoubo"]);
    assert!(narration_violations(&world, &heard, "周伯说雨后上游闸口常被树枝堵住。").is_empty());
    // 柴刀还挂在工具架上：写成拿着就算越界；拿到之后可以
    let (_, yard) = run(&world, &["go:millroom", "go:yard"]);
    assert!(narration_violations(&world, &yard, "你提着那把柴刀往闸口走。")[0].contains("没有拿它"));
    assert!(narration_violations(&world, &yard, "工具架上挂着柴刀。").is_empty());
    let (_, armed) = run(&world, &["take-sickle"]);
    assert!(narration_violations(&world, &armed, "你提着那把柴刀往闸口走。").is_empty());
    // 材料里与公开描述重合的部分（一眼就能看到的）不算泄露，材料独有的仍算
    let mut seen = world.clone();
    seen.materials.push(Material { id: "wheel-note".into(), title: "水轮轴上的刻字".into(),
        content: "磨房外墙上的大木轮，轴上刻着「丙寅年周记修」。".into(), holder: "wheel".into() });
    assert!(narration_violations(&seen, &state, "窗外是磨房外墙上的大木轮。").is_empty());
    assert!(narration_violations(&seen, &state, "轴上刻着丙寅年周记修。")[0].contains("水轮轴上的刻字"));
}

#[test]
fn going_somewhere_far_walks_each_leg_and_stops_where_a_leg_cannot_be_walked() {
    let (mut world, _) = mill();
    let state = WorldState::initial(&world);
    // 从磨房到闸口：先回院子再上闸口
    let (_, at_millroom) = run(&world, &["go:millroom"]);
    assert_eq!(route_to(&world, &at_millroom, "sluice", false), Some(vec!["yard".to_string(), "sluice".to_string()]));
    let (events, stopped) = travel(&world, &at_millroom, "sluice").unwrap();
    assert!(stopped.is_none());
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Arrived { .. })).count(), 2);
    // 去闸口那段要力气，力气不够：走到院子就停下，说明原因
    world.initial.resources.insert("力气".into(), 0);
    let go = world.actions.iter_mut().find(|action| action.id == "go:sluice").unwrap();
    go.preconditions.push(Condition::Resource { resource: "力气".into(), at_least: Some(1), at_most: None });
    let (_, tired) = run(&world, &["go:millroom"]);
    let (events, stopped) = travel(&world, &tired, "sluice").unwrap();
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Arrived { .. })).count(), 1);
    assert!(stopped.unwrap().contains("走到磨坊院子就走不下去了"));
    let _ = state;
}

#[test]
fn time_moves_forward_on_declared_routes_and_effects_only() {
    let (base, _) = mill();
    let mut world = base.clone();
    world.time = Some(TimeDef { phases: vec!["午后".into(), "傍晚".into(), "入夜".into()], initial: None });
    for route in world.routes.iter_mut().filter(|route| route.to == "sluice" || route.from == "sluice") {
        route.time = 1;
    }
    world.actions.push(ActionDef { id: "doze".into(), verb: Verb::Rest, target: None, object: None, label: "靠着麦袋打个盹".into(),
        preconditions: Vec::new(), effects: vec![Effect { kind: EffectKind::AdvanceTime { segments: 5 }, when: Vec::new() }] });
    assert!(world.validate().is_ok());
    let start = WorldState::initial(&world);
    assert_eq!(start.slot(TIME_ENTITY, TIME_SLOT), Some("午后"));
    // 去磨房不花时间；去闸口那段路要一段时间
    let (_, millroom) = run(&world, &["go:millroom"]);
    assert_eq!(millroom.slot(TIME_ENTITY, TIME_SLOT), Some("午后"));
    let (events, sluice) = run(&world, &["go:millroom", "go:sluice"]);
    assert_eq!(sluice.slot(TIME_ENTITY, TIME_SLOT), Some("傍晚"));
    assert!(result_lines(&world, &events).iter().any(|line| line["kind"] == "TIME" && line["text"] == "时间到了：傍晚"));
    assert_eq!(known_context(&world, &known_now(&world, &events), &sluice)["time"], "傍晚");
    // 推进到最后一段就停住，不会倒回去
    let (_, late) = run(&world, &["doze"]);
    assert_eq!(late.slot(TIME_ENTITY, TIME_SLOT), Some("入夜"));
    // 条件可以写时间；没启用时间的世界不能写
    assert!(world.check_condition(&Condition::Slot { entity: TIME_ENTITY.into(), slot: TIME_SLOT.into(), value: "入夜".into() }).is_ok());
    assert!(base.check_condition(&Condition::Slot { entity: TIME_ENTITY.into(), slot: TIME_SLOT.into(), value: "入夜".into() }).is_err());
}

#[test]
fn cross_chapter_talk_prioritizes_new_or_unlocked_statements_and_separates_earlier_heard_lines() {
    let (mut world, _) = mill();
    // 第一章已听过 zhoubo-sluice
    let (ch1_events, mut state) = run(&world, &["go:millroom", "talk:zhoubo"]);
    assert!(state.heard.contains("zhoubo-sluice"));

    // 第二章新增一条无条件陈述和一条信任解锁陈述；再加入一条第一章遗留未听的旧陈述对照优先级
    world.statements.insert(
        1,
        crate::services::world_model::Statement {
            id: "zhoubo-old-extra".into(),
            actor: "zhoubo".into(),
            text: "院墙根那堆旧麦秸回头得归拢。".into(),
            when: Vec::new(),
        },
    );
    world.statements.push(crate::services::world_model::Statement {
        id: "zhoubo-ch2-flour".into(),
        actor: "zhoubo".into(),
        text: "新磨好的面粉装在麻袋里了，帮我送去村口李婶家。".into(),
        when: Vec::new(),
    });
    world.statements.push(crate::services::world_model::Statement {
        id: "zhoubo-ch2-secret".into(),
        actor: "zhoubo".into(),
        text: "磨盘底下压着库房备用钥匙。".into(),
        when: vec![Condition::Relation {
            actor: "zhoubo".into(),
            measure: npc::Measure::Trust,
            at_least: Some(60),
            at_most: None,
        }],
    });
    state.npcs.insert("zhoubo".into(), state.mood("zhoubo").adjusted(npc::Measure::Trust, 15));

    let ch2_talk = talk_events(&world, &state, "zhoubo");
    let heard_ids = ch2_talk
        .iter()
        .filter_map(|event| match event {
            Event::StatementHeard { statement, .. } => Some(statement.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    // 第一章已听过的 zhoubo-sluice 绝不重发；新解锁条件陈述排最前，其次是新章新增陈述，最后才是更早遗留陈述
    assert_eq!(heard_ids, vec!["zhoubo-ch2-secret", "zhoubo-ch2-flour", "zhoubo-old-extra"]);

    let mut all_events = ch1_events.clone();
    for event in &ch2_talk {
        state.apply(event);
        all_events.push(event.clone());
    }
    // narrator_context 的 heardStatements 只放本轮之前听过的旧话，不把本轮刚说的陈述混进去重复提示
    let ctx = narrator_context(&world, &ch1_events, &all_events, &state);
    let heard_before = ctx["heardStatements"].as_array().unwrap();
    assert_eq!(heard_before.len(), 1);
    assert!(heard_before[0]["text"].as_str().unwrap().contains("树枝堵住"));
}

#[test]
fn completed_step_descriptions_clamps_out_of_bounds_and_reversed_ranges() {
    let (_, chapter) = mill();
    let len = chapter.steps.len();
    assert!(len >= 2);

    assert_eq!(
        completed_step_descriptions(&chapter.steps, 0, 1),
        vec![chapter.steps[0].description.clone()]
    );
    // 反转区间（如未来步骤可回退）安全返回空列表而不 panic
    assert!(completed_step_descriptions(&chapter.steps, 2, 1).is_empty());
    // 越界区间自动钳制到 steps.len()
    assert_eq!(
        completed_step_descriptions(&chapter.steps, len - 1, len + 5),
        vec![chapter.steps[len - 1].description.clone()]
    );
    assert!(completed_step_descriptions(&chapter.steps, len + 2, len + 5).is_empty());
}
