//! 新模型世界的游玩（架构重设计第 4 阶段）。
//!
//! 一回合：玩家点了动作（或输入对上了某个动作）→ 本地执行效果、写事件、按条件判定步骤；只是描写
//! 就不改变任何状态。叙述由模型写，只拿到玩家已知层与这一轮的结果，写出越界内容（没揭示的材料、
//! 没听到的话、写反的状态）就交回重写一次，仍越界就不采用、只显示结果。动作的结果不依赖叙述：
//! 叙述调用失败时照常结算，玩家不会卡住。
use std::path::Path;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use crate::app_state::AppState;
use crate::llm::{call_openai_compatible_model_observed, extract_json_payload, worldbuilding_json_params, ResolvedModelConfig};
use crate::services::world_model::chapter::{extended_world, Additions, Chapter};
use crate::services::world_model::play::{
    act, actions_here, chapter_progress, known_context, known_now, narration_violations, result_lines, steps_done,
};
use crate::services::world_model::{store, EntityKind, Event, Place, Verb, WorldDef, WorldState};
use crate::services::world_runtime::load_default_chat_model;

const SKILL_KEY: &str = "world_model.narration";
const RECENT_TURNS: usize = 3;

const NARRATOR: &str = r#"你是文字冒险的旁白，用中文第二人称写这一轮发生的事：2 到 5 句，不超过 220 字。
旁白契约：
1. 世界的事实只来自 context（玩家此刻已知的东西）与 thisTurn（宿主这一轮实际结算的结果）。不写这两者以外的事实：不新增物品、人物、痕迹、文字、声音线索或状态变化，不替玩家做别的动作，不预告以后会发现什么，也不断言「没有某样东西」。
2. thisTurn.results 原样承认，不改写取值。材料原文与人物原话会单独完整显示给玩家，旁白概述即可，不必逐字照抄。
3. results 里有 STATEMENT 时，让那个人用自己的口吻说出这些话，可以自然改写语气，但不能多说他没说的事实。本轮没有 STATEMENT 时，人物不开口说事实；context.heardStatements 是以前听过的话，只作参考，不让人物再说一遍。
4. thisTurn.kind=NARRATION 表示玩家只是描写自己的动作、想法或说话：只写他的动作与感受、眼前已知的景象，世界不因此发生任何变化，也不发现新东西；他对人说的话，对方只能用已知的事回应或简单应答。玩家写的若与 context 不符（例如说手里拿着并不在身上的东西），不要当真：照事实写（他伸手一摸才想起东西还在原处，或只写他说了这句话）。
5. thisTurn.kind=FAILED 表示动作做不了，写清楚为什么做不了（reason）。
6. context.present 里带 descriptionBeforeChanges 的东西已经变了：那是它原来的样子。knownState 里带「原来」的状态已经从「原来」变成了「值」，描写这样东西时只写「值」的样子，不再写描述里与「原来」相符的情形（例如树枝已移开，就不能再写它横在线上）。
7. 玩家身上只有 context.playerHolding 里的东西（本轮 results 里拿到的也算）。看到过、翻到过但没拿的东西还留在原处，不能写成拿着、捏着、揣着或带走。
8. stepsCompleted 里的事刚刚做成，可以自然带一句；chapterFinished 为 true 时停在这里，不写收尾总结（收尾另行显示）。
只输出一个 JSON 对象：{"narration":"……"}"#;

fn open(state: &State<'_, AppState>) -> Result<(Connection, std::path::PathBuf), String> {
    let paths = state.current_paths()?;
    let connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    Ok((connection, paths.encryption_key_path.clone()))
}

/// 一个新模型世界此刻的样子：世界定义（含各章新增与标准动作）、当前章节与之前各章、事件、状态
pub(crate) struct Loaded {
    pub branch_id: i64,
    /// 作者写定的世界（不含各章新增与标准动作）
    pub base: WorldDef,
    pub world: WorldDef,
    pub chapter: Chapter,
    /// 当前章节从第几个事件、第几个回合开始
    pub start_event: usize,
    pub start_turn: usize,
    /// 之前的各章（不含当前章）
    pub earlier: Vec<Chapter>,
    pub events: Vec<Event>,
    pub state: WorldState,
    /// 存下的定义：world（公开信息与作者秘密）、answerPlan 等
    pub definition: Value,
}

pub(crate) fn load(connection: &Connection, worldbook_id: i64) -> Result<Loaded, String> {
    let definition = store::load_definition(connection, worldbook_id)?.ok_or("这个世界不是新模型世界")?;
    let base: WorldDef = serde_json::from_value(definition["model"].clone()).map_err(|_| "世界模型格式无效")?;
    let branch_id: i64 = connection
        .query_row("SELECT activeBranchId FROM Worldbook WHERE id=?1", [worldbook_id], |row| row.get(0))
        .map_err(|_| "读取世界分支失败")?;
    let stored = store::load_chapters(connection, worldbook_id, branch_id)?;
    let current = stored.last().ok_or("世界还没有章节")?;
    let (start_event, start_turn) = (current.start_event, current.start_turn);
    let mut chapters = stored.iter().map(|stored| serde_json::from_value::<Chapter>(stored.chapter.clone()).map_err(|_| "章节格式无效".to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let chapter = chapters.pop().ok_or("世界还没有章节")?;
    // 各章新增的东西都留在世界里
    let mut additions = Additions::default();
    for added in chapters.iter().chain(std::iter::once(&chapter)).map(|chapter| &chapter.additions) {
        additions.entities.extend(added.entities.iter().cloned());
        additions.routes.extend(added.routes.iter().cloned());
        additions.actions.extend(added.actions.iter().cloned());
        additions.materials.extend(added.materials.iter().cloned());
        additions.statements.extend(added.statements.iter().cloned());
        additions.items.extend(added.items.iter().map(|(item, place)| (item.clone(), place.clone())));
        for (key, slots) in &added.slots {
            additions.slots.entry(key.clone()).or_default().extend(slots.iter().map(|(slot, def)| (slot.clone(), def.clone())));
        }
    }
    let world = extended_world(&base, &additions);
    let events = store::load_events(connection, worldbook_id, branch_id)?;
    let state = WorldState::replay(&world, &events);
    Ok(Loaded { branch_id, base, world, chapter, start_event, start_turn, earlier: chapters, events, state, definition })
}

fn name(world: &WorldDef, key: &str) -> String {
    world.entity(key).map_or(key.to_string(), |entity| entity.name.clone())
}

pub(crate) fn view(connection: &Connection, worldbook_id: i64, loaded: &Loaded) -> Result<Value, String> {
    let Loaded { world, chapter, events, state, definition, branch_id, start_event, start_turn, earlier, .. } = loaded;
    let info = &definition["world"];
    let here = world.entity(&state.location);
    let held = state.items.iter().filter(|(_, place)| *place == &Place::HeldBy(world.player.clone()))
        .map(|(item, _)| name(world, item)).collect::<Vec<_>>();
    let mut progress = chapter_progress(world, events, *start_event, chapter);
    progress["number"] = json!(earlier.len() + 1);
    let finished = progress["finished"] == true;
    let actions = if finished { Vec::new() } else { actions_here(world, state) };
    // 只显示本章的回合；之前各章只留标题与收尾
    let turns = store::load_turns(connection, worldbook_id, *branch_id)?.into_iter().skip(*start_turn).map(|turn| {
        let label = turn.action_id.as_deref().and_then(|id| world.action(id)).map(|action| action.label.clone());
        let mut value = json!(turn);
        value["actionLabel"] = json!(label);
        value
    }).collect::<Vec<_>>();
    Ok(json!({
        "worldbookId": worldbook_id, "branchId": branch_id,
        "name": info["name"], "summary": info["summary"],
        "player": name(world, &world.player),
        "location": {"name": here.map(|l| &l.name), "description": here.map(|l| &l.description)},
        "resources": state.resources, "held": held,
        "chapter": progress, "actions": actions, "turns": turns, "eventCount": events.len(),
        "earlierChapters": earlier.iter().map(|chapter| json!({"title": chapter.title, "resolution": chapter.resolution})).collect::<Vec<_>>(),
    }))
}

#[tauri::command]
pub fn get_model_play_state(state: State<'_, AppState>, worldbook_id: i64) -> Result<Value, String> {
    let (connection, _) = open(&state)?;
    let loaded = load(&connection, worldbook_id)?;
    view(&connection, worldbook_id, &loaded)
}

/// 口语里的简称：“的”后面的部分（没送出去的信 → 信）、去掉数量词（一捆柴 → 柴）、末两个字（铁炉子 → 炉子）
fn short_names(name: &str) -> Vec<String> {
    let chars = name.chars().collect::<Vec<_>>();
    let mut short = Vec::new();
    if let Some((_, tail)) = name.rsplit_once("的") {
        short.push(tail.to_string());
    }
    if chars.len() >= 3 && chars[0] == '一' {
        short.push(chars[2..].iter().collect());
    }
    if chars.len() >= 3 {
        short.push(chars[chars.len() - 2..].iter().collect());
    }
    short.retain(|name| !name.is_empty() && !name.starts_with('的'));
    short.dedup();
    short
}

/// 玩家这句话像在做哪个动作（第 6 阶段换成完整的输入理解）：名称或别名出现在话里、并带有对应的动词。
/// 否定、假设、提问都不对。只给候选，由玩家确认后才执行。
pub(crate) fn match_input(world: &WorldDef, state: &WorldState, text: &str) -> Vec<Value> {
    let text = text.trim();
    if text.is_empty() || ["不", "别", "没", "如果", "假如", "要不要", "？", "?"].iter().any(|word| text.contains(word)) {
        return Vec::new();
    }
    let verbs = |verb: Verb| -> &'static [&'static str] {
        match verb {
            Verb::Go => &["去", "前往", "走", "到", "回", "进", "上", "下"],
            Verb::Talk => &["问", "聊", "说", "找", "谈", "打听", "请教"],
            Verb::Look => &["看", "瞧", "查", "观察", "打量", "检查", "端详"],
            Verb::Search => &["翻", "找", "搜", "掏", "摸"],
            Verb::Read => &["读", "看", "翻", "念"],
            Verb::Take => &["拿", "取", "捡", "带", "借", "抱", "揣"],
            Verb::Use => &["用", "使", "拿", "吹", "擦", "砍", "锯", "换", "开"],
            Verb::Operate => &["拉", "推", "转", "打开", "关", "点", "开", "生", "调", "按", "拧", "合"],
            Verb::Put | Verb::Give => &["放", "给", "递", "交"],
            Verb::Rest | Verb::Wait => &["歇", "休息", "等", "坐"],
        }
    };
    let mut scored = actions_here(world, state).into_iter().filter(|action| action["available"] == true).filter_map(|action| {
        let def = world.action(action["id"].as_str()?)?;
        let label = def.label.as_str();
        // 前往某处时，说出那里的人也算（“去找老陈” → 前往老陈修理铺）
        let residents = def.target.iter().filter(|_| def.verb == Verb::Go).flat_map(|place| world.entities.iter()
            .filter(|entity| entity.kind == EntityKind::Actor && entity.key != world.player
                && state.location_of(world, &entity.key).as_deref() == Some(place.as_str())));
        let names = def.target.iter().chain(def.object.iter()).filter_map(|key| world.entity(key)).chain(residents)
            .flat_map(|entity| std::iter::once(entity.name.clone()).chain(entity.aliases.clone()).chain(short_names(&entity.name))).collect::<Vec<_>>();
        let named = names.iter().any(|candidate| text.contains(candidate.as_str()));
        let verbed = verbs(def.verb).iter().any(|word| text.contains(word));
        let score = if text.contains(label) { 3 } else if named && verbed { 2 } else { 0 };
        (score > 0).then(|| (score, json!({"id": def.id, "label": label})))
    }).collect::<Vec<_>>();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let best = scored.first().map(|(score, _)| *score).unwrap_or(0);
    scored.into_iter().filter(|(score, _)| *score == best).take(3).map(|(_, action)| action).collect()
}

#[tauri::command]
pub fn match_model_play_input(state: State<'_, AppState>, worldbook_id: i64, text: String) -> Result<Vec<Value>, String> {
    let (connection, _) = open(&state)?;
    let loaded = load(&connection, worldbook_id)?;
    Ok(match_input(&loaded.world, &loaded.state, &text))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPlayTurnInput {
    pub worldbook_id: i64,
    /// 按钮或确认过的动作
    #[serde(default)]
    pub action_id: Option<String>,
    /// 玩家写的话（只有它时是描写回合，不改变状态）
    #[serde(default)]
    pub text: Option<String>,
    /// 提交时看到的事件数，结算前核对，防止两次点击叠在一起
    pub expected_events: usize,
}

pub(crate) struct NarrationOutcome {
    narration: Option<String>,
    note: Option<String>,
    calls: Vec<CallRecord>,
}

/// 一次叙述调用的审计（模型调用期间不持有数据库连接，结束后一并写入）
pub(crate) struct CallRecord {
    prompt: String,
    response: Option<String>,
    tokens: (Option<i64>, Option<i64>),
    latency: i64,
    error: Option<(&'static str, String)>,
}

fn save_calls(connection: &Connection, worldbook_id: i64, branch_id: i64, model: &ResolvedModelConfig, calls: &[CallRecord]) -> Result<(), String> {
    for call in calls {
        connection.execute(
            "INSERT INTO LlmCallLog(worldbookId,branchId,skillKey,skillVersion,worldSkillModuleKey,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage) VALUES(?1,?2,?3,1,'WORLD_MODEL',?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![worldbook_id, branch_id, SKILL_KEY, model.name, model.provider, call.prompt, call.response, call.tokens.0, call.tokens.1,
                call.latency, call.error.as_ref().map(|e| e.0), call.error.as_ref().map(|e| e.1.clone())],
        ).map_err(|_| "保存叙述调用记录失败")?;
    }
    Ok(())
}

/// 写叙述：越界就带着问题重写一次，仍越界不采用。调用期间不碰数据库。
async fn narrate(model: &ResolvedModelConfig, key: &Path, world: &WorldDef, after: &WorldState, request: Value) -> NarrationOutcome {
    let mut feedback: Option<Vec<String>> = None;
    let mut calls = Vec::new();
    for attempt in 0..2 {
        let mut user = request.clone();
        if let Some(problems) = &feedback {
            user["previousAttemptProblems"] = json!(problems);
        }
        let messages = vec![json!({"role": "system", "content": NARRATOR}), json!({"role": "user", "content": user.to_string()})];
        let prompt = serde_json::to_string(&messages).unwrap_or_default();
        // 叙述不需要推理：在核实过的 DeepSeek 白名单上关掉思考（推理吃掉额度时正文会是空的）
        let params = match worldbuilding_json_params(model, Some(json!({"max_tokens": 1024}))) {
            Ok(params) => params,
            Err(error) => return NarrationOutcome { narration: None, note: Some(error), calls },
        };
        let started = Instant::now();
        let called = call_openai_compatible_model_observed(model, messages, params, key).await;
        let latency = started.elapsed().as_millis() as i64;
        let result = match called {
            Ok(result) => result,
            Err(error) => {
                let message = crate::services::narrative_call_audit::safe_provider_failure_detail(&error.message)
                    .unwrap_or_else(|| "叙述模型调用失败".into());
                calls.push(CallRecord { prompt, response: None, tokens: (None, None), latency, error: Some(("PROVIDER_CALL_FAILED", message.clone())) });
                // 空正文、偶发断线：同样的请求再试一次
                if attempt == 0 && feedback.is_none() {
                    continue;
                }
                return NarrationOutcome { narration: None, note: Some(format!("叙述没写成（{message}），这一轮的结果照常记下了")), calls };
            }
        };
        let tokens = (result.prompt_tokens, result.completion_tokens);
        let narration = extract_json_payload(&result.content).ok()
            .and_then(|payload| payload["narration"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string));
        let Some(narration) = narration else {
            calls.push(CallRecord { prompt, response: Some(result.content), tokens, latency, error: Some(("MODEL_OUTPUT_INVALID", "叙述不是有效 JSON".into())) });
            return NarrationOutcome { narration: None, note: Some("叙述格式无效，这一轮只显示结果".into()), calls };
        };
        let problems = narration_violations(world, after, &narration);
        if problems.is_empty() {
            calls.push(CallRecord { prompt, response: Some(result.content), tokens, latency, error: None });
            return NarrationOutcome { narration: Some(narration), note: None, calls };
        }
        calls.push(CallRecord { prompt, response: Some(result.content), tokens, latency, error: Some(("NARRATION_BOUNDARY", problems.join("；"))) });
        feedback = Some(problems);
    }
    NarrationOutcome { narration: None, note: Some("叙述写出了玩家还不知道的事，没有采用；这一轮只显示结果".into()), calls }
}

#[tauri::command]
pub async fn model_play_turn(state: State<'_, AppState>, input: ModelPlayTurnInput) -> Result<Value, String> {
    let (prepared, model, key) = {
        let (connection, key) = open(&state)?;
        let model = load_default_chat_model(&connection).ok().flatten();
        (prepare_turn(&connection, &input)?, model, key)
    };
    let outcome = match &model {
        Some(model) => narrate(model, &key, &prepared.world, &prepared.after, prepared.request.clone()).await,
        None if prepared.kind == "NARRATION" => return Err("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。".into()),
        None => NarrationOutcome { narration: None, note: Some("没有配置对话模型，这一轮只显示结果".into()), calls: Vec::new() },
    };
    let (mut connection, _) = open(&state)?;
    commit_turn(&mut connection, &input, prepared, outcome, model.as_ref())
}

/// 本地结算好的一回合，等叙述
pub(crate) struct PreparedTurn {
    branch_id: i64,
    world: WorldDef,
    after: WorldState,
    kind: &'static str,
    text: Option<String>,
    events: Vec<Event>,
    result: Vec<Value>,
    finished: bool,
    request: Value,
}

pub(crate) fn prepare_turn(connection: &Connection, input: &ModelPlayTurnInput) -> Result<PreparedTurn, String> {
    let loaded = load(connection, input.worldbook_id)?;
    if loaded.events.len() != input.expected_events {
        return Err("世界状态已经变了，请看最新的画面再操作".into());
    }
    if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] == true {
        return Err("这一章已经结束，可以继续下一章".into());
    }
    let text = input.text.as_deref().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    let (kind, events, reason, label) = match input.action_id.as_deref() {
        Some(id) => {
            let label = loaded.world.action(id).map(|action| action.label.clone()).ok_or("没有这个动作")?;
            match act(&loaded.world, &loaded.state, id) {
                Ok(events) => ("ACTION", events, None, Some(label)),
                Err(reason) => ("FAILED", Vec::new(), Some(reason), Some(label)),
            }
        }
        None if text.is_some() => ("NARRATION", Vec::new(), None, None),
        None => return Err("这一轮没有动作也没有输入".into()),
    };
    let mut after = loaded.state.clone();
    for event in &events {
        after.apply(event);
    }
    let all = loaded.events.iter().cloned().chain(events.iter().cloned()).collect::<Vec<_>>();
    let before_done = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
    let after_done = steps_done(&loaded.world, &all, loaded.start_event, &loaded.chapter.steps);
    let completed = loaded.chapter.steps[before_done..after_done].iter().map(|step| step.description.clone()).collect::<Vec<_>>();
    let mut result = result_lines(&loaded.world, &events);
    if let Some(reason) = &reason {
        result.push(json!({"kind": "FAILED", "text": format!("做不了：{reason}")}));
    }
    for step in &completed {
        result.push(json!({"kind": "STEP", "text": format!("完成：{step}")}));
    }
    let finished = after_done == loaded.chapter.steps.len();
    let recent = store::load_turns(connection, input.worldbook_id, loaded.branch_id)?.into_iter().rev().take(RECENT_TURNS)
        .filter_map(|turn| turn.narration).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>();
    let request = json!({
        "context": known_context(&loaded.world, &known_now(&loaded.world, &all), &after),
        "thisTurn": {"kind": kind, "playerText": text, "action": label, "reason": reason, "results": result,
            "stepsCompleted": completed, "chapterFinished": finished},
        "opening": loaded.events.is_empty().then_some(&loaded.chapter.opening),
        "recentNarration": recent,
    });
    Ok(PreparedTurn { branch_id: loaded.branch_id, world: loaded.world, after, kind, text, events, result, finished, request })
}

pub(crate) fn commit_turn(connection: &mut Connection, input: &ModelPlayTurnInput, prepared: PreparedTurn,
    outcome: NarrationOutcome, model: Option<&ResolvedModelConfig>) -> Result<Value, String> {
    let PreparedTurn { branch_id, kind, text, events, mut result, finished, .. } = prepared;
    if let Some(model) = model {
        save_calls(connection, input.worldbook_id, branch_id, model, &outcome.calls)?;
    }
    if kind == "NARRATION" && outcome.narration.is_none() {
        return Err(outcome.note.unwrap_or_else(|| "叙述没写成".into()));
    }
    if let Some(note) = &outcome.note {
        result.push(json!({"kind": "NOTE", "text": note}));
    }
    // 叙述期间状态不能被别的请求改动
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let current = store::load_events(&transaction, input.worldbook_id, branch_id)?.len();
    if current != input.expected_events {
        return Err("世界状态已经变了，这一轮没有保存，请看最新的画面再操作".into());
    }
    store::append_turn(&transaction, input.worldbook_id, branch_id, text.as_deref(), input.action_id.as_deref(),
        outcome.narration.as_deref(), &json!(result), &events)?;
    if finished {
        transaction.execute("UPDATE WorldChapter SET status='DONE' WHERE worldbookId=?1 AND branchId=?2 AND seq=(SELECT MAX(seq) FROM WorldChapter WHERE worldbookId=?1 AND branchId=?2)",
            params![input.worldbook_id, branch_id]).map_err(|_| "更新章节状态失败")?;
    }
    transaction.commit().map_err(|_| "保存回合失败")?;
    let loaded = load(connection, input.worldbook_id)?;
    view(connection, input.worldbook_id, &loaded)
}

#[cfg(test)]
#[path = "model_play_tests.rs"]
mod tests;
