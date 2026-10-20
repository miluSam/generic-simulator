use super::*;
use crate::services::world_model::draft::check_draft;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

/// 一个已建成的磨坊世界（新模型），活动分支 1
pub(super) fn seeded() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    let draft = check_draft(&serde_json::from_str(include_str!("../../services/world_model/examples/mill.json")).unwrap()).draft.unwrap();
    db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'河湾磨坊','WORLD_MODEL','{}',1)", []).unwrap();
    let definition = json!({"world": draft.world, "model": draft.model});
    store::save_definition(&db, 1, &definition, None).unwrap();
    store::append_chapter(&db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    db
}

pub(super) fn input(action: Option<&str>, text: Option<&str>, expected: usize) -> ModelPlayTurnInput {
    ModelPlayTurnInput { worldbook_id: 1, action_id: action.map(str::to_string), text: text.map(str::to_string), expected_events: expected }
}

fn quiet(narration: Option<&str>) -> NarrationOutcome {
    NarrationOutcome { narration: narration.map(str::to_string), note: None, calls: Vec::new() }
}

pub(super) fn play(db: &mut Connection, action: &str) -> Value {
    let expected = store::load_events(db, 1, 1).unwrap().len();
    let turn = input(Some(action), None, expected);
    let prepared = prepare_turn(db, &turn, Some(&npc::neutral())).unwrap();
    commit_turn(db, &turn, prepared, quiet(Some("你照做了。"))).unwrap()
}

#[test]
fn a_chapter_plays_through_with_buttons_and_closes() {
    let mut db = seeded();
    let start = view(&db, 1, &load(&db, 1).unwrap()).unwrap();
    assert_eq!(start["location"]["name"], "磨坊院子");
    assert_eq!(start["chapter"]["current"], 0);
    let after_talk = { play(&mut db, "go:millroom"); play(&mut db, "talk:zhoubo") };
    assert_eq!(after_talk["chapter"]["steps"][0]["done"], true);
    let result = &after_talk["turns"][1]["result"];
    assert!(result.as_array().unwrap().iter().any(|line| line["kind"] == "STATEMENT"));
    assert!(result.as_array().unwrap().iter().any(|line| line["text"] == "完成：问周伯水轮为什么停了"));
    for action in ["go:yard", "take-sickle", "go:sluice", "clear-branches"] {
        play(&mut db, action);
    }
    let done = play(&mut db, "raise-gate");
    assert_eq!(done["chapter"]["finished"], true);
    assert!(done["chapter"]["closing"]["resolution"].as_str().unwrap().contains("水轮又吱呀吱呀地转了起来"));
    assert_eq!(done["actions"], json!([]));
    let status: String = db.query_row("SELECT status FROM WorldChapter WHERE worldbookId=1", [], |row| row.get(0)).unwrap();
    assert_eq!(status, "DONE");
    // 章节结束后不能再结算
    assert!(prepare_turn(&db, &input(Some("look:sluice"), None, 999), Some(&npc::neutral())).is_err());
}

#[test]
fn an_impossible_action_is_recorded_with_its_reason_and_changes_nothing() {
    let mut db = seeded();
    play(&mut db, "go:sluice");
    let after = play(&mut db, "clear-branches");
    let result = after["turns"][1]["result"].as_array().unwrap();
    assert_eq!(result[0]["kind"], "FAILED");
    assert!(result[0]["text"].as_str().unwrap().contains("柴刀"));
    assert_eq!(store::load_events(&db, 1, 1).unwrap().len(), 2, "只有前往闸口的两个事件");
}

#[test]
fn a_description_turn_changes_nothing_and_needs_a_narration() {
    let mut db = seeded();
    let turn = input(None, Some("我在院子里伸了个懒腰"), 0);
    let prepared = prepare_turn(&db, &turn, Some(&npc::neutral())).unwrap();
    assert_eq!(prepared.kind, "NARRATION");
    let again = prepare_turn(&db, &turn, Some(&npc::neutral())).unwrap();
    assert!(commit_turn(&mut db, &turn, again, quiet(None)).is_err());
    let view = commit_turn(&mut db, &turn, prepared, quiet(Some("你伸了个懒腰。"))).unwrap();
    assert_eq!(view["turns"][0]["narration"], "你伸了个懒腰。");
    assert!(store::load_events(&db, 1, 1).unwrap().is_empty());
}

#[test]
fn a_stale_screen_cannot_commit_over_a_newer_turn() {
    let mut db = seeded();
    let turn = input(Some("go:millroom"), None, 0);
    let prepared = prepare_turn(&db, &turn, Some(&npc::neutral())).unwrap();
    play(&mut db, "go:sluice");
    assert!(commit_turn(&mut db, &turn, prepared, quiet(Some("x"))).is_err());
    assert!(prepare_turn(&db, &turn, Some(&npc::neutral())).is_err());
}

#[test]
fn typed_lines_are_read_against_the_current_step() {
    let mut db = seeded();
    let read = |db: &Connection, text: &str| {
        let value = read_input(&load(db, 1).unwrap(), text);
        (value["kind"].as_str().unwrap().to_string(), value["action"]["id"].as_str().unwrap_or_default().to_string())
    };
    let pair = |kind: &str, id: &str| (kind.to_string(), id.to_string());
    // 第一步是问周伯；去磨房只是去找他（到了还要交谈），算一个普通动作
    assert_eq!(read(&db, "我先去磨房看看"), pair("ACTION", "go:millroom"));
    assert_eq!(read(&db, "去找周伯问问"), pair("ACTION", "go:millroom"));
    assert_eq!(read(&db, "从工具架上取下柴刀"), pair("ACTION", "take-sickle"));
    assert_eq!(read(&db, "把柴刀拿上"), pair("ACTION", "take-sickle"));
    assert_eq!(read(&db, "先不去磨房").0, "BLOCKED");
    assert_eq!(read(&db, "要不要去磨房？").0, "BLOCKED");
    assert_eq!(read(&db, "今天天气真好").0, "NARRATION");
    // 先去再做：第一个动作是移动
    assert_eq!(read(&db, "去闸口用柴刀砍树枝"), pair("ACTION", "go:sluice"));
    play(&mut db, "go:millroom");
    assert_eq!(read(&db, "周伯，水轮怎么不转了？"), pair("STEP", "talk:zhoubo"));
    assert_eq!(read(&db, "问问他水轮的事"), pair("STEP", "talk:zhoubo"));
    // 不相邻的闸口：沿路线一次走过去（第 7 阶段寻路）
    assert_eq!(read(&db, "我去闸口看看"), pair("ACTION", "go:sluice"));
    // 想做的动作此刻做不了：直接说原因
    let walked = play(&mut db, "go:sluice");
    let lines = walked["turns"].as_array().unwrap().last().unwrap()["result"].as_array().unwrap().iter()
        .map(|line| line["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(lines, ["来到磨坊院子", "来到上游闸口"], "一回合里逐段走到");
    let blocked = read_input(&load(&db, 1).unwrap(), "用柴刀把树枝砍开");
    assert_eq!(blocked["kind"], "BLOCKED", "{blocked}");
    assert!(blocked["reason"].as_str().unwrap().contains("柴刀"), "{blocked}");
}

fn scripted(replies: Vec<String>) -> (ResolvedModelConfig, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        for content in replies {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 8192];
            let (end, length) = loop {
                let count = socket.read(&mut buffer).unwrap();
                bytes.extend_from_slice(&buffer[..count]);
                if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let length = String::from_utf8_lossy(&bytes[..end]).lines().find_map(|line| line.split_once(':')
                        .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .map(|(_, value)| value.trim().parse::<usize>().unwrap())).unwrap();
                    break (end + 4, length);
                }
            };
            while bytes.len() < end + length {
                let count = socket.read(&mut buffer).unwrap();
                bytes.extend_from_slice(&buffer[..count]);
            }
            let response = json!({"choices": [{"message": {"content": content}, "finish_reason": "stop"}]}).to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
        }
    });
    (ResolvedModelConfig { name: "narrator-fixture".into(), provider: Some("loopback".into()), api_url: format!("http://{address}"),
        api_key: None, protocol: Some("openai-chat".into()), network_mode: Some("DIRECT".into()) }, worker)
}

#[test]
fn a_narration_that_leaks_is_rewritten_once_and_dropped_if_it_still_leaks() {
    let db = seeded();
    let prepared = prepare_turn(&db, &input(Some("go:millroom"), None, 0), Some(&npc::neutral())).unwrap();
    let run_with = |replies: Vec<&str>, closing: Option<&str>| {
        let (model, worker) = scripted(replies.into_iter().map(|text| json!({"narration": text}).to_string()).collect());
        let outcome = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
            .block_on(narrate(&model, Path::new("unused.key"), &prepared.world, &prepared.after, prepared.request.clone(), closing));
        worker.join().unwrap();
        outcome
    };
    let run = |replies: Vec<&str>| run_with(replies, None);
    // 第一稿把周伯还没说的话写了出来、还把水轮写成转着；重写后采用
    let fixed = run(vec!["周伯说雨后上游闸口常被树枝堵住，水轮转着。", "你走进磨房，水轮停着，周伯在石磨边。"]);
    assert_eq!(fixed.narration.as_deref(), Some("你走进磨房，水轮停着，周伯在石磨边。"));
    assert_eq!(fixed.calls.len(), 2);
    assert_eq!(fixed.calls[0].error.as_ref().unwrap().0, "NARRATION_BOUNDARY");
    // 两稿都越界：不采用，只显示结果
    let dropped = run(vec!["水轮转着。", "水轮已经转着。"]);
    assert!(dropped.narration.is_none() && dropped.note.is_some());
    // 做完本章的这一轮：正文抄了收尾就重写（收尾另用卡片显示）
    let closing = "水轮又吱呀吱呀地转了起来，面粉的香气飘满了院子。";
    let ended = run_with(vec!["你拉起闸门。水轮又吱呀吱呀地转了起来，面粉的香气飘满了院子。", "你转动绞盘，闸门一点点升起。"], Some(closing));
    assert_eq!(ended.narration.as_deref(), Some("你转动绞盘，闸门一点点升起。"));
    assert!(ended.calls[0].error.as_ref().unwrap().1.contains("收尾"));
}

#[test]
fn typed_words_to_a_person_are_answered_by_them_and_change_their_mood_and_memory() {
    let mut db = seeded();
    play(&mut db, "go:millroom");
    let text = "你这个老糊涂，真没用！水轮怎么停了？";
    let turn = input(Some("talk:zhoubo"), Some(text), store::load_events(&db, 1, 1).unwrap().len());
    // 没配 Jev：判定与台词合成一次调用，结算时先不改情绪
    let mut prepared = prepare_turn(&db, &turn, None).unwrap();
    assert_eq!(dialogue::addressed(&prepared.world, &turn).as_deref(), Some("zhoubo"));
    let tone = json!({"kind": "INSULT", "confidence": 0.9, "evidence": "真没用"});
    let (model, worker) = scripted(vec![
        // 第一稿把停着的水轮说成转着：带着问题重写
        json!({"tone": tone, "speech": "周伯哼了一声：「水轮转着呢，你看什么？」"}).to_string(),
        json!({"tone": {"kind": "NEUTRAL", "confidence": 0.9, "evidence": ""},
            "speech": "周伯把烟袋往桌上一磕：「没用？雨后上游闸口常被树枝堵住，水下不来。工具架上有柴刀，自己去。」"}).to_string(),
        // 自述核验：没有问题
        json!({"unsupported": []}).to_string(),
    ]);
    let spoken = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
        .block_on(dialogue::speak(&model, Path::new("unused.key"), &prepared, "zhoubo", text, true));
    worker.join().unwrap();
    assert_eq!(spoken.outcome.calls.len(), 3);
    assert_eq!(spoken.outcome.calls[0].error.as_ref().unwrap().0, "NARRATION_BOUNDARY");
    let speech = spoken.outcome.narration.clone().unwrap();
    assert!(speech.contains("烟袋"));
    // 判定取第一次的回答（辱骂），经本地校验后改情绪；再记一条私有记忆
    dialogue::settle(&mut prepared, "zhoubo", Some(text), dialogue::Tone::Merged(spoken.tone), Some(&speech));
    assert!(prepared.events.iter().any(|event| matches!(event, Event::NpcMoodChanged { stimulus, .. } if stimulus == "INSULT")));
    assert!(prepared.result.iter().any(|line| line["kind"] == "MOOD"));
    let view = commit_turn(&mut db, &turn, prepared, spoken.outcome).unwrap();
    assert_eq!(view["people"], json!([{"name": "周伯", "mood": "有点恼火"}]));
    assert_eq!(view["turns"].as_array().unwrap().last().unwrap()["narration"], json!(speech));
    let events = store::load_events(&db, 1, 1).unwrap();
    let memories = npc::memories(&events, "zhoubo");
    assert_eq!(memories.len(), 1);
    assert_eq!(memories[0]["playerSaid"], text);
    assert_eq!(memories[0]["playerTone"], "INSULT");
    // 记忆随分支走：复制到另一分支后，原分支再交谈不影响它
    store::restore_events(&db, 1, 2, Some(&store::snapshot_events(&db, 1, 1).unwrap())).unwrap();
    play(&mut db, "talk:zhoubo");
    assert_eq!(npc::memories(&store::load_events(&db, 1, 2).unwrap(), "zhoubo").len(), 1);
    assert_eq!(npc::memories(&store::load_events(&db, 1, 1).unwrap(), "zhoubo").len(), 1, "点按钮又没听到新话：不记");
}

#[test]
fn a_reading_that_cannot_be_trusted_leaves_the_mood_alone_and_the_talk_goes_on() {
    let db = seeded();
    let mut db = db;
    play(&mut db, "go:millroom");
    let text = "周伯，我不是在骂你，水轮怎么了？";
    let turn = input(Some("talk:zhoubo"), Some(text), store::load_events(&db, 1, 1).unwrap().len());
    let mut prepared = prepare_turn(&db, &turn, None).unwrap();
    // 模型把否定当成辱骂，但证据「骂你」没有辱骂的词：本地校验不认，按判定不可靠处理
    dialogue::settle(&mut prepared, "zhoubo", Some(text), dialogue::Tone::Merged(Some(json!({"kind": "INSULT", "confidence": 0.9, "evidence": "骂你"}))), None);
    assert!(!prepared.events.iter().any(|event| matches!(event, Event::NpcMoodChanged { .. })));
    assert!(prepared.events.iter().any(|event| matches!(event, Event::StatementHeard { .. })));
    assert!(prepared.events.iter().any(|event| matches!(event, Event::NpcRemembered { stimulus, .. } if stimulus == "UNKNOWN")));
}
