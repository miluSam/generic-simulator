//! 新模型世界的续章（架构重设计第 5 阶段，设计 4.15）。上一章结束后玩家点「继续下一章」（可写方向）：
//!
//! 作者从此刻的世界写下一章 → 本地检查（不通过就把具体问题交回作者，最多两轮，不经过玩家）
//! → 统一创作管线（核验、片段修订、复核）→ 通过就与当前事件数核对后存为新的一章。
//! 仍不通过就把问题交给玩家：补一句方向再试。整个过程不改变世界状态。
use super::authoring_pipeline::{review_with_repair, PipelineOutcome, ReviewSubject};
use super::model_worldbuilding::{call_author, CONTRACT};
use super::*;
use crate::commands::world_modeling::model_play::{load, view, Loaded};
use crate::services::authoring_review::chapter::{self as chapter_review, ChapterSources};
use crate::services::world_model::chapter::{Chapter, Issue};
use crate::services::world_model::continuation::{self, chapter_history, check_chapter, world_now, ChapterCheck};
use crate::services::world_model::draft::{issue_lines, PlannedQuestion};
use crate::services::world_model::play::chapter_progress;
use crate::services::world_model::store;
use serde::Deserialize;

const SKILL: &str = "story.continuation";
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

fn system_prompt() -> String {
    format!(
        "你是文字冒险的合作编剧，负责续写下一章。\n\n{CHAPTER_CONTRACT}\n\n## 世界模型的写法（实体、路线、动作、条件、效果、材料、陈述、章节的格式；建世界时的合同，续章照用其中的写法）\n{CONTRACT}\n\n## 示例：磨坊世界第一章修好水轮之后的第二章（只借鉴结构，不复制题材）\n{EXAMPLE}\n\n## 提交前逐项对照\n1. 引用的 key、id 都存在且类型对；新增的不与已有的重复。\n2. 开场与 worldNow 一致：玩家在哪、谁在场、东西在谁身上、状态的当前值。\n3. 每一步从此刻起按顺序做得到；第一步此刻还没成立。\n4. 材料只写可观察内容；按钮、步骤、收尾只承诺效果真正做到的事。"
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

/// 作者看到的世界（不含宿主自动提供的前往、交谈、观察动作）
fn author_view(loaded: &Loaded) -> Value {
    let mut model = serde_json::to_value(&loaded.world).unwrap_or(Value::Null);
    if let Some(actions) = model.get_mut("actions").and_then(Value::as_array_mut) {
        actions.retain(|action| action["id"].as_str().is_none_or(|id| !id.contains(':')));
    }
    model
}

fn brief(loaded: &Loaded, earlier: &[Chapter], plan: &Value, direction: Option<&str>, problems: &[String]) -> Value {
    json!({
        "world": {"info": loaded.definition["world"], "model": author_view(loaded)},
        "answerPlan": plan,
        "earlierChapters": chapter_history(earlier),
        "worldNow": world_now(&loaded.world, &loaded.state),
        "direction": direction.map(str::trim).filter(|text| !text.is_empty()),
        "previousAttemptProblems": problems,
    })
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
        authoring_span_repair::apply_span_edits_with(draft, edits, &continuation::replace_in_texts)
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

#[tauri::command]
pub async fn model_continue_chapter(state: State<'_, AppState>, input: ContinueChapterInput) -> Result<Value, String> {
    let paths = state.current_paths()?;
    let mut connection = Connection::open(&paths.database_path).map_err(|error| format!("打开数据库失败：{error}"))?;
    let model = load_default_chat_model(&connection).ok().flatten()
        .ok_or("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")?;
    continue_chapter(&mut connection, &model, &paths.encryption_key_path, &input).await
}

pub(crate) async fn continue_chapter(
    connection: &mut Connection,
    model: &ResolvedModelConfig,
    encryption_key_path: &Path,
    input: &ContinueChapterInput,
) -> Result<Value, String> {
    let loaded = load(connection, input.worldbook_id)?;
    if loaded.events.len() != input.expected_events {
        return Err("世界状态已经变了，请看最新的画面再操作".into());
    }
    if chapter_progress(&loaded.world, &loaded.events, loaded.start_event, &loaded.chapter)["finished"] != true {
        return Err("这一章还没结束，先把这一章做完".into());
    }
    let chapter_count = loaded.earlier.len() + 1;
    let earlier = loaded.earlier.iter().cloned().chain(std::iter::once(loaded.chapter.clone())).collect::<Vec<_>>();
    let plan_value = loaded.definition.get("answerPlan").cloned().unwrap_or_else(|| json!([]));
    let plan: Vec<PlannedQuestion> = serde_json::from_value(plan_value.clone()).unwrap_or_default();
    let brief = brief(&loaded, &earlier, &plan_value, input.direction.as_deref(), &input.previous_problems);
    let params = worldbuilding_json_params(model, None)?;
    let system = json!({"role": "system", "content": system_prompt()});

    // 作者写，本地检查不通过就把问题交回去（不经过玩家）
    let messages = vec![system.clone(), json!({"role": "user", "content": user_prompt(&brief, &[], None)})];
    let Some(payload) = call_author::<fn(String)>(connection, SKILL, model, messages, params.clone(), encryption_key_path, None).await? else {
        return Ok(not_continued(Vec::new(), "作者交回的下一章格式不完整，没有采用；可以再试一次。", Vec::new()));
    };
    let subject = ChapterSubject { sources: ChapterSources { before: &loaded.world, events: &loaded.events, earlier: &earlier }, plan: &plan };
    let mut check = subject.check(&payload);
    let mut fixed_rounds = 0;
    while !check.issues.is_empty() && fixed_rounds < AUTO_LOCAL_FIX_ROUNDS {
        fixed_rounds += 1;
        let messages = vec![system.clone(), json!({"role": "user", "content": user_prompt(&brief, &shown(&check.issues), Some(&check.normalized))})];
        let Some(fix) = call_author::<fn(String)>(connection, SKILL, model, messages, params.clone(), encryption_key_path, None).await? else { break };
        check = subject.check(&fix);
    }
    if !check.issues.is_empty() {
        return Ok(not_continued(shown(&check.issues), "下一章没有通过本地检查，世界没有改变；可以补一句方向再试。", shown(&check.issues)));
    }

    // 统一创作管线：核验 → 片段修订 → 复核
    let mut draft = check.normalized;
    let outcome = review_with_repair(connection, model, encryption_key_path, &mut draft, None, &subject, &mut |_| {}).await;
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
    commit(connection, input, &loaded, chapter_count, &chapter, call_id)?;
    let loaded = load(connection, input.worldbook_id)?;
    Ok(json!({"continued": true, "state": view(connection, input.worldbook_id, &loaded)?,
        "autoFixes": fixed_rounds, "repaired": repaired}))
}

/// 存为新的一章：这段时间里世界没被改动、也没有别的续章先存进去
fn commit(connection: &mut Connection, input: &ContinueChapterInput, loaded: &Loaded, chapter_count: usize, chapter: &Chapter, call_id: i64) -> Result<(), String> {
    let transaction = connection.transaction().map_err(|_| "开启事务失败")?;
    let events = store::load_events(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    let chapters = store::load_chapters(&transaction, input.worldbook_id, loaded.branch_id)?;
    if events != input.expected_events || chapters.len() != chapter_count {
        return Err("世界状态已经变了，这一章没有保存，请看最新的画面再操作".into());
    }
    let turns = store::load_turns(&transaction, input.worldbook_id, loaded.branch_id)?.len();
    let mut value = serde_json::to_value(chapter).map_err(|_| "序列化章节失败")?;
    value["reviewCallId"] = json!(call_id);
    transaction.execute("UPDATE WorldChapter SET status='DONE' WHERE worldbookId=?1 AND branchId=?2 AND status='ACTIVE'",
        params![input.worldbook_id, loaded.branch_id]).map_err(|_| "更新章节状态失败")?;
    store::append_chapter(&transaction, input.worldbook_id, loaded.branch_id, &value, "ACTIVE", (events, turns))?;
    transaction.commit().map_err(|_| "保存下一章失败")?;
    Ok(())
}

#[cfg(test)]
#[path = "model_continuation_tests.rs"]
mod tests;
