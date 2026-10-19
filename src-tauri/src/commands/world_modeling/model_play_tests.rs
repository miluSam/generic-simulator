use super::*;
use crate::services::world_model::draft::check_draft;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

/// 一个已建成的磨坊世界（新模型），活动分支 1
fn seeded() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    let draft = check_draft(&serde_json::from_str(include_str!("../../services/world_model/examples/mill.json")).unwrap()).draft.unwrap();
    db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'河湾磨坊','WORLD_MODEL','{}',1)", []).unwrap();
    let definition = json!({"world": draft.world, "model": draft.model});
    store::save_definition(&db, 1, &definition, None).unwrap();
    store::append_chapter(&db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    db
}

fn input(action: Option<&str>, text: Option<&str>, expected: usize) -> ModelPlayTurnInput {
    ModelPlayTurnInput { worldbook_id: 1, action_id: action.map(str::to_string), text: text.map(str::to_string), expected_events: expected }
}

fn quiet(narration: Option<&str>) -> NarrationOutcome {
    NarrationOutcome { narration: narration.map(str::to_string), note: None, calls: Vec::new() }
}

fn play(db: &mut Connection, action: &str) -> Value {
    let expected = store::load_events(db, 1, 1).unwrap().len();
    let turn = input(Some(action), None, expected);
    let prepared = prepare_turn(db, &turn).unwrap();
    commit_turn(db, &turn, prepared, quiet(Some("你照做了。")), None).unwrap()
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
    assert!(prepare_turn(&db, &input(Some("look:sluice"), None, 999)).is_err());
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
    let prepared = prepare_turn(&db, &turn).unwrap();
    assert_eq!(prepared.kind, "NARRATION");
    let again = prepare_turn(&db, &turn).unwrap();
    assert!(commit_turn(&mut db, &turn, again, quiet(None), None).is_err());
    let view = commit_turn(&mut db, &turn, prepared, quiet(Some("你伸了个懒腰。")), None).unwrap();
    assert_eq!(view["turns"][0]["narration"], "你伸了个懒腰。");
    assert!(store::load_events(&db, 1, 1).unwrap().is_empty());
}

#[test]
fn a_stale_screen_cannot_commit_over_a_newer_turn() {
    let mut db = seeded();
    let turn = input(Some("go:millroom"), None, 0);
    let prepared = prepare_turn(&db, &turn).unwrap();
    play(&mut db, "go:sluice");
    assert!(commit_turn(&mut db, &turn, prepared, quiet(Some("x")), None).is_err());
    assert!(prepare_turn(&db, &turn).is_err());
}

#[test]
fn typed_lines_suggest_matching_actions_but_never_negations() {
    let db = seeded();
    let loaded = load(&db, 1).unwrap();
    let ids = |text: &str| match_input(&loaded.world, &loaded.state, text).iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ids("我先去磨房看看"), ["go:millroom"]);
    assert_eq!(ids("去找周伯问问"), ["go:millroom"], "前往某处时说出那里的人也算");
    assert_eq!(ids("从工具架上取下柴刀"), ["take-sickle"]);
    assert_eq!(ids("把柴刀拿上"), ["take-sickle"]);
    assert_eq!(short_names("没送出去的信"), ["信"].map(String::from));
    assert_eq!(short_names("一捆柴"), ["柴", "捆柴"].map(String::from));
    assert_eq!(short_names("铁炉子"), ["炉子"].map(String::from));
    assert!(ids("先不去磨房").is_empty());
    assert!(ids("要不要去磨房？").is_empty());
    assert!(ids("今天天气真好").is_empty());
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
    let prepared = prepare_turn(&db, &input(Some("go:millroom"), None, 0)).unwrap();
    let run = |replies: Vec<&str>| {
        let (model, worker) = scripted(replies.into_iter().map(|text| json!({"narration": text}).to_string()).collect());
        let outcome = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
            .block_on(narrate(&model, Path::new("unused.key"), &prepared.world, &prepared.after, prepared.request.clone()));
        worker.join().unwrap();
        outcome
    };
    // 第一稿把周伯还没说的话写了出来、还把水轮写成转着；重写后采用
    let fixed = run(vec!["周伯说雨后上游闸口常被树枝堵住，水轮转着。", "你走进磨房，水轮停着，周伯在石磨边。"]);
    assert_eq!(fixed.narration.as_deref(), Some("你走进磨房，水轮停着，周伯在石磨边。"));
    assert_eq!(fixed.calls.len(), 2);
    assert_eq!(fixed.calls[0].error.as_ref().unwrap().0, "NARRATION_BOUNDARY");
    // 两稿都越界：不采用，只显示结果
    let dropped = run(vec!["水轮转着。", "水轮已经转着。"]);
    assert!(dropped.narration.is_none() && dropped.note.is_some());
}
