use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

fn example(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE LlmCallLog(id INTEGER PRIMARY KEY,worldbookId INTEGER,worldbookVersionId INTEGER,branchId INTEGER,worldSkillModuleKey TEXT,skillKey TEXT,skillVersion INTEGER,modelName TEXT,providerName TEXT,skill TEXT,response TEXT,inputTokens INTEGER,outputTokens INTEGER,latencyMs INTEGER,errorType TEXT,errorMessage TEXT);").unwrap();
    db
}

/// 本机回环：按顺序回答每一次请求（不连外网、不用密钥）。每个回答由请求正文算出，返回收到的全部请求。
fn scripted(replies: Vec<Box<dyn Fn(&Value) -> String + Send>>) -> (ResolvedModelConfig, std::thread::JoinHandle<Vec<Value>>) {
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
    let model = ResolvedModelConfig {
        name: "author-fixture".into(),
        provider: Some("loopback".into()),
        api_url: format!("http://{address}"),
        api_key: None,
        protocol: Some("openai-chat".into()),
        network_mode: Some("DIRECT".into()),
        max_tokens: None,
        thinking_mode: None,
    };
    (model, worker)
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
}

fn review_input(body: &Value) -> Value {
    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap()
}

#[test]
fn the_prompt_carries_the_contract_and_both_examples_that_pass_the_local_check() {
    let prompt = system_prompt(None, "根据用户提供的信息构建世界。");
    assert!(prompt.contains("FIXTURE") && prompt.contains("风口牧场") && prompt.contains("河湾磨坊"));
    // 示例是固定文本（前缀缓存），且都能通过本地检查
    for text in [EXAMPLE_PASTURE, EXAMPLE_MILL] {
        assert!(check_draft(&example(text)).issues.is_empty());
    }
    let first = user_prompt(None, &[], &[], "我想玩守灯塔", false, None);
    assert!(first.contains("尚未命名") && first.contains("返回更新后的完整 worldDraft"));
    let xianxia = user_prompt(None, &[], &[], "随便开局", false, Some("XIANXIA_CULTIVATION"));
    assert!(xianxia.contains("修仙 · 玄幻") && xianxia.contains("不要写成现代日常"));
    let xianxia_sys = system_prompt_with_modules_and_preset(
        None,
        "构建世界",
        &EnabledModulesMask { attributes: true, vitals: true, progression: true, abilities: true, economy: true, dice: true, sheets: false },
        Some("XIANXIA_CULTIVATION"),
    );
    assert!(xianxia_sys.contains("玩家已选定题材预设：修仙 · 玄幻"));
    let fix = user_prompt(Some(&example(EXAMPLE_MILL)), &["chapter.steps[1].goal：没有任何动作能让它成立".into()], &[], "修", true, None);
    assert!(fix.contains("世界名：河湾磨坊") && fix.contains("本地检查问题") && fix.contains("只写需要改动的顶层部分"));
}

#[test]
fn authored_parts_replace_whole_top_level_sections() {
    let current = example(EXAMPLE_PASTURE);
    let merged = merge_draft(Some(&current), &json!({"chapter": {"id": "ch1"}}));
    assert_eq!(merged["chapter"], json!({"id": "ch1"}));
    assert_eq!(merged["model"], current["model"]);
    // 第一轮没有当前草案：补上 modelVersion
    let fresh = merge_draft(None, &json!({"world": {"name": "x"}}));
    assert_eq!(fresh["modelVersion"], MODEL_VERSION);
    // 末尾少一个括号也能读
    assert!(parse_payload(r#"{"assistantReply":"好","worldDraft":{"world":{"name":"x"}}"#).is_some());
}

#[test]
fn a_local_slip_is_fixed_by_the_author_and_a_flagged_phrase_by_span_repair_without_the_player() {
    block_on(async {
    // 第二步引用了不存在的材料 → 自动交回作者修一轮；核验指出草窝材料一句 → 片段修订 → 复核只审那一句 → 通过
    let mut broken = example(EXAMPLE_PASTURE);
    broken["chapter"]["steps"][1]["goal"]["material"] = json!("ghost");
    let fixed_chapter = example(EXAMPLE_PASTURE)["chapter"].clone();
    let first = json!({"assistantReply": "给你一个高原牧场。", "readyToCreate": true, "worldDraft": broken}).to_string();
    let fix = json!({"assistantReply": "改好了第二步。", "worldDraft": {"chapter": fixed_chapter}}).to_string();
    let (model, worker) = scripted(vec![
        Box::new(move |_| first.clone()),
        Box::new(move |body| {
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert!(prompt.contains("材料「ghost」不存在"), "修正轮要带上本地问题");
            fix.clone()
        }),
        Box::new(|body| {
            let input = review_input(body);
            assert_eq!(input["contract"], "AUTHORING_WORLD_MODEL_V1");
            json!({"approved": false, "reviewedPaths": input["requiredPaths"], "issues": [{"path": "/plan/model/materials/2/content",
                "code": "IDENTITY_UNSUPPORTED", "quote": "窝里留着几撮白色羊毛", "reason": "示例"}]}).to_string()
        }),
        Box::new(|_| json!({"edits": [{"quote": "窝里留着几撮白色羊毛", "replacement": "窝里留着几撮白毛"}]}).to_string()),
        Box::new(|body| {
            let input = review_input(body);
            assert_eq!(input["requiredPaths"], json!(["/plan/model/materials/2/content"]), "复核只审改过的那份材料");
            json!({"approved": true, "reviewedPaths": input["requiredPaths"], "issues": []}).to_string()
        }),
    ]);
    let mut connection = db();
    let mut phases = Vec::new();
    let mut on_phase = |phase: &'static str| phases.push(phase);
    let messages = vec![json!({"role": "system", "content": system_prompt(None, "构建世界")})];
    let dialogue = run_model_dialogue::<fn(String)>(&mut connection, model, messages, "高原上放羊", None, Path::new("unused.key"), None, None, &mut on_phase)
        .await.unwrap();
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(), 5);
    assert!(dialogue.ready_to_create, "{}", dialogue.assistant_reply);
    assert_eq!(phases, ["world_authoring", "world_repair", "world_review", "world_repair", "world_review"]);
    assert_eq!(dialogue.world_draft["model"]["materials"][2]["content"], "倒下的老松树后面的草被压出一个小窝，窝里留着几撮白毛。窝边没有看到小羊本身。");
    assert!(dialogue.assistant_reply.contains("自动修正 1 轮") && dialogue.assistant_reply.contains("1 处措辞已自动改好"));
    // 创建时用的凭据：复核通过且继承完整核验
    model_review::verify_receipt_for(&connection, dialogue.authoring_review_id.unwrap(), &dialogue.world_draft).unwrap();
    let authored: i64 = connection.query_row("SELECT COUNT(*) FROM LlmCallLog WHERE skillKey='world_generation_dialogue' AND skillVersion=2 AND worldSkillModuleKey='WORLD_MODEL'", [], |row| row.get(0)).unwrap();
    assert_eq!(authored, 2);
    });
}

#[test]
fn local_issues_that_survive_the_fix_rounds_go_to_the_player_without_review() {
    block_on(async {
    let mut broken = example(EXAMPLE_MILL);
    broken["chapter"]["steps"][1]["goal"]["item"] = json!("ghost");
    let first = json!({"assistantReply": "磨坊来了。", "readyToCreate": true, "worldDraft": broken}).to_string();
    let same = json!({"assistantReply": "改了。", "worldDraft": {"world": example(EXAMPLE_MILL)["world"]}}).to_string();
    let again = same.clone();
    let (model, worker) = scripted(vec![
        Box::new(move |_| first.clone()),
        Box::new(move |_| same.clone()),
        Box::new(move |_| again.clone()),
    ]);
    let mut connection = db();
    let mut on_phase = |_: &'static str| {};
    let messages = vec![json!({"role": "system", "content": "s"})];
    let dialogue = run_model_dialogue::<fn(String)>(&mut connection, model, messages, "磨坊", None, Path::new("unused.key"), None, None, &mut on_phase)
        .await.unwrap();
    assert_eq!(worker.join().unwrap().len(), 3, "两轮自动修正后不再调用，也不核验");
    assert!(!dialogue.ready_to_create);
    assert!(dialogue.missing_fields.iter().any(|line| line.starts_with("chapter.steps[1].goal")), "{:?}", dialogue.missing_fields);
    assert!(dialogue.assistant_reply.contains("创建前还需处理"));
    });
}

#[test]
fn a_question_without_a_draft_is_passed_through() {
    block_on(async {
    let (model, worker) = scripted(vec![Box::new(|_| json!({"assistantReply": "想要白天还是夜里的故事？", "readyToCreate": false}).to_string())]);
    let mut connection = db();
    let mut on_phase = |_: &'static str| {};
    let dialogue = run_model_dialogue::<fn(String)>(&mut connection, model, vec![json!({"role": "system", "content": "s"})], "灯塔", None, Path::new("unused.key"), None, None, &mut on_phase)
        .await.unwrap();
    worker.join().unwrap();
    assert_eq!(dialogue.assistant_reply, "想要白天还是夜里的故事？");
    assert!(dialogue.missing_fields.is_empty() && !dialogue.ready_to_create);
    });
}

#[test]
fn an_approved_model_draft_creates_a_world_in_the_new_tables_and_a_changed_one_does_not() {
    block_on(async {
        let first = json!({"assistantReply": "河湾磨坊。", "readyToCreate": true, "worldDraft": example(EXAMPLE_MILL)}).to_string();
        let (model, worker) = scripted(vec![
            Box::new(move |_| first.clone()),
            Box::new(|body| {
                let input = review_input(body);
                json!({"approved": true, "reviewedPaths": input["requiredPaths"], "issues": []}).to_string()
            }),
        ]);
        let mut connection = crate::db::open_ephemeral_database().unwrap();
        let mut on_phase = |_: &'static str| {};
        let dialogue = run_model_dialogue::<fn(String)>(&mut connection, model, vec![json!({"role": "system", "content": "s"})], "磨坊", None, Path::new("unused.key"), None, None, &mut on_phase)
            .await.unwrap();
        worker.join().unwrap();
        assert!(dialogue.ready_to_create);
        let draft = dialogue.world_draft.to_string();
        // 草案被改过：凭据不成立，不创建
        let mut changed = dialogue.world_draft.clone();
        changed["chapter"]["resolution"] = json!("水轮转了。");
        assert!(create_model_world(&mut connection, &changed.to_string(), dialogue.authoring_review_id).is_err());
        assert!(create_model_world(&mut connection, &draft, None).is_err());
        let version = create_model_world(&mut connection, &draft, dialogue.authoring_review_id).unwrap();
        let world: i64 = connection.query_row("SELECT worldbookId FROM WorldbookVersion WHERE id=?1", [version], |row| row.get(0)).unwrap();
        assert!(crate::services::world_model::store::is_model_world(&connection, world));
        let (source, actors): (String, i64) = connection.query_row(
            "SELECT w.sourceType, (SELECT COUNT(*) FROM Actor a WHERE a.worldbookId=w.id) FROM Worldbook w WHERE w.id=?1", [world], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!((source.as_str(), actors), ("WORLD_MODEL", 2));
        let overview = overview(&connection, world).unwrap().unwrap();
        assert_eq!(overview["name"], "河湾磨坊");
        assert_eq!(overview["location"], "磨坊院子");
        assert_eq!(overview["chapter"]["steps"][2], "到上游闸口砍开堵住的树枝");
        assert_eq!(overview["people"], json!([{"name": "周伯", "role": "磨坊主", "location": "磨房"}]));
        // 概览不带材料、陈述与私有设定
        assert!(!overview.to_string().contains("工具架上有柴刀"));
        // 旧世界没有概览
        assert!(overview_of_missing(&connection));
    });
}

fn overview_of_missing(connection: &Connection) -> bool {
    overview(connection, 99_999).unwrap().is_none()
}
