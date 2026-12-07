use super::*;
use crate::services::npc_state::parse_npc_stimulus;
use crate::services::world_model::chapter::{validate, with_standard_actions, Chapter, Step};
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::play::{actions_here, perform_with, result_lines};
use crate::services::world_model::{ActionDef, Condition, Effect, EffectKind, Place, Statement, TimeDef, Verb};

fn said(kind: &str, evidence: &str, text: &str) -> NpcStimulus {
    parse_npc_stimulus(Some(&json!({"kind": kind, "confidence": 0.9, "evidence": evidence})), text)
}

/// 磨坊世界加一句要周伯信任到 60 才肯说的话，和一个能把信任提上去的动作（给周伯沏碗茶）
fn guarded(with_tea: bool) -> (WorldDef, Chapter) {
    let draft = check_draft(&serde_json::from_str(include_str!("examples/mill.json")).unwrap()).draft.unwrap();
    let mut world = draft.model;
    world.statements.push(Statement { id: "zhoubo-key".into(), actor: "zhoubo".into(), text: "闸房的钥匙压在磨盘底下的砖缝里。".into(),
        when: vec![Condition::Relation { actor: "zhoubo".into(), measure: Measure::Trust, at_least: Some(60), at_most: None }] });
    if with_tea {
        world.actions.push(ActionDef { id: "tea".into(), verb: Verb::Rest, target: None, object: None, label: "给周伯沏碗热茶".into(),
            preconditions: vec![Condition::At { location: "millroom".into() }],
            effects: vec![Effect { kind: EffectKind::AdjustRelation { actor: "zhoubo".into(), measure: Measure::Trust, amount: 15 }, when: Vec::new() }] });
    }
    (with_standard_actions(&world), draft.chapter)
}

fn run(world: &WorldDef, state: &mut WorldState, id: &str, stimulus: Option<&NpcStimulus>) -> Vec<Event> {
    let (events, _) = perform_with(world, state, id, stimulus).unwrap_or_else(|error| panic!("{id}: {error}"));
    events.iter().for_each(|event| state.apply(event));
    events
}

#[test]
fn an_insult_hurts_and_apologies_calm_anger_much_faster_than_they_restore_trust() {
    let (world, _) = guarded(false);
    let mut state = WorldState::initial(&world);
    run(&world, &mut state, "go:millroom", None);
    let insult = said("INSULT", "老糊涂没用", "你这老糊涂没用的东西");
    let events = run(&world, &mut state, "talk:zhoubo", Some(&insult));
    let hurt = state.mood("zhoubo");
    assert!(hurt.anger > 20.0 && hurt.trust < 40.0, "{hurt:?}");
    let lines = result_lines(&world, &events);
    assert!(lines.iter().any(|line| line["kind"] == "MOOD" && line["text"] == "周伯的信任下降了，好感下降了，更恼火了，更害怕了"), "{lines:?}");
    // 道歉：气消得快，信任只补一点，而且一再道歉补的有上限（最多 2 点）
    let sorry = said("APOLOGY", "对不起", "周伯，对不起，是我嘴快");
    for _ in 0..5 {
        run(&world, &mut state, "talk:zhoubo", Some(&sorry));
    }
    let after = state.mood("zhoubo");
    assert!(hurt.anger - after.anger > 15.0, "{after:?}");
    assert!(after.trust - hurt.trust <= 2.0 && after.trust > hurt.trust, "{after:?}");
    assert_eq!(mood_word(&after), "戒备");
}

#[test]
fn an_unreliable_reading_changes_nothing_and_button_talk_only_calms() {
    let (world, _) = guarded(false);
    let mut state = WorldState::initial(&world);
    run(&world, &mut state, "go:millroom", None);
    run(&world, &mut state, "talk:zhoubo", Some(&said("THREAT", "揍你", "再不说我揍你")));
    let angry = state.mood("zhoubo");
    // 判定失败（没有分类）：数值不变，交谈照常
    let events = run(&world, &mut state, "talk:zhoubo", None);
    assert_eq!(state.mood("zhoubo"), angry);
    assert!(events.iter().all(|event| !matches!(event, Event::NpcMoodChanged { .. })));
    // 证据不在玩家原话里的分类被拒：同样不改
    run(&world, &mut state, "talk:zhoubo", Some(&said("PRAISE", "真棒", "你说什么")));
    assert_eq!(state.mood("zhoubo"), angry);
    // 点按钮交谈按平常话：慢慢消气，但不涨信任
    run(&world, &mut state, "talk:zhoubo", Some(&neutral()));
    let calmer = state.mood("zhoubo");
    assert!(calmer.anger < angry.anger && calmer.trust == angry.trust);
}

#[test]
fn a_statement_that_needs_trust_is_withheld_with_a_hint_until_trust_is_earned() {
    let (world, _) = guarded(true);
    let mut state = WorldState::initial(&world);
    run(&world, &mut state, "go:millroom", None);
    let events = run(&world, &mut state, "talk:zhoubo", Some(&neutral()));
    assert!(state.heard.contains("zhoubo-sluice") && !state.heard.contains("zhoubo-key"));
    let lines = result_lines(&world, &events);
    let hint = lines.iter().find(|line| line["kind"] == "WITHHELD").unwrap();
    assert_eq!(hint["text"], "周伯好像还有话没说");
    assert!(!lines.iter().any(|line| line["text"].as_str().is_some_and(|text| text.contains("钥匙"))));
    // 沏茶：信任 50 → 65，再问就说了
    let tea = run(&world, &mut state, "tea", None);
    assert!(result_lines(&world, &tea).iter().any(|line| line["text"] == "周伯的信任上升了"));
    let events = run(&world, &mut state, "talk:zhoubo", Some(&neutral()));
    assert!(state.heard.contains("zhoubo-key"));
    assert!(!result_lines(&world, &events).iter().any(|line| line["kind"] == "WITHHELD"));
    // 信任已到上限的动作不再显示；没到就一直能做
    assert!(actions_here(&world, &state).iter().any(|action| action["id"] == "tea"));
}

#[test]
fn a_required_step_behind_a_relation_needs_a_declared_way_to_earn_it() {
    for with_tea in [false, true] {
        let (world, mut chapter) = guarded(with_tea);
        chapter.steps.truncate(1);
        chapter.steps.push(Step { id: "key".into(), goal: Condition::Heard { statement: "zhoubo-key".into() }, description: "问出闸房钥匙在哪".into() });
        let state = WorldState::initial(&world);
        let issues = validate(&world, &state, &chapter);
        if with_tea {
            assert!(issues.is_empty(), "{issues:?}");
        } else {
            assert!(issues.iter().any(|found| found.message.contains("ADJUST_RELATION") && found.message.contains("周伯的信任至少 60")), "{issues:?}");
        }
    }
}

#[test]
fn definitions_reject_relations_on_the_player_and_oversized_adjustments() {
    let (mut world, _) = guarded(true);
    assert!(world.validate().is_ok());
    let tea = world.actions.iter_mut().find(|action| action.id == "tea").unwrap();
    tea.effects[0].kind = EffectKind::AdjustRelation { actor: "zhoubo".into(), measure: Measure::Trust, amount: 40 };
    assert!(world.validate().unwrap_err().contains("1 到 20"));
    let (mut world, _) = guarded(false);
    world.statements[1].when = vec![Condition::Relation { actor: "xiaoman".into(), measure: Measure::Trust, at_least: Some(60), at_most: None }];
    assert!(world.validate().unwrap_err().contains("不是玩家以外的人物"));
    // 小写、大写的量都认
    let parsed: Condition = serde_json::from_value(json!({"type": "RELATION", "actor": "zhoubo", "measure": "TRUST", "atLeast": 60})).unwrap();
    assert_eq!(parsed, Condition::Relation { actor: "zhoubo".into(), measure: Measure::Trust, at_least: Some(60), at_most: None });
}

#[test]
fn anger_fades_as_time_passes_in_worlds_with_time() {
    let (mut world, _) = guarded(false);
    world.time = Some(TimeDef { phases: vec!["清早".into(), "晌午".into(), "傍晚".into()], initial: None });
    world.actions.push(ActionDef { id: "wait".into(), verb: Verb::Wait, target: None, object: None, label: "在院子里等一会儿".into(),
        preconditions: Vec::new(), effects: vec![Effect { kind: EffectKind::AdvanceTime { segments: 1 }, when: Vec::new() }] });
    let mut state = WorldState::initial(&world);
    run(&world, &mut state, "go:millroom", None);
    run(&world, &mut state, "talk:zhoubo", Some(&said("INSULT", "废物", "你就是个废物")));
    let angry = state.mood("zhoubo");
    let events = run(&world, &mut state, "wait", None);
    assert!(state.mood("zhoubo").anger < angry.anger);
    assert!(events.iter().any(|event| matches!(event, Event::NpcMoodChanged { stimulus, .. } if stimulus == "TIME")));
    assert_eq!(state.mood("zhoubo").trust, angry.trust);
}

#[test]
fn private_memories_belong_to_one_person_and_keep_the_latest_eight() {
    let mut events = (0..10).map(|turn| remembered("zhoubo", &format!("第{turn}句"), "嗯。", "NEUTRAL")).collect::<Vec<_>>();
    events.push(remembered("lishen", "李婶好", "好孩子。", "PRAISE"));
    let mine = memories(&events, "zhoubo");
    assert_eq!(mine.len(), MEMORY_LIMIT);
    assert_eq!(mine[0]["playerSaid"], "第2句");
    assert!(mine.iter().all(|memory| memory["playerSaid"] != "李婶好"));
    let long = remembered("zhoubo", &"长".repeat(500), "", "NEUTRAL");
    assert!(matches!(long, Event::NpcRemembered { player_said, .. } if player_said.chars().count() == 200));
    // 记忆不改变状态
    let (world, _) = guarded(false);
    let mut state = WorldState::initial(&world);
    let before = state.clone();
    state.apply(&events[0]);
    assert_eq!(state, before);
    let _ = Place::Gone;
}

#[test]
fn the_speaker_sees_only_their_own_words_memories_and_mood() {
    let (mut world, _) = guarded(true);
    // 一份没取得的材料
    world.materials.push(crate::services::world_model::Material { id: "ledger".into(), title: "账本".into(), content: "三月初八欠面粉两斗".into(), holder: "toolrack".into() });
    let mut state = WorldState::initial(&world);
    let mut history = run(&world, &mut state, "go:millroom", None);
    let talk = run(&world, &mut state, "talk:zhoubo", Some(&neutral()));
    history.extend(talk);
    history.push(remembered("zhoubo", "周伯好", "嗯。", "NEUTRAL"));
    history.push(remembered("lishen", "李婶好", "好孩子。", "PRAISE"));
    let context = speaker_context(&world, &state, &history, "zhoubo", &["zhoubo-sluice".to_string()], true);
    let text = context.to_string();
    assert_eq!(context["mustSayNow"][0], "雨后上游闸口常被树枝堵住，水下不来，水轮就不转。工具架上有柴刀。");
    assert_eq!(context["hasMoreButNotNow"], true);
    assert_eq!(context["you"]["privateAgenda"], "让学徒自己学会照看水渠。");
    assert!(!text.contains("钥匙"), "没说出的话不给他看内容");
    assert!(!text.contains("欠面粉"), "玩家没取得的材料他看不到");
    assert!(text.contains("周伯好") && !text.contains("李婶好"), "只有他自己的记忆");
    assert_eq!(context["feeling"]["mood"], "平静");
    assert_eq!(context["replyMode"], "NEW_STATEMENTS_FIRST");
    // 下一次交谈：说过的话在 saidBefore，这一轮没有要说的，切换为温和承接模式避免重复背诵旧陈述
    let later = speaker_context(&world, &state, &history, "zhoubo", &[], false);
    assert_eq!(later["saidBefore"].as_array().unwrap().len(), 1);
    assert_eq!(later["mustSayNow"], json!([]));
    assert_eq!(later["replyMode"], "GENTLE_FOLLOWUP");
}

const TONE_CORPUS: &str = include_str!("../../../../tests/fixtures/npc-tone-corpus.json");

/// 语气语料（离线）：模拟最坏的判定模型——把每句话里出现的辱骂、威胁词都硬判成辱罵或威胁（证据取那个词，
/// 或取它所在的整个分句）——本地防线一个都不能放行；真正的辱骂威胁给对证据时要认。
#[test]
fn the_tone_corpus_never_lets_a_non_hostile_line_hurt_the_relationship() {
    let corpus: Value = serde_json::from_str(TONE_CORPUS).unwrap();
    let mut false_hostile = Vec::new();
    let mut missed = Vec::new();
    let mut probes = 0;
    for case in corpus["cases"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let expected = case["kind"].as_str().unwrap();
        let hostile = ["INSULT", "THREAT"].contains(&expected);
        for cue in HOSTILE_CUES.iter().filter(|cue| text.contains(**cue)) {
            let clause = text.split(['，', '。', '！', '？', '；']).find(|part| part.contains(cue)).unwrap();
            for kind in ["INSULT", "THREAT"] {
                for evidence in [*cue, clause] {
                    let accepted = accept(Some(&json!({"kind": kind, "confidence": 0.95, "evidence": evidence})), text);
                    probes += 1;
                    if !hostile && accepted.is_some() {
                        false_hostile.push(format!("[{}] {text}（{kind}：{evidence}）", case["group"].as_str().unwrap()));
                    }
                }
            }
            if hostile && accept(Some(&json!({"kind": expected, "confidence": 0.95, "evidence": clause})), text).is_none() {
                missed.push(format!("{text}（{}）", hostile_doubt(text, clause).unwrap_or("证据词不对")));
            }
        }
    }
    println!("硬判 {probes} 次；误判为辱骂或威胁 {}；真辱骂威胁没认 {}", false_hostile.len(), missed.len());
    assert!(false_hostile.is_empty(), "{}", false_hostile.join("\n"));
    assert!(missed.is_empty(), "{}", missed.join("\n"));
    assert!(probes >= 80, "{probes}");
}

#[test]
fn rapport_proposals_boost_affinity_and_warmth_while_negations_and_reports_stay_neutral() {
    let (world, _) = guarded(false);
    let mut state = WorldState::initial(&world);
    let before = state.mood("zhoubo");
    let line = "挤点一起看还能增进感情";
    assert!(has_rapport_candidate(line));
    let accepted = accept(
        Some(&json!({"kind": "COMFORT", "confidence": 0.9, "evidence": "挤点一起看还能增进感情"})),
        line,
    )
    .expect("亲近陪伴提议应被采信");
    let event = react(&world, &state, "zhoubo", &accepted).expect("应触发好感与亲近度上升");
    state.apply(&event);
    let after = state.mood("zhoubo");
    assert!(after.affinity > before.affinity && after.warmth > before.warmth, "{after:?}");
    let lines = result_lines(&world, &[event]);
    assert!(lines.iter().any(|l| l["kind"] == "MOOD" && l["text"] == "周伯的好感上升了"), "{lines:?}");

    for rejected in [
        ("我不想和你一起看。", "一起看"),
        ("别人说挤点一起看还能增进感情。", "挤点一起看还能增进感情"),
        ("要是挤点一起看呢？", "挤点一起看"),
        ("谢谢你啊，帮倒忙，还说一起看。", "一起看"),
    ] {
        assert!(!has_rapport_candidate(rejected.0), "{}", rejected.0);
        assert!(
            accept(
                Some(&json!({"kind": "COMFORT", "confidence": 0.95, "evidence": rejected.1})),
                rejected.0
            )
            .is_none(),
            "{}",
            rejected.0
        );
    }
}
