use super::*;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};

const CORPUS: &str = include_str!("../../../../tests/fixtures/player-phrasing-corpus.json");

fn verb(text: &str) -> Verb {
    serde_json::from_value(Value::String(text.into())).unwrap()
}

/// 语料里的一个场景按游玩时的样子摆出来：此处的动作、人、出口、观察所在地点，当前步骤对应的动作
fn scene(corpus: &Value, id: &str) -> Scene {
    let scene = &corpus["scenes"][id];
    let world = &corpus["worlds"][scene["world"].as_str().unwrap()];
    let aliases = |name: &str| -> Vec<String> {
        std::iter::once(name.to_string()).chain(world["aliases"][name].as_array().into_iter().flatten()
            .filter_map(Value::as_str).map(str::to_string)).collect()
    };
    let fill = |template: &str, target: &str| template.replace("{target}", target);
    let list = |key: &str| scene[key].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect::<Vec<_>>();
    let location = scene["location"].as_str().unwrap().to_string();
    let mut choices = Vec::new();
    let choice = |id: String, label: String, verb: Verb, target: Vec<String>, place: bool| Choice {
        id, label, verb, target, object: Vec::new(), target_is_place: place, advances: false };
    for actor in list("actors") {
        choices.push(choice(format!("talk:{actor}"), fill(world["labels"]["talk"].as_str().unwrap(), &actor), Verb::Talk, aliases(&actor), false));
    }
    for exit in list("exits") {
        choices.push(choice(format!("go:{exit}"), fill(world["labels"]["go"].as_str().unwrap(), &exit), Verb::Go, aliases(&exit), true));
    }
    choices.push(choice(format!("look:{location}"), fill(world["labels"]["look"].as_str().unwrap(), &location), Verb::Look, vec![location.clone()], true));
    let items = list("items");
    for action in world["actions"].as_array().unwrap() {
        let legacy = &action["legacy"];
        if legacy["kind"] == "ITEM" && !items.iter().any(|item| Some(item.as_str()) == legacy["item"].as_str()) {
            continue;
        }
        let label = action["label"].as_str().unwrap().to_string();
        let mut entry = choice(label.clone(), label, verb(action["verb"].as_str().unwrap()),
            action["target"].as_str().map(aliases).unwrap_or_default(), false);
        entry.object = action["object"].as_str().map(aliases).unwrap_or_default();
        choices.push(entry);
    }
    // 当前步骤：同动词同目标的动作就是它；没有就按步骤补一个（翻工作台抽屉）
    let (step_verb, step_target) = (verb(scene["step"]["verb"].as_str().unwrap()), scene["step"]["target"].as_str().unwrap());
    let existing = choices.iter_mut().find(|choice| choice.verb == step_verb && choice.target.first().map(String::as_str) == Some(step_target));
    let step_id = match existing {
        Some(choice) => {
            choice.advances = true;
            choice.id.clone()
        }
        None => {
            let mut entry = choice("step".into(), scene["step"]["description"].as_str().unwrap().into(), step_verb, aliases(step_target), false);
            entry.advances = true;
            choices.push(entry);
            "step".into()
        }
    };
    // 这个世界里的路线（各场景的出口拼起来，双向）与别处的地点
    let mut routes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for other in corpus["scenes"].as_object().unwrap().values().filter(|other| other["world"] == scene["world"]) {
        let from = other["location"].as_str().unwrap().to_string();
        for exit in other["exits"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()) {
            routes.entry(from.clone()).or_default().insert(exit.clone());
            routes.entry(exit).or_default().insert(from.clone());
        }
    }
    let exits = list("exits");
    let mut extra = Vec::new();
    let elsewhere = routes.keys().filter(|place| **place != location).map(|place| {
        // 去那里的第一段路
        let mut first: BTreeMap<String, String> = BTreeMap::new();
        let mut queue = VecDeque::new();
        for exit in &exits {
            first.insert(exit.clone(), exit.clone());
            queue.push_back(exit.clone());
        }
        while let Some(at) = queue.pop_front() {
            for next in routes.get(&at).into_iter().flatten() {
                if *next != location && !first.contains_key(next) {
                    let hop = first[&at].clone();
                    first.insert(next.clone(), hop);
                    queue.push_back(next.clone());
                }
            }
        }
        // 不相邻但走得到的地点：新模型一次走过去（设计 4.12）
        if first.contains_key(place) && !exits.contains(place) {
            extra.push(choice(format!("go:{place}"), fill(world["labels"]["go"].as_str().unwrap(), place), Verb::Go, aliases(place), true));
        }
        (aliases(place), first.contains_key(place).then(|| format!("go:{place}")))
    }).collect();
    choices.extend(extra);
    let step_look = matches!(step_verb, Verb::Look | Verb::Search | Verb::Read).then(|| step_id.clone());
    Scene { here: vec![location.clone()], choices, elsewhere, step_look, here_look: Some(format!("look:{location}")), abilities: Vec::new() }
}

fn outcome(scene: &Scene, reading: &Reading) -> (String, Option<String>) {
    let label = |id: &str| scene.choices.iter().find(|choice| choice.id == id).map(|choice| choice.label.clone());
    match reading {
        Reading::Step { .. } => ("STEP".into(), None),
        Reading::Action { action } => ("ACTION".into(), label(action)),
        Reading::Ambiguous { .. } | Reading::Blocked { .. }
        | Reading::FreeAction { .. } | Reading::RerouteSuggested => ("BLOCK".into(), None),
        Reading::Narration => ("NARRATION".into(), None),
    }
}

#[test]
fn the_player_phrasing_corpus_reads_better_than_the_front_end_baseline() {
    let corpus: Value = serde_json::from_str(CORPUS).unwrap();
    let mut by_kind: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut misses = Vec::new();
    let mut false_triggers = 0;
    for case in corpus["cases"].as_array().unwrap() {
        let id = case["scene"].as_str().unwrap();
        let scene = scene(&corpus, id);
        let text = case["text"].as_str().unwrap();
        let (kind, action) = outcome(&scene, &interpret(&scene, text));
        let expected = case["expect"]["kind"].as_str().unwrap();
        let hit = kind == expected && (expected != "ACTION" || action.as_deref() == case["expect"]["action"].as_str());
        let entry = by_kind.entry(expected.to_string()).or_default();
        entry.1 += 1;
        if hit {
            entry.0 += 1;
        } else {
            misses.push(format!("[{id}] {text} → 期望 {expected}{} 实际 {kind}{}",
                case["expect"]["action"].as_str().map(|a| format!("（{a}）")).unwrap_or_default(),
                action.map(|a| format!("（{a}）")).unwrap_or_default()));
        }
        if ["NARRATION", "BLOCK"].contains(&expected) && ["STEP", "ACTION"].contains(&kind.as_str()) {
            false_triggers += 1;
        }
    }
    let hits = by_kind.values().map(|(hit, _)| hit).sum::<usize>();
    let total = by_kind.values().map(|(_, all)| all).sum::<usize>();
    println!("命中 {hits}/{total}；{by_kind:?}；误触发 {false_triggers}\n{}", misses.join("\n"));
    // 基线（现行前端）：103/169，误触发 2，拦下 6/20
    assert!(hits >= 165, "命中 {hits}/{total}\n{}", misses.join("\n"));
    assert_eq!(by_kind["BLOCK"], (20, 20), "{}", misses.join("\n"));
    assert_eq!(false_triggers, 0, "{}", misses.join("\n"));
}


fn look(id: &str, names: &[&str]) -> Choice {
    Choice { id: id.into(), label: format!("看看{}", names[0]), verb: Verb::Look, target: names.iter().map(|n| n.to_string()).collect(),
        object: Vec::new(), target_is_place: false, advances: false }
}

#[test]
fn the_thing_after_de_is_what_is_looked_at_and_its_spoken_name_counts() {
    // 「电杆上钉着的那块牌子」看的是牌子：「电杆」只是修饰，「牌子」就是「铁牌」
    let scene = Scene { here: vec!["老街东头".into()], choices: vec![look("pole", &["歪电杆"]), look("sign", &["电杆上的铁牌"])], ..Default::default() };
    assert_eq!(interpret(&scene, "看看电杆上钉着的那块牌子"), Reading::Action { action: "sign".into() });
    assert_eq!(interpret(&scene, "抬头看看那根歪电杆"), Reading::Action { action: "pole".into() });
    // 「电杆和牌子」是两样，都要看：请玩家选
    assert!(matches!(interpret(&scene, "看看电杆和牌子"), Reading::Ambiguous { .. }));
}

#[test]
fn asking_around_with_one_person_present_means_asking_them() {
    let talk = Choice { id: "talk:auntie".into(), label: "与卖布头的婶子交谈".into(), verb: Verb::Talk, target: vec!["卖布头的婶子".into()],
        object: Vec::new(), target_is_place: false, advances: true };
    let scene = Scene { here: vec!["集市".into()], choices: vec![talk], ..Default::default() };
    assert_eq!(interpret(&scene, "在集市上打听林秀云的下落"), Reading::Step { action: "talk:auntie".into() });
    assert_eq!(interpret(&scene, "集市上人来人往，吆喝声此起彼伏"), Reading::Narration);
}

#[test]
fn going_indoors_and_calling_someone_who_is_elsewhere() {
    let go = Choice { id: "go:station".into(), label: "前往护林站屋里".into(), verb: Verb::Go, target: vec!["护林站屋里".into()],
        object: Vec::new(), target_is_place: true, advances: false };
    // 别处的地点：名字在前，后面是在那里的人
    let scene = Scene { here: vec!["院子".into()], choices: vec![go],
        elsewhere: vec![(vec!["护林站屋里".into(), "老周".into()], Some("go:station".into()))], ..Default::default() };
    assert_eq!(interpret(&scene, "进屋"), Reading::Action { action: "go:station".into() });
    assert!(matches!(interpret(&scene, "老周，你下山走哪条路？"), Reading::Blocked { reason } if reason.contains("老周不在这里")));
}

#[test]
fn asking_someone_to_hand_back_what_the_step_needs() {
    let talk = Choice { id: "talk:wangyue".into(), label: "与王悦交谈".into(), verb: Verb::Talk, target: vec!["王悦".into()],
        object: Vec::new(), target_is_place: false, advances: false };
    let back = Choice { id: "ask-back".into(), label: "请王悦把手电筒还回来".into(), verb: Verb::Give, target: vec!["红光手电筒".into()],
        object: Vec::new(), target_is_place: false, advances: true };
    let scene = Scene { here: vec!["教室".into()], choices: vec![talk, back], ..Default::default() };
    assert_eq!(interpret(&scene, "王悦，手电筒用完了吧？还给我吧"), Reading::Step { action: "ask-back".into() });
    assert_eq!(interpret(&scene, "跟王悦要回手电筒"), Reading::Step { action: "ask-back".into() });
    assert_eq!(interpret(&scene, "王悦，你月偏食那天看到了吗？"), Reading::Action { action: "talk:wangyue".into() });
}

fn linxi_astronomy_scene(wangyue_advances: bool, include_wangyue: bool, include_suwan: bool) -> Scene {
    let mut choices = Vec::new();
    if include_wangyue {
        choices.push(Choice {
            id: "talk:wangyue".into(),
            label: "与王悦交谈".into(),
            verb: Verb::Talk,
            target: vec!["王悦".into()],
            object: Vec::new(),
            target_is_place: false,
            advances: wangyue_advances,
        });
    }
    if include_suwan {
        choices.push(Choice {
            id: "talk:suwan".into(),
            label: "与苏晚交谈".into(),
            verb: Verb::Talk,
            target: vec!["苏晚".into()],
            object: Vec::new(),
            target_is_place: false,
            advances: false,
        });
    }
    choices.push(Choice {
        id: "go:office".into(),
        label: "前往物理办公室".into(),
        verb: Verb::Go,
        target: vec!["物理办公室".into()],
        object: Vec::new(),
        target_is_place: true,
        advances: false,
    });
    choices.push(Choice {
        id: "look:classroom".into(),
        label: "观察高二（3）班教室".into(),
        verb: Verb::Look,
        target: vec!["高二（3）班教室".into(), "教室".into()],
        object: Vec::new(),
        target_is_place: true,
        advances: false,
    });
    Scene {
        here: vec!["高二（3）班教室".into(), "教室".into()],
        choices,
        elsewhere: vec![(vec!["物理办公室".into()], Some("go:office".into()))],
        step_look: None,
        here_look: Some("look:classroom".into()),
        abilities: Vec::new(),
    }
}

#[test]
fn social_look_and_colloquial_proposals_do_not_misread_as_place_inspection() {
    // 临溪天文社第 4 章《多一把椅子》：在场只有王悦且交谈推进当前步骤
    let step_scene = linxi_astronomy_scene(true, true, false);
    for proposal in [
        "挤点一起看还能增进感情",
        "别去物理办公室借了，咱们挤一挤一起看",
        "要不别借了，咱俩挤挤看行不行？",
        "「挤一挤就够坐了」",
        "别借了",
        "在教室里一起看月食吧，咱们挤一挤",
    ] {
        assert_eq!(
            interpret(&step_scene, proposal),
            Reading::Step { action: "talk:wangyue".into() },
            "proposal: {proposal}"
        );
    }

    // 交谈不推进当前步骤时返回 Action
    let action_scene = linxi_astronomy_scene(false, true, false);
    assert_eq!(
        interpret(&action_scene, "挤点一起看还能增进感情"),
        Reading::Action { action: "talk:wangyue".into() }
    );

    // 具体移动/查看与静态发呆描写、拒绝交谈均不受影响
    assert_eq!(
        interpret(&step_scene, "去物理办公室借折叠椅"),
        Reading::Action { action: "go:office".into() }
    );
    for inspect_phrase in ["看看这里", "四处看看", "仔细观察", "观察教室"] {
        assert_eq!(
            interpret(&step_scene, inspect_phrase),
            Reading::Action { action: "look:classroom".into() },
            "inspect: {inspect_phrase}"
        );
    }
    assert_eq!(interpret(&step_scene, "静静发呆，一起听风声"), Reading::Narration);
    assert!(matches!(
        interpret(&step_scene, "先别问王悦了，算了"),
        Reading::Blocked { .. }
    ));

    // 无人在场时，社交/抽象/活动类「看」绝不误落入「观察教室」
    let empty_scene = linxi_astronomy_scene(false, false, false);
    for non_inspect in [
        "挤点一起看还能增进感情",
        "陪你看月食",
        "看看星星",
        "看情况",
        "看热闹",
        "给王悦看",
        "让王悦看看",
    ] {
        assert_eq!(
            interpret(&empty_scene, non_inspect),
            Reading::Narration,
            "non_inspect: {non_inspect}"
        );
    }
    assert_eq!(
        interpret(&empty_scene, "看看这里"),
        Reading::Action { action: "look:classroom".into() }
    );

    // 多人在场：有推进当前步骤的人物选它，否则 Ambiguous
    let multi_step = linxi_astronomy_scene(true, true, true);
    assert_eq!(
        interpret(&multi_step, "挤点一起看还能增进感情"),
        Reading::Step { action: "talk:wangyue".into() }
    );
    let multi_ambig = linxi_astronomy_scene(false, true, true);
    assert_eq!(
        interpret(&multi_ambig, "挤点一起看还能增进感情"),
        Reading::Ambiguous {
            actions: vec!["talk:wangyue".into(), "talk:suwan".into()]
        }
    );
}
