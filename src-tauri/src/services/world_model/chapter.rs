//! 章节模型（架构重设计第 2 阶段，设计 4.8–4.10）：一章 = 开场、可选的问题、若干条件式步骤、
//! 本章新增的实体/动作/材料/陈述、可选的答案与收尾。建世界与续章共用这里的整理、检查与预演。
//!
//! - normalize：作者常见的格式小错（步骤写进 chapter 里、旧字段名、移动步骤漏写描述）直接整理，
//!   只改本地副本；
//! - validate：结构、引用、答案与材料的对应，错误写明哪一步、哪个字段、怎么改；
//! - simulate：从当前状态出发按步骤顺序搜索动作序列，每步都要在有限步内能达成、资源够用。
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::director::{DirectorArcDef, DirectorDef, NpcRoutineDef};
use super::engine::{availability, execute, WorldState};
use super::modules::{AbilitiesModule, AbilityDef, CustomSheetsModule, SheetDef, StatusTag};
use super::npc::{neutral, Mood};
use super::play::talk_followups;
use super::{ActionDef, Condition, EffectKind, EntityDef, EntityKind, Event, Material, Place, Route, SlotDef, Statement, Verb, WorldDef};

/// 每一步最多试这么多个动作（多段移动也算在内，寻路在第 7 阶段）
const MAX_ACTIONS_PER_STEP: usize = 6;
const MAX_STEPS: usize = 6;
/// 防软锁沙箱单步 BFS 探索状态硬上限，保障复杂环路地图下校验稳定在毫秒级
const MAX_SEARCH_STATES: usize = 2_048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub id: String,
    pub goal: Condition,
    /// 给玩家看的这一步
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AnswerStatus {
    Answered,
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AnswerValue {
    pub label: String,
    pub value: String,
    /// 回答它的材料 id；原文只存在材料里，这里只引用
    pub material: String,
    /// 材料原文里的一段，必须包含 value
    pub quote: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Answer {
    pub status: AnswerStatus,
    pub values: Vec<AnswerValue>,
    #[serde(default)]
    pub remaining_unknowns: Vec<String>,
}

/// 本章新增到世界里的内容
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Additions {
    #[serde(default)]
    pub entities: Vec<EntityDef>,
    #[serde(default)]
    pub routes: Vec<Route>,
    #[serde(default)]
    pub actions: Vec<ActionDef>,
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub statements: Vec<Statement>,
    /// 新物品的位置（只能给本章新增的物品）
    #[serde(default)]
    pub items: BTreeMap<String, Place>,
    /// 给已有的物件或物品加的新状态：实体 key → 状态名 → 定义（续章用）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, BTreeMap<String, SlotDef>>,
    /// 本章新增的功法/非凡能力（挂入 modules.abilities，满足拜师/得秘籍跨章习得）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abilities: Vec<AbilityDef>,
    /// 本章新增的自定义扩展表（挂入 modules.sheets）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sheets: Vec<SheetDef>,
    /// 本章新增的幕后导演局势钟（挂入 director.arcs）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub director_arcs: Vec<DirectorArcDef>,
    /// 本章新增的 NPC 幕后日程（挂入 director.routines）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub director_routines: Vec<NpcRoutineDef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Chapter {
    pub id: String,
    pub title: String,
    pub opening: String,
    /// 非解谜题材可以没有问题
    #[serde(default)]
    pub question: Option<String>,
    /// 回答的是解答计划里的哪个问题（不关联时是旁支）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub additions: Additions,
    #[serde(default)]
    pub answer: Option<Answer>,
    pub resolution: String,
    #[serde(default)]
    pub next_hook: Option<String>,
}

/// 一条检查意见：哪个字段、怎么回事、怎么改
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Issue {
    pub field: String,
    pub message: String,
}

fn issue(field: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue { field: field.into(), message: message.into() }
}

/// 每个世界都有、不必作者逐个写的动作：沿路线移动、和不是玩家的人物交谈、观察所在地点。
/// 作者已经写了同动词同目标的动作时不重复。
pub(crate) fn with_standard_actions(world: &WorldDef) -> WorldDef {
    let mut world = world.clone();
    let has = |actions: &[ActionDef], verb: Verb, target: &str| {
        actions.iter().any(|action| action.verb == verb && action.target.as_deref() == Some(target))
    };
    let names = world.entities.iter().map(|entity| (entity.key.clone(), entity.name.clone())).collect::<BTreeMap<_, _>>();
    let mut extra = Vec::new();
    let destinations = world.routes.iter().map(|route| route.to.clone()).collect::<std::collections::BTreeSet<_>>();
    for to in destinations {
        if !has(&world.actions, Verb::Go, &to) {
            extra.push(standard(format!("go:{to}"), Verb::Go, &to, format!("前往{}", names[&to])));
        }
    }
    for entity in &world.entities {
        match entity.kind {
            EntityKind::Actor if entity.key != world.player && !has(&world.actions, Verb::Talk, &entity.key) => {
                extra.push(standard(format!("talk:{}", entity.key), Verb::Talk, &entity.key, format!("与{}交谈", entity.name)));
            }
            EntityKind::Location if !has(&world.actions, Verb::Look, &entity.key) => {
                extra.push(standard(format!("look:{}", entity.key), Verb::Look, &entity.key, format!("观察{}", entity.name)));
            }
            _ => {}
        }
    }
    world.actions.extend(extra);
    world
}

fn standard(id: String, verb: Verb, target: &str, label: String) -> ActionDef {
    ActionDef { id, verb, target: Some(target.to_string()), object: None, label, preconditions: Vec::new(), effects: Vec::new() }
}

/// 把本章新增的内容并入世界（含标准动作），用来检查与预演。
pub(crate) fn extended_world(world: &WorldDef, additions: &Additions) -> WorldDef {
    with_standard_actions(&merged(world, additions))
}

/// 只并入本章新增的内容（不加标准动作）：给续章作者看的完整世界
pub(crate) fn merged(world: &WorldDef, additions: &Additions) -> WorldDef {
    let mut merged = world.clone();
    merged.entities.extend(additions.entities.iter().cloned());
    merged.routes.extend(additions.routes.iter().cloned());
    merged.actions.extend(additions.actions.iter().cloned());
    merged.materials.extend(additions.materials.iter().cloned());
    merged.statements.extend(additions.statements.iter().cloned());
    for (item, place) in &additions.items {
        merged.initial.items.entry(item.clone()).or_insert_with(|| place.clone());
    }
    for (key, slots) in &additions.slots {
        if let Some(entity) = merged.entities.iter_mut().find(|entity| &entity.key == key) {
            for (slot, def) in slots {
                entity.slots.entry(slot.clone()).or_insert_with(|| def.clone());
            }
        }
    }
    if !additions.abilities.is_empty() {
        let abilities = merged
            .modules
            .get_or_insert_with(Default::default)
            .abilities
            .get_or_insert_with(|| AbilitiesModule { label: "功法与能力".into(), defs: Vec::new() });
        for def in &additions.abilities {
            if !abilities.defs.iter().any(|existing| existing.key == def.key) {
                abilities.defs.push(def.clone());
            }
        }
    }
    if !additions.sheets.is_empty() {
        let sheets = merged
            .modules
            .get_or_insert_with(Default::default)
            .sheets
            .get_or_insert_with(CustomSheetsModule::default);
        for def in &additions.sheets {
            if !sheets.defs.iter().any(|existing| existing.key == def.key) {
                sheets.defs.push(def.clone());
            }
        }
    }
    if !additions.director_arcs.is_empty() || !additions.director_routines.is_empty() {
        let director = merged.director.get_or_insert_with(DirectorDef::default);
        for arc in &additions.director_arcs {
            if !director.arcs.iter().any(|existing| existing.id == arc.id) {
                director.arcs.push(arc.clone());
            }
        }
        for routine in &additions.director_routines {
            if !director.routines.iter().any(|existing| existing.id == routine.id) {
                director.routines.push(routine.clone());
            }
        }
    }
    merged
}

/// 作者常见的格式小错，整理后再检查（只改本地副本）。返回整理后的值与做了哪些整理。
pub(crate) fn normalize(world: &WorldDef, raw: &Value) -> (Value, Vec<String>) {
    let mut value = raw.clone();
    let mut fixes = Vec::new();
    let Some(object) = value.as_object_mut() else { return (value, fixes) };
    // 问题、步骤、答案、收尾写进了 chapter 对象里
    if let Some(Value::Object(inner)) = object.remove("chapter") {
        for (key, item) in inner {
            if object.contains_key(&key) {
                fixes.push(format!("chapter.{key} 与顶层重复，保留顶层"));
            } else {
                fixes.push(format!("chapter.{key} 移到顶层"));
                object.insert(key, item);
            }
        }
    }
    // 旧字段名
    for (old, new) in [("objectives", "steps"), ("prose", "opening")] {
        if !object.contains_key(new) {
            if let Some(item) = object.remove(old) {
                fixes.push(format!("{old} 改名为 {new}"));
                object.insert(new.into(), item);
            }
        }
    }
    // 可选字段写成 null
    for key in ["question", "questionId", "answer", "nextHook", "additions"] {
        if object.get(key).is_some_and(Value::is_null) {
            object.remove(key);
        }
    }
    // 移动步骤漏写描述：按目的地命名
    if let Some(steps) = object.get_mut("steps").and_then(Value::as_array_mut) {
        for (index, step) in steps.iter_mut().enumerate() {
            let missing = step.get("description").and_then(Value::as_str).is_none_or(|text| text.trim().is_empty());
            let destination = (step.pointer("/goal/type") == Some(&json!("AT")))
                .then(|| step.pointer("/goal/location").and_then(Value::as_str)).flatten()
                .and_then(|key| world.entity(key).map(|entity| entity.name.clone()));
            if let (true, Some(name)) = (missing, destination) {
                step["description"] = json!(format!("前往{name}"));
                fixes.push(format!("第 {} 步移动目标补上描述", index + 1));
            }
        }
    }
    (value, fixes)
}

/// 本地检查：结构、引用、答案与材料。没有结构问题时再做可达性预演。
pub(crate) fn validate(world: &WorldDef, state: &WorldState, chapter: &Chapter) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (field, text) in [("title", &chapter.title), ("opening", &chapter.opening), ("resolution", &chapter.resolution)] {
        if text.trim().is_empty() {
            issues.push(issue(field, "不能为空"));
        }
    }
    if chapter.steps.is_empty() || chapter.steps.len() > MAX_STEPS {
        issues.push(issue("steps", format!("一章要有 1 到 {MAX_STEPS} 个步骤")));
    }
    let mut ids = std::collections::BTreeSet::new();
    for (index, step) in chapter.steps.iter().enumerate() {
        let field = format!("steps[{index}]");
        if !ids.insert(step.id.as_str()) {
            issues.push(issue(&field, format!("步骤标识「{}」重复", step.id)));
        }
        let length = step.description.trim().chars().count();
        if length == 0 || length > 80 {
            issues.push(issue(format!("{field}.description"), "描述要写明这一步做什么，1 到 80 个字"));
        }
    }
    if chapter.steps.last().is_some_and(|step| matches!(step.goal, Condition::At { .. })) {
        issues.push(issue(format!("steps[{}].goal", chapter.steps.len() - 1), "最后一步不能只是走到某地；安排一次查看、交谈或要做成的事"));
    }
    for item in chapter.additions.items.keys() {
        if world.initial.items.contains_key(item) {
            let name = world.entity(item).map_or(item.as_str(), |entity| entity.name.as_str());
            issues.push(issue(format!("additions.items.{item}"), format!("「{name}」已经有位置，一件物品只能有一个位置；要换地方请用移动物品的动作效果")));
        }
    }
    let merged = extended_world(world, &chapter.additions);
    if let Err(error) = merged.validate() {
        issues.push(issue("additions", error));
        return issues;
    }
    for (index, step) in chapter.steps.iter().enumerate() {
        let field = format!("steps[{index}].goal");
        if let Err(error) = merged.check_condition(&step.goal) {
            issues.push(issue(&field, error));
            continue;
        }
        if let Some(problem) = impossible(&merged, &step.goal) {
            issues.push(issue(&field, problem));
        }
    }
    // 每一步的条件在本章开始时都还没成立（炉火上一章就生着了，「让炉火旺起来」就不是一步）
    for (index, step) in chapter.steps.iter().enumerate() {
        if state.holds_condition(&merged, &step.goal) {
            issues.push(issue(format!("steps[{index}].goal"), format!("第 {} 步一开始就已经成立，等于没有这一步；换一个此刻还没做成的目标", index + 1)));
        }
    }
    check_answer(&merged, state, chapter, &mut issues);
    if issues.is_empty() {
        if let Err(problem) = simulate(&merged, state, &chapter.steps) {
            issues.push(problem);
        }
    }
    issues
}

/// 世界里根本没有能让它成立的东西
fn impossible(world: &WorldDef, goal: &Condition) -> Option<String> {
    let producers = producers(world, goal);
    match goal {
        Condition::Heard { statement } => {
            let actor = &world.statements.iter().find(|s| &s.id == statement)?.actor;
            (actor == &world.player).then(|| "陈述必须是别的人物说的".into())
        }
        Condition::Resource { .. } => Some("步骤不能以资源数量为目标".into()),
        Condition::Relation { .. } => Some("步骤不能以关系数值为目标；要等关系够了才说的话，把关系条件写在那句陈述的 when 里".into()),
        Condition::Attribute { .. } => Some("步骤不能以属性数值为目标".into()),
        Condition::VitalBand { .. } => Some("步骤不能以状态条区间为目标".into()),
        Condition::ArcAt { .. } => Some("步骤不能以幕后局势钟阶段为直接目标".into()),
        Condition::ActorAt { .. } => Some("步骤不能以其他人物位置为直接目标".into()),
        _ if producers.is_empty() => Some(format!("没有任何动作能让「{}」成立：补上能做到它的动作，或改成已有动作能达成的目标", describe(world, goal))),
        _ => None,
    }
}

/// 能让条件成立的动作（交谈让该人物的陈述成立）
fn producers<'a>(world: &'a WorldDef, goal: &Condition) -> Vec<&'a ActionDef> {
    world.actions.iter().filter(|action| match goal {
        Condition::At { location } => action.verb == Verb::Go && action.target.as_ref() == Some(location),
        Condition::Heard { statement } => world.statements.iter().find(|s| &s.id == statement)
            .is_some_and(|s| action.verb == Verb::Talk && action.target.as_ref() == Some(&s.actor)),
        _ => action.effects.iter().any(|effect| match (&effect.kind, goal) {
            (EffectKind::Reveal { material }, Condition::Revealed { material: wanted }) => material == wanted,
            (EffectKind::SetSlot { entity, slot, value }, Condition::Slot { entity: e, slot: s, value: v }) => entity == e && slot == s && value == v,
            (EffectKind::MoveItem { item, to }, Condition::ItemAt { item: wanted, place }) => item == wanted && to == place,
            (EffectKind::MoveItem { item, to }, Condition::Holds { item: wanted }) => item == wanted && to == &Place::HeldBy(world.player.clone()),
            (EffectKind::AdvanceProgression { to }, Condition::Progression { at_least, exact }) => {
                let exact_ok = exact.as_deref().is_none_or(|wanted| wanted == to.as_str());
                let least_ok = at_least.as_deref().is_none_or(|wanted| {
                    let modules = world.modules.as_ref();
                    let to_rank = modules.and_then(|m| m.tier_def(to)).map(|t| t.rank);
                    let min_rank = modules.and_then(|m| m.tier_def(wanted)).map(|t| t.rank);
                    matches!((to_rank, min_rank), (Some(a), Some(b)) if a >= b)
                });
                exact_ok && least_ok
            }
            (EffectKind::GrantAbility { ability, level }, Condition::HasAbility { ability: wanted, min_level }) => {
                ability == wanted && level >= min_level
            }
            _ => false,
        }),
    }).collect()
}

fn describe(world: &WorldDef, goal: &Condition) -> String {
    let name = |key: &str| world.entity(key).map_or(key.to_string(), |entity| entity.name.clone());
    match goal {
        Condition::At { location } => format!("到{}", name(location)),
        Condition::Slot { entity, slot, value } => format!("{}的{slot}为「{value}」", name(entity)),
        Condition::Holds { item } => format!("拿到{}", name(item)),
        Condition::ItemAt { item, .. } => format!("把{}放到位", name(item)),
        Condition::Revealed { material } => format!("取得材料「{}」", world.materials.iter().find(|m| &m.id == material).map_or(material.as_str(), |m| m.title.as_str())),
        Condition::Heard { statement } => format!("听到陈述「{statement}」"),
        Condition::Resource { resource, at_least, at_most } => match (at_least, at_most) {
            (Some(least), None) => format!("{resource}至少 {least}"),
            (None, Some(most)) => format!("{resource}至多 {most}"),
            (Some(least), Some(most)) => format!("{resource}在 {least}–{most} 之间"),
            (None, None) => resource.clone(),
        },
        Condition::Relation { actor, measure, at_least, at_most } => match (at_least, at_most) {
            (Some(least), None) => format!("{}的{}至少 {least}", name(actor), measure.label()),
            (None, Some(most)) => format!("{}的{}至多 {most}", name(actor), measure.label()),
            (least, most) => format!("{}的{}在 {}–{} 之间", name(actor), measure.label(), least.unwrap_or(0), most.unwrap_or(100)),
        },
        Condition::Attribute { key, at_least, at_most } => {
            let label = world.modules.as_ref().and_then(|m| m.attribute_def(key)).map_or(key.as_str(), |d| d.name.as_str());
            match (at_least, at_most) {
                (Some(least), None) => format!("{label}至少 {least}"),
                (None, Some(most)) => format!("{label}至多 {most}"),
                (Some(least), Some(most)) => format!("{label}在 {least}–{most} 之间"),
                (None, None) => label.to_string(),
            }
        }
        Condition::VitalBand { vital, band } => {
            let vital_def = world.modules.as_ref().and_then(|m| m.vital_def(vital));
            let vlabel = vital_def.map_or(vital.as_str(), |d| d.label.as_str());
            let blabel = vital_def.and_then(|d| d.band(band)).map_or(band.as_str(), |b| b.label.as_str());
            format!("{vlabel}处于「{blabel}」")
        }
        Condition::Progression { at_least, exact } => {
            let key = exact.as_deref().or(at_least.as_deref()).unwrap_or_default();
            let tlabel = world.modules.as_ref().and_then(|m| m.tier_def(key)).map_or(key, |t| t.name.as_str());
            format!("达到「{tlabel}」")
        }
        Condition::HasAbility { ability, min_level } => {
            let alabel = world.modules.as_ref().and_then(|m| m.ability_def(ability)).map_or(ability.as_str(), |a| a.name.as_str());
            if *min_level <= 1 {
                format!("习得「{alabel}」")
            } else {
                format!("「{alabel}」达到 {min_level} 级")
            }
        }
        Condition::ArcAt { arc, at_least } => {
            let title = world.director.as_ref().and_then(|d| d.arcs.iter().find(|a| &a.id == arc)).map_or(arc.as_str(), |a| a.title.as_str());
            format!("局势「{title}」推进到第 {at_least} 阶段")
        }
        Condition::ActorAt { actor, location } => format!("{}位于{}", name(actor), name(location)),
    }
}

fn check_answer(world: &WorldDef, state: &WorldState, chapter: &Chapter, issues: &mut Vec<Issue>) {
    let Some(answer) = &chapter.answer else { return };
    if chapter.question.as_deref().is_none_or(|text| text.trim().is_empty()) {
        issues.push(issue("answer", "有答案就要有问题；非解谜章节两者都不写"));
    }
    if answer.values.is_empty() {
        issues.push(issue("answer.values", "答案至少要有一项具体值；本章答不了就不写答案"));
    }
    match (answer.status, answer.remaining_unknowns.iter().any(|text| !text.trim().is_empty())) {
        (AnswerStatus::Answered, true) => issues.push(issue("answer.status", "还列着未解的事就不是完整解答，改为 PARTIAL")),
        (AnswerStatus::Partial, false) => issues.push(issue("answer.remainingUnknowns", "部分解答要写明还缺什么")),
        _ => {}
    }
    let earned = chapter.steps.iter().filter_map(|step| match &step.goal {
        Condition::Revealed { material } => Some(material.as_str()),
        _ => None,
    }).collect::<Vec<_>>();
    for (index, value) in answer.values.iter().enumerate() {
        let field = format!("answer.values[{index}]");
        let Some(material) = world.materials.iter().find(|m| m.id == value.material) else {
            let message = if world.statements.iter().any(|s| s.id == value.material) {
                format!("「{}」是人物的陈述，不是材料：答案只能引用玩家亲眼看到的材料原文，人物的话写进收尾并注明是谁说的", value.material)
            } else {
                format!("材料「{}」不存在", value.material)
            };
            issues.push(issue(&field, message));
            continue;
        };
        if !state.revealed.contains(&value.material) && !earned.contains(&value.material.as_str()) {
            issues.push(issue(&field, format!("材料「{}」既不是已取得的，也不是本章某一步要取得的；答案只能引用玩家拿得到的材料", material.title)));
        }
        if value.label.trim().is_empty() || value.value.trim().is_empty() {
            issues.push(issue(&field, "标签与值都不能为空"));
        } else if !material.content.contains(&value.quote) {
            issues.push(issue(format!("{field}.quote"), format!("引文要逐字取自材料「{}」的原文", material.title)));
        } else if !value.quote.contains(&value.value) {
            issues.push(issue(format!("{field}.value"), "值要逐字出现在引文里"));
        }
    }
}

/// 当前章未完成步骤的受保护锚点集合（供 ClampPolicy C2 与阶段 D 幕后导演共用）。
#[derive(Clone, Debug, Default)]
pub(crate) struct ProtectedAnchors {
    /// 受保护的状态槽目标 `(entity, slot)`，以及其对应的必经正式动作是否存在尚未满足的硬前置
    pub protected_slot_goals: BTreeMap<(String, String), BTreeSet<String>>,
    /// 已完成步骤锁定的状态槽目标（防止幕后导演将玩家辛苦完成的步骤状态回退）
    pub locked_completed_slots: BTreeMap<(String, String), String>,
    /// 剩余步骤或前置用到的关键状态槽 `(entity, slot)`
    pub referenced_slots: BTreeSet<(String, String)>,
    /// 剩余步骤或前置用到的关键物品 key
    pub referenced_items: BTreeSet<String>,
    /// 剩余步骤或前置用到的关键人物 key
    pub referenced_actors: BTreeSet<String>,
    /// 传递闭包后的核心线索人物（含持有关键物品或被可达计划直接交互的人物，供 Layer 3 强制留痕）
    pub critical_actors: BTreeSet<String>,
}

fn scan_condition_anchors(world: &WorldDef, cond: &Condition, anchors: &mut ProtectedAnchors) {
    match cond {
        Condition::Slot { entity, slot, .. } => {
            anchors.referenced_slots.insert((entity.clone(), slot.clone()));
        }
        Condition::Holds { item } | Condition::ItemAt { item, .. } => {
            anchors.referenced_items.insert(item.clone());
        }
        Condition::Heard { statement } => {
            if let Some(st) = world.statements.iter().find(|s| &s.id == statement) {
                anchors.referenced_actors.insert(st.actor.clone());
                for sub in &st.when {
                    scan_condition_anchors(world, sub, anchors);
                }
            }
        }
        Condition::Relation { actor, .. } | Condition::ActorAt { actor, .. } => {
            anchors.referenced_actors.insert(actor.clone());
        }
        _ => {}
    }
}

fn has_unmet_hard_precondition(world: &WorldDef, state: &WorldState, action: &ActionDef) -> bool {
    action.preconditions.iter().any(|cond| {
        let is_hard = matches!(
            cond,
            Condition::Holds { .. }
                | Condition::Revealed { .. }
                | Condition::Heard { .. }
                | Condition::Progression { .. }
                | Condition::HasAbility { .. }
                | Condition::Slot { .. }
        );
        is_hard && !state.holds_condition(world, cond)
    })
}

/// 提取当前章剩余未完成步骤的关键锚点（扫描 Step.goal、producers 前置与 effect.when、以及 statement.when）。
pub(crate) fn protected_anchors(world: &WorldDef, state: &WorldState, remaining_steps: &[Step]) -> ProtectedAnchors {
    let mut anchors = ProtectedAnchors::default();
    for step in remaining_steps {
        scan_condition_anchors(world, &step.goal, &mut anchors);
        if let Condition::Slot { entity, slot, value } = &step.goal {
            let step_producers = producers(world, &step.goal);
            let gated = step_producers.is_empty()
                || step_producers.iter().all(|act| has_unmet_hard_precondition(world, state, act));
            if gated {
                anchors
                    .protected_slot_goals
                    .entry((entity.clone(), slot.clone()))
                    .or_default()
                    .insert(value.clone());
            }
        }
        for act in producers(world, &step.goal) {
            if let Some(target) = &act.target {
                if world.entity(target).is_some_and(|e| e.kind == EntityKind::Actor) {
                    anchors.referenced_actors.insert(target.clone());
                } else if world.entity(target).is_some_and(|e| e.kind == EntityKind::Item) {
                    anchors.referenced_items.insert(target.clone());
                }
            }
            for pre in &act.preconditions {
                scan_condition_anchors(world, pre, &mut anchors);
                if let Condition::Slot { entity, slot, value } = pre {
                    if !state.holds_condition(world, pre) {
                        anchors
                            .protected_slot_goals
                            .entry((entity.clone(), slot.clone()))
                            .or_default()
                            .insert(value.clone());
                    }
                }
            }
            for eff in &act.effects {
                for w in &eff.when {
                    scan_condition_anchors(world, w, &mut anchors);
                }
            }
        }
    }
    anchors.critical_actors.extend(anchors.referenced_actors.iter().cloned());
    for item in &anchors.referenced_items {
        if let Some(Place::HeldBy(holder)) = state.items.get(item) {
            if holder != &world.player {
                anchors.critical_actors.insert(holder.clone());
            }
        }
    }
    anchors
}

/// 扩展版受保护锚点：叠加已完成步骤的状态槽锁定，并沿当前有效 BFS 计划提取传递依赖的核心人物与关键物品。
pub(crate) fn protected_anchors_with_plan(
    world: &WorldDef,
    state: &WorldState,
    completed_steps: &[Step],
    remaining_steps: &[Step],
) -> ProtectedAnchors {
    let mut anchors = protected_anchors(world, state, remaining_steps);
    for step in completed_steps {
        if let Condition::Slot { entity, slot, value } = &step.goal {
            anchors
                .locked_completed_slots
                .insert((entity.clone(), slot.clone()), value.clone());
        }
    }
    if let Ok(plans) = simulate(world, state, remaining_steps) {
        for plan in plans {
            for action_id in plan {
                let Some(action) = world.action(&action_id) else { continue };
                if let Some(target) = &action.target {
                    if let Some(ent) = world.entity(target) {
                        if ent.kind == EntityKind::Actor && target != &world.player {
                            anchors.critical_actors.insert(target.clone());
                        } else if ent.kind == EntityKind::Item {
                            anchors.referenced_items.insert(target.clone());
                            if let Some(Place::HeldBy(holder)) = state.items.get(target) {
                                if holder != &world.player {
                                    anchors.critical_actors.insert(holder.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    anchors
}

/// 防软锁沙箱校验（详细错误版，供 `DirectorAuditLog` 落库精确驳回原因）。
pub(crate) fn verify_no_softlock_detail(
    world: &WorldDef,
    state_before: &WorldState,
    remaining_steps: &[Step],
    candidate_events: &[Event],
) -> Result<(), Issue> {
    if remaining_steps.is_empty() {
        return Ok(());
    }
    let mut trial = state_before.clone();
    for ev in candidate_events {
        trial.apply(ev);
    }
    simulate(world, &trial, remaining_steps).map(|_| ())
}

/// 防软锁沙箱校验：在内存中把 `candidate_events` 叠加到 `state_before` 上，再用 `simulate()` 确认剩余步骤依然全部可达。
pub(crate) fn verify_no_softlock(
    world: &WorldDef,
    state_before: &WorldState,
    remaining_steps: &[Step],
    candidate_events: &[Event],
) -> bool {
    verify_no_softlock_detail(world, state_before, remaining_steps, candidate_events).is_ok()
}

/// 可达性预演：从当前状态出发，按步骤顺序，每一步在有限个动作内能达成（资源随之消耗）。
/// 交谈视为能听到该人物的陈述（实际是否说到由交谈核验决定）。返回每一步的一条可行动作序列。
pub(crate) fn simulate(world: &WorldDef, state: &WorldState, steps: &[Step]) -> Result<Vec<Vec<String>>, Issue> {
    let mut current = state.clone();
    let mut plans = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        match search(world, &current, &step.goal) {
            Some((path, reached)) => {
                plans.push(path);
                current = reached;
            }
            None => return Err(issue(format!("steps[{index}].goal"), unreachable(world, &current, index, step))),
        }
    }
    Ok(plans)
}

/// 按预演走一遍：每句陈述在本章第几步（从 0 起）第一次听到。预演不通时为 None。
pub(crate) fn heard_at_steps(world: &WorldDef, state: &WorldState, steps: &[Step]) -> Option<BTreeMap<String, usize>> {
    let plans = simulate(world, state, steps).ok()?;
    let mut current = state.clone();
    let mut found = BTreeMap::new();
    for (index, plan) in plans.iter().enumerate() {
        for id in plan {
            let (events, _) = super::play::perform(world, &current, id).ok()?;
            for event in &events {
                if let Event::StatementHeard { statement, .. } = event {
                    found.entry(statement.clone()).or_insert(index);
                }
                current.apply(event);
            }
        }
    }
    Some(found)
}

/// BFS 环路判重投影键：剥离纯展示扩展表 `sheets`、玩家锁定集合 `locked_fields`、以及单调递增的
/// `location_traces` / `director_beats` / `director_active`，保留影响条件的 `arcs` 与 `fired_routines`。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SearchKey {
    location: String,
    slots: BTreeMap<(String, String), String>,
    items: BTreeMap<String, Place>,
    actors: BTreeMap<String, String>,
    revealed: BTreeSet<String>,
    heard: BTreeSet<String>,
    resources: BTreeMap<String, i64>,
    unlocked: BTreeSet<String>,
    npcs: BTreeMap<String, Mood>,
    attributes: BTreeMap<String, i64>,
    progression: Option<String>,
    abilities: BTreeMap<String, i64>,
    status_tags: BTreeMap<String, Vec<StatusTag>>,
    arcs: BTreeMap<String, i64>,
    fired_routines: BTreeSet<String>,
}

impl From<&WorldState> for SearchKey {
    fn from(state: &WorldState) -> Self {
        Self {
            location: state.location.clone(),
            slots: state.slots.clone(),
            items: state.items.clone(),
            actors: state.actors.clone(),
            revealed: state.revealed.clone(),
            heard: state.heard.clone(),
            resources: state.resources.clone(),
            unlocked: state.unlocked.clone(),
            npcs: state.npcs.clone(),
            attributes: state.attributes.clone(),
            progression: state.progression.clone(),
            abilities: state.abilities.clone(),
            status_tags: state.status_tags.clone(),
            arcs: state.arcs.clone(),
            fired_routines: state.fired_routines.clone(),
        }
    }
}

fn search(world: &WorldDef, start: &WorldState, goal: &Condition) -> Option<(Vec<String>, WorldState)> {
    if start.holds_condition(world, goal) {
        return Some((Vec::new(), start.clone()));
    }
    let mut seen = HashSet::from([SearchKey::from(start)]);
    let mut queue = VecDeque::from([(start.clone(), Vec::<String>::new())]);
    while let Some((state, path)) = queue.pop_front() {
        if path.len() >= MAX_ACTIONS_PER_STEP {
            continue;
        }
        for action in &world.actions {
            let Ok(events) = execute(world, &state, &action.id) else { continue };
            let mut next = state.clone();
            for event in &events {
                next.apply(event);
            }
            // 交谈按点按钮算：只听到此刻条件成立的陈述。打字道歉、称赞不算提升关系的路（设计 4.18 不能卡死）
            if let (Verb::Talk, Some(actor)) = (action.verb, &action.target) {
                for event in talk_followups(world, &next, actor, Some(&neutral())) {
                    next.apply(&event);
                }
            }
            if !seen.insert(SearchKey::from(&next)) {
                continue;
            }
            let mut path = path.clone();
            path.push(action.id.clone());
            if next.holds_condition(world, goal) {
                return Some((path, next));
            }
            if seen.len() >= MAX_SEARCH_STATES {
                return None;
            }
            queue.push_back((next, path));
        }
    }
    None
}

/// 达不成时说明原因：能让它成立的动作此刻为什么做不了
fn unreachable(world: &WorldDef, state: &WorldState, index: usize, step: &Step) -> String {
    let head = format!("第 {} 步「{}」在前面步骤完成后，{MAX_ACTIONS_PER_STEP} 个动作内达不成", index + 1, step.description);
    // 要听的话带着条件：说明是哪个条件，关系条件要有作者声明的提升办法
    if let Condition::Heard { statement } = &step.goal {
        if let Some(statement) = world.statements.iter().find(|s| &s.id == statement) {
            let blocked = statement.when.iter().filter(|condition| !state.holds_condition(world, condition)).collect::<Vec<_>>();
            if !blocked.is_empty() {
                let relation = blocked.iter().any(|condition| matches!(condition, Condition::Relation { .. }));
                return format!("{head}：这句话要等{}才会说{}", blocked.iter().map(|condition| describe(world, condition)).collect::<Vec<_>>().join("、"),
                    if relation {
                        "；关系只能靠作者声明的动作提升（效果 ADJUST_RELATION，例如送他一样东西：信任 +15，一次最多 20），玩家打字道歉、称赞不算。补上这样的动作并让它在这一步之前做得到，或去掉这个条件"
                    } else { "，补上让它成立的安排，或去掉这个条件" });
            }
        }
    }
    let reasons = producers(world, &step.goal).iter().map(|action| match availability(world, state, action) {
        Err(reason) => format!("「{}」此时做不了：{reason}", action.label),
        Ok(()) => format!("「{}」能做，但带条件的效果此时不会成立", action.label),
    }).collect::<Vec<_>>();
    if reasons.is_empty() {
        head
    } else {
        format!("{head}；{}。可能缺资源、路线锁着或前置条件没安排", reasons.join("；"))
    }
}

#[cfg(test)]
#[path = "chapter_tests.rs"]
mod tests;
