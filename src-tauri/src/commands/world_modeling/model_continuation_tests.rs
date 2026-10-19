use super::*;
use crate::services::world_model::draft::check_draft;
use crate::services::world_model::play::act;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

const CHAPTER_TWO: &str = include_str!("../../services/world_model/examples/mill_chapter2.json");

/// 建好的磨坊世界（新模型），活动分支 1
fn seeded() -> Connection {
    let db = crate::db::open_ephemeral_database().unwrap();
    let draft = check_draft(&serde_json::from_str(include_str!("../../services/world_model/examples/mill.json")).unwrap()).draft.unwrap();
    db.execute("INSERT INTO Worldbook(id,name,sourceType,rawDefinition,activeBranchId) VALUES(1,'河湾磨坊','WORLD_MODEL','{}',1)", []).unwrap();
    store::save_definition(&db, 1, &json!({"world": draft.world, "model": draft.model, "answerPlan": []}), None).unwrap();
    store::append_chapter(&db, 1, 1, &serde_json::to_value(&draft.chapter).unwrap(), "ACTIVE", (0, 0)).unwrap();
    db
}

/// 按按钮顺序玩（不写叙述），返回现在的事件数
fn play(db: &Connection, ids: &[&str]) -> usize {
    for id in ids {
        let loaded = load(db, 1).unwrap();
        let events = act(&loaded.world, &loaded.state, id).unwrap_or_else(|error| panic!("{id}: {error}"));
        store::append_turn(db, 1, 1, None, Some(id), None, &json!([]), &events).unwrap();
    }
    store::load_events(db, 1, 1).unwrap().len()
}

fn first_chapter(db: &Connection) -> usize {
    play(db, &["go:millroom", "talk:zhoubo", "go:yard", "take-sickle", "go:sluice", "clear-branches", "raise-gate"])
}

type Reply = Box<dyn Fn(&Value) -> String + Send>;

/// 本机回环：按顺序回答每一次请求，回答由请求正文算出（不连外网、不用密钥）
fn scripted(replies: Vec<Reply>) -> (ResolvedModelConfig, std::thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for reply in replies {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 8192];
            let (end, length) = loop {
                let count = socket.read(&mut buffer).unwrap();
                assert!(count > 0);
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
            let body: Value = serde_json::from_slice(&bytes[end..end + length]).unwrap();
            let content = reply(&body);
            let response = json!({"choices": [{"message": {"content": content}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 10}}).to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response).unwrap();
            seen.push(body);
        }
        seen
    });
    (ResolvedModelConfig { name: "author-fixture".into(), provider: Some("loopback".into()), api_url: format!("http://{address}"),
        api_key: None, protocol: Some("openai-chat".into()), network_mode: Some("DIRECT".into()) }, worker)
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
}

fn user_input(body: &Value) -> Value {
    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap()
}

fn author(chapter: Value) -> Reply {
    Box::new(move |_| chapter.to_string())
}

fn approve() -> Reply {
    Box::new(|body| json!({"approved": true, "reviewedPaths": user_input(body)["requiredPaths"], "issues": []}).to_string())
}

fn input(expected: usize, direction: Option<&str>) -> ContinueChapterInput {
    ContinueChapterInput { worldbook_id: 1, direction: direction.map(str::to_string), previous_problems: Vec::new(), expected_events: expected }
}

#[test]
fn a_finished_chapter_continues_from_the_current_state_and_the_new_one_plays_through() {
    let mut db = seeded();
    let events = first_chapter(&db);
    let (model, worker) = scripted(vec![author(serde_json::from_str(CHAPTER_TWO).unwrap()), approve()]);
    let result = block_on(continue_chapter(&mut db, &model, Path::new("unused.key"), &input(events, Some("想去村里走走")))).unwrap();
    let seen = worker.join().unwrap();
    assert_eq!(result["continued"], true, "{result}");
    // 作者看到此刻的世界、上一章与玩家的方向；看不到宿主自动提供的动作
    let brief = seen[0]["messages"][1]["content"].as_str().unwrap();
    assert!(brief.contains("\"playerAt\":\"上游闸口\"") && brief.contains("想去村里走走") && brief.contains("让水轮转起来"));
    assert!(!brief.contains("\"go:millroom\""));
    assert_eq!(user_input(&seen[1])["contract"], "AUTHORING_CHAPTER_MODEL_V1");
    // 新的一章从现在开始：第 2 章，没有回合，上一章的收尾留作回顾
    let state = &result["state"];
    assert_eq!(state["chapter"]["number"], 2);
    assert_eq!(state["chapter"]["title"], "送面粉");
    assert_eq!(state["turns"], json!([]));
    assert_eq!(state["earlierChapters"][0]["title"], "让水轮转起来");
    let chapters = store::load_chapters(&db, 1, 1).unwrap();
    assert_eq!((chapters[0].status.as_str(), chapters[1].status.as_str()), ("DONE", "ACTIVE"));
    assert_eq!((chapters[1].start_event, chapters[1].start_turn), (events, 7));
    // 新地点、新物品、新人物都在世界里，按步骤玩完第二章
    play(&db, &["go:yard", "go:millroom", "take-flour", "go:yard", "go:village", "give-flour"]);
    let loaded = load(&db, 1).unwrap();
    let progress = chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter);
    assert_eq!(progress["finished"], true, "{progress}");
    // 交到李婶手里的面粉不再显示「扛起面粉袋」
    let shown = crate::services::world_model::play::actions_here(&loaded.world, &loaded.state);
    assert!(shown.iter().all(|action| action["id"] != "take-flour"), "{shown:?}");
}

#[test]
fn local_problems_go_back_to_the_author_before_review() {
    let mut db = seeded();
    let events = first_chapter(&db);
    let mut broken: Value = serde_json::from_str(CHAPTER_TWO).unwrap();
    broken["chapter"]["additions"]["routes"] = json!([]);
    let (model, worker) = scripted(vec![author(broken), author(serde_json::from_str(CHAPTER_TWO).unwrap()), approve()]);
    let result = block_on(continue_chapter(&mut db, &model, Path::new("unused.key"), &input(events, None))).unwrap();
    let seen = worker.join().unwrap();
    assert_eq!(result["continued"], true);
    assert_eq!(result["autoFixes"], 1);
    assert!(seen[1]["messages"][1]["content"].as_str().unwrap().contains("走不到新地点「村口」"));
}

#[test]
fn a_rejected_chapter_changes_nothing_and_tells_the_player_why() {
    let mut db = seeded();
    let events = first_chapter(&db);
    let reject: Reply = Box::new(|body| {
        let input = user_input(body);
        json!({"approved": false, "reviewedPaths": input["requiredPaths"], "issues": [{"path": "/plan/chapter/opening", "code": "OTHER_UNSUPPORTED",
            "quote": "水轮又吱呀吱呀地转起来了", "reason": "测试用的拒绝"}]}).to_string()
    });
    // 片段修订没给出可用的改动：不再复核，直接交给玩家
    let no_edits: Reply = Box::new(|_| json!({"edits": []}).to_string());
    let (model, worker) = scripted(vec![author(serde_json::from_str(CHAPTER_TWO).unwrap()), reject, no_edits]);
    let result = block_on(continue_chapter(&mut db, &model, Path::new("unused.key"), &input(events, None))).unwrap();
    worker.join().unwrap();
    assert_eq!(result["continued"], false);
    assert!(result["problems"][0].as_str().unwrap().starts_with("下一章开场"), "{result}");
    assert_eq!(store::load_chapters(&db, 1, 1).unwrap().len(), 1);
}

#[test]
fn only_a_finished_chapter_on_the_screen_the_player_saw_can_continue() {
    let mut db = seeded();
    let partway = play(&db, &["go:millroom", "talk:zhoubo"]);
    let (model, _) = scripted(Vec::new());
    let error = block_on(continue_chapter(&mut db, &model, Path::new("unused.key"), &input(partway, None))).unwrap_err();
    assert!(error.contains("还没结束"));
    let events = play(&db, &["go:yard", "take-sickle", "go:sluice", "clear-branches", "raise-gate"]);
    let error = block_on(continue_chapter(&mut db, &model, Path::new("unused.key"), &input(events - 1, None))).unwrap_err();
    assert!(error.contains("已经变了"));
}
