//! 新模型的建世界草案（架构重设计第 3 阶段，设计 4.15、6 节阶段 3）。
//!
//! 作者一次写出：世界的公开设定、模型（实体、物件与状态槽、路线、带效果的动作、材料、陈述、初始状态）、
//! 可选的解答计划（按材料 id 引用）和第一章。这里只做本地的整理与检查，不调用模型：
//! - 整理：枚举值大小写、章节的格式小错（见 chapter::normalize），只改本地副本；
//! - 检查：逐项解析（错误写明是第几个实体、动作），世界定义一致、地点连通、第一章的结构与预演、
//!   解答计划与章节答案逐字对得上材料原文。
//!
//! 路线在草案里写一条就是双向；锁住的路线只锁去程（进去要开锁，出来不用）。
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::chapter::{self, AnswerStatus, AnswerValue, Chapter, Issue};
use super::director::DirectorDef;
use super::engine::WorldState;
use super::modules::WorldModules;
use super::{ActionDef, EntityDef, EntityKind, InitialState, Material, Route, Statement, TimeDef, WorldDef};

/// 草案的 `modelVersion`：有它才走新模型
pub(crate) const MODEL_VERSION: i64 = 2;

const MAX_ENTITIES: usize = 40;
const MAX_ACTIONS: usize = 40;
const MAX_MATERIALS: usize = 24;
const MAX_STATEMENTS: usize = 40;
const MAX_PLANNED_QUESTIONS: usize = 6;
pub(crate) const MAX_MATERIAL_CHARS: usize = 1200;
pub(crate) const MAX_STATEMENT_CHARS: usize = 300;
pub(crate) const MAX_OPENING_CHARS: usize = 800;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorldInfo {
    pub name: String,
    pub summary: String,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub background: String,
    /// 作者私有的设定（不进入人物知识与公开文字）
    #[serde(default)]
    pub secrets: Vec<String>,
}

/// 解答计划里的一个问题：固定的答案值，每项按 id 引用材料、引文逐字取自材料原文
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlannedQuestion {
    pub id: String,
    pub question: String,
    pub values: Vec<AnswerValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorldDraft {
    #[serde(default)]
    pub meta: Value,
    pub world: WorldInfo,
    pub model: WorldDef,
    #[serde(default)]
    pub answer_plan: Vec<PlannedQuestion>,
    pub chapter: Chapter,
}

pub(crate) struct DraftCheck {
    /// 整理后的草案原样（路线仍按作者写法），之后的核验与修订都基于它
    pub normalized: Value,
    pub fixes: Vec<String>,
    pub issues: Vec<Issue>,
    /// 解析成功时的草案（路线已展开为双向）
    pub draft: Option<WorldDraft>,
}

/// 草案是否走新模型
pub(crate) fn is_model_draft(raw: &Value) -> bool {
    raw.get("modelVersion").and_then(Value::as_i64) == Some(MODEL_VERSION)
}

fn issue(field: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue { field: field.into(), message: message.into() }
}

/// serde 的英文报错换成作者与玩家都看得懂的说法
pub(crate) fn explain(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let quoted = |text: &str| text.split('`').nth(1).unwrap_or_default().to_string();
    if text.starts_with("missing field") {
        format!("缺少字段 {}", quoted(&text))
    } else if text.starts_with("unknown variant") {
        let allowed = text.split("expected").nth(1).unwrap_or_default().replace(['`', ' '], "")
            .trim_start_matches("oneof").trim_start_matches("one of").to_string();
        format!("不支持的取值 {}（可用：{}）", quoted(&text), allowed.trim_start_matches(':'))
    } else if text.starts_with("invalid type") {
        format!("类型不对：{}", text.split(',').next().unwrap_or_default().trim_start_matches("invalid type: "))
    } else {
        text
    }
}

fn parse_one<T: DeserializeOwned>(value: &Value, field: &str, issues: &mut Vec<Issue>) -> Option<T> {
    serde_json::from_value(value.clone()).map_err(|error| issues.push(issue(field, explain(&error)))).ok()
}

fn parse_each<T: DeserializeOwned>(value: Option<&Value>, field: &str, required: bool, issues: &mut Vec<Issue>) -> Vec<T> {
    match value {
        None | Some(Value::Null) if !required => Vec::new(),
        Some(Value::Array(items)) => items.iter().enumerate()
            .filter_map(|(index, item)| parse_one(item, &format!("{field}[{index}]"), issues))
            .collect(),
        _ => {
            issues.push(issue(field, "要写成数组"));
            Vec::new()
        }
    }
}

/// 枚举值（kind、verb、visibility、type）写成小写时改成大写
pub(crate) fn uppercase_enums(value: &mut Value) -> bool {
    match value {
        Value::Object(map) => {
            let mut changed = false;
            for (key, item) in map.iter_mut() {
                if matches!(key.as_str(), "kind" | "verb" | "visibility" | "type" | "status" | "style" | "system" | "modifierFormula") {
                    if let Value::String(text) = item {
                        let upper = text.trim().to_uppercase();
                        if &upper != text {
                            *text = upper;
                            changed = true;
                        }
                    }
                }
                changed |= uppercase_enums(item);
            }
            changed
        }
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| uppercase_enums(item) | changed),
        _ => false,
    }
}

/// 作者写的一条路线 = 双向；锁住的只锁去程
pub(crate) fn expand_routes(authored: Vec<Route>) -> Vec<Route> {
    let mut routes: Vec<Route> = Vec::new();
    for route in authored {
        // 回程一样远，不上锁
        let back = Route { from: route.to.clone(), to: route.from.clone(), locked: false, time: route.time };
        for candidate in [route, back] {
            if let Some(existing) = routes.iter_mut().find(|r| r.from == candidate.from && r.to == candidate.to) {
                existing.locked |= candidate.locked;
            } else {
                routes.push(candidate);
            }
        }
    }
    routes
}

fn parse_model(raw: Option<&Value>, issues: &mut Vec<Issue>) -> Option<WorldDef> {
    let Some(model) = raw.filter(|value| value.is_object()) else {
        issues.push(issue("model", "缺少世界模型"));
        return None;
    };
    let before = issues.len();
    let player = model.get("player").and_then(Value::as_str).unwrap_or_default().to_string();
    if player.is_empty() {
        issues.push(issue("model.player", "写明玩家扮演的人物 key"));
    }
    let entities: Vec<EntityDef> = parse_each(model.get("entities"), "model.entities", true, issues);
    let routes: Vec<Route> = parse_each(model.get("routes"), "model.routes", false, issues);
    let actions: Vec<ActionDef> = parse_each(model.get("actions"), "model.actions", false, issues);
    let materials: Vec<Material> = parse_each(model.get("materials"), "model.materials", false, issues);
    let statements: Vec<Statement> = parse_each(model.get("statements"), "model.statements", false, issues);
    let time: Option<TimeDef> = match model.get("time") {
        None | Some(Value::Null) => None,
        Some(value) => parse_one(value, "model.time", issues),
    };
    let modules: Option<WorldModules> = match model.get("modules") {
        None | Some(Value::Null) => None,
        Some(value) => parse_one(value, "model.modules", issues),
    };
    let director: Option<DirectorDef> = match model.get("director") {
        None | Some(Value::Null) => None,
        Some(value) => parse_one(value, "model.director", issues),
    };
    let initial: Option<InitialState> = match model.get("initial") {
        Some(value) => parse_one(value, "model.initial", issues),
        None => {
            issues.push(issue("model.initial", "缺少初始状态"));
            None
        }
    };
    if issues.len() > before {
        return None;
    }
    Some(WorldDef { player, entities, routes: expand_routes(routes), actions, materials, statements, initial: initial?, time, modules, director })
}

/// 草案只按草案本身检查；返回整理结果与全部意见。意见为空才可进入核验。
pub(crate) fn check_draft(raw: &Value) -> DraftCheck {
    let mut normalized = raw.clone();
    let mut fixes = Vec::new();
    let mut issues = Vec::new();
    if !normalized.is_object() {
        issues.push(issue("worldDraft", "草案要是一个对象"));
        return DraftCheck { normalized, fixes, issues, draft: None };
    }
    if let Some(model) = normalized.get_mut("model") {
        if uppercase_enums(model) {
            fixes.push("模型里的枚举值改为大写".into());
        }
    }
    let world_info: Option<WorldInfo> = match normalized.get("world") {
        Some(value) => parse_one(value, "world", &mut issues),
        None => {
            issues.push(issue("world", "缺少世界设定"));
            None
        }
    };
    let world = parse_model(normalized.get("model"), &mut issues);
    let Some(world) = world else {
        return DraftCheck { normalized, fixes, issues, draft: None };
    };
    if let Err(error) = world.validate() {
        issues.push(issue("model", error));
        return DraftCheck { normalized, fixes, issues, draft: None };
    }
    check_model(&world, &mut issues);
    let plan: Vec<PlannedQuestion> = parse_each(normalized.get("answerPlan"), "answerPlan", false, &mut issues);
    check_plan(&world, &plan, &mut issues);

    let chapter = match normalized.get("chapter") {
        Some(raw_chapter) => {
            let (tidy, chapter_fixes) = chapter::normalize(&world, raw_chapter);
            fixes.extend(chapter_fixes.into_iter().map(|fix| format!("chapter：{fix}")));
            normalized["chapter"] = tidy.clone();
            if let Some(chapter) = parse_one::<Chapter>(&tidy, "chapter", &mut issues) {
                check_first_chapter(&world, &plan, &chapter, &mut issues);
                Some(chapter)
            } else {
                None
            }
        }
        None => {
            issues.push(issue("chapter", "缺少第一章"));
            None
        }
    };
    if let Some(info) = &world_info {
        for (field, text) in [("world.name", &info.name), ("world.summary", &info.summary)] {
            if text.trim().is_empty() {
                issues.push(issue(field, "不能为空"));
            }
        }
    }
    let draft = match (world_info, chapter) {
        (Some(world_info), Some(chapter)) => Some(WorldDraft {
            meta: normalized.get("meta").cloned().unwrap_or(Value::Null),
            world: world_info,
            model: world,
            answer_plan: plan,
            chapter,
        }),
        _ => None,
    };
    DraftCheck { normalized, fixes, issues, draft }
}

fn check_model(world: &WorldDef, issues: &mut Vec<Issue>) {
    for (count, limit, field) in [
        (world.entities.len(), MAX_ENTITIES, "model.entities"),
        (world.actions.len(), MAX_ACTIONS, "model.actions"),
        (world.materials.len(), MAX_MATERIALS, "model.materials"),
        (world.statements.len(), MAX_STATEMENTS, "model.statements"),
    ] {
        if count > limit {
            issues.push(issue(field, format!("最多 {limit} 项，现在 {count} 项；只写这一章和解答计划会用到的")));
        }
    }
    for (index, entity) in world.entities.iter().enumerate() {
        if entity.kind == EntityKind::Actor
            && entity.profile.as_ref().is_none_or(|profile| profile.role.trim().is_empty() || profile.biography.trim().is_empty())
        {
            issues.push(issue(format!("model.entities[{index}].profile"), format!("人物「{}」要写 profile.role 与 profile.biography", entity.name)));
        }
        if entity.kind != EntityKind::Actor && entity.profile.is_some() {
            issues.push(issue(format!("model.entities[{index}].profile"), "只有人物有 profile"));
        }
        if entity.kind == EntityKind::Location && entity.description.trim().is_empty() {
            issues.push(issue(format!("model.entities[{index}].description"), format!("地点「{}」要有一句描述", entity.name)));
        }
    }
    for (index, material) in world.materials.iter().enumerate() {
        let length = material.content.trim().chars().count();
        if material.title.trim().is_empty() || length == 0 || length > MAX_MATERIAL_CHARS {
            issues.push(issue(format!("model.materials[{index}]"), format!("材料要有标题，原文 1 到 {MAX_MATERIAL_CHARS} 字")));
        }
    }
    for (index, statement) in world.statements.iter().enumerate() {
        let length = statement.text.trim().chars().count();
        if length == 0 || length > MAX_STATEMENT_CHARS {
            issues.push(issue(format!("model.statements[{index}].text"), format!("一条陈述 1 到 {MAX_STATEMENT_CHARS} 字")));
        }
        if statement.actor == world.player {
            issues.push(issue(format!("model.statements[{index}].actor"), "陈述是别的人物会说的话，不能是玩家"));
        }
    }
    // 每个地点都要能从开场地点沿路线走到（锁住的路线算在内，解锁动作由预演检查）
    let mut reached = BTreeSet::from([world.initial.location.clone()]);
    let mut queue = VecDeque::from([world.initial.location.clone()]);
    while let Some(here) = queue.pop_front() {
        for route in world.routes.iter().filter(|route| route.from == here) {
            if reached.insert(route.to.clone()) {
                queue.push_back(route.to.clone());
            }
        }
    }
    for entity in world.entities.iter().filter(|entity| entity.kind == EntityKind::Location) {
        if !reached.contains(&entity.key) {
            issues.push(issue("model.routes", format!("从开场地点走不到「{}」：补一条路线，或删掉这个地点", entity.name)));
        }
    }
}

fn check_value(world: &WorldDef, value: &AnswerValue, field: &str, issues: &mut Vec<Issue>) {
    let Some(material) = world.materials.iter().find(|m| m.id == value.material) else {
        // 真实 1241–1242：作者两轮都想用人物的话当答案依据，只看到「材料不存在」改不对
        let message = if world.statements.iter().any(|s| s.id == value.material) {
            format!("「{}」是人物的陈述，不是材料：答案只能引用玩家亲眼看到的材料原文。人物的话写进 resolution 并注明是谁说的，这一项从答案里去掉；或另写一份查得到的材料（比如本子上的记录）再引用它", value.material)
        } else {
            format!("材料「{}」不存在", value.material)
        };
        issues.push(issue(field, message));
        return;
    };
    if value.label.trim().is_empty() || value.value.trim().is_empty() {
        issues.push(issue(field, "标签与值都不能为空"));
    } else if value.quote.trim().is_empty() || !material.content.contains(&value.quote) {
        issues.push(issue(format!("{field}.quote"), format!("引文要逐字取自材料「{}」的原文", material.title)));
    } else if !value.quote.contains(&value.value) {
        issues.push(issue(format!("{field}.value"), "值要逐字出现在引文里，直接从引文摘词"));
    }
}

fn check_plan(world: &WorldDef, plan: &[PlannedQuestion], issues: &mut Vec<Issue>) {
    if plan.len() > MAX_PLANNED_QUESTIONS {
        issues.push(issue("answerPlan", format!("最多 {MAX_PLANNED_QUESTIONS} 个问题")));
    }
    let mut ids = BTreeSet::new();
    for (index, question) in plan.iter().enumerate() {
        let field = format!("answerPlan[{index}]");
        if !ids.insert(question.id.as_str()) {
            issues.push(issue(&field, format!("问题标识「{}」重复", question.id)));
        }
        if question.question.trim().is_empty() || question.values.is_empty() {
            issues.push(issue(&field, "要有问题和至少一项固定答案"));
        }
        for (j, value) in question.values.iter().enumerate() {
            check_value(world, value, &format!("{field}.values[{j}]"), issues);
        }
    }
}

fn check_first_chapter(world: &WorldDef, plan: &[PlannedQuestion], chapter: &Chapter, issues: &mut Vec<Issue>) {
    let additions = &chapter.additions;
    if !(additions.entities.is_empty() && additions.routes.is_empty() && additions.actions.is_empty()
        && additions.materials.is_empty() && additions.statements.is_empty() && additions.items.is_empty()
        && additions.slots.is_empty() && additions.abilities.is_empty() && additions.sheets.is_empty()
        && additions.director_arcs.is_empty() && additions.director_routines.is_empty())
    {
        issues.push(issue("chapter.additions", "建世界时实体、动作与材料都直接写进 model，chapter.additions 不写"));
    }
    if chapter.steps.len() < 2 || chapter.steps.len() > 4 {
        issues.push(issue("chapter.steps", "第一章写 2 到 4 个有序步骤"));
    }
    if chapter.opening.chars().count() > MAX_OPENING_CHARS {
        issues.push(issue("chapter.opening", format!("开场最多 {MAX_OPENING_CHARS} 字")));
    }
    let state = WorldState::initial(world);
    issues.extend(chapter::validate(world, &state, chapter).into_iter()
        .map(|found| issue(format!("chapter.{}", found.field), found.message)));
    issues.extend(check_planned_answer(plan, chapter, "chapter."));
}

/// 章节关联解答计划时：问题原样、答案的值与材料与计划逐项一致（建世界与续章共用）
pub(crate) fn check_planned_answer(plan: &[PlannedQuestion], chapter: &Chapter, prefix: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let Some(id) = &chapter.question_id else { return issues };
    let Some(planned) = plan.iter().find(|question| &question.id == id) else {
        issues.push(issue(format!("{prefix}questionId"), format!("解答计划里没有问题「{id}」")));
        return issues;
    };
    if chapter.question.as_deref() != Some(planned.question.as_str()) {
        issues.push(issue(format!("{prefix}question"), "关联了解答计划的问题时，原样使用计划里的问题"));
    }
    let Some(answer) = &chapter.answer else { return issues };
    for (index, value) in answer.values.iter().enumerate() {
        let fixed = planned.values.iter().find(|fixed| fixed.label == value.label);
        if fixed.is_none_or(|fixed| fixed.value != value.value || fixed.material != value.material) {
            issues.push(issue(format!("{prefix}answer.values[{index}]"), format!("要与解答计划「{id}」里同标签的值和材料完全一致")));
        }
    }
    let labels = answer.values.iter().map(|value| value.label.as_str()).collect::<BTreeSet<_>>();
    if answer.status == AnswerStatus::Answered && planned.values.iter().any(|fixed| !labels.contains(fixed.label.as_str())) {
        issues.push(issue(format!("{prefix}answer.status"), "还没答出计划里的全部项，改为 PARTIAL 并写明还缺什么"));
    }
    issues
}

/// 给作者与玩家看的意见文字
pub(crate) fn issue_lines(issues: &[Issue]) -> Vec<String> {
    issues.iter().map(|found| format!("{}：{}", found.field, found.message)).collect()
}

/// 草案里需要核验的公开与材料文字所在的位置（JSON 指针，不含 `/plan`）。片段修订只改这些位置。
pub(crate) fn text_paths(raw: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    let mut push = |path: String| {
        if raw.pointer(&path).is_some_and(Value::is_string) {
            paths.push(path);
        }
    };
    for key in ["summary", "background"] {
        push(format!("/world/{key}"));
    }
    let count = |path: &str| raw.pointer(path).and_then(Value::as_array).map_or(0, Vec::len);
    for i in 0..count("/model/entities") {
        push(format!("/model/entities/{i}/description"));
        for key in ["role", "biography"] {
            push(format!("/model/entities/{i}/profile/{key}"));
        }
    }
    for i in 0..count("/model/actions") {
        push(format!("/model/actions/{i}/label"));
    }
    for i in 0..count("/model/materials") {
        push(format!("/model/materials/{i}/title"));
        push(format!("/model/materials/{i}/content"));
    }
    for i in 0..count("/model/statements") {
        push(format!("/model/statements/{i}/text"));
    }
    for i in 0..count("/answerPlan") {
        push(format!("/answerPlan/{i}/question"));
        for j in 0..count(&format!("/answerPlan/{i}/values")) {
            for key in ["label", "value", "quote"] {
                push(format!("/answerPlan/{i}/values/{j}/{key}"));
            }
        }
    }
    for key in ["title", "opening", "question", "resolution", "nextHook"] {
        push(format!("/chapter/{key}"));
    }
    for i in 0..count("/chapter/steps") {
        push(format!("/chapter/steps/{i}/description"));
    }
    for i in 0..count("/chapter/answer/values") {
        for key in ["label", "value", "quote"] {
            push(format!("/chapter/answer/values/{i}/{key}"));
        }
    }
    for i in 0..count("/chapter/answer/remainingUnknowns") {
        push(format!("/chapter/answer/remainingUnknowns/{i}"));
    }
    paths
}

fn initial_location_anchors(raw: &Value) -> Vec<String> {
    let Some(loc_key) = raw.pointer("/model/initial/location").and_then(Value::as_str) else {
        return Vec::new();
    };
    let Some(entities) = raw.pointer("/model/entities").and_then(Value::as_array) else {
        return Vec::new();
    };
    entities.iter()
        .find(|entity| entity.get("key").and_then(Value::as_str) == Some(loc_key))
        .map(|entity| {
            let mut names = Vec::new();
            if let Some(name) = entity.get("name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                names.push(name.trim().to_string());
            }
            if let Some(aliases) = entity.get("aliases").and_then(Value::as_array) {
                names.extend(aliases.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
            }
            names
        })
        .unwrap_or_default()
}

/// 整句删除保底：单句字段禁止删空；开场等场景锚点字段删句后仍须保留至少一句完整正文且不能丢失所在地点锚点。
pub(crate) fn can_apply_span_replacement(
    path: Option<&str>,
    before: &str,
    after: &str,
    replacement: &str,
    anchor_names: &[String],
) -> bool {
    if !replacement.trim().is_empty() {
        return true;
    }
    let after_trimmed = after.trim();
    if after_trimmed.is_empty() {
        return false;
    }
    let sentences = |text: &str| text.chars().filter(|c| matches!(c, '。' | '！' | '？' | '!' | '?')).count();
    if sentences(before) < 2 || sentences(after_trimmed) < 1 {
        return false;
    }
    let visible = after_trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && !"，。、；：！？「」“”‘’（）—…,.!?;:\"'()[]-".contains(*c))
        .count();
    let is_opening = path.is_some_and(|p| p.ends_with("/opening") || p.ends_with("/taskContext") || p.ends_with("/prose"));
    if visible < if is_opening { 8 } else { 6 } {
        return false;
    }
    if is_opening {
        if !anchor_names.is_empty() {
            let had_anchor = anchor_names.iter().any(|name| !name.is_empty() && before.contains(name.as_str()));
            let keeps_anchor = anchor_names.iter().any(|name| !name.is_empty() && after_trimmed.contains(name.as_str()));
            if had_anchor && !keeps_anchor {
                return false;
            }
        } else {
            const SPATIAL_CUES: [&str; 9] = ["站在", "身在", "身处", "来到", "回到", "走进", "留在", "守在", "坐在"];
            let had_spatial = SPATIAL_CUES.iter().any(|cue| before.contains(cue));
            let keeps_spatial = SPATIAL_CUES.iter().any(|cue| after_trimmed.contains(cue)) || after_trimmed.contains('在');
            if had_spatial && !keeps_spatial {
                return false;
            }
        }
    }
    true
}

/// 片段修订：只在文字位置上逐字替换（不碰 key、id、条件与效果），返回改动的条数
pub(crate) fn replace_in_texts(raw: &mut Value, quote: &str, replacement: &str) -> usize {
    let anchors = initial_location_anchors(raw);
    let mut changed = 0;
    for path in text_paths(raw) {
        if let Some(Value::String(text)) = raw.pointer_mut(&path) {
            if text.contains(quote) {
                let candidate = replace_without_echo(text, quote, replacement);
                if can_apply_span_replacement(Some(&path), text, &candidate, replacement, &anchors) && candidate != *text {
                    *text = candidate;
                    changed += 1;
                }
            }
        }
    }
    changed
}

/// 逐处替换；替换文字开头若重复了原文紧挨在前面的一段（至少 4 个字），去掉重复。
/// 真实 1236：原句「电台的指示灯亮稳，跟山下报了个平安」只给了后半句作引文，替换却从前半句写起，
/// 改完成了「电台的指示灯亮稳，电台的指示灯亮稳，看样子……」。
pub(crate) fn replace_without_echo(text: &str, quote: &str, replacement: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(position) = rest.find(quote) {
        out.push_str(&rest[..position]);
        let chars = replacement.chars().collect::<Vec<_>>();
        let echo = (4..chars.len()).rev()
            .find(|&count| out.ends_with(&chars[..count].iter().collect::<String>()))
            .unwrap_or(0);
        out.extend(&chars[echo..]);
        rest = &rest[position + quote.len()..];
    }
    out.push_str(rest);
    out
}

/// 人物 key → 名称，给提示与显示用
pub(crate) fn names(world: &WorldDef) -> BTreeMap<String, String> {
    world.entities.iter().map(|entity| (entity.key.clone(), entity.name.clone())).collect()
}

/// 空草案骨架：作者第一轮看到的结构
pub(crate) fn skeleton() -> Value {
    json!({"modelVersion": MODEL_VERSION, "meta": {"language": "zh-CN"}, "world": {}, "model": {}, "chapter": {}})
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;
