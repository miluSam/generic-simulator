//! 续章（架构重设计第 5 阶段，设计 4.15）：上一章结束后，作者从此刻的世界状态写下一章。
//!
//! 下一章与第一章同一个章节结构；可以新增实体、路线、动作、材料与陈述（写进 additions），
//! 已有的东西直接按 key 引用，不重写。本地检查从此刻的状态出发：开场不能与状态矛盾、
//! 不能提前写出没取得的材料与没听过的话，每一步都要从现在按顺序做得到。
use std::collections::{BTreeSet, VecDeque};

use serde_json::{json, Value};

use super::chapter::{self, extended_world, merged, Chapter, Issue};
use super::draft::{
    can_apply_span_replacement, check_planned_answer, expand_routes, explain, replace_without_echo, uppercase_enums,
    PlannedQuestion, MAX_MATERIAL_CHARS, MAX_OPENING_CHARS, MAX_STATEMENT_CHARS,
};
use super::engine::WorldState;
use super::play::narration_violations;
use super::{npc, EntityKind, Event, Place, WorldDef};

/// 一章最多新增这么多（世界保持小，旧的东西优先复用）
const MAX_NEW_ENTITIES: usize = 12;
const MAX_NEW_ACTIONS: usize = 12;
const MAX_NEW_MATERIALS: usize = 8;
const MAX_NEW_STATEMENTS: usize = 8;
const MAX_STEPS: usize = 4;

fn issue(field: impl Into<String>, message: impl Into<String>) -> Issue {
    Issue { field: field.into(), message: message.into() }
}

pub(crate) struct ChapterCheck {
    /// 整理后的作者稿 {"chapter": {...}}，核验与片段修订都基于它
    pub normalized: Value,
    pub fixes: Vec<String>,
    pub issues: Vec<Issue>,
    /// 解析成功时的章节（新增路线已展开为双向），提交时存它
    pub chapter: Option<Chapter>,
}

/// 续章的本地检查。`before` 是之前各章合并后的世界（不含本章新增），`events` 是到现在的全部事件。
pub(crate) fn check_chapter(before: &WorldDef, events: &[Event], plan: &[PlannedQuestion], raw: &Value) -> ChapterCheck {
    let mut fixes = Vec::new();
    let mut issues = Vec::new();
    let mut normalized = raw.clone();
    // 作者直接交回了章节本身
    if !normalized.get("chapter").is_some_and(Value::is_object) && normalized.get("steps").is_some() {
        normalized = json!({"chapter": normalized});
        fixes.push("章节外面补上 chapter".into());
    }
    let Some(raw_chapter) = normalized.get("chapter").filter(|value| value.is_object()).cloned() else {
        issues.push(issue("chapter", "缺少下一章"));
        return ChapterCheck { normalized, fixes, issues, chapter: None };
    };
    let (mut tidy, chapter_fixes) = chapter::normalize(before, &raw_chapter);
    fixes.extend(chapter_fixes);
    if tidy.get_mut("additions").is_some_and(uppercase_enums) {
        fixes.push("新增内容里的枚举值改为大写".into());
    }
    fixes.extend(move_item_locations(before, &mut tidy));
    normalized = json!({"chapter": tidy.clone()});
    let mut chapter: Chapter = match serde_json::from_value(tidy) {
        Ok(chapter) => chapter,
        Err(error) => {
            issues.push(issue("chapter", explain(&error)));
            return ChapterCheck { normalized, fixes, issues, chapter: None };
        }
    };
    chapter.additions.routes = expand_routes(std::mem::take(&mut chapter.additions.routes));
    if chapter.steps.is_empty() || chapter.steps.len() > MAX_STEPS {
        issues.push(issue("chapter.steps", format!("下一章写 1 到 {MAX_STEPS} 个有序步骤（通常两三步）")));
    }
    if chapter.opening.chars().count() > MAX_OPENING_CHARS {
        issues.push(issue("chapter.opening", format!("开场最多 {MAX_OPENING_CHARS} 字")));
    }
    check_additions(before, events, &chapter, &mut issues);
    if issues.is_empty() {
        // 新增的东西从一开始就在世界里：此刻的状态按合并后的世界重放
        let world = extended_world(before, &chapter.additions);
        let state = WorldState::replay(&world, events);
        issues.extend(chapter::validate(before, &state, &chapter).into_iter()
            .map(|found| issue(format!("chapter.{}", found.field), found.message)));
        issues.extend(check_planned_answer(plan, &chapter, "chapter."));
        for problem in narration_violations(&world, &state, &chapter.opening) {
            issues.push(issue("chapter.opening", format!("开场{problem}；开场只写此刻的样子与玩家已经知道的事")));
        }
    }
    ChapterCheck { normalized, fixes, issues, chapter: Some(chapter) }
}

/// 新物品的位置写在了实体的 location 上：挪到 additions.items（在地点上是放在那里，在物件上是放在它里面）
fn move_item_locations(before: &WorldDef, chapter: &mut Value) -> Vec<String> {
    let mut fixes = Vec::new();
    let Some(additions) = chapter.get_mut("additions").and_then(Value::as_object_mut) else { return fixes };
    let added_kinds = additions.get("entities").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|entity| Some((entity["key"].as_str()?.to_string(), entity["kind"].as_str()?.to_string())))
        .collect::<Vec<_>>();
    let kind_of = |key: &str| before.entity(key).map(|entity| match entity.kind {
        EntityKind::Location => "LOCATION",
        EntityKind::Fixture => "FIXTURE",
        EntityKind::Actor => "ACTOR",
        EntityKind::Item => "ITEM",
    }.to_string()).or_else(|| added_kinds.iter().find(|(added, _)| added == key).map(|(_, kind)| kind.clone()));
    let mut moved = Vec::new();
    for entity in additions.get_mut("entities").and_then(Value::as_array_mut).into_iter().flatten() {
        if entity["kind"] != "ITEM" {
            continue;
        }
        let (Some(key), Some(place)) = (entity["key"].as_str().map(str::to_string), entity["location"].as_str().map(str::to_string)) else { continue };
        let kind = match kind_of(&place).as_deref() {
            Some("LOCATION") => "AT",
            Some("FIXTURE") => "IN",
            Some("ACTOR") => "HELD_BY",
            _ => continue,
        };
        entity.as_object_mut().map(|object| object.remove("location"));
        moved.push((key, json!({"type": kind, "key": place})));
    }
    if moved.is_empty() {
        return fixes;
    }
    let items = additions.entry("items").or_insert_with(|| json!({}));
    for (key, place) in moved {
        if let Some(items) = items.as_object_mut() {
            items.entry(key.clone()).or_insert(place);
        }
        fixes.push(format!("新物品「{key}」的位置挪到 additions.items"));
    }
    fixes
}

/// 新增内容：只写新的东西、数量有限、写全人物资料与地点描述，新地点从玩家所在处走得到
fn check_additions(before: &WorldDef, events: &[Event], chapter: &Chapter, issues: &mut Vec<Issue>) {
    let added = &chapter.additions;
    for (count, limit, field) in [
        (added.entities.len(), MAX_NEW_ENTITIES, "entities"),
        (added.actions.len(), MAX_NEW_ACTIONS, "actions"),
        (added.materials.len(), MAX_NEW_MATERIALS, "materials"),
        (added.statements.len(), MAX_NEW_STATEMENTS, "statements"),
    ] {
        if count > limit {
            issues.push(issue(format!("chapter.additions.{field}"), format!("一章最多新增 {limit} 项，现在 {count} 项；已有的东西直接按 key 引用")));
        }
    }
    let field = |kind: &str, index: usize| format!("chapter.additions.{kind}[{index}]");
    for (index, entity) in added.entities.iter().enumerate() {
        if let Some(existing) = before.entity(&entity.key) {
            issues.push(issue(field("entities", index), format!("「{}」（{}）已经在世界里：已有的东西直接按 key 引用，不要重写；新东西换一个 key", existing.name, entity.key)));
            continue;
        }
        if entity.kind == EntityKind::Actor
            && entity.profile.as_ref().is_none_or(|profile| profile.role.trim().is_empty() || profile.biography.trim().is_empty())
        {
            issues.push(issue(format!("{}.profile", field("entities", index)), format!("人物「{}」要写 profile.role 与 profile.biography", entity.name)));
        }
        if entity.kind != EntityKind::Actor && entity.profile.is_some() {
            issues.push(issue(format!("{}.profile", field("entities", index)), "只有人物有 profile"));
        }
        if entity.kind == EntityKind::Location && entity.description.trim().is_empty() {
            issues.push(issue(format!("{}.description", field("entities", index)), format!("地点「{}」要有一句描述", entity.name)));
        }
    }
    // 给已有的东西加状态：只能加在物件或物品上，不能改已有的状态
    for (key, slots) in &added.slots {
        let field = format!("chapter.additions.slots.{key}");
        let Some(entity) = before.entity(key).or_else(|| added.entities.iter().find(|entity| &entity.key == key)) else {
            issues.push(issue(&field, format!("没有「{key}」这样东西")));
            continue;
        };
        if !matches!(entity.kind, EntityKind::Fixture | EntityKind::Item) {
            issues.push(issue(&field, format!("状态只能加在物件或物品上，「{}」不是", entity.name)));
        }
        for slot in slots.keys().filter(|slot| entity.slots.contains_key(*slot)) {
            issues.push(issue(&field, format!("「{}」已经有状态「{slot}」；改它的值用动作效果，不要重新定义", entity.name)));
        }
    }
    for (index, action) in added.actions.iter().enumerate() {
        if before.action(&action.id).is_some() {
            issues.push(issue(field("actions", index), format!("动作标识「{}」已经有了，新动作换一个 id", action.id)));
        }
    }
    for (index, ability) in added.abilities.iter().enumerate() {
        if before.modules.as_ref().and_then(|m| m.ability_def(&ability.key)).is_some() {
            issues.push(issue(field("abilities", index), format!("功法/能力「{}」已经有了，不要重复定义", ability.key)));
        }
    }
    for (index, sheet) in added.sheets.iter().enumerate() {
        if before.modules.as_ref().and_then(|m| m.sheet_def(&sheet.key)).is_some() {
            issues.push(issue(field("sheets", index), format!("扩展表「{}」已经有了，不要重复定义", sheet.key)));
        }
    }
    for (index, arc) in added.director_arcs.iter().enumerate() {
        if before.director.as_ref().is_some_and(|d| d.arcs.iter().any(|existing| existing.id == arc.id)) {
            issues.push(issue(field("directorArcs", index), format!("局势钟「{}」已经有了，不要重复定义", arc.id)));
        }
    }
    for (index, routine) in added.director_routines.iter().enumerate() {
        if before.director.as_ref().is_some_and(|d| d.routines.iter().any(|existing| existing.id == routine.id)) {
            issues.push(issue(field("directorRoutines", index), format!("NPC 日程「{}」已经有了，不要重复定义", routine.id)));
        }
    }
    for (index, material) in added.materials.iter().enumerate() {
        if before.materials.iter().any(|existing| existing.id == material.id) {
            issues.push(issue(field("materials", index), format!("材料标识「{}」已经有了；要用旧材料就直接引用它的 id", material.id)));
        }
        let length = material.content.trim().chars().count();
        if material.title.trim().is_empty() || length == 0 || length > MAX_MATERIAL_CHARS {
            issues.push(issue(field("materials", index), format!("材料要有标题，原文 1 到 {MAX_MATERIAL_CHARS} 字")));
        }
    }
    for (index, statement) in added.statements.iter().enumerate() {
        if before.statements.iter().any(|existing| existing.id == statement.id) {
            issues.push(issue(field("statements", index), format!("陈述标识「{}」已经有了，新陈述换一个 id", statement.id)));
        }
        let length = statement.text.trim().chars().count();
        if length == 0 || length > MAX_STATEMENT_CHARS {
            issues.push(issue(format!("{}.text", field("statements", index)), format!("一条陈述 1 到 {MAX_STATEMENT_CHARS} 字")));
        }
        if statement.actor == before.player {
            issues.push(issue(format!("{}.actor", field("statements", index)), "陈述是别的人物会说的话，不能是玩家"));
        }
    }
    // 新地点要能从玩家此刻所在处走到（锁住的路线算在内，解锁由预演检查）
    let world = merged(before, &chapter.additions);
    let here = WorldState::replay(&world, events).location;
    let mut reached = BTreeSet::from([here.clone()]);
    let mut queue = VecDeque::from([here]);
    while let Some(place) = queue.pop_front() {
        for route in world.routes.iter().filter(|route| route.from == place) {
            if reached.insert(route.to.clone()) {
                queue.push_back(route.to.clone());
            }
        }
    }
    for entity in added.entities.iter().filter(|entity| entity.kind == EntityKind::Location) {
        if !reached.contains(&entity.key) {
            issues.push(issue("chapter.additions.routes", format!("从玩家现在所在的地方走不到新地点「{}」：补一条路线", entity.name)));
        }
    }
}

/// 下一章作者稿里需要核验的文字位置（JSON 指针）。片段修订只改这些位置。
pub(crate) fn text_paths(raw: &Value) -> Vec<String> {
    let mut paths = Vec::new();
    let mut push = |path: String| {
        if raw.pointer(&path).is_some_and(Value::is_string) {
            paths.push(path);
        }
    };
    let count = |path: &str| raw.pointer(path).and_then(Value::as_array).map_or(0, Vec::len);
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
    for i in 0..count("/chapter/additions/entities") {
        push(format!("/chapter/additions/entities/{i}/description"));
        for key in ["role", "biography"] {
            push(format!("/chapter/additions/entities/{i}/profile/{key}"));
        }
    }
    for i in 0..count("/chapter/additions/actions") {
        push(format!("/chapter/additions/actions/{i}/label"));
    }
    for i in 0..count("/chapter/additions/materials") {
        push(format!("/chapter/additions/materials/{i}/title"));
        push(format!("/chapter/additions/materials/{i}/content"));
    }
    for i in 0..count("/chapter/additions/statements") {
        push(format!("/chapter/additions/statements/{i}/text"));
    }
    paths
}

/// 片段修订：只在文字位置上逐字替换，返回改动的条数
pub(crate) fn replace_in_texts(raw: &mut Value, quote: &str, replacement: &str) -> usize {
    replace_in_texts_anchored(raw, quote, replacement, &[])
}

/// 同上，带玩家当前所在地的名称/别名锚点（防止整句删除把开场里的当前位置一起删掉）
pub(crate) fn replace_in_texts_anchored(raw: &mut Value, quote: &str, replacement: &str, anchors: &[String]) -> usize {
    let mut changed = 0;
    for path in text_paths(raw) {
        if let Some(Value::String(text)) = raw.pointer_mut(&path) {
            if text.contains(quote) {
                let candidate = replace_without_echo(text, quote, replacement);
                if can_apply_span_replacement(Some(&path), text, &candidate, replacement, anchors) && candidate != *text {
                    *text = candidate;
                    changed += 1;
                }
            }
        }
    }
    changed
}

fn name(world: &WorldDef, key: &str) -> String {
    world.entity(key).map_or(key.to_string(), |entity| entity.name.clone())
}

fn place_text(world: &WorldDef, place: &Place) -> String {
    match place {
        Place::HeldBy(actor) if actor == &world.player => "在玩家身上".into(),
        Place::HeldBy(actor) => format!("在{}身上", name(world, actor)),
        Place::At(location) => format!("放在{}", name(world, location)),
        Place::In(fixture) => format!("在{}里", name(world, fixture)),
        Place::Gone => "已用掉".into(),
    }
}

/// 此刻的世界（作者与核验共用）：玩家与人物在哪、物品在哪、各物件状态的当前值、玩家已取得的材料与听过的话
pub(crate) fn world_now(world: &WorldDef, state: &WorldState) -> Value {
    let actors = world.entities.iter().filter(|entity| entity.kind == EntityKind::Actor).map(|entity| json!({
        "key": entity.key, "name": entity.name, "isPlayer": entity.key == world.player,
        "at": state.location_of(world, &entity.key).map(|place| name(world, &place)),
    })).collect::<Vec<_>>();
    let items = state.items.iter().map(|(item, place)| json!({"key": item, "name": name(world, item), "place": place_text(world, place)}))
        .collect::<Vec<_>>();
    let slots = world.entities.iter().flat_map(|entity| entity.slots.iter().filter_map(|(slot, def)| {
        let value = state.slot(&entity.key, slot)?;
        Some(json!({"entity": entity.key, "name": entity.name, "slot": slot, "value": value, "initial": def.initial}))
    })).collect::<Vec<_>>();
    let locked = world.routes.iter().filter(|route| route.locked && !state.unlocked.contains(&route.to))
        .map(|route| json!({"from": name(world, &route.from), "to": name(world, &route.to)})).collect::<Vec<_>>();
    let mut now = json!({
        "playerAt": name(world, &state.location), "actors": actors, "items": items, "slots": slots,
        "resources": state.resources, "lockedRoutes": locked,
        "obtainedMaterials": world.materials.iter().filter(|m| state.revealed.contains(&m.id)).map(|m| &m.id).collect::<Vec<_>>(),
        "heardStatements": world.statements.iter().filter(|s| state.heard.contains(&s.id)).map(|s| &s.id).collect::<Vec<_>>(),
        // 人物此刻的情绪与对玩家的关系（0–100，默认信任 50）：新陈述的关系条件按它定，开场不能写成与它矛盾
        "npcs": world.entities.iter().filter(|entity| entity.kind == EntityKind::Actor && entity.key != world.player).map(|entity| {
            let mood = state.mood(&entity.key);
            json!({"key": entity.key, "name": entity.name, "mood": npc::mood_word(&mood),
                "trust": mood.trust.round(), "affinity": mood.affinity.round(), "warmth": mood.warmth.round(),
                "anger": mood.anger.round(), "fear": mood.fear.round()})
        }).collect::<Vec<_>>(),
    });
    if let Some(modules) = world.modules.as_ref().filter(|m| !m.is_empty()) {
        let mut mod_now = serde_json::Map::new();
        if let Some(progression) = &modules.progression {
            let key = state.progression.as_deref().unwrap_or(progression.initial.as_str());
            let tier_name = modules.tier_def(key).map_or(key, |t| t.name.as_str());
            mod_now.insert("progression".into(), json!({ "key": key, "name": tier_name }));
        }
        if let Some(attributes) = &modules.attributes {
            let attrs = attributes
                .defs
                .iter()
                .map(|def| (def.key.clone(), json!(state.effective_attribute(world, &def.key))))
                .collect::<serde_json::Map<_, _>>();
            mod_now.insert("attributes".into(), Value::Object(attrs));
        }
        if let Some(vitals) = &modules.vitals {
            let items = vitals
                .defs
                .iter()
                .map(|def| {
                    let value = state.resources.get(&def.key).copied().unwrap_or(def.initial);
                    let max = state.effective_vital_max(world, &def.key).unwrap_or(def.max);
                    json!({
                        "key": def.key,
                        "label": def.label,
                        "value": value,
                        "max": max,
                        "band": def.band_for(value).map(|b| b.label.as_str()),
                    })
                })
                .collect::<Vec<_>>();
            mod_now.insert("vitals".into(), json!(items));
        }
        if let Some(abilities) = &modules.abilities {
            let learned = abilities
                .defs
                .iter()
                .filter_map(|def| {
                    let level = state.ability_level(&def.key);
                    (level > 0).then(|| json!({ "key": def.key, "name": def.name, "level": level }))
                })
                .collect::<Vec<_>>();
            mod_now.insert("abilities".into(), json!(learned));
        }
        if let Some(economy) = &modules.economy {
            let currencies = economy
                .currencies
                .iter()
                .map(|def| {
                    let amount = state.resources.get(&def.key).copied().unwrap_or(def.initial);
                    json!({ "key": def.key, "name": def.name, "amount": amount, "formatted": def.format_amount(amount) })
                })
                .collect::<Vec<_>>();
            mod_now.insert("economy".into(), json!(currencies));
        }
        now["modules"] = Value::Object(mod_now);
    }
    now
}

/// 供续章/改道作者参考的幕后导演局势与近期幕后动向；未启用导演时返回 `None`（保证零提示词膨胀）。
/// 隐藏暗线与未见幕后移动显式标注 `authorOnly: true`，提醒作者绝不可在开场白中越界剧透玩家未知暗线。
pub(crate) fn director_status(
    world: &WorldDef,
    state: &WorldState,
    known: &super::known::Known,
    events: &[Event],
) -> Option<Value> {
    let director = world.director.as_ref()?;
    let arcs = director
        .arcs
        .iter()
        .map(|arc| {
            let current = state.arcs.get(&arc.id).copied().unwrap_or(arc.initial_segments);
            let halted = !arc.halt_when.is_empty()
                && arc.halt_when.iter().all(|c| state.holds_condition(world, c));
            json!({
                "id": arc.id,
                "title": arc.title,
                "current": current,
                "max": arc.max_segments,
                "visibility": arc.visibility,
                "halted": halted,
                "authorOnly": arc.visibility != super::Visibility::Visible,
                "playerKnownSegment": known.visible_arcs.get(&arc.id).copied(),
            })
        })
        .collect::<Vec<_>>();
    let recent_offscreen_moves = events
        .iter()
        .rev()
        .filter_map(|ev| match ev {
            Event::OffscreenActorMoved { actor, from, to, reason, trace_at_origin, .. } => Some(json!({
                "actor": actor,
                "actorName": world.entity(actor).map_or(actor.as_str(), |e| e.name.as_str()),
                "from": from,
                "to": to,
                "reason": reason,
                "traceAtOrigin": trace_at_origin,
                "authorOnly": true,
                "playerKnownIntel": known.actor_intel.get(actor),
            })),
            _ => None,
        })
        .take(6)
        .collect::<Vec<_>>();
    Some(json!({
        "arcs": arcs,
        "recentOffscreenMoves": recent_offscreen_moves,
        "learnedRumors": known.learned_rumors,
    }))
}

/// 之前各章的回顾：标题、问题、收尾、留下的线索、给出的答案
pub(crate) fn chapter_history(chapters: &[Chapter]) -> Vec<Value> {
    chapters.iter().enumerate().map(|(index, chapter)| json!({
        "number": index + 1, "title": chapter.title, "question": chapter.question, "questionId": chapter.question_id,
        "resolution": chapter.resolution, "nextHook": chapter.next_hook,
        "answer": chapter.answer.as_ref().map(|answer| json!({"status": answer.status,
            "values": answer.values.iter().map(|value| json!({"label": value.label, "value": value.value})).collect::<Vec<_>>(),
            "remainingUnknowns": answer.remaining_unknowns})),
    })).collect()
}

#[cfg(test)]
#[path = "continuation_tests.rs"]
pub(crate) mod tests;
