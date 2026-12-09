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
        api_key: None, protocol: Some("openai-chat".into()), network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None, }, worker)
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

#[test]
fn continuation_binds_worldbook_id_on_all_logs_emits_stages_and_protects_opening_anchor() {
    let mut db = seeded();
    let events = first_chapter(&db);
    let mut broken: Value = serde_json::from_str(CHAPTER_TWO).unwrap();
    broken["chapter"]["additions"]["routes"] = json!([]);

    let mut needs_repair: Value = serde_json::from_str(CHAPTER_TWO).unwrap();
    needs_repair["chapter"]["opening"] = json!(
        "小满站在上游闸口旁，水轮在磨房外转动。李婶托人捎话说家里等着用面粉蒸馒头。"
    );

    let reject_once: Reply = Box::new(|body| {
        let input = user_input(body);
        json!({
            "approved": false,
            "reviewedPaths": input["requiredPaths"],
            "issues": [{
                "path": "/plan/chapter/opening",
                "code": "OTHER_UNSUPPORTED",
                "quote": "李婶托人捎话说家里等着用面粉蒸馒头。",
                "reason": "开场提前写出了尚未交谈得知的安排"
            }]
        })
        .to_string()
    });
    // 第一条试图把含当前地点「上游闸口」的首句整句删空，应被删句保底拦截；第二条删除末尾剧透句，正常生效
    let repair_edits: Reply = Box::new(|_| {
        json!({
            "edits": [
                {"quote": "小满站在上游闸口旁，水轮在磨房外转动。", "replacement": ""},
                {"quote": "李婶托人捎话说家里等着用面粉蒸馒头。", "replacement": ""}
            ]
        })
        .to_string()
    });

    let (model, worker) = scripted(vec![
        author(broken),
        author(needs_repair),
        reject_once,
        repair_edits,
        approve(),
    ]);
    let mut stages = Vec::new();
    let result = block_on(continue_chapter_with_progress(
        &mut db,
        &model,
        Path::new("unused.key"),
        &input(events, None),
        &mut |stage, label, round| stages.push((stage, label, round)),
    ))
    .unwrap();
    worker.join().unwrap();

    assert_eq!(result["continued"], true, "{result}");
    assert_eq!(result["autoFixes"], 1);
    assert_eq!(result["repaired"], 1);
    assert_eq!(
        result["state"]["chapter"]["opening"],
        "小满站在上游闸口旁，水轮在磨房外转动。"
    );
    assert_eq!(
        stages,
        vec![
            ("authoring", "正在编写下一章", None),
            ("local_check", "本地检查与预演", None),
            ("local_fix", "按本地检查修正章节", Some(1)),
            ("local_check", "本地检查与预演", Some(1)),
            ("reviewing", "核验连续性", None),
            ("repairing", "按核验意见微调片段", Some(1)),
            ("rechecking", "复核改动", Some(1)),
            ("saving", "保存下一章", None),
        ]
    );

    let mut stmt = db
        .prepare("SELECT skillKey, worldbookId, branchId FROM LlmCallLog ORDER BY id ASC")
        .unwrap();
    let logs = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(logs.len(), 5, "{logs:?}");
    for (skill_key, world_id, branch_id) in &logs {
        assert_eq!(*world_id, Some(1), "skill {skill_key} missing worldbookId");
        assert_eq!(*branch_id, Some(1), "skill {skill_key} missing branchId");
    }
}

#[test]
fn rerouting_an_active_chapter_replaces_unplayed_steps_preserves_entities_and_executes_immediate_talk_turn() {
    let mut db = seeded();
    // 给第 1 章预置一件新增物品和一条即将被改道淘汰的未听陈述，验证实体保留而旧路线未听台词被替换
    let mut ch1: Value = serde_json::from_str(&db.query_row::<String, _, _>(
        "SELECT chapter FROM WorldChapter WHERE worldbookId=1 AND branchId=1 AND seq=1",
        [],
        |r| r.get(0),
    ).unwrap()).unwrap();
    ch1["additions"] = json!({
        "entities": [{"key": "tea_cup", "kind": "ITEM", "name": "粗瓷茶碗", "description": "桌面上的粗瓷碗。"}],
        "items": {"tea_cup": {"type": "AT", "key": "millroom"}},
        "statements": [{"id": "zhoubo-abandoned", "actor": "zhoubo", "text": "旧路线里原本要你去借大锤。"}]
    });
    store::replace_active_chapter(&db, 1, 1, &ch1, (0, 0)).unwrap();

    // 先走到磨房（周伯在场），此时第 1 章仍未结束（2 个事件，1 个回合）
    let events_before = play(&db, &["go:millroom"]);
    assert_eq!(events_before, 2);

    let rerouted_draft = json!({
        "chapter": {
            "id": "ch1",
            "title": "炉边歇脚",
            "opening": "磨房里水轮还停着，周伯站在石磨边。小满看着桌上的粗瓷茶碗，想先陪周伯挤在一块儿坐下歇歇聊聊。",
            "steps": [
                {"id": "s1", "description": "跟周伯提议先一起坐下歇歇", "goal": {"type": "HEARD", "statement": "zhoubo-rest-ok"}},
                {"id": "s2", "description": "端起桌上的粗瓷茶碗", "goal": {"type": "HOLDS", "item": "tea_cup"}}
            ],
            "additions": {
                "actions": [{
                    "id": "pick-cup",
                    "verb": "TAKE",
                    "target": "tea_cup",
                    "label": "端起粗瓷茶碗",
                    "preconditions": [{"type": "AT", "location": "millroom"}],
                    "effects": [{"type": "MOVE_ITEM", "item": "tea_cup", "to": {"type": "HELD_BY", "key": "xiaoman"}}]
                }],
                "statements": [{
                    "id": "zhoubo-rest-ok",
                    "actor": "zhoubo",
                    "text": "行啊，活儿不急在一时，咱们爷俩挤一块儿先歇口气。"
                }]
            },
            "resolution": "周伯笑着应下先歇口气，小满端起了桌上的粗瓷茶碗。",
            "nextHook": "歇过气后再去上游看看水渠。"
        }
    });
    let speech_reply: Reply = Box::new(|_| {
        json!({
            "tone": {"kind": "COMFORT", "confidence": 0.92, "evidence": "一起坐下歇歇"},
            "speech": "周伯笑眯眯地往长凳边挪了挪：「行啊，活儿不急在一时，咱们爷俩挤一块儿先歇口气。」"
        })
        .to_string()
    });
    let self_claim_ok: Reply = Box::new(|_| json!({"unsupported": []}).to_string());

    let (model, worker) = scripted(vec![author(rerouted_draft), approve(), speech_reply, self_claim_ok]);
    let mut stages = Vec::new();
    let reroute_input = RerouteChapterInput {
        worldbook_id: 1,
        player_intent: "周伯，先别忙活了，咱们一起坐下歇歇吧".into(),
        previous_problems: Vec::new(),
        expected_events: events_before,
    };
    let result = block_on(reroute_chapter_with_progress(
        &mut db,
        None,
        &model,
        Path::new("unused.key"),
        &reroute_input,
        &mut |stage, label, round| stages.push((stage, label, round)),
    ))
    .unwrap();
    let seen = worker.join().unwrap();

    assert_eq!(result["continued"], true, "{result}");
    assert_eq!(result["firstTurnExecuted"], true, "{result}");
    // 章节总数保持为 1（原位替换 ACTIVE 章节），且旧路线未听台词不会混入作者视图与交谈结果
    let chapters = store::load_chapters(&db, 1, 1).unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!((chapters[0].seq, chapters[0].status.as_str(), chapters[0].start_event, chapters[0].start_turn), (1, "ACTIVE", 2, 1));
    assert!(!seen[0]["messages"][1]["content"].as_str().unwrap().contains("zhoubo-abandoned"));

    let state = &result["state"];
    assert_eq!(state["chapter"]["title"], "炉边歇脚");
    assert_eq!(state["chapter"]["steps"][0]["done"], true, "{state}");
    assert_eq!(state["chapter"]["steps"][1]["done"], false, "{state}");
    let turns = state["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1, "改道前的旧回合隐藏在新章节起点之前，只展示新走向的首轮即时互动");
    assert!(turns[0]["narration"].as_str().unwrap().contains("长凳"));
    let results = turns[0]["result"].as_array().unwrap();
    assert!(results.iter().any(|r| r["kind"] == "MOOD" && r["text"] == "周伯的好感上升了"), "{results:?}");
    assert!(results.iter().any(|r| r["kind"] == "STATEMENT" && r["text"].as_str().unwrap().contains("先歇口气")), "{results:?}");
    assert!(!results.iter().any(|r| r["text"].as_str().is_some_and(|t| t.contains("借大锤"))), "{results:?}");

    assert_eq!(
        stages,
        vec![
            ("authoring", "正在按你的想法重排本章", None),
            ("local_check", "本地检查与预演", None),
            ("reviewing", "核验连续性", None),
            ("saving", "保存新走向并结算", None),
        ]
    );

    // 原章已落地的 tea_cup 仍完好保留，执行第 2 步即可走通改写后的整章
    play(&db, &["pick-cup"]);
    let loaded = load(&db, 1).unwrap();
    assert_eq!(chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"], true);

    // 已结束章节或空白意图不能再调用改道
    let err_finished = block_on(reroute_chapter(
        &mut db,
        &model,
        Path::new("unused.key"),
        &RerouteChapterInput {
            worldbook_id: 1,
            player_intent: "再换个主意".into(),
            previous_problems: Vec::new(),
            expected_events: loaded.events.len(),
        },
    ))
    .unwrap_err();
    assert!(err_finished.contains("已经结束"), "{err_finished}");
    let err_empty = block_on(reroute_chapter(
        &mut db,
        &model,
        Path::new("unused.key"),
        &RerouteChapterInput {
            worldbook_id: 1,
            player_intent: "   ".into(),
            previous_problems: Vec::new(),
            expected_events: loaded.events.len(),
        },
    ))
    .unwrap_err();
    assert!(err_empty.contains("请先写下"), "{err_empty}");
}
