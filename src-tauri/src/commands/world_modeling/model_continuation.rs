//! 新模型世界的续章（架构重设计第 5 阶段，设计 4.15）。上一章结束后玩家点「继续下一章」（可写方向）：
//!
//! 作者从此刻的世界写下一章 → 本地检查（不通过就把具体问题交回作者，最多两轮，不经过玩家）
//! → 统一创作管线（核验、片段修订、复核）→ 通过就与当前事件数核对后存为新的一章。
//! 仍不通过就把问题交给玩家：补一句方向再试。整个过程不改变世界状态。
use super::authoring_pipeline::{review_with_repair_scoped, PipelineOutcome, ReviewSubject};
use super::model_worldbuilding::{build_contract, call_author_scoped};
use crate::services::world_model::modules::EnabledModulesMask;
use super::*;
use crate::app_state::AppPaths;
use crate::commands::world_modeling::model_play::{load, run_turn_in_connection, view, Loaded, ModelPlayTurnInput};
use crate::services::authoring_review::chapter::{self as chapter_review, ChapterSources};
use crate::services::world_model::chapter::{extended_world, Additions, Chapter, Issue};
use crate::services::world_model::continuation::{self, chapter_history, check_chapter, director_status, world_now, ChapterCheck};
use crate::services::world_model::director::{self, DirectorAuditEntry};
use crate::services::world_model::draft::{issue_lines, PlannedQuestion};
use crate::services::world_model::known::{step_known, Known};
use crate::services::world_model::play::{actions_here, chapter_progress, input_scene, steps_done};
use crate::services::world_model::{checkpoint, recall, store, Condition, EntityKind, Event, Verb, WorldDef, WorldState};
use serde::Deserialize;

const SKILL: &str = "story.continuation";
const REROUTE_SKILL: &str = "story.chapter_reroute";
pub(crate) const CONTINUATION_PROGRESS_EVENT: &str = "model-world-continuation-progress";
/// 本地检查不通过时自动交回作者的轮数
const AUTO_LOCAL_FIX_ROUNDS: usize = 2;
const SHOWN_ISSUES: usize = 6;
const EXAMPLE: &str = include_str!("../../services/world_model/examples/mill_chapter2.json");

const CHAPTER_CONTRACT: &str = r#"## 当前任务：写下一章
世界已经玩过若干章。你要从此刻接着写下一章，只输出一个 JSON 对象：{"chapter":{id,title,opening,question?,questionId?,steps,additions?,answer?,resolution,nextHook?}}

- 来源：world.model 是世界里已有的全部东西（含之前各章新增的）；worldNow 是此刻的世界：玩家在哪（playerAt）、每个人物与物品在哪、每个状态的当前值（value，initial 是最初的值）、玩家已取得的材料（obtainedMaterials）与听过的话（heardStatements）、每个人物此刻的情绪与对玩家的关系（npcs：mood 是一个词，trust、affinity 等是 0–100 的数值）；earlierChapters 是之前各章；direction 是玩家希望的方向（可能为空）；previousAttemptProblems 是上一次写的下一章没通过的具体问题（原文与理由），这次要避开。
- 下一章接着上一章的收尾与 nextHook 往下走，不重复已经做完的事；题材、人物与语气保持一致。
- opening：玩家此刻就在 worldNow.playerAt。一两句写眼前、为什么要做这件事，最后一句点出第一件事。状态按当前值写（上一章把水轮修好了，就写水轮转着；作者描述只是最初的样子）；东西在谁身上、人在哪里都照 worldNow；只写玩家已经知道的事（已取得的材料、听过的话、之前各章的收尾），没取得的材料与没听过的话不提前写；不替玩家做第一步。人物的神态与 worldNow.npcs 一致（他此刻恼火，开场就不能写他笑呵呵地迎上来）。开场里人物说的话只能是玩家听过的陈述（heardStatements，保留原意）：要让某人交代新的事（嘱咐、托付、消息），就给他加一条新陈述，让第一步去和他交谈，或者把开场写成玩家自己的打算。≤800 字。
- steps：1 到 4 步（通常两三步），有序，规则与第一章相同；第一步此刻不能已经成立；每一步都要从此刻做得到（宿主会从现在的状态预演）。
- 已有的东西直接按 key / id 引用，不要重写或改名。之前没取得的旧材料，可以在本章加一个取得它的动作。
- additions：本章新增的东西 {entities,routes,actions,materials,statements,items,slots}，每项写法与下面合同里 model 的同名部分完全相同。新地点要有路线连到已有地点（写一条就是双向）；新物品的位置写在 additions.items（只能给新物品）；新人物写 location 与 profile；已有人物可以加新的陈述（交谈时会听到他此刻条件成立的全部陈述）；陈述可以带 when 条件，关系条件按 worldNow.npcs 此刻的数值定，必经步骤要听的话带关系条件时，本章要有 ADJUST_RELATION 的动作在那一步之前做得到。已有的物件或物品要用一个它还没有的状态时，写在 additions.slots：{"物件key":{"状态名":{"values":[...],"initial":"现在的值","visibility":...}}}，initial 是此刻的样子；已有的状态不能重新定义，改它的值用动作效果。动作 id、材料 id、陈述 id 与已有的不重复。每章最多新增 12 个实体、12 个动作、8 份材料、8 条陈述，不需要就不写 additions。
- 解谜题材：answerPlan 是建世界时固定的答案。本章回答其中某个问题时写 questionId，question 原样用计划里的问题，answer 的值与材料与计划逐项一致；之前各章答过的不当新发现重复。answer 只能引用已取得的或本章步骤取得的材料。非解谜题材不写 question、questionId、answer。
- resolution 只归纳玩家知道的事，以及本章各步骤条件保证会发生的事（取得的材料、听到的陈述，保留是谁说的；做成的状态）；步骤没要求的可选动作不能写成已经做了，人物没有移动效果就不能写成已经离开；nextHook 是还没验证的下一步线索。
- 只写这一章会用到的新东西，世界保持小。"#;

const REROUTE_CONTRACT: &str = r#"## 当前任务：按玩家的想法重排本章走向
世界正在进行当前这一章，但玩家没有照原定步骤走，而是提出了自己的新想法或对在场人物说了新提议（playerIntent）。你要顺着 playerIntent 从此刻的世界状态（worldNow）重新设计本章接下来的走向，替换尚未完成的旧步骤，只输出一个 JSON 对象：{"chapter":{id,title,opening,question?,questionId?,steps,additions?,answer?,resolution,nextHook?}}

- 来源：world.model 是世界里已有的全部东西（含此前各章及本章已保留的实体、物品、路线、动作、材料与已听陈述）；worldNow 是此刻的世界：玩家在哪（playerAt）、每个人物与物品在哪、每个状态的当前值（value，initial 是最初的值）、玩家已取得的材料（obtainedMaterials）与听过的话（heardStatements）、每个人物此刻的情绪与对玩家的关系（npcs）；earlierChapters 是此前已完结各章；currentChapterSoFar 是本章原计划（原名、已做完的步骤、现已放弃的原未完成步骤）；playerIntent 是玩家此刻提出的新主意或对在场人物说的话；previousAttemptProblems 是上一次改写未通过的具体问题，这次要避开。
- 彻底顺应 playerIntent，不把玩家强扭回旧路线：abandonedSteps 已经作废（例如原本要去别处借椅子，玩家提议「挤点一起看还能增进感情」，就不再去借椅子，改为按玩家的新方案商定并把现场或观测位安排妥当）。题材、人物性格与语气保持一致，起一个贴合新走向的简短 title。
- 首步即时承接在场互动（关键体验）：如果此刻在场（worldNow.playerAt）有非玩家人物，且 playerIntent 是在跟对方商量、提议、调侃或说话，请把第 1 步（steps[0]）设为听到该人物的回应陈述（{"type":"HEARD","statement":"新增陈述id"}），并在 additions.statements 里为该人物新增一条自然回应玩家提议的陈述（不加尚未成立的 when 条件，让玩家刚说的这句话当场就能触发回应并完成第 1 步）；随后的第 2、3 步再安排把商量好的新办法真正落地（如一起或前往目标地点调整物件状态 SET_SLOT、放置物品 MOVE_ITEM，并可在共同完成的动作上加 ADJUST_RELATION 让好感 affinity 或亲近 warmth 提升 10–15）。
- opening：玩家此刻就在 worldNow.playerAt，所有物品位置、状态当前值、人物心情严格照 worldNow 写。一两句写眼前的处境与玩家刚冒出的这个新念头，最后一句自然引出第 1 步（≤800 字）。铁律：opening 停在第 1 步发生之前——绝对不要在 opening 里提前写出 additions.statements 里还没听到的新台词，不要写对方已经答应或做出了回应，也不要把任何不在 worldNow.heardStatements 里的话写成「某某说……」（之前已完结章节 earlierChapters 收尾里的公开事实可以自然承接）。
- steps：1 到 4 步（通常 2 到 3 步），有序；每一步此刻都不能已经成立，且从此刻的状态按顺序做得到（宿主会预演）。
- 解谜题材弹性：若原章关联过 answerPlan 的某个问题，而 playerIntent 转向了别的事不再调查该问题，本章可以不写 questionId、question、answer（留给后续章节）；若仍回答计划问题，则必须与 answerPlan 逐项一致且只引用已取得或本章步骤取得的材料。非解谜题材不写 question、questionId、answer。
- additions 与 resolution：已有实体/物品/动作直接按 key/id 引用，不重复定义；可用 additions.slots 给已有物件加新状态（initial 为此刻的样子）或新增必要的物件/动作/陈述来完成新方案；resolution 只归纳玩家已知的事与本章各步骤条件保证发生的事（听到的新陈述保留是谁说的、做成的状态变化），nextHook 留一句下一步悬念。"#;

pub(crate) fn system_prompt_for_mask(mask: &EnabledModulesMask) -> String {
    let contract = build_contract(mask);
    let mut extra_additions = String::new();
    if mask.abilities {
        extra_additions.push_str("\n- 本章如安排拜师或得秘籍习得新功法/非凡能力，可在 additions.abilities 中声明新能力，并由 GRANT_ABILITY 效果授予。");
    }
    if mask.sheets {
        extra_additions.push_str("\n- 本章如需新增自定义结构化台账，可在 additions.sheets 中声明。");
    }
    format!(
        "你是文字冒险的合作编剧，负责续写下一章。\n\n{CHAPTER_CONTRACT}{extra_additions}\n\n## 世界模型的写法（实体、路线、动作、条件、效果、材料、陈述、章节的格式；建世界时的合同，续章照用其中的写法）\n{contract}\n\n## 示例：磨坊世界第一章修好水轮之后的第二章（只借鉴结构，不复制题材）\n{EXAMPLE}\n\n## 提交前逐项对照\n1. 引用的 key、id 都存在且类型对；新增的不与已有的重复。\n2. 开场与 worldNow 一致：玩家在哪、谁在场、东西在谁身上、状态的当前值。\n3. 每一步从此刻起按顺序做得到；第一步此刻还没成立。\n4. 材料只写可观察内容；按钮、步骤、收尾只承诺效果真正做到的事。"
    )
}

pub(crate) fn reroute_system_prompt_for_mask(mask: &EnabledModulesMask) -> String {
    let contract = build_contract(mask);
    format!(
        "你是文字冒险的合作编剧，负责根据玩家的临场想法重排当前章节接下来的走向。\n\n{REROUTE_CONTRACT}\n\n## 世界模型的写法（实体、路线、动作、条件、效果、材料、陈述、章节的格式；建世界时的合同，改道照用其中的写法）\n{contract}\n\n## 示例：章节结构参考（只借鉴 JSON 结构，不复制磨坊题材）\n{EXAMPLE}\n\n## 提交前逐项对照\n1. 引用的 key、id 都存在且类型对；新增的不与已有的重复。\n2. 开场与 worldNow 一致且停在第 1 步之前：不提前写人物未说出的新回应，不把未听过的话安在人物头上。\n3. 每一步从此刻起按顺序做得到，且此刻都还没成立。\n4. 按钮、步骤、收尾只承诺效果真正做到的事。"
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueChapterInput {
    pub worldbook_id: i64,
    /// 玩家希望的方向（可不填）
    #[serde(default)]
    pub direction: Option<String>,
    /// 上一次续章没成时核验或检查指出的具体问题（原文与理由），交给作者避开
    #[serde(default)]
    pub previous_problems: Vec<String>,
    /// 点击时看到的事件数：续章期间世界不能被改动
    pub expected_events: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RerouteChapterInput {
    pub worldbook_id: i64,
    /// 玩家提出的临场新想法或对在场人物说的话（必填）
    pub player_intent: String,
    /// 上一次改道没通过时核验或检查指出的具体问题（原文与理由）
    #[serde(default)]
    pub previous_problems: Vec<String>,
    /// 点击时看到的事件数：改道期间世界不能被改动
    pub expected_events: usize,
}

/// 作者看到的世界（不含宿主自动提供的前往、交谈、观察动作）
fn author_view_of(world: &WorldDef) -> Value {
    let mut model = serde_json::to_value(world).unwrap_or(Value::Null);
    if let Some(actions) = model.get_mut("actions").and_then(Value::as_array_mut) {
        actions.retain(|action| action["id"].as_str().is_none_or(|id| !id.contains(':')));
    }
    model
}

fn author_view(loaded: &Loaded) -> Value {
    author_view_of(&loaded.world)
}

fn brief(
    loaded: &Loaded,
    state: &WorldState,
    known: &Known,
    events: &[Event],
    earlier: &[Chapter],
    plan: &Value,
    direction: Option<&str>,
    problems: &[String],
    recalled_chronicle: Option<&Value>,
) -> Value {
    let mut out = json!({
        "world": {"info": loaded.definition["world"], "model": author_view(loaded)},
        "answerPlan": plan,
        "earlierChapters": chapter_history(earlier),
        "worldNow": world_now(&loaded.world, state),
        "direction": direction.map(str::trim).filter(|text| !text.is_empty()),
        "previousAttemptProblems": problems,
    });
    if let Some(dir_status) = director_status(&loaded.world, state, known, events) {
        out["directorStatus"] = dir_status;
    }
    if let Some(recalled) = recalled_chronicle {
        out["recalledChronicle"] = recalled.clone();
    }
    out
}

fn user_prompt(brief: &Value, issues: &[String], draft: Option<&Value>) -> String {
    match draft {
        None => format!("{brief}\n\n请写下一章，只输出 {{\"chapter\":{{...}}}}。"),
        Some(draft) => format!(
            "{brief}\n\n你刚写的下一章：{draft}\n本地检查发现的问题（字段：问题）：{}\n逐条修正后输出完整的 {{\"chapter\":{{...}}}}；没问题的部分原样保留。",
            serde_json::to_string(issues).unwrap_or_default()
        ),
    }
}

struct ChapterSubject<'a> {
    sources: ChapterSources<'a>,
    plan: &'a [PlannedQuestion],
}

impl ChapterSubject<'_> {
    fn check(&self, draft: &Value) -> ChapterCheck {
        check_chapter(self.sources.before, self.sources.events, self.plan, draft)
    }
}

impl ReviewSubject for ChapterSubject<'_> {
    fn full(&self, draft: &Value) -> Result<AuthoringReviewRequest, String> {
        AuthoringReviewRequest::next_chapter(draft.clone(), &self.sources)
    }

    fn recheck(&self, draft: &Value, full: &AuthoringReviewRequest, base_id: i64, base_plan: &Value, flagged: &BTreeSet<String>) -> Option<AuthoringReviewRequest> {
        let seeds = chapter_review::recheck_seeds(&full.claim_paths(), base_plan, draft, flagged)?;
        AuthoringReviewRequest::next_chapter_recheck(draft.clone(), &self.sources, base_id, &seeds).ok()
    }

    fn local_check(&self, draft: Value) -> Result<Value, Vec<String>> {
        let check = self.check(&draft);
        if check.issues.is_empty() { Ok(check.normalized) } else { Err(issue_lines(&check.issues)) }
    }

    fn apply_edits(&self, draft: &mut Value, edits: &Value) -> usize {
        let state = WorldState::replay(self.sources.before, self.sources.events);
        let anchors = self.sources.before.entity(&state.location)
            .map(|entity| std::iter::once(entity.name.clone()).chain(entity.aliases.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        authoring_span_repair::apply_span_edits_with(draft, edits, &|raw, quote, replacement| {
            continuation::replace_in_texts_anchored(raw, quote, replacement, &anchors)
        })
    }

    fn rejection_messages(&self, outcome: &authoring_review::AuthoringReviewOutcome) -> Vec<String> {
        chapter_review::issue_messages(outcome)
    }
}

/// 没续成：给玩家看的问题，以及再试时交回作者的具体问题（原文与理由；前端原样带回，不显示）
fn not_continued(problems: Vec<String>, note: &str, for_author: Vec<String>) -> Value {
    json!({"continued": false, "problems": problems.into_iter().take(SHOWN_ISSUES).collect::<Vec<_>>(), "note": note, "forAuthor": for_author})
}

fn shown(issues: &[Issue]) -> Vec<String> {
    issue_lines(issues)
}

fn progress_payload(world_id: i64, stage: &'static str, label: &'static str, round: Option<usize>) -> Value {
    match round {
        Some(round) => json!({"worldId": world_id, "stage": stage, "label": label, "round": round}),
        None => json!({"worldId": world_id, "stage": stage, "label": label}),
    }
}

#[tauri::command]
pub async fn model_continue_chapter(
    app: AppHandle,
    state: State<'_, AppState>,
    input: ContinueChapterInput,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    let model = load_default_chat_model(&connection).ok().flatten()
        .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?;
    let world_id = input.worldbook_id;
    continue_chapter_with_progress(&mut connection, &model, &paths.encryption_key_path, &input, &mut |stage, label, round| {
        let _ = app.emit(CONTINUATION_PROGRESS_EVENT, progress_payload(world_id, stage, label, round));
    })
    .await
}

#[cfg(test)]
pub(crate) async fn continue_chapter(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    input: &ContinueChapterInput,
) -> Result<Value, String> {
    continue_chapter_with_progress(connection, model, encryption_key_path, input, &mut |_, _, _| {}).await
}

pub(crate) async fn continue_chapter_with_progress(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    input: &ContinueChapterInput,
    on_progress: &mut (dyn FnMut(&'static str, &'static str, Option<usize>) + Send),
) -> Result<Value, String> {
    let loaded = load(connection, input.worldbook_id)?;
    if loaded.events.len() != input.expected_events {
        return Err("世界状态已经变了，请看最新的画面再操作".into());
    }
    if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] != true {
        return Err("这一章还没结束，先把这一章做完".into());
    }
    let scope = Some((input.worldbook_id, loaded.branch_id));
    let chapter_count = loaded.earlier.len() + 1;
    let earlier = loaded.earlier.iter().cloned().chain(std::iter::once(loaded.chapter.clone())).collect::<Vec<_>>();
    let plan_value = loaded.definition.get("answerPlan").cloned().unwrap_or_else(|| json!([]));
    let plan: Vec<PlannedQuestion> = serde_json::from_value(plan_value.clone()).unwrap_or_default();

    // 跨章幕后演进（仅在内存推演，审核不通过时 0 数据库写入；通过后在 commit() CAS 事务内原子落库）
    let mut transition_events: Vec<Event> = Vec::new();
    let mut transition_audits: Vec<DirectorAuditEntry> = Vec::new();
    let mut effective_state = loaded.state.clone();
    let mut effective_known = loaded.known.clone();
    if loaded.world.director.as_ref().is_some_and(|d| d.cadence.on_chapter_transition) {
        let tick_out = director::tick(
            &loaded.world,
            &effective_state,
            &effective_known,
            &loaded.chapter.steps,
            &[],
            None,
            false,
            true,
        );
        if tick_out.ticked {
            for ev in &tick_out.events {
                effective_state.apply(ev);
                step_known(&loaded.world, &effective_state, &mut effective_known, ev);
            }
            transition_events.extend(tick_out.events);
            transition_audits.extend(tick_out.audits);
            if let Some(dir) = &loaded.world.director {
                if dir.ai_enabled && tick_out.applied_ops < dir.max_ops_per_tick {
                    let l2 = director::run_layer2_ai_director(
                        model,
                        encryption_key_path,
                        &loaded.world,
                        &effective_state,
                        &effective_known,
                        &loaded.chapter.steps,
                        &[],
                        None,
                        &tick_out.trigger,
                        tick_out.applied_ops,
                    )
                    .await;
                    if let Some(call) = l2.call {
                        let _ = connection.execute(
                            "INSERT INTO LlmCallLog(worldbookId,branchId,skillKey,skillVersion,worldSkillModuleKey,modelName,providerName,skill,response,inputTokens,outputTokens,latencyMs,errorType,errorMessage) VALUES(?1,?2,?3,1,'WORLD_MODEL',?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                            params![
                                input.worldbook_id,
                                loaded.branch_id,
                                director::LAYER2_SKILL_KEY,
                                call.model_name,
                                call.provider_name,
                                call.prompt,
                                call.response,
                                call.input_tokens,
                                call.output_tokens,
                                call.latency_ms,
                                call.error.as_ref().map(|e| e.0),
                                call.error.as_ref().map(|e| e.1.clone()),
                            ],
                        );
                    }
                    transition_audits.extend(l2.audits);
                    for ev in &l2.events {
                        effective_state.apply(ev);
                        step_known(&loaded.world, &effective_state, &mut effective_known, ev);
                    }
                    transition_events.extend(l2.events);
                }
            }
        }
    }
    let effective_events = loaded
        .events
        .iter()
        .cloned()
        .chain(transition_events.iter().cloned())
        .collect::<Vec<_>>();
    let recalled_chronicle = recall::recall_prompt_items(
        connection,
        input.worldbook_id,
        loaded.branch_id,
        &loaded.world,
        &effective_state,
        &effective_known,
        &[],
        (chapter_count + 1) as i64,
        input.direction.as_deref().unwrap_or(""),
    );
    let brief = brief(
        &loaded,
        &effective_state,
        &effective_known,
        &effective_events,
        &earlier,
        &plan_value,
        input.direction.as_deref(),
        &input.previous_problems,
        recalled_chronicle.as_ref(),
    );
    let params = worldbuilding_json_params(model, None)?;
    let mask = EnabledModulesMask::from_modules(loaded.world.modules.as_ref());
    let system = json!({"role": "system", "content": system_prompt_for_mask(&mask)});

    // 作者写，本地检查不通过就把问题交回去（不经过玩家）
    on_progress("authoring", "正在编写下一章", None);
    let messages = vec![system.clone(), json!({"role": "user", "content": user_prompt(&brief, &[], None)})];
    let Some(payload) = call_author_scoped::<fn(String)>(connection, scope, SKILL, model, messages, params.clone(), encryption_key_path, None).await? else {
        return Ok(not_continued(Vec::new(), "作者交回的下一章格式不完整，没有采用；可以再试一次。", Vec::new()));
    };
    let subject = ChapterSubject { sources: ChapterSources { before: &loaded.world, events: &effective_events, earlier: &earlier }, plan: &plan };
    on_progress("local_check", "本地检查与预演", None);
    let mut check = subject.check(&payload);
    let mut fixed_rounds = 0;
    while !check.issues.is_empty() && fixed_rounds < AUTO_LOCAL_FIX_ROUNDS {
        fixed_rounds += 1;
        on_progress("local_fix", "按本地检查修正章节", Some(fixed_rounds));
        let messages = vec![system.clone(), json!({"role": "user", "content": user_prompt(&brief, &shown(&check.issues), Some(&check.normalized))})];
        let Some(fix) = call_author_scoped::<fn(String)>(connection, scope, SKILL, model, messages, params.clone(), encryption_key_path, None).await? else { break };
        on_progress("local_check", "本地检查与预演", Some(fixed_rounds));
        check = subject.check(&fix);
    }
    if !check.issues.is_empty() {
        return Ok(not_continued(shown(&check.issues), "下一章没有通过本地检查，世界没有改变；可以补一句方向再试。", shown(&check.issues)));
    }

    // 统一创作管线：核验 → 片段修订 → 复核
    let mut draft = check.normalized;
    on_progress("reviewing", "核验连续性", None);
    let mut repair_round = 0usize;
    let outcome = review_with_repair_scoped(connection, scope, model, encryption_key_path, &mut draft, None, &subject, &mut |phase| {
        match phase {
            "world_repair" => {
                repair_round += 1;
                on_progress("repairing", "按核验意见微调片段", Some(repair_round));
            }
            "world_review" => on_progress("rechecking", "复核改动", Some(repair_round)),
            _ => {}
        }
    }).await;
    let (call_id, repaired) = match outcome {
        PipelineOutcome::Approved { call_id, repaired } => (call_id, repaired),
        PipelineOutcome::Rejected { messages, findings, .. } => {
            let for_author = findings.iter().map(|finding| format!("{}「{}」：{}", finding["path"].as_str().unwrap_or_default(),
                finding["quote"].as_str().unwrap_or_default(), finding["reason"].as_str().unwrap_or_default())).collect();
            return Ok(not_continued(messages, "下一章没有通过核验，世界没有改变；可以补一句方向再试。", for_author));
        }
        PipelineOutcome::Blocked(issues) => return Ok(not_continued(issues.clone(), "下一章没能完成核验，世界没有改变。", issues)),
    };
    let chapter = subject.check(&draft).chapter.ok_or("下一章格式无效")?;
    on_progress("saving", "保存下一章", None);
    commit(connection, input, &loaded, chapter_count, &chapter, call_id, &transition_events, &transition_audits)?;
    let loaded = load(connection, input.worldbook_id)?;
    Ok(json!({"continued": true, "state": view(connection, input.worldbook_id, &loaded)?,
        "autoFixes": fixed_rounds, "repaired": repaired}))
}

/// 存为新的一章：这段时间里世界没被改动、也没有别的续章先存进去
#[allow(clippy::too_many_arguments)]
fn commit(
    connection: &mut Connection,
    input: &ContinueChapterInput,
    loaded: &Loaded,
    chapter_count: usize,
    chapter: &Chapter,
    call_id: i64,
    transition_events: &[Event],
    transition_audits: &[DirectorAuditEntry],
) -> Result<(), String> {
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let events = store::load_events(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    let chapters = store::load_chapters(&transaction, input.worldbook_id, loaded.branch_id)?;
    if events != input.expected_events || chapters.len() != chapter_count {
        return Err("世界状态已经变了，这一章没有保存，请看最新的画面再操作".into());
    }
    let turns = store::load_turns(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    if !transition_events.is_empty() {
        store::append_events(&transaction, input.worldbook_id, loaded.branch_id, None, transition_events)?;
    }
    director::insert_audit_logs(&transaction, input.worldbook_id, loaded.branch_id, None, transition_audits)?;
    let mut value = serde_json::to_value(chapter).map_err(|_| "序列化章节失败")?;
    value["reviewCallId"] = json!(call_id);
    transaction.execute("UPDATE WorldChapter SET status='DONE' WHERE worldbookId=?1 AND branchId=?2 AND status='ACTIVE'",
        params![input.worldbook_id, loaded.branch_id]).map_err(|_| "更新章节状态失败")?;
    store::append_chapter(
        &transaction,
        input.worldbook_id,
        loaded.branch_id,
        &value,
        "ACTIVE",
        (events + transition_events.len(), turns),
    )?;
    checkpoint::invalidate_branch_checkpoints(&transaction, input.worldbook_id, loaded.branch_id)?;
    transaction.execute(
        "UPDATE SimulationState SET currentTask=?3, updatedAt=CURRENT_TIMESTAMP WHERE worldbookId=?1 AND branchId=?2",
        params![input.worldbook_id, loaded.branch_id, chapter.title],
    ).map_err(|_| "更新当前章节标题失败")?;
    transaction.commit().map_err(|_| "保存下一章失败")?;
    Ok(())
}

/// 无损合并两份章节新增内容（保留原章已落地的实体/路线/动作/材料/物品/状态槽与已听陈述，叠加改道新增项）
fn merge_additions(kept: &Additions, added: &Additions) -> Additions {
    let mut out = kept.clone();
    for entity in &added.entities {
        if !out.entities.iter().any(|e| e.key == entity.key) {
            out.entities.push(entity.clone());
        }
    }
    for route in &added.routes {
        if !out.routes.iter().any(|r| r.from == route.from && r.to == route.to) {
            out.routes.push(route.clone());
        }
    }
    for action in &added.actions {
        if !out.actions.iter().any(|a| a.id == action.id) {
            out.actions.push(action.clone());
        }
    }
    for material in &added.materials {
        if !out.materials.iter().any(|m| m.id == material.id) {
            out.materials.push(material.clone());
        }
    }
    for statement in &added.statements {
        if !out.statements.iter().any(|s| s.id == statement.id) {
            out.statements.push(statement.clone());
        }
    }
    for (item, place) in &added.items {
        out.items.entry(item.clone()).or_insert_with(|| place.clone());
    }
    for (key, slots) in &added.slots {
        let target = out.slots.entry(key.clone()).or_default();
        for (slot, def) in slots {
            target.entry(slot.clone()).or_insert_with(|| def.clone());
        }
    }
    for ability in &added.abilities {
        if !out.abilities.iter().any(|existing| existing.key == ability.key) {
            out.abilities.push(ability.clone());
        }
    }
    for sheet in &added.sheets {
        if !out.sheets.iter().any(|existing| existing.key == sheet.key) {
            out.sheets.push(sheet.clone());
        }
    }
    for arc in &added.director_arcs {
        if !out.director_arcs.iter().any(|existing| existing.id == arc.id) {
            out.director_arcs.push(arc.clone());
        }
    }
    for routine in &added.director_routines {
        if !out.director_routines.iter().any(|existing| existing.id == routine.id) {
            out.director_routines.push(routine.clone());
        }
    }
    out
}

/// 提取改道前需要保留的原章 additions：保留全部实体/路线/物品/状态槽/材料/动作，仅剔除原章里尚未听过且未被动作条件引用的旧路线台词
fn retained_active_additions(loaded: &Loaded) -> (Additions, WorldDef) {
    let mut prior_additions = Additions::default();
    for earlier in &loaded.earlier {
        prior_additions = merge_additions(&prior_additions, &earlier.additions);
    }
    let mut action_heard_refs = BTreeSet::new();
    for action in loaded.base.actions.iter().chain(&prior_additions.actions).chain(&loaded.chapter.additions.actions) {
        for cond in &action.preconditions {
            if let Condition::Heard { statement } = cond {
                action_heard_refs.insert(statement.clone());
            }
        }
        for effect in &action.effects {
            for cond in &effect.when {
                if let Condition::Heard { statement } = cond {
                    action_heard_refs.insert(statement.clone());
                }
            }
        }
    }
    let mut kept = loaded.chapter.additions.clone();
    kept.statements.retain(|stmt| loaded.state.heard.contains(&stmt.id) || action_heard_refs.contains(&stmt.id));
    let combined = merge_additions(&prior_additions, &kept);
    let before_world = extended_world(&loaded.base, &combined);
    (kept, before_world)
}

#[allow(clippy::too_many_arguments)]
fn reroute_brief(
    loaded: &Loaded,
    before_world: &WorldDef,
    before_state: &WorldState,
    done_steps: usize,
    plan: &Value,
    intent: &str,
    problems: &[String],
    recalled_chronicle: Option<&Value>,
) -> Value {
    let completed = loaded.chapter.steps[..done_steps]
        .iter()
        .map(|s| json!({"id": s.id, "description": s.description}))
        .collect::<Vec<_>>();
    let abandoned = loaded.chapter.steps[done_steps..]
        .iter()
        .map(|s| json!({"id": s.id, "description": s.description}))
        .collect::<Vec<_>>();
    let mut out = json!({
        "world": {"info": loaded.definition["world"], "model": author_view_of(before_world)},
        "answerPlan": plan,
        "earlierChapters": chapter_history(&loaded.earlier),
        "currentChapterSoFar": {
            "originalId": loaded.chapter.id,
            "originalTitle": loaded.chapter.title,
            "originalOpening": loaded.chapter.opening,
            "completedSteps": completed,
            "abandonedSteps": abandoned,
        },
        "worldNow": world_now(before_world, before_state),
        "playerIntent": intent,
        "previousAttemptProblems": problems,
    });
    if let Some(dir_status) = director_status(before_world, before_state, &loaded.known, &loaded.events) {
        out["directorStatus"] = dir_status;
    }
    if let Some(recalled) = recalled_chronicle {
        out["recalledChronicle"] = recalled.clone();
    }
    out
}

fn reroute_user_prompt(brief: &Value, issues: &[String], draft: Option<&Value>) -> String {
    match draft {
        None => format!("{brief}\n\n请顺着 playerIntent 重排当前这一章接下来的走向，只输出 {{\"chapter\":{{...}}}}。"),
        Some(draft) => format!(
            "{brief}\n\n你刚改写的章节：{draft}\n本地检查发现的问题（字段：问题）：{}\n逐条修正后输出完整的 {{\"chapter\":{{...}}}}；没问题的部分原样保留。",
            serde_json::to_string(issues).unwrap_or_default()
        ),
    }
}

/// 检查新章第 1 步是否可以在当前所在地点由玩家刚说的这句话当场触发执行（如与在场人物交谈，或当前地点唯一可用且推进第 1 步的非移动动作）
fn immediate_reroute_action(reloaded: &Loaded, added_statements: &[crate::services::world_model::Statement]) -> Option<String> {
    let done = steps_done(&reloaded.world, &reloaded.events, reloaded.start_event, &reloaded.chapter.steps);
    let goal = reloaded.chapter.steps.get(done).map(|step| &step.goal);
    let scene = input_scene(&reloaded.world, &reloaded.state, &reloaded.known, goal);
    let shown = actions_here(&reloaded.world, &reloaded.state);
    let is_available_here = |id: &str| {
        shown
            .iter()
            .any(|action| action["id"].as_str() == Some(id) && action["available"] == true)
    };
    let advancing_here = scene
        .choices
        .iter()
        .filter(|choice| choice.advances && choice.verb != Verb::Go && is_available_here(&choice.id))
        .collect::<Vec<_>>();
    if let Some(talk) = advancing_here.iter().find(|choice| choice.verb == Verb::Talk) {
        return Some(talk.id.clone());
    }
    if advancing_here.len() == 1 {
        return Some(advancing_here[0].id.clone());
    }
    // 若在场恰好只有一位非玩家人物，且改道专门为他补了尚未听过的新回应台词，也当场触发与他的交谈
    let people_here = reloaded
        .world
        .entities
        .iter()
        .filter(|e| {
            e.kind == EntityKind::Actor
                && e.key != reloaded.world.player
                && reloaded.state.location_of(&reloaded.world, &e.key).as_deref() == Some(reloaded.state.location.as_str())
        })
        .map(|e| e.key.clone())
        .collect::<Vec<_>>();
    if let [only_actor] = people_here.as_slice() {
        let talk_id = format!("talk:{only_actor}");
        let has_new_line = added_statements
            .iter()
            .any(|stmt| &stmt.actor == only_actor && !reloaded.state.heard.contains(&stmt.id));
        if has_new_line && is_available_here(&talk_id) {
            return Some(talk_id);
        }
    }
    None
}

fn commit_reroute(
    connection: &mut Connection,
    input: &RerouteChapterInput,
    loaded: &Loaded,
    chapter_count: usize,
    chapter: &Chapter,
    call_id: i64,
) -> Result<(), String> {
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let events = store::load_events(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    let chapters = store::load_chapters(&transaction, input.worldbook_id, loaded.branch_id)?;
    if events != input.expected_events || chapters.len() != chapter_count {
        return Err("世界状态已经变了，这次改写没有保存，请看最新的画面再操作".into());
    }
    let turns = store::load_turns(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    let mut value = serde_json::to_value(chapter).map_err(|_| "序列化章节失败")?;
    value["reviewCallId"] = json!(call_id);
    store::replace_active_chapter(&transaction, input.worldbook_id, loaded.branch_id, &value, (events, turns))?;
    checkpoint::invalidate_branch_checkpoints(&transaction, input.worldbook_id, loaded.branch_id)?;
    transaction.execute(
        "UPDATE SimulationState SET currentTask=?3, updatedAt=CURRENT_TIMESTAMP WHERE worldbookId=?1 AND branchId=?2",
        params![input.worldbook_id, loaded.branch_id, chapter.title],
    ).map_err(|_| "更新当前章节标题失败")?;
    transaction.commit().map_err(|_| "保存改写后的章节失败")?;
    Ok(())
}

#[tauri::command]
pub async fn model_reroute_chapter(
    app: AppHandle,
    state: State<'_, AppState>,
    input: RerouteChapterInput,
) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    let model = load_default_chat_model(&connection).ok().flatten()
        .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?;
    let world_id = input.worldbook_id;
    reroute_chapter_with_progress(
        &mut connection,
        Some(&paths),
        &model,
        &paths.encryption_key_path,
        &input,
        &mut |stage, label, round| {
            let _ = app.emit(CONTINUATION_PROGRESS_EVENT, progress_payload(world_id, stage, label, round));
        },
    )
    .await
}

#[allow(dead_code)]
pub(crate) async fn reroute_chapter(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    input: &RerouteChapterInput,
) -> Result<Value, String> {
    reroute_chapter_with_progress(connection, None, model, encryption_key_path, input, &mut |_, _, _| {}).await
}

pub(crate) async fn reroute_chapter_with_progress(
    connection: &mut Connection,
    app_paths: Option<&AppPaths>,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    input: &RerouteChapterInput,
    on_progress: &mut (dyn FnMut(&'static str, &'static str, Option<usize>) + Send),
) -> Result<Value, String> {
    let intent = input.player_intent.trim();
    if intent.is_empty() {
        return Err("请先写下你想怎么推进这一章".into());
    }
    let loaded = load(connection, input.worldbook_id)?;
    if loaded.events.len() != input.expected_events {
        return Err("世界状态已经变了，请看最新的画面再操作".into());
    }
    let done_steps = steps_done(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter.steps);
    if done_steps >= loaded.chapter.steps.len() {
        return Err("这一章已经结束，请直接点「继续下一章」".into());
    }
    let scope = Some((input.worldbook_id, loaded.branch_id));
    let chapter_count = loaded.earlier.len() + 1;
    let (kept_additions, before_world) = retained_active_additions(&loaded);
    let before_state = WorldState::replay(&before_world, &loaded.events);
    let plan_value = loaded.definition.get("answerPlan").cloned().unwrap_or_else(|| json!([]));
    let plan: Vec<PlannedQuestion> = serde_json::from_value(plan_value.clone()).unwrap_or_default();
    let recalled_chronicle = recall::recall_prompt_items(
        connection,
        input.worldbook_id,
        loaded.branch_id,
        &before_world,
        &before_state,
        &loaded.known,
        &loaded.chapter.steps[done_steps..],
        chapter_count as i64,
        intent,
    );
    let brief = reroute_brief(
        &loaded,
        &before_world,
        &before_state,
        done_steps,
        &plan_value,
        intent,
        &input.previous_problems,
        recalled_chronicle.as_ref(),
    );
    let params = worldbuilding_json_params(model, None)?;
    let mask = EnabledModulesMask::from_modules(loaded.world.modules.as_ref());
    let system = json!({"role": "system", "content": reroute_system_prompt_for_mask(&mask)});

    on_progress("authoring", "正在按你的想法重排本章", None);
    let messages = vec![system.clone(), json!({"role": "user", "content": reroute_user_prompt(&brief, &[], None)})];
    let Some(payload) = call_author_scoped::<fn(String)>(connection, scope, REROUTE_SKILL, model, messages, params.clone(), encryption_key_path, None).await? else {
        return Ok(not_continued(Vec::new(), "作者交回的新走向格式不完整，没有采用；可以再试一次。", Vec::new()));
    };
    let subject = ChapterSubject {
        sources: ChapterSources { before: &before_world, events: &loaded.events, earlier: &loaded.earlier },
        plan: &plan,
    };
    on_progress("local_check", "本地检查与预演", None);
    let mut check = subject.check(&payload);
    let mut fixed_rounds = 0;
    while !check.issues.is_empty() && fixed_rounds < AUTO_LOCAL_FIX_ROUNDS {
        fixed_rounds += 1;
        on_progress("local_fix", "按本地检查调整走向", Some(fixed_rounds));
        let messages = vec![
            system.clone(),
            json!({"role": "user", "content": reroute_user_prompt(&brief, &shown(&check.issues), Some(&check.normalized))}),
        ];
        let Some(fix) = call_author_scoped::<fn(String)>(connection, scope, REROUTE_SKILL, model, messages, params.clone(), encryption_key_path, None).await? else { break };
        on_progress("local_check", "本地检查与预演", Some(fixed_rounds));
        check = subject.check(&fix);
    }
    if !check.issues.is_empty() {
        return Ok(not_continued(shown(&check.issues), "新走向没有通过本地检查，当前章节保持原样；可以调整说法再试。", shown(&check.issues)));
    }

    let mut draft = check.normalized;
    on_progress("reviewing", "核验连续性", None);
    let mut repair_round = 0usize;
    let outcome = review_with_repair_scoped(connection, scope, model, encryption_key_path, &mut draft, None, &subject, &mut |phase| {
        match phase {
            "world_repair" => {
                repair_round += 1;
                on_progress("repairing", "按核验意见微调片段", Some(repair_round));
            }
            "world_review" => on_progress("rechecking", "复核改动", Some(repair_round)),
            _ => {}
        }
    }).await;
    let (call_id, repaired) = match outcome {
        PipelineOutcome::Approved { call_id, repaired } => (call_id, repaired),
        PipelineOutcome::Rejected { messages, findings, .. } => {
            let for_author = findings.iter().map(|finding| format!("{}「{}」：{}", finding["path"].as_str().unwrap_or_default(),
                finding["quote"].as_str().unwrap_or_default(), finding["reason"].as_str().unwrap_or_default())).collect();
            return Ok(not_continued(messages, "新走向没有通过核验，当前章节保持原样；可以调整说法再试。", for_author));
        }
        PipelineOutcome::Blocked(issues) => return Ok(not_continued(issues.clone(), "新走向没能完成核验，当前章节保持原样。", issues)),
    };

    let mut chapter = subject.check(&draft).chapter.ok_or("新走向章节格式无效")?;
    let newly_added_statements = chapter.additions.statements.clone();
    chapter.id = loaded.chapter.id.clone();
    chapter.additions = merge_additions(&kept_additions, &chapter.additions);

    on_progress("saving", "保存新走向并结算", None);
    commit_reroute(connection, input, &loaded, chapter_count, &chapter, call_id)?;

    let reloaded = load(connection, input.worldbook_id)?;
    let (state_view, first_turn_executed) = if let Some(step1_action) = immediate_reroute_action(&reloaded, &newly_added_statements) {
        let turn_input = ModelPlayTurnInput {
            worldbook_id: input.worldbook_id,
            action_id: Some(step1_action),
            text: Some(intent.to_string()),
            expected_events: reloaded.events.len(),
        };
        match run_turn_in_connection(connection, app_paths, Some(model), encryption_key_path, &turn_input).await {
            Ok(settled_view) => (settled_view, true),
            Err(_) => {
                let latest = load(connection, input.worldbook_id)?;
                (view(connection, input.worldbook_id, &latest)?, false)
            }
        }
    } else {
        (view(connection, input.worldbook_id, &reloaded)?, false)
    };

    Ok(json!({
        "continued": true,
        "state": state_view,
        "autoFixes": fixed_rounds,
        "repaired": repaired,
        "firstTurnExecuted": first_turn_executed,
    }))
}

#[cfg(test)]
#[path = "model_continuation_tests.rs"]
mod tests;
