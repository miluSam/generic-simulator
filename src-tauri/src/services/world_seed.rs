//! Pure validation of authored initial locations, character placement and quests.
//! This is used only when creating a new world; it is not a branch migration.
use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{json, Value};

use super::action_effects::simulate_action_effects;
use super::state_machine::{
    resolve_dynamic_actions, RuntimeActionResolverContext, RuntimeResolvedAction,
};
use super::story_progression::{
    authored_chapter, authored_finding, authored_tool_action, matches_authored_tool_action,
};
use super::world_properties::{initialize_attributes, parse_property_schema};
use crate::models::{InteractiveEntitySummaryDto, InteractiveRelationDto};

#[derive(Clone, Debug)]
pub(crate) struct LocationSeed {
    pub name: String,
    pub description: Option<String>,
    pub connections: Vec<String>,
    pub unlocked: bool,
    pub payload: Value,
}

#[derive(Clone, Debug)]
pub(crate) struct ObjectiveSeed {
    pub id: String,
    pub kind: String,
    pub target_name: String,
    pub description: String,
    pub required_reply_text: Option<String>,
    pub authored_finding: Option<Value>,
    pub tool_action: Option<Value>,
}

#[derive(Clone, Debug)]
pub(crate) struct QuestSeed {
    pub name: String,
    pub description: String,
    pub objectives: Vec<ObjectiveSeed>,
    pub unlock_locations: Vec<String>,
    pub chapter: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ItemSeed {
    pub key: String,
    pub name: String,
    pub owner_name: String,
    pub description: Option<String>,
    pub quantity: i64,
    pub tags: Vec<String>,
    pub attributes: Value,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct WorldSeed {
    pub locations: Vec<LocationSeed>,
    pub actor_locations: HashMap<String, String>,
    /// Ordered chain. The next entry is activated when the current one finishes.
    pub quests: Vec<QuestSeed>,
    pub structured: bool,
    pub actor_attributes: HashMap<String, Value>,
    pub items: Vec<ItemSeed>,
}

/// Preflight only: simulate the authored chain against the same actions used during play.
/// Never persist the simulated position, completion, unlocks or dialogue evidence.
pub(crate) fn validate_seed_runtime_actions(
    seed: &WorldSeed,
    context: &RuntimeActionResolverContext,
) -> Result<(), String> {
    if seed.quests.is_empty() {
        return Ok(());
    }
    let mut simulated = context.clone();
    let player = simulated
        .entities
        .iter()
        .find(|entity| {
            entity.entity_type == "ACTOR" && entity.entity_key == simulated.player_entity_key
        })
        .cloned()
        .ok_or("初始任务缺少主控角色")?;
    runtime_actor_location(&simulated, player.id)?;
    for quest in &seed.quests {
        let task = simulated
            .entities
            .iter()
            .find(|entity| entity.entity_type == "TASK" && entity.name == quest.name)
            .cloned()
            .ok_or_else(|| format!("初始任务 {} 未初始化", quest.name))?;
        simulated.current_task = task.name.clone();
        set_simulated_relation(&mut simulated, player.id, task.id, "ACTOR_FOCUS_ON");
        let active_task = simulated
            .entities
            .iter_mut()
            .find(|entity| entity.id == task.id)
            .unwrap();
        active_task.status = "ACTIVE".into();
        active_task.payload["eventStatus"] = json!("ACTIVE");
        if !active_task.payload["eventLifecycle"].is_object() {
            active_task.payload["eventLifecycle"] = json!({});
        }
        active_task.payload["eventLifecycle"]["status"] = json!("ACTIVE");
        for objective in &quest.objectives {
            let target_type = match objective.kind.as_str() {
                "TALK" => "ACTOR",
                "INSPECT" if objective.target_name == quest.name => "TASK",
                _ => "LOCATION",
            };
            let target = simulated
                .entities
                .iter()
                .find(|entity| {
                    entity.entity_type == target_type && entity.name == objective.target_name
                })
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "任务 {} / 目标 {} 的对象 {} 未初始化",
                        quest.name, objective.id, objective.target_name
                    )
                })?;
            let prefix = format!(
                "任务「{}」目标「{}」（{}）",
                quest.name, objective.description, objective.id
            );
            let destination = match target_type {
                "ACTOR" => Some(
                    runtime_actor_location(&simulated, target.id)
                        .map_err(|error| format!("{prefix}：{error}"))?,
                ),
                "LOCATION" => Some(target.clone()),
                _ => None,
            };
            if let Some(destination) = destination {
                move_simulated_player(
                    &mut simulated,
                    player.id,
                    &destination,
                    objective.kind == "TRAVEL",
                )
                .map_err(|error| format!("{prefix}：{error}"))?;
            }
            if objective.kind != "TRAVEL" {
                let current = runtime_actor_location(&simulated, player.id)?;
                let actions = resolve_dynamic_actions(&simulated);
                let matching = actions
                    .iter()
                    .filter(|action| {
                        seed_objective_action(
                            &simulated, action, objective, &target, &task, &current,
                        )
                    })
                    .collect::<Vec<_>>();
                if let Some(action) = matching.iter().find(|action| action.availability.available) {
                    simulate_action_effects(&mut simulated, action)
                        .map_err(|error| format!("{prefix}：{error}"))?;
                } else {
                    let mut reasons = matching
                        .iter()
                        .flat_map(|action| action.availability.reasons.iter())
                        .cloned()
                        .collect::<Vec<_>>();
                    // Tool completion matching also checks availability. Keep
                    // its strict success test, but recover the rejected bound
                    // candidate's actual reasons for authoring diagnostics.
                    if let Some(binding) = &objective.tool_action {
                        if let (Some(action_id), Some(item_key)) = (
                            binding.get("actionId").and_then(Value::as_str),
                            binding.get("itemKey").and_then(Value::as_str),
                        ) {
                            reasons.extend(
                                actions
                                    .iter()
                                    .filter(|action| {
                                        action.kind == "ITEM"
                                            && action.id == action_id
                                            && action.target_item_key.as_deref() == Some(item_key)
                                    })
                                    .flat_map(|action| action.availability.reasons.iter().cloned()),
                            );
                            reasons.sort();
                            reasons.dedup();
                        }
                    }
                    let required = if objective.kind == "TALK" {
                        "同场 NPC 交谈（talk/dialogue/ask/chat）"
                    } else {
                        "调查（INSPECT）"
                    };
                    return Err(format!(
                        "{prefix}：缺少可执行的{required}行动；{}。请修正世界行动模板或前置条件",
                        if reasons.is_empty() {
                            "未定义匹配行动".into()
                        } else {
                            reasons.join("；")
                        }
                    ));
                }
            }
            let active_task = simulated
                .entities
                .iter_mut()
                .find(|entity| entity.id == task.id)
                .unwrap();
            active_task.status = "IN_PROGRESS".into();
            active_task.payload["progression"]["completedObjectiveIds"]
                .as_array_mut()
                .ok_or("初始任务完成目标字段无效")?
                .push(json!(objective.id));
        }
        let finished = simulated
            .entities
            .iter_mut()
            .find(|entity| entity.id == task.id)
            .unwrap();
        finished.status = "COMPLETED".into();
        finished.payload["eventStatus"] = json!("RESOLVED");
        finished.payload["lockedActionIds"] = json!([]);
        finished.payload["eventLifecycle"] =
            json!({"status":"RESOLVED","phase":"COMPLETED","lockedActionIds":[]});
        for location_name in &quest.unlock_locations {
            let location = simulated
                .entities
                .iter_mut()
                .find(|entity| entity.entity_type == "LOCATION" && entity.name == *location_name)
                .ok_or_else(|| format!("任务 {} 的解锁地点未初始化", quest.name))?;
            location.status = "ACTIVE".into();
            location.payload["unlocked"] = json!(true);
            location.payload["isUnlocked"] = json!(true);
        }
    }
    Ok(())
}

fn runtime_actor_location(
    context: &RuntimeActionResolverContext,
    actor_id: i64,
) -> Result<InteractiveEntitySummaryDto, String> {
    let positions = context
        .relations
        .iter()
        .filter(|relation| {
            relation.relation_type == "ACTOR_AT"
                && relation.status == "ACTIVE"
                && relation.from_entity_id == actor_id
        })
        .collect::<Vec<_>>();
    if positions.len() != 1 {
        return Err("角色必须有且仅有一个初始地点".into());
    }
    context
        .entities
        .iter()
        .find(|entity| entity.id == positions[0].to_entity_id && entity.entity_type == "LOCATION")
        .cloned()
        .ok_or_else(|| "角色初始地点不存在".into())
}

fn set_simulated_relation(
    context: &mut RuntimeActionResolverContext,
    player_id: i64,
    target_id: i64,
    kind: &str,
) {
    for relation in &mut context.relations {
        if relation.from_entity_id == player_id && relation.relation_type == kind {
            relation.status = "INACTIVE".into();
        }
    }
    if let Some(relation) = context.relations.iter_mut().find(|relation| {
        relation.from_entity_id == player_id
            && relation.to_entity_id == target_id
            && relation.relation_type == kind
    }) {
        relation.status = "ACTIVE".into();
    } else {
        context.relations.push(InteractiveRelationDto {
            id: context
                .relations
                .iter()
                .map(|relation| relation.id)
                .max()
                .unwrap_or(0)
                + 1,
            from_entity_id: player_id,
            to_entity_id: target_id,
            relation_type: kind.into(),
            status: "ACTIVE".into(),
            payload: json!({}),
            updated_at: None,
        });
    }
}

fn place_simulated_player(
    context: &mut RuntimeActionResolverContext,
    player_id: i64,
    location: &InteractiveEntitySummaryDto,
) {
    set_simulated_relation(context, player_id, location.id, "ACTOR_AT");
    context.current_scene = location.name.clone();
}

fn move_simulated_player(
    context: &mut RuntimeActionResolverContext,
    player_id: i64,
    destination: &InteractiveEntitySummaryDto,
    require_arrival: bool,
) -> Result<(), String> {
    let start = runtime_actor_location(context, player_id)?;
    if start.id == destination.id && !require_arrival {
        return Ok(());
    }
    // Search states carry their own resource/inventory budget. Visiting the
    // same place via a cheaper path must not reuse or lose another path's costs.
    const MAX_SEARCH_STATES: usize = 256;
    let mut queue = VecDeque::from([context.clone()]);
    let mut visited = HashSet::from([simulated_budget_key(context, player_id)?]);
    let mut reasons = Vec::new();
    let mut limited = false;
    while let Some(at_location) = queue.pop_front() {
        let location = runtime_actor_location(&at_location, player_id)?;
        for action in resolve_dynamic_actions(&at_location)
            .iter()
            .filter(|action| matches!(action.intent.as_str(), "travel" | "force_travel" | "risk"))
        {
            if action.target_actor_key.is_some() {
                continue;
            }
            let Some(target_key) = action.target_location_key.as_deref() else {
                continue;
            };
            let Some(target) = at_location
                .entities
                .iter()
                .find(|entity| entity.entity_type == "LOCATION" && entity.entity_key == target_key)
                .cloned()
            else {
                continue;
            };
            // New structured worlds have explicit routes. An INTERACT template
            // without LOCATION_REACHABLE must not invent a shortcut between them.
            if !at_location.relations.iter().any(|relation| {
                relation.relation_type == "LOCATION_CONNECTS"
                    && relation.status == "ACTIVE"
                    && relation.from_entity_id == location.id
                    && relation.to_entity_id == target.id
            }) {
                continue;
            }
            if !action.availability.available {
                for reason in &action.availability.reasons {
                    if reasons.len() < 6 && !reasons.contains(reason) {
                        reasons.push(reason.clone());
                    }
                }
                continue;
            }
            if target.id == location.id {
                continue;
            }
            let mut next = at_location.clone();
            if let Err(error) = simulate_action_effects(&mut next, action) {
                if reasons.len() < 6 && !reasons.contains(&error) {
                    reasons.push(error);
                }
                continue;
            }
            place_simulated_player(&mut next, player_id, &target);
            if target.id == destination.id {
                *context = next;
                return Ok(());
            }
            let key = simulated_budget_key(&next, player_id)?;
            if !visited.contains(&key) {
                if visited.len() >= MAX_SEARCH_STATES {
                    limited = true;
                    continue;
                }
                visited.insert(key);
                queue.push_back(next);
            }
        }
    }
    if limited {
        return Err(format!("到达「{}」的属性与库存路径超过 {MAX_SEARCH_STATES} 个验证状态，无法确认可达；请简化初始路线或资源条件",destination.name));
    }
    Err(format!(
        "缺少到达「{}」的可执行移动（TRAVEL）路径；{}。请修正行动模板或前置条件",
        destination.name,
        if reasons.is_empty() {
            "没有匹配的移动行动".into()
        } else {
            reasons.join("；")
        }
    ))
}

fn simulated_budget_key(
    context: &RuntimeActionResolverContext,
    player_id: i64,
) -> Result<String, String> {
    let location = runtime_actor_location(context, player_id)?;
    Ok(json!({"location":location.id,"budgets":context.entities.iter().filter(|entity|matches!(entity.entity_type.as_str(),"ACTOR"|"ITEM"))
        .map(|entity|json!({"id":entity.id,"status":entity.status,"attributes":entity.payload.get("attributes"),"quantity":entity.payload.get("quantity")})).collect::<Vec<_>>()}).to_string())
}

fn seed_objective_action(
    context: &RuntimeActionResolverContext,
    action: &RuntimeResolvedAction,
    objective: &ObjectiveSeed,
    target: &InteractiveEntitySummaryDto,
    task: &InteractiveEntitySummaryDto,
    current: &InteractiveEntitySummaryDto,
) -> bool {
    match objective.kind.as_str() {
        "TALK" => {
            target.entity_type == "ACTOR"
                && action.target_actor_key.as_deref() == Some(target.entity_key.as_str())
                && matches!(action.intent.as_str(), "talk" | "dialogue" | "ask" | "chat")
        }
        "INSPECT" => {
            if let Some(tool) = &objective.tool_action {
                return target.entity_type == "LOCATION"
                    && target.id == current.id
                    && matches_authored_tool_action(context, action, &target.entity_key, tool);
            }
            action.target_actor_key.is_none()
                && ((target.entity_type == "TASK"
                    && target.id == task.id
                    && action.target_task_key.as_deref() == Some(task.entity_key.as_str())
                    && action.intent == "inspect_task")
                    || (target.entity_type == "LOCATION"
                        && target.id == current.id
                        && crate::services::story_progression::targets_location_inspection(
                            action,
                            &target.entity_key,
                        )))
        }
        _ => false,
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn string_list(value: Option<&Value>, field: &str) -> Result<Vec<String>, String> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let values = value
        .as_array()
        .ok_or_else(|| format!("{field}必须是名称数组"))?;
    let mut result = Vec::new();
    for value in values {
        let name = text(Some(value)).ok_or_else(|| format!("{field}包含空名称或非字符串"))?;
        if !result.contains(&name) {
            result.push(name);
        }
    }
    Ok(result)
}

/// Strict mode is for newly co-created drafts. Legacy imports retain authored
/// locations/NPCs but receive no invented roads, placements or quest objectives.
pub(crate) fn prepare_world_seed(
    draft: &Value,
    current_scene: &str,
    strict: bool,
) -> Result<WorldSeed, String> {
    let explicit_locations = draft
        .get("locations")
        .or_else(|| draft.pointer("/world/locations"));
    let structured = explicit_locations.is_some() || draft.get("initialQuest").is_some();
    if strict && explicit_locations.is_none() {
        return Err("缺少可游玩的场景与连接路线".into());
    }
    let source = explicit_locations.or_else(|| draft.pointer("/world/geography"));
    let entries = match source {
        Some(value) => value
            .as_array()
            .ok_or_else(|| "地点必须是数组".to_string())?
            .clone(),
        None => Vec::new(),
    };
    let mut locations = Vec::new();
    let mut location_names = HashSet::new();
    let mut location_keys = HashSet::new();
    for entry in entries {
        let name = text(entry.get("name"))
            .or_else(|| text(Some(&entry)))
            .ok_or_else(|| "地点缺少有效名称".to_string())?;
        if !location_names.insert(name.clone()) || !location_keys.insert(name.to_lowercase()) {
            return Err(format!("地点名称重复：{name}"));
        }
        let connections = string_list(entry.get("connections"), "地点连接")?;
        let unlocked = match entry.get("unlocked") {
            Some(Value::Bool(value)) => *value,
            None => true,
            _ => return Err("地点 unlocked 必须是布尔值".into()),
        };
        locations.push(LocationSeed {
            name: name.clone(),
            description: text(entry.get("description")),
            connections,
            unlocked,
            payload: entry
                .as_object()
                .map(|_| entry.clone())
                .unwrap_or_else(|| json!({"name":name})),
        });
    }
    let current_scene = current_scene.trim();
    if current_scene.is_empty() {
        return Err("缺少开场地点".into());
    }
    if !location_names.contains(current_scene) {
        if strict || structured {
            return Err("开场地点必须引用场景表中的地点".into());
        }
        location_names.insert(current_scene.into());
        locations.push(LocationSeed {
            name: current_scene.into(),
            description: None,
            connections: Vec::new(),
            unlocked: true,
            payload: json!({"name":current_scene}),
        });
    }
    if locations
        .iter()
        .any(|location| location.name == current_scene && !location.unlocked)
    {
        return Err("开场地点不能处于锁定状态".into());
    }
    for location in &locations {
        for target in &location.connections {
            if !location_names.contains(target) {
                return Err(format!("地点连接指向未定义场景：{target}"));
            }
            if target == &location.name {
                return Err("地点不能连接自身".into());
            }
        }
    }
    // connections describe bidirectional physical routes. Hidden/locked places
    // may be connected physically while remaining unavailable until a quest unlocks them.
    if strict || structured {
        let mut reached = HashSet::from([current_scene.to_string()]);
        loop {
            let before = reached.len();
            for location in &locations {
                for target in &location.connections {
                    if reached.contains(&location.name) {
                        reached.insert(target.clone());
                    }
                    if reached.contains(target) {
                        reached.insert(location.name.clone());
                    }
                }
            }
            if before == reached.len() {
                break;
            }
        }
        if reached.len() != locations.len() {
            return Err("所有初始场景须通过明确路线连接开场地点".into());
        }
    }
    let mut actors = HashMap::new();
    let mut actor_locations = HashMap::new();
    let player_name = text(draft.pointer("/playableActor/name"));
    if let Some(entries) = draft.get("supportingActors").and_then(Value::as_array) {
        for actor in entries {
            let name = text(actor.get("name")).ok_or_else(|| "配角缺少名称".to_string())?;
            if Some(&name) == player_name.as_ref() || actors.insert(name.clone(), actor).is_some() {
                return Err(format!("角色名称重复：{name}"));
            }
            let location = text(actor.get("initialLocation"))
                .or_else(|| text(actor.pointer("/initialStatus/location")));
            match location {
                Some(location) if location_names.contains(&location) => {
                    actor_locations.insert(name, location);
                }
                Some(_) => return Err(format!("配角 {name} 的初始位置未在场景表定义")),
                None if strict || structured => {
                    return Err(format!("配角 {name} 缺少明确初始位置"))
                }
                None => {}
            }
        }
    }
    let answer_plan = super::world_answer_plan::parse_answer_plan(draft)?;
    let mut quests = Vec::new();
    let mut next = draft.get("initialQuest");
    let mut quest_names = HashSet::new();
    let mut finding_ids = HashSet::new();
    let mut finding_contents = HashSet::new();
    // Definitions of earlier mandatory steps, not earned findings. Nothing in
    // this preflight list is persisted as observation evidence at world creation.
    let mut earlier_inspections = Vec::new();
    // 已在前面章节作为答案揭示过的具体值：后面的章节不应再揭示一遍
    let mut revealed_values: Vec<(String, String, usize)> = Vec::new();
    let normalize_finding = |value: &str| {
        value
            .chars()
            .filter(|ch| ch.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    while let Some(value) = next {
        if quests.len() >= 12 {
            return Err("初始任务链最多包含 12 项任务".into());
        }
        if !value.is_object() {
            return Err("初始任务必须是结构化对象".into());
        }
        let name = text(value.get("name")).ok_or_else(|| "初始任务缺少名称".to_string())?;
        if !quest_names.insert(name.to_lowercase()) {
            return Err(format!("任务名称重复：{name}"));
        }
        let description =
            text(value.get("description")).ok_or_else(|| "初始任务缺少描述".to_string())?;
        // Presence is intentional authoring: null or malformed results must not
        // silently turn into a legacy task without an earned result.
        // 说明是第几章，作者才知道改哪一章
        let chapter = value
            .get("chapter")
            .map(authored_chapter)
            .transpose()
            .map_err(|error| format!("第 {} 章「{name}」：{error}", quests.len() + 1))?;
        // 风脊站：作者把第二章记录本里的「十月十二日」也写进第一章的材料和答案，两章揭示同一件事，
        // 核验在两份重复材料之间推理到输出上限。
        if let Some(values) = chapter.as_ref().and_then(|chapter| chapter["answer"]["values"].as_array()) {
            let number = quests.len() + 1;
            for entry in values {
                let (Some(value), Some(finding)) = (entry["value"].as_str().map(str::trim), entry["findingId"].as_str()) else { continue };
                if value.is_empty() { continue; }
                // 后面章节沿用前面已取得的同一份材料累积作答是允许的；两份不同材料揭示同一个值才是重复
                if let Some((_, earlier_source, earlier)) = revealed_values.iter().find(|(seen, source, _)| seen == value && source != finding) {
                    return Err(format!("第 {number} 章「{name}」：答案「{value}」（材料 {finding}）第 {earlier} 章已经由材料 {earlier_source} 揭示过。同一件事只在一章里查到：把它从其中一章的调查材料和答案里删掉（多半是较早那章提前写进了后面才该查到的内容），那一章改问自己材料里的事"));
                }
                revealed_values.push((value.to_string(), finding.to_string(), number));
            }
        }
        let entries = value
            .get("objectives")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty() && items.len() <= 12)
            .ok_or_else(|| "每项任务须有 1 至 12 个可验证目标".to_string())?;
        let mut objectives = Vec::new();
        let mut ids = HashSet::new();
        for objective in entries {
            let id = text(objective.get("id")).ok_or_else(|| "任务目标缺少 id".to_string())?;
            if !ids.insert(id.clone()) {
                return Err("同一任务的目标 id 不能重复".into());
            }
            let kind = text(objective.get("kind"))
                .unwrap_or_default()
                .to_uppercase();
            if !matches!(kind.as_str(), "TALK" | "TRAVEL" | "INSPECT") {
                return Err("目标类型只支持 TALK、TRAVEL 或 INSPECT".into());
            }
            let target_name = text(objective.get("targetName"))
                .or_else(|| (kind == "INSPECT").then_some(name.clone()))
                .ok_or_else(|| "任务目标缺少目标名称".to_string())?;
            let description =
                text(objective.get("description")).ok_or_else(|| "任务目标缺少描述".to_string())?;
            let required_reply_text = text(objective.get("requiredReplyText"));
            match kind.as_str() {
                "TALK" => {
                    let actor = actors
                        .get(&target_name)
                        .ok_or_else(|| format!("交谈目标不是已定义配角：{target_name}"))?;
                    if let Some(anchor) = required_reply_text.as_ref() {
                        if anchor.chars().count() > 32 {
                            return Err("线索目标请使用不超过 32 字的短锚点".into());
                        }
                        let known = actor
                            .get("knownFacts")
                            .or_else(|| actor.pointer("/profile/knownFacts"));
                        if !known.is_some_and(|value| contains_fact(value, anchor)) {
                            return Err(format!(
                                "交谈线索必须写入 {target_name} 自己的 knownFacts"
                            ));
                        }
                    }
                }
                "TRAVEL" if !location_names.contains(&target_name) => {
                    return Err(format!("移动目标未在场景表定义：{target_name}"))
                }
                "INSPECT" if target_name != name && !location_names.contains(&target_name) => {
                    return Err("检查目标必须引用本任务或已定义地点".into())
                }
                _ => {}
            }
            if kind != "TALK" && required_reply_text.is_some() {
                return Err("仅交谈目标可使用对白锚点".into());
            }
            let finding = objective
                .get("authoredFinding")
                .map(authored_finding)
                .transpose()?;
            let tool_action = objective
                .get("toolAction")
                .map(authored_tool_action)
                .transpose()?;
            if tool_action.is_some()
                && (kind != "INSPECT"
                    || finding.is_none()
                    || target_name == name
                    || !location_names.contains(&target_name))
            {
                return Err("工具调查必须绑定地点 INSPECT、明确发现和章节结果".into());
            }
            if let Some(finding) = &finding {
                if kind != "INSPECT"
                    || target_name == name
                    || !location_names.contains(&target_name)
                {
                    return Err(
                        "初始调查发现只能绑定已定义地点的 INSPECT 目标，不能绑定任务自身".into(),
                    );
                }
                let id = normalize_finding(finding["id"].as_str().unwrap());
                let content = normalize_finding(finding["content"].as_str().unwrap());
                if id.is_empty()
                    || content.is_empty()
                    || !finding_ids.insert(id)
                    || !finding_contents.insert(content)
                {
                    return Err("初始任务链的调查发现 id 或内容重复、或缺少有效文字".into());
                }
            }
            objectives.push(ObjectiveSeed {
                id,
                kind,
                target_name,
                description,
                required_reply_text,
                authored_finding: finding,
                tool_action,
            });
        }
        let has_finding = objectives
            .iter()
            .any(|objective| objective.authored_finding.is_some());
        if chapter.is_some() != has_finding {
            return Err("初始章节结果须与至少一个地点调查发现配套定义".into());
        }
        if chapter.is_some()
            && objectives
                .last()
                .is_some_and(|objective| objective.kind == "TRAVEL")
        {
            return Err("初始章节不能以仅到达地点作为结局，请安排实际调查或交谈".into());
        }
        let unlock_locations = string_list(value.get("unlockLocations"), "任务解锁地点")?;
        if unlock_locations
            .iter()
            .any(|name| !location_names.contains(name))
        {
            return Err("任务解锁地点必须引用场景表".into());
        }
        let normalized = objectives.iter().map(|objective| {
                let mut value = json!({"id":objective.id,"kind":objective.kind,"targetName":objective.target_name});
                if let Some(finding) = &objective.authored_finding { value["authoredFinding"] = finding.clone(); }
                value
            }).collect::<Vec<_>>();
        if let Some(chapter) = &chapter {
            let available_definitions = normalized
                .iter()
                .chain(earlier_inspections.iter())
                .cloned()
                .collect::<Vec<_>>();
            super::world_answer_plan::validate_plan_chapter(
                answer_plan.as_ref(),
                chapter,
                &available_definitions,
                &[],
            )?;
        }
        earlier_inspections.extend(normalized.into_iter().filter(|objective| {
            objective["kind"] == "INSPECT" && objective.get("authoredFinding").is_some()
        }));
        quests.push(QuestSeed {
            name,
            description,
            objectives,
            unlock_locations,
            chapter,
        });
        next = value.get("nextQuest").filter(|value| !value.is_null());
    }
    // Location descriptions are public before an inspection is earned. Do not
    // allow the same authored result to bypass its gate through scene context.
    for location in &locations {
        if let Some(description) = location.description.as_deref() {
            let visible = normalize_finding(description);
            if finding_contents
                .iter()
                .any(|content| visible.contains(content))
            {
                return Err(format!(
                    "地点 {} 的公开描述提前透露了待调查发现，请只描述可见环境",
                    location.name,
                ));
            }
        }
    }
    // All task descriptions can become visible during play. A future discovery
    // must not be revealed verbatim in another task's label or objective either.
    for quest in &quests {
        for visible in std::iter::once(quest.name.as_str())
            .chain(std::iter::once(quest.description.as_str()))
            .chain(
                quest
                    .objectives
                    .iter()
                    .map(|objective| objective.description.as_str()),
            )
        {
            let visible = normalize_finding(visible);
            if finding_contents
                .iter()
                .any(|content| visible.contains(content))
            {
                return Err(
                    "初始任务名称、描述或目标提前透露了待调查发现，请仅说明调查方向".into(),
                );
            }
        }
    }
    // 调查目标只能靠「观察/查看地点」完成。描述却写成要做世界里的另一个动作（灯塔：「在灯室点一次灯」，
    // 而「点灯」是单独的按钮），玩家点那个动作不会算完成。没有用 toolAction 绑定时在这里说清。
    let chores = draft["actionTemplates"].as_array().into_iter().flatten()
        .filter(|template| matches!(template["kind"].as_str(), Some("SELF" | "ITEM"))
            && !matches!(template["intent"].as_str(), Some("inspect" | "inspect_location" | "observe" | "investigate" | "dialogue" | "rest" | "read_logbook")))
        .filter_map(|template| template["labelTemplate"].as_str())
        .map(|label| label.replace("{itemName}", "").replace("{targetName}", ""))
        .filter(|label| label.chars().count() >= 2)
        .collect::<Vec<_>>();
    // 同理：调查目标说的是玩家随身带着的物品（灯塔：日志在玩家背包里，目标却是「观察日志架」），玩家会
    // 直接翻那件物品，而不是去观察地点
    let carried = draft.pointer("/playableActor/initialResources").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|item| item["name"].as_str()).filter(|name| name.chars().count() >= 2).collect::<Vec<_>>();
    let mut quest = draft.get("initialQuest").filter(|value| value.is_object());
    let mut number = 1;
    while let Some(current) = quest {
        for objective in current["objectives"].as_array().into_iter().flatten() {
            if objective["kind"] != "INSPECT" || objective.get("toolAction").is_some() {
                continue;
            }
            let description = objective["description"].as_str().unwrap_or_default();
            let place = objective["targetName"].as_str().unwrap_or("那个地点");
            if let Some(problem) = inspect_goal_problem(description, place, &carried, &chores) {
                return Err(format!("第 {number} 章{problem}"));
            }
        }
        quest = current.get("nextQuest").filter(|value| value.is_object());
        number += 1;
    }
    // 建世界只需要第一章（后面的章节在游玩时续写）：一次要写对的内容少一半。风脊站修了三十多轮，
    // 卡住的几乎都在第二章。第一章仍须是有先后步骤的真实任务。
    let total_objectives: usize = quests.iter().map(|quest| quest.objectives.len()).sum();
    if (strict || structured) && (quests.is_empty() || total_objectives < 2) {
        return Err("缺少有明确完成目标的第一章：至少两步有序目标".into());
    }
    if let Some(first) = quests.first() {
        if text(draft.pointer("/initialState/task")).as_deref() != Some(first.name.as_str()) {
            return Err("initialState.task 必须与初始任务名称一致".into());
        }
    }
    // Reject obvious progression deadlocks: a quest cannot require reaching a
    // locked place and only unlock that same place after it has been completed.
    let mut unlocked: HashSet<String> = locations
        .iter()
        .filter(|location| location.unlocked)
        .map(|location| location.name.clone())
        .collect();
    let mut position = current_scene.to_string();
    for quest in &quests {
        for objective in &quest.objectives {
            let destination = match objective.kind.as_str() {
                "TRAVEL" => Some(&objective.target_name),
                "TALK" => actor_locations.get(&objective.target_name),
                "INSPECT" if objective.target_name != quest.name => Some(&objective.target_name),
                _ => None,
            };
            if let Some(destination) = destination {
                let reached = reachable_locations(&position, &locations, &unlocked);
                if !reached.contains(destination) {
                    return Err(format!(
                        "任务 {} 的目标地点尚不可达，请在前序任务解锁",
                        quest.name
                    ));
                }
                // This is only validation of a possible route, not initial state mutation.
                position = destination.clone();
            }
        }
        unlocked.extend(quest.unlock_locations.iter().cloned());
    }
    let (actor_attributes, items) = prepare_property_seeds(draft)?;
    Ok(WorldSeed {
        locations,
        actor_locations,
        quests,
        structured,
        actor_attributes,
        items,
    })
}

/// Only explicit authoring sources create runtime values or inventory. This is
/// never called when loading a running branch or restoring a snapshot.
pub(crate) fn prepare_property_seeds(
    draft: &Value,
) -> Result<(HashMap<String, Value>, Vec<ItemSeed>), String> {
    if draft
        .get("payloadSchema")
        .is_some_and(|value| !value.is_object())
    {
        return Err("payloadSchema 必须是对象".into());
    }
    let actor_schema =
        parse_property_schema(draft.pointer("/payloadSchema/ACTOR").unwrap_or(&json!({})))
            .map_err(|error| format!("人物属性定义：{error}"))?;
    let mut item_schema =
        parse_property_schema(draft.pointer("/payloadSchema/ITEM").unwrap_or(&json!({})))
            .map_err(|error| format!("物品属性定义：{error}"))?;
    item_schema
        .attributes
        .retain(|attribute| attribute.key != "quantity");
    let mut attributes = HashMap::new();
    let mut items: Vec<ItemSeed> = Vec::new();
    let mut owners = Vec::new();
    if let Some(player) = draft.get("playableActor") {
        if let Some(name) = text(player.get("name")) {
            owners.push((name, player, true));
        }
    }
    if let Some(actors) = draft.get("supportingActors") {
        for actor in actors.as_array().ok_or("supportingActors 必须是数组")? {
            let name = text(actor.get("name")).ok_or("配角缺少名称")?;
            owners.push((name, actor, false));
        }
    }
    for (owner, actor, is_player) in owners {
        let values = initialize_attributes(&actor_schema, actor)
            .map_err(|error| format!("角色 {owner} 的初始属性：{error}"))?;
        if attributes.insert(owner.clone(), values).is_some() {
            return Err(format!("角色名称重复：{owner}"));
        }
        let mut sources = vec![(
            actor.get("initialResources"),
            format!("{owner}.initialResources"),
        )];
        if is_player {
            sources.push((
                draft.pointer("/initialState/initialItems"),
                "initialState.initialItems".into(),
            ));
        }
        for (source, path) in sources {
            let Some(source) = source else { continue };
            let entries = source
                .as_array()
                .ok_or_else(|| format!("{path} 必须是明确的物品数组"))?;
            if entries.len() > 64 {
                return Err(format!("{path} 最多 64 件物品"));
            }
            for (index, item) in entries.iter().enumerate() {
                let path = format!("{path}[{index}]");
                if !item.is_object() {
                    return Err(format!("{path} 必须是物品对象"));
                }
                let name = text(item.get("name")).ok_or_else(|| format!("{path} 缺少物品名称"))?;
                if item
                    .get("ownerName")
                    .is_some_and(|value| value.as_str() != Some(owner.as_str()))
                    || [
                        "owner",
                        "ownerEntityKey",
                        "location",
                        "locationName",
                        "locationKey",
                    ]
                    .iter()
                    .any(|field| item.get(field).is_some())
                {
                    return Err(format!(
                        "{path} 是 {owner} 的随身物品，不能同时声明其他归属或地点"
                    ));
                }
                let mut authored_quantity = None;
                for value in [
                    item.get("quantity"),
                    item.get("count"),
                    item.pointer("/stats/quantity"),
                    item.pointer("/attributes/quantity"),
                ]
                .into_iter()
                .flatten()
                {
                    let value = value
                        .as_i64()
                        .filter(|value| (1..=1_000_000).contains(value))
                        .ok_or_else(|| format!("{path}.quantity 必须是 1 至 1000000 的正整数"))?;
                    if authored_quantity.is_some_and(|previous| previous != value) {
                        return Err(format!("{path} 的库存数量声明冲突"));
                    }
                    authored_quantity = Some(value);
                }
                let quantity = authored_quantity.unwrap_or(1);
                let key = match item.get("key") {
                    Some(value) => text(Some(value))
                        .filter(|key| key.chars().count() <= 128)
                        .ok_or_else(|| format!("{path}.key 必须是非空且不超过 128 字的标识"))?,
                    None => format!("item-{}", stable_seed_key(&format!("{owner}\0{name}"))),
                };
                let mut authored = item.clone();
                for field in ["stats", "attributes"] {
                    if let Some(values) = authored.get_mut(field).and_then(Value::as_object_mut) {
                        values.remove("quantity");
                    }
                }
                let properties = initialize_attributes(&item_schema, &authored)
                    .map_err(|error| format!("{path} 的物品属性：{error}"))?;
                let seed = ItemSeed {
                    key,
                    name,
                    owner_name: owner.clone(),
                    description: text(item.get("description")),
                    quantity,
                    tags: string_list(item.get("tags"), &format!("{path}.tags"))?,
                    attributes: properties,
                };
                if let Some(previous) = items.iter().find(|old| {
                    old.key == seed.key
                        || (old.owner_name == seed.owner_name && old.name == seed.name)
                }) {
                    if previous != &seed {
                        return Err(format!("{path} 与已声明的同名或同 key 物品冲突"));
                    }
                    continue;
                }
                items.push(seed);
            }
        }
    }
    if draft.pointer("/initialState/initialItems").is_some()
        && !attributes.contains_key(
            text(draft.pointer("/playableActor/name"))
                .as_deref()
                .unwrap_or(""),
        )
    {
        return Err("initialState.initialItems 缺少明确的主控角色归属".into());
    }
    Ok((attributes, items))
}

fn stable_seed_key(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

fn reachable_locations(
    start: &str,
    locations: &[LocationSeed],
    unlocked: &HashSet<String>,
) -> HashSet<String> {
    let mut reached = HashSet::from([start.to_string()]);
    loop {
        let before = reached.len();
        for location in locations {
            for target in &location.connections {
                if reached.contains(&location.name) && unlocked.contains(target) {
                    reached.insert(target.clone());
                }
                if reached.contains(target) && unlocked.contains(&location.name) {
                    reached.insert(location.name.clone());
                }
            }
        }
        if reached.len() == before {
            break;
        }
    }
    reached
}

fn contains_fact(value: &Value, anchor: &str) -> bool {
    match value {
        Value::String(text) => text.contains(anchor),
        Value::Array(items) => items.iter().any(|item| contains_fact(item, anchor)),
        Value::Object(fields) => fields.values().any(|value| contains_fact(value, anchor)),
        _ => false,
    }
}

/// 目标描述里按顺序出现动作名的每个字，且相隔不远（「点一次灯」对「点灯」）。
/// 调查目标（没有绑定 toolAction）只能靠观察地点完成。描述要看的是玩家随身物品，或写的是另一个
/// 日常动作时，玩家会去翻物品、点那个动作，不会算完成。建世界与续章共用。
pub(crate) fn inspect_goal_problem(description: &str, place: &str, carried: &[&str], chores: &[String]) -> Option<String> {
    if let Some(item) = carried.iter().find(|item| description.contains(**item)) {
        return Some(format!("目标「{description}」要看的「{item}」在玩家身上，玩家会直接翻看那件物品，不会去观察「{place}」：让要查的东西放在那个地点（不要同时是随身物品），或改用 toolAction 绑定翻看这件物品的动作"));
    }
    // 已写成看、读、翻查的（「看看点亮后的灯室」「逐行看天气和点灯的记载」）不算做那个动作
    let observing = ["看", "读", "翻", "查", "观察", "记载", "记录"].iter().any(|verb| description.contains(verb));
    chores.iter().find(|label| !observing && names_action(description, label)).map(|label| {
        format!("目标「{description}」要做的是「{label}」这个动作，但调查目标只能靠观察地点完成，玩家点「{label}」不会算完成：改写成观察（例如「看看点亮后的灯室」），或用 toolAction 绑定能完成它的物品动作")
    })
}

fn names_action(description: &str, label: &str) -> bool {
    let text = description.chars().collect::<Vec<_>>();
    let wanted = label.chars().collect::<Vec<_>>();
    let window = wanted.len() + 2;
    (0..text.len()).any(|start| {
        if text[start] != wanted[0] {
            return false;
        }
        let mut next = 1;
        for ch in text.iter().skip(start + 1).take(window - 1) {
            if next < wanted.len() && *ch == wanted[next] {
                next += 1;
            }
        }
        next == wanted.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::state_machine::{
        graph::{load_entities, load_relations, sync_world_state_entities},
        schema::default_transition_rules,
    };

    #[test]
    fn authored_properties_and_explicit_inventory_become_canonical_seed_values() {
        let authored = json!({
            "payloadSchema":{
                "ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100,"default":50}]},
                "ITEM":{"attributes":[{"key":"quantity","name":"数量","type":"number"},
                    {"key":"quality","name":"品质","type":"enum","options":["普通","稀有"],"default":"普通"}]}
            },
            "playableActor":{"name":"旅人","stats":{"体力":80},"initialResources":[
                {"key":"tea","name":"茶叶","description":"纸袋装","quantity":2,"stats":{"quantity":2,"品质":"稀有"},"tags":["饮品"]}]},
            "supportingActors":[{"name":"老板","attributes":{"stamina":30},"initialResources":[{"name":"钥匙"}]}],
            "initialState":{"initialItems":[{"key":"tea","name":"茶叶","description":"纸袋装","quantity":2,"stats":{"quantity":2,"品质":"稀有"},"tags":["饮品"]}],
                "resources":{"金钱":200}}
        });
        let (attributes, items) = prepare_property_seeds(&authored).unwrap();
        assert_eq!(attributes["旅人"], json!({"stamina":80}));
        assert_eq!(attributes["老板"], json!({"stamina":30}));
        assert_eq!(
            items.len(),
            2,
            "identical explicit inventories must not double quantities"
        );
        assert_eq!(items[0].quantity, 2);
        assert_eq!(items[0].attributes, json!({"quality":"稀有"}));
        assert_eq!(items[0].tags, ["饮品"]);
        assert_eq!(items[1].owner_name, "老板");
        assert_eq!(items[1].quantity, 1);
        assert_eq!(items[1].attributes, json!({"quality":"普通"}));
        let (_, no_items) = prepare_property_seeds(
            &json!({"playableActor":{"name":"旅人"},"initialState":{"resources":{"金钱":200}}}),
        )
        .unwrap();
        assert!(no_items.is_empty());
    }

    #[test]
    fn initial_inventory_rejects_conflicting_quantity_values_and_ownership() {
        for item in [
            json!({"name":"茶","quantity":2,"attributes":{"quantity":3}}),
            json!({"name":"茶","quantity":0}),
            json!({"name":"茶","quantity":1.5}),
            json!({"name":"茶","ownerName":"陌生人"}),
            json!({"name":"茶","location":"后院"}),
            json!({"name":"茶","attributes":{"undeclared":1}}),
        ] {
            assert!(prepare_property_seeds(
                &json!({"playableActor":{"name":"旅人","initialResources":[item]}})
            )
            .is_err());
        }
        assert!(prepare_property_seeds(
            &json!({"playableActor":{"name":"旅人","initialResources":{"金钱":200}}})
        )
        .is_err());
        assert!(
            prepare_property_seeds(&json!({"initialState":{"initialItems":[{"name":"茶"}]}}))
                .is_err()
        );
    }

    #[test]
    fn character_seeds_reject_undefined_conflicting_or_out_of_range_stats() {
        let mut authored = json!({"payloadSchema":{"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100,"default":50}]}},"playableActor":{"name":"旅人"}});
        assert_eq!(
            prepare_property_seeds(&authored).unwrap().0["旅人"],
            json!({"stamina":50})
        );
        for actor in [
            json!({"name":"旅人","stats":{"stamina":101}}),
            json!({"name":"旅人","stats":{"体力":80},"attributes":{"stamina":70}}),
            json!({"name":"旅人","stats":{"金钱":200}}),
        ] {
            authored["playableActor"] = actor;
            assert!(prepare_property_seeds(&authored).is_err());
        }
    }

    fn initialized_context(
        connection: &rusqlite::Connection,
        draft: &Value,
    ) -> (WorldSeed, RuntimeActionResolverContext) {
        let seed = prepare_world_seed(draft, "茶馆", true).unwrap();
        connection
            .execute_batch(
                "INSERT INTO Actor (id,worldbookId,isPlayable,name,profile) VALUES
            (1,1,1,'旅人','{}'),(2,1,0,'老板','{}'),(3,1,0,'学徒','{}');",
            )
            .unwrap();
        sync_world_state_entities(
            connection,
            1,
            1,
            1,
            1,
            "山间小镇",
            "雨夜",
            "旅人",
            "过客",
            "",
            "茶馆",
            &seed.quests[0].name,
            &seed,
        )
        .unwrap();
        let context = RuntimeActionResolverContext {
            entities: load_entities(connection, 1, 1).unwrap(),
            relations: load_relations(connection, 1, 1).unwrap(),
            player_entity_key: "actor-1".into(),
            current_scene: "茶馆".into(),
            current_task: seed.quests[0].name.clone(),
            known_regions: seed
                .locations
                .iter()
                .map(|location| location.name.clone())
                .collect(),
            transition_rules: default_transition_rules(),
            property_schemas: crate::services::world_properties::schema_map(
                &crate::commands::state_machine::schema::default_entity_types_with_payload(draft)
                    .unwrap(),
            )
            .unwrap(),
        };
        (seed, context)
    }

    fn budget_context(
        connection: &rusqlite::Connection,
        amount: i64,
        inventory: bool,
    ) -> (WorldSeed, RuntimeActionResolverContext) {
        let mut authored = draft();
        authored["payloadSchema"] = json!({"ACTOR":{"attributes":[{"key":"stamina","name":"体力","type":"number","min":0,"max":100,"default":amount}]}});
        if inventory {
            authored["playableActor"]["initialResources"] =
                json!([{"key":"tonic","name":"补给","quantity":1,"description":"仅一份"}]);
        }
        initialized_context(connection, &authored)
    }

    fn consume_resource(template: &mut crate::models::ActionTemplate, amount: i64) {
        template.effects = vec![serde_json::from_value(
            json!({"type":"CONSUME_RESOURCE","resource":"stamina","amount":amount}),
        )
        .unwrap()];
    }

    #[test]
    fn preflight_carries_costs_between_objectives_without_changing_live_seed() {
        let connection = crate::db::model_test_database();
        let (mut seed, mut context) = budget_context(&connection, 10, false);
        seed.quests.truncate(1);
        let mut next = seed.quests[0].objectives[0].clone();
        next.id = "second_talk".into();
        seed.quests[0].objectives.push(next);
        consume_resource(
            context
                .transition_rules
                .action_templates
                .iter_mut()
                .find(|template| template.intent == "talk")
                .unwrap(),
            6,
        );
        let before = serde_json::to_value(&context.entities).unwrap();
        let error = validate_seed_runtime_actions(&seed, &context).unwrap_err();
        assert!(
            error.contains("second_talk") && error.contains("不足"),
            "{error}"
        );
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
        let persisted = load_entities(&connection, 1, 1).unwrap();
        assert_eq!(
            persisted
                .iter()
                .find(|entity| entity.entity_key == "actor-1")
                .unwrap()
                .payload["attributes"]["stamina"],
            10
        );
    }

    #[test]
    fn preflight_multihop_travel_cannot_spend_the_initial_budget_again_on_each_edge() {
        let connection = crate::db::model_test_database();
        let (_, mut context) = budget_context(&connection, 10, false);
        let player_id = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == context.player_entity_key)
            .unwrap()
            .id;
        let yard = context
            .entities
            .iter_mut()
            .find(|entity| entity.name == "后院")
            .unwrap();
        yard.status = "ACTIVE".into();
        yard.payload["unlocked"] = json!(true);
        let destination = yard.clone();
        consume_resource(
            context
                .transition_rules
                .action_templates
                .iter_mut()
                .find(|template| template.intent == "travel")
                .unwrap(),
            6,
        );
        let before = simulated_budget_key(&context, player_id).unwrap();
        let error = move_simulated_player(&mut context, player_id, &destination, true).unwrap_err();
        assert!(error.contains("不足"), "{error}");
        assert_eq!(
            simulated_budget_key(&context, player_id).unwrap(),
            before,
            "failed search must not partly charge the seed"
        );
    }

    #[test]
    fn preflight_preserves_a_cheaper_alternative_budget_at_the_same_intermediate_location() {
        let connection = crate::db::model_test_database();
        let (_, mut context) = budget_context(&connection, 10, false);
        let player_id = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == context.player_entity_key)
            .unwrap()
            .id;
        let yard = context
            .entities
            .iter_mut()
            .find(|entity| entity.name == "后院")
            .unwrap();
        yard.status = "ACTIVE".into();
        yard.payload["unlocked"] = json!(true);
        let destination = yard.clone();
        let costly = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "travel")
            .unwrap();
        consume_resource(costly, 9);
        let mut cheaper = costly.clone();
        cheaper.id = "careful_{targetKey}".into();
        cheaper.label_template = "慢慢走到{targetName}".into();
        consume_resource(&mut cheaper, 3);
        context.transition_rules.action_templates.push(cheaper);
        move_simulated_player(&mut context, player_id, &destination, true).unwrap();
        assert_eq!(
            runtime_actor_location(&context, player_id).unwrap().name,
            "后院"
        );
        assert_eq!(
            context
                .entities
                .iter()
                .find(|entity| entity.entity_key == "actor-1")
                .unwrap()
                .payload["attributes"]["stamina"],
            4
        );
    }

    #[test]
    fn simulated_item_settlement_is_once_only_and_keeps_item_properties() {
        let connection = crate::db::model_test_database();
        let (_, mut context) = budget_context(&connection, 5, true);
        context.transition_rules.action_templates.iter_mut().find(|template|template.kind==crate::models::ActionTemplateKind::Item).unwrap().effects=
            serde_json::from_value(json!([{"type":"RESTORE_RESOURCE","resource":"stamina","amount":5},{"type":"CONSUME_ITEM","amount":1}])).unwrap();
        let selected = resolve_dynamic_actions(&context)
            .into_iter()
            .find(|action| {
                action.target_item_key.as_deref() == Some("tonic") && action.availability.available
            })
            .unwrap();
        simulate_action_effects(&mut context, &selected).unwrap();
        let item = context
            .entities
            .iter()
            .find(|entity| entity.entity_key == "tonic")
            .unwrap();
        assert_eq!(item.status, "CONSUMED");
        assert_eq!(item.payload["quantity"], 0);
        assert_eq!(item.payload["description"], "仅一份");
        assert_eq!(
            context
                .entities
                .iter()
                .find(|entity| entity.entity_key == "actor-1")
                .unwrap()
                .payload["attributes"]["stamina"],
            10
        );
        assert!(simulate_action_effects(&mut context, &selected).is_err());
        let persisted = load_entities(&connection, 1, 1).unwrap();
        assert_eq!(
            persisted
                .iter()
                .find(|entity| entity.entity_key == "tonic")
                .unwrap()
                .payload["quantity"],
            1
        );
    }

    #[test]
    fn initial_chain_requires_real_talk_and_travel_templates() {
        let connection = crate::db::model_test_database();
        let (seed, original) = initialized_context(&connection, &draft());
        assert!(validate_seed_runtime_actions(&seed, &original).is_ok());
        for (missing_intent, task, expected) in [
            ("talk", "打听去向", "同场 NPC 交谈"),
            ("travel", "前往药铺", "TRAVEL"),
        ] {
            let mut context = original.clone();
            context
                .transition_rules
                .action_templates
                .retain(|template| template.intent != missing_intent);
            let error = validate_seed_runtime_actions(&seed, &context).unwrap_err();
            assert!(error.contains(task) && error.contains(expected), "{error}");
        }
        // The authored generic engagement is accepted only via the shared
        // resolver's existing speech normalization, not by an extra fallback.
        let mut context = original.clone();
        let talk = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "talk")
            .unwrap();
        talk.intent = "engage".into();
        talk.label_template = "向{targetName}打听一件事".into();
        assert!(validate_seed_runtime_actions(&seed, &context).is_ok());
        let talk = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "engage")
            .unwrap();
        // Real co-created bookshop draft omitted targetEntityType and used this
        // explicit speech label. The gameplay resolver must accept it too.
        talk.target_entity_type = None;
        talk.label_template = "和{targetName}说话".into();
        assert!(validate_seed_runtime_actions(&seed, &context).is_ok());
        talkless_physical_action_is_rejected(&seed, &mut context);
    }

    fn talkless_physical_action_is_rejected(
        seed: &WorldSeed,
        context: &mut RuntimeActionResolverContext,
    ) {
        let template = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "engage")
            .unwrap();
        template.label_template = "抓住{targetName}并询问".into();
        assert!(validate_seed_runtime_actions(seed, context)
            .unwrap_err()
            .contains("同场 NPC 交谈"));
    }

    #[test]
    fn initial_chain_honors_preconditions_instead_of_only_matching_intent() {
        let connection = crate::db::model_test_database();
        let (seed, mut context) = initialized_context(&connection, &draft());
        let talk = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "talk")
            .unwrap();
        talk.preconditions.push(
            serde_json::from_value(
                json!({"type":"PLAYER_STATUS_IS","status":"CAPTURED","desc":"当前角色状态不符合交谈条件"}),
            )
            .unwrap(),
        );
        let error = validate_seed_runtime_actions(&seed, &context).unwrap_err();
        assert!(
            error.contains("打听去向") && error.contains("当前角色状态不符合交谈条件"),
            "{error}"
        );
    }

    #[test]
    fn earlier_unlocks_and_indirect_travel_are_simulated_without_mutating_seed_graph() {
        let connection = crate::db::model_test_database();
        let mut authored = draft();
        authored["initialQuest"]["unlockLocations"] = json!(["后院"]);
        authored["initialQuest"]["nextQuest"]["objectives"][0]["targetName"] = json!("后院");
        let (seed, context) = initialized_context(&connection, &authored);
        let before_entities = serde_json::to_value(&context.entities).unwrap();
        let before_relations = serde_json::to_value(&context.relations).unwrap();
        // 茶馆 -> 药铺 -> 后院 needs two actual moves, then the next TASK must
        // become the current focus before its inspect_task action is available.
        validate_seed_runtime_actions(&seed, &context).unwrap();
        assert_eq!(
            before_entities,
            serde_json::to_value(&context.entities).unwrap()
        );
        assert_eq!(
            before_relations,
            serde_json::to_value(&context.relations).unwrap()
        );
        assert_eq!(
            before_entities,
            serde_json::to_value(load_entities(&connection, 1, 1).unwrap()).unwrap()
        );
        assert_eq!(
            before_relations,
            serde_json::to_value(load_relations(&connection, 1, 1).unwrap()).unwrap()
        );
        let mut no_unlock = seed.clone();
        no_unlock.quests[0].unlock_locations.clear();
        assert!(validate_seed_runtime_actions(&no_unlock, &context)
            .unwrap_err()
            .contains("后院"));
    }

    #[test]
    fn location_inspection_requires_explicit_site_and_not_self_npc_or_other_task_actions() {
        let connection = crate::db::model_test_database();
        let mut authored = draft();
        authored["initialQuest"]["nextQuest"]["nextQuest"]["objectives"][0]["targetName"] =
            json!("药铺");
        let (seed, mut context) = initialized_context(&connection, &authored);
        context
            .transition_rules
            .action_templates
            .retain(|template| template.intent != "inspect_task");
        validate_seed_runtime_actions(&seed, &context).unwrap();
        context
            .transition_rules
            .action_templates
            .retain(|template| template.intent != "inspect_location");
        assert!(validate_seed_runtime_actions(&seed, &context)
            .unwrap_err()
            .contains("INSPECT"));
        let observe = context
            .transition_rules
            .action_templates
            .iter_mut()
            .find(|template| template.intent == "observe")
            .unwrap();
        observe.kind = crate::models::ActionTemplateKind::Interact;
        observe.target_entity_type = Some("ACTOR".into());
        observe.label_template = "观察{targetName}".into();
        assert!(validate_seed_runtime_actions(&seed, &context)
            .unwrap_err()
            .contains("INSPECT"));
        let mut task_seed = seed.clone();
        task_seed.quests[2].objectives[0].target_name = task_seed.quests[2].name.clone();
        let mut inspect = default_transition_rules()
            .action_templates
            .into_iter()
            .find(|template| template.intent == "inspect_task")
            .unwrap();
        inspect.preconditions.push(
            serde_json::from_value(json!({"type":"TARGET_STATUS_IS","status":"COMPLETED"}))
                .unwrap(),
        );
        context.transition_rules.action_templates.push(inspect);
        // Earlier completed tasks meet this status condition but are not the
        // active objective; their actions cannot substitute for the current one.
        assert!(validate_seed_runtime_actions(&task_seed, &context)
            .unwrap_err()
            .contains("INSPECT"));
    }

    #[test]
    fn failed_preflight_rolls_back_seeded_entities_and_snapshots() {
        let mut connection = crate::db::model_test_database();
        let result = (|| -> Result<(), String> {
            let transaction = connection.transaction().unwrap();
            let (seed, mut context) = initialized_context(&transaction, &draft());
            context
                .transition_rules
                .action_templates
                .retain(|template| template.intent == "observe");
            validate_seed_runtime_actions(&seed, &context)?;
            transaction.commit().unwrap();
            Ok(())
        })();
        assert!(result.unwrap_err().contains("同场 NPC 交谈"));
        for table in [
            "Actor",
            "SimulationEntity",
            "SimulationRelation",
            "SimulationEntityState",
        ] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table} must roll back");
        }
    }
    pub(crate) fn draft() -> Value {
        json!({
            "locations":[{"name":"茶馆","connections":["药铺"]},{"name":"药铺","connections":["后院"]},
                {"name":"后院","unlocked":false}],
            "playableActor":{"name":"旅人"},
            "supportingActors":[{"name":"老板","initialLocation":"茶馆","knownFacts":["药铺留有故友的包裹"]},
                {"name":"学徒","initialLocation":"药铺"}],
            "initialState":{"location":"茶馆","task":"打听去向"},
            "initialQuest":{"name":"打听去向","description":"询问老板故友去向",
                "objectives":[{"id":"ask","kind":"TALK","targetName":"老板","description":"获取药铺线索","requiredReplyText":"药铺"}],
                "nextQuest":{"name":"前往药铺","description":"按线索前往药铺",
                    "objectives":[{"id":"travel","kind":"TRAVEL","targetName":"药铺","description":"到达药铺"}],
                    "nextQuest":{"name":"检查包裹","description":"检查故友的包裹","unlockLocations":["后院"],
                        "objectives":[{"id":"inspect","kind":"INSPECT","targetName":"检查包裹","description":"检查包裹"}]}}}
        })
    }
    #[test]
    fn structured_seed_keeps_distinct_positions_connections_and_quest_chain() {
        let seed = prepare_world_seed(&draft(), "茶馆", true).unwrap();
        assert_eq!(seed.locations.len(), 3);
        assert_eq!(seed.actor_locations["老板"], "茶馆");
        assert_eq!(seed.actor_locations["学徒"], "药铺");
        assert_eq!(seed.quests.len(), 3);
        assert_eq!(
            seed.quests[0].objectives[0].required_reply_text.as_deref(),
            Some("药铺")
        );
        assert_eq!(seed.quests[2].unlock_locations, ["后院"]);
        assert!(!seed.locations[2].unlocked);
        assert!(seed.quests.iter().all(|quest| quest.chapter.is_none()
            && quest
                .objectives
                .iter()
                .all(|objective| objective.authored_finding.is_none())));
    }

    fn initial_result_draft() -> Value {
        let mut value = draft();
        value["initialQuest"]["chapter"] = json!({
            "question":"纸页记下了什么？", "resolution":"纸页留下了一项待比对的记录，尚不能确认记录者。",
            "nextHook":"到药铺寻找可以比对的记录。"
        });
        value["initialQuest"]["objectives"] = json!([
            {"id":"look","kind":"INSPECT","targetName":"茶馆","description":"查看窗边纸页",
                "authoredFinding":{"id":"page-one","title":"残缺登记页","content":"纸页第七行写着：包裹三件，签收栏空白。"}},
            {"id":"ask","kind":"TALK","targetName":"老板","description":"询问记录去向","requiredReplyText":"药铺"}
        ]);
        value
    }

    #[test]
    fn tool_result_seed_requires_the_actual_owned_action_and_cumulative_budget() {
        let mut draft = initial_result_draft();
        draft["payloadSchema"] = json!({"ACTOR":{"attributes":[
            {"key":"stamina","name":"体力","type":"number","min":0,"max":9}]}});
        draft["playableActor"]["stats"] = json!({"stamina":3});
        draft["playableActor"]["initialResources"] = json!([
            {"key":"scanner","name":"记录扫描器","quantity":1}]);
        draft["initialQuest"]["objectives"][0]["toolAction"] =
            json!({"actionId":"scan_scanner","itemKey":"scanner"});
        let database = crate::db::model_test_database();
        let (seed, mut context) = initialized_context(&database, &draft);
        let template = serde_json::from_value(
            json!({"id":"scan_{itemKey}","name":"扫描记录","intent":"use_item",
            "kind":"ITEM","difficulty":"低","labelTemplate":"使用{itemName}扫描",
            "preconditions":[{"type":"TARGET_ITEM_IS","itemKey":"scanner"}],
            "effects":[{"type":"CONSUME_RESOURCE","resource":"stamina","amount":2}]}),
        )
        .unwrap();
        context.transition_rules.action_templates.push(template);
        let task = context
            .entities
            .iter()
            .find(|entity| entity.entity_type == "TASK" && entity.name == seed.quests[0].name)
            .unwrap();
        assert_eq!(
            task.payload["progression"]["objectives"][0]["toolAction"],
            draft["initialQuest"]["objectives"][0]["toolAction"]
        );
        let before = serde_json::to_value(&context.entities).unwrap();
        validate_seed_runtime_actions(&seed, &context).unwrap();
        assert_eq!(serde_json::to_value(&context.entities).unwrap(), before);
        let mut misplaced_condition = context.clone();
        misplaced_condition
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .preconditions
            .push(serde_json::from_value(json!({"type":"SAME_LOCATION"})).unwrap());
        let error = validate_seed_runtime_actions(&seed, &misplaced_condition).unwrap_err();
        assert!(error.contains("需要先到达目标所在地点"), "{error}");
        assert!(!error.contains("未定义匹配行动"), "{error}");
        assert_eq!(
            serde_json::to_value(&misplaced_condition.entities).unwrap(),
            before,
            "failed diagnostics must not execute the tool or alter its state"
        );
        let mut different_binding = seed.clone();
        different_binding.quests[0].objectives[0].tool_action =
            Some(json!({"actionId":"other_scan","itemKey":"scanner"}));
        let error =
            validate_seed_runtime_actions(&different_binding, &misplaced_condition).unwrap_err();
        assert!(error.contains("未定义匹配行动"), "{error}");
        assert!(!error.contains("需要先到达目标所在地点"), "{error}");
        let mut risky = context.clone();
        risky
            .transition_rules
            .action_templates
            .last_mut()
            .unwrap()
            .difficulty = "高".into();
        assert!(
            validate_seed_runtime_actions(&seed, &risky).is_err(),
            "high-risk tool result is not deterministic"
        );
        let mut gated = context.clone();
        let location_id = gated
            .entities
            .iter()
            .find(|entity| entity.entity_type == "LOCATION" && entity.name == gated.current_scene)
            .unwrap()
            .id;
        let mut event = gated
            .entities
            .iter()
            .find(|entity| entity.entity_type == "TASK")
            .unwrap()
            .clone();
        event.id = gated.entities.iter().map(|entity| entity.id).max().unwrap() + 1;
        event.entity_key = "independent-alarm".into();
        event.name = "独立警报".into();
        event.status = "ACTIVE".into();
        event.payload = json!({"eventLifecycle":{"status":"ACTIVE"}});
        let mut relation = gated.relations[0].clone();
        relation.id = gated
            .relations
            .iter()
            .map(|relation| relation.id)
            .max()
            .unwrap()
            + 1;
        relation.relation_type = "LOCATION_HOSTS_TASK".into();
        relation.from_entity_id = location_id;
        relation.to_entity_id = event.id;
        relation.status = "ACTIVE".into();
        gated.entities.push(event);
        gated.relations.push(relation);
        assert!(
            validate_seed_runtime_actions(&seed, &gated).is_err(),
            "tool template without PLAYER_FREE must still obey the related event"
        );
        let mut missing = context.clone();
        missing
            .transition_rules
            .action_templates
            .retain(|template| template.id != "scan_{itemKey}");
        assert!(
            validate_seed_runtime_actions(&seed, &missing).is_err(),
            "generic inspection cannot substitute for the tool"
        );
        let mut unowned = context.clone();
        unowned
            .relations
            .retain(|relation| relation.relation_type != "ACTOR_OWNS_ITEM");
        assert!(validate_seed_runtime_actions(&seed, &unowned).is_err());
        let mut two_uses = seed.clone();
        two_uses.quests.truncate(1);
        let mut second = two_uses.quests[0].objectives[0].clone();
        second.id = "scan_again".into();
        two_uses.quests[0].objectives.insert(1, second);
        assert!(
            validate_seed_runtime_actions(&two_uses, &context).is_err(),
            "two uses cannot reuse the initial resource budget"
        );
    }

    #[test]
    fn tool_result_seed_rejects_invalid_or_unpaired_bindings() {
        let valid = json!({"actionId":"scan_scanner","itemKey":"scanner"});
        for binding in [
            Value::Null,
            json!({}),
            json!({"actionId":"scan_{itemKey}","itemKey":"scanner"}),
            json!({"actionId":"host:view_item_record:scanner","itemKey":"scanner"}),
            json!({"actionId":"scan_scanner","itemKey":"scanner","worldPatch":{}}),
        ] {
            let mut draft = initial_result_draft();
            draft["initialQuest"]["objectives"][0]["toolAction"] = binding;
            assert!(prepare_world_seed(&draft, "茶馆", true).is_err());
        }
        let mut no_result = initial_result_draft();
        no_result["initialQuest"]["objectives"][0]["toolAction"] = valid.clone();
        no_result["initialQuest"]["objectives"][0]
            .as_object_mut()
            .unwrap()
            .remove("authoredFinding");
        assert!(prepare_world_seed(&no_result, "茶馆", true).is_err());
        let mut talk = initial_result_draft();
        talk["initialQuest"]["objectives"][1]["toolAction"] = valid;
        assert!(prepare_world_seed(&talk, "茶馆", true).is_err());
    }

    #[test]
    fn initial_results_preserve_validated_finding_and_chapter_without_inventing_evidence() {
        let authored = initial_result_draft();
        let seed = prepare_world_seed(&authored, "茶馆", true).unwrap();
        assert_eq!(
            seed.quests[0].chapter.as_ref(),
            Some(&authored["initialQuest"]["chapter"])
        );
        assert_eq!(
            seed.quests[0].objectives[0].authored_finding.as_ref(),
            Some(&authored["initialQuest"]["objectives"][0]["authoredFinding"])
        );
        assert!(
            seed.quests[1].chapter.is_none(),
            "legacy successor stays legacy"
        );
    }

    #[test]
    fn initial_results_reject_null_malformed_unpaired_and_non_location_findings() {
        for malformed in [
            Value::Null,
            json!([]),
            json!("text"),
            json!({}),
            json!({"id":"x","title":"纸页","content":"内容","statePatch":{}}),
        ] {
            let mut authored = initial_result_draft();
            authored["initialQuest"]["objectives"][0]["authoredFinding"] = malformed;
            assert!(prepare_world_seed(&authored, "茶馆", true).is_err());
        }
        for malformed in [
            Value::Null,
            json!([]),
            json!("text"),
            json!({}),
            json!({"question":"问题","resolution":"结局","nextHook":"线索","sourceNodeId":1}),
        ] {
            let mut authored = initial_result_draft();
            authored["initialQuest"]["chapter"] = malformed;
            assert!(prepare_world_seed(&authored, "茶馆", true).is_err());
        }
        for field in ["chapter", "authoredFinding"] {
            let mut authored = initial_result_draft();
            if field == "chapter" {
                authored["initialQuest"]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
            } else {
                authored["initialQuest"]["objectives"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
            }
            assert!(prepare_world_seed(&authored, "茶馆", true)
                .unwrap_err()
                .contains("配套"));
        }
        for (kind, target) in [
            ("TALK", "老板"),
            ("TRAVEL", "药铺"),
            ("INSPECT", "打听去向"),
        ] {
            let mut authored = initial_result_draft();
            authored["initialQuest"]["objectives"][0]["kind"] = json!(kind);
            authored["initialQuest"]["objectives"][0]["targetName"] = json!(target);
            assert!(prepare_world_seed(&authored, "茶馆", true)
                .unwrap_err()
                .contains("只能绑定"));
        }
        let mut ends_at_arrival = initial_result_draft();
        ends_at_arrival["initialQuest"]["objectives"][1] =
            json!({"id":"go","kind":"TRAVEL","targetName":"药铺","description":"前往药铺"});
        assert!(prepare_world_seed(&ends_at_arrival, "茶馆", true)
            .unwrap_err()
            .contains("仅到达地点"));
    }

    #[test]
    fn an_empty_chapter_answer_says_which_chapter_and_how_to_fix_it() {
        // 风脊站：作者五轮都交回空的 values，提示只有「必须包含具体值」
        let mut authored = initial_result_draft();
        authored["initialQuest"]["chapter"]["answer"] = json!({"version":1,"status":"PARTIAL",
            "values":[],"remainingUnknowns":["还不知道"]});
        let name = authored["initialQuest"]["name"].as_str().unwrap().to_string();
        let error = prepare_world_seed(&authored, "茶馆", true).unwrap_err();
        assert!(error.starts_with(&format!("第 1 章「{name}」：")), "{error}");
        assert!(error.contains("把 question 改成本章材料能回答的问题"), "{error}");
    }

    #[test]
    fn an_inspect_goal_that_names_another_action_is_flagged() {
        // 灯塔：「在灯室点一次灯」是调查目标，「点灯」却是单独的按钮，点了不算完成
        let mut authored = initial_result_draft();
        authored["actionTemplates"] = json!([{"id":"light_the_lamp","kind":"SELF","intent":"operate_lighthouse","labelTemplate":"点灯"}]);
        authored["initialQuest"]["objectives"][0]["description"] = json!("在茶馆点一次灯");
        let error = prepare_world_seed(&authored, "茶馆", true).unwrap_err();
        assert!(error.contains("要做的是「点灯」这个动作"), "{error}");
        // 写成观察就没问题；绑定了 toolAction 的也不管
        authored["initialQuest"]["objectives"][0]["description"] = json!("看看点亮后的灯室");
        assert!(!prepare_world_seed(&authored, "茶馆", true).err().unwrap_or_default().contains("这个动作"));
        assert!(names_action("在灯室点一次灯", "点灯") && !names_action("查看窗边纸页", "点灯"));
        // 要查的东西在玩家身上
        authored["playableActor"]["initialResources"] = json!([{"key":"logbook","name":"灯塔日志","quantity":1}]);
        authored["initialQuest"]["objectives"][0]["description"] = json!("在日志架翻灯塔日志缺页的地方");
        let error = prepare_world_seed(&authored, "茶馆", true).unwrap_err();
        assert!(error.contains("「灯塔日志」在玩家身上"), "{error}");
    }

    #[test]
    fn the_same_answer_value_from_two_different_materials_is_rejected() {
        // 风脊站：第一章材料也写上第二章记录本里的「十月十二日」，两章各自揭示同一个值
        let mut authored = initial_result_draft();
        let value = |finding: &str, quote: &str| json!({"key":"parcels","label":"包裹数","value":"包裹三件","findingId":finding,"quote":quote});
        authored["initialQuest"]["chapter"]["answer"] = json!({"version":1,"status":"ANSWERED",
            "values":[value("page-one","纸页第七行写着：包裹三件，签收栏空白。")],"remainingUnknowns":[]});
        authored["initialQuest"]["nextQuest"]["chapter"] = json!({"question":"药铺的记录写着什么？","resolution":"药铺的记录也记着同样的件数。",
            "nextHook":"再比对","answer":{"version":1,"status":"ANSWERED",
                "values":[value("page-two","药铺账上也写着：包裹三件。")],"remainingUnknowns":[]}});
        authored["initialQuest"]["nextQuest"]["objectives"] = json!([{"id":"other-look","kind":"INSPECT","targetName":"药铺",
            "description":"查看药铺账本","authoredFinding":{"id":"page-two","title":"药铺账本","content":"药铺账上也写着：包裹三件。"}}]);
        let error = prepare_world_seed(&authored, "茶馆", true).unwrap_err();
        assert!(error.contains("第 1 章已经由材料 page-one 揭示过"), "{error}");
    }

    #[test]
    fn initial_results_reject_duplicate_ids_contents_and_visible_spoilers_across_chain() {
        for duplicate_id in [true, false] {
            let mut authored = initial_result_draft();
            let mut finding = authored["initialQuest"]["objectives"][0]["authoredFinding"].clone();
            if duplicate_id {
                finding["id"] = json!("PAGE ONE");
                finding["content"] = json!("另一张纸页有不同记录。");
            } else {
                finding["id"] = json!("page-two");
                finding["content"] = json!("纸页第七行写着 包裹三件 签收栏空白");
            }
            authored["initialQuest"]["nextQuest"]["chapter"] =
                authored["initialQuest"]["chapter"].clone();
            authored["initialQuest"]["nextQuest"]["objectives"] = json!([{
                "id":"other-look","kind":"INSPECT","targetName":"药铺","description":"调查药铺", "authoredFinding":finding
            }]);
            assert!(prepare_world_seed(&authored, "茶馆", true)
                .unwrap_err()
                .contains("重复"));
        }
        for pointer in [
            "/initialQuest/description",
            "/initialQuest/objectives/1/description",
            "/initialQuest/nextQuest/description",
        ] {
            let mut authored = initial_result_draft();
            *authored.pointer_mut(pointer).unwrap() =
                json!("纸页第七行写着 包裹三件 签收栏空白 请去核对");
            assert!(prepare_world_seed(&authored, "茶馆", true)
                .unwrap_err()
                .contains("提前透露"));
        }
    }
    #[test]
    fn initial_results_keep_public_scene_description_without_leaking_the_gated_finding() {
        let mut authored = initial_result_draft();
        authored["locations"][0]["description"] = json!("茶馆窗边放着一叠尚待核对的纸页。");
        let seed = prepare_world_seed(&authored, "茶馆", true).unwrap();
        assert_eq!(
            seed.locations[0].description.as_deref(),
            Some("茶馆窗边放着一叠尚待核对的纸页。")
        );
        assert_eq!(
            seed.quests[0].objectives[0]
                .authored_finding
                .as_ref()
                .unwrap()["content"],
            "纸页第七行写着：包裹三件，签收栏空白。"
        );
        for description in [
            "纸页第七行写着：包裹三件，签收栏空白。",
            "窗边有纸页；纸页第七行写着 包裹三件 签收栏空白 窗外正下雨。",
        ] {
            authored["locations"][0]["description"] = json!(description);
            let error = prepare_world_seed(&authored, "茶馆", true).unwrap_err();
            assert!(error.contains("地点 茶馆") && error.contains("提前透露"));
        }
    }

    #[test]
    fn malformed_references_or_private_clue_without_owner_knowledge_are_rejected() {
        for pointer in [
            "/supportingActors/1/initialLocation",
            "/locations/0/connections/0",
            "/initialQuest/objectives/0/targetName",
        ] {
            let mut draft = draft();
            *draft.pointer_mut(pointer).unwrap() = json!("不存在");
            assert!(prepare_world_seed(&draft, "茶馆", true).is_err());
        }
        let mut missing_owner = draft();
        missing_owner["supportingActors"][0]["knownFacts"] = json!([]);
        missing_owner["supportingActors"][1]["knownFacts"] = json!(["药铺有包裹"]);
        assert!(prepare_world_seed(&missing_owner, "茶馆", true)
            .unwrap_err()
            .contains("老板 自己"));
        let mut disconnected = draft();
        disconnected["locations"][1]["connections"] = json!([]);
        assert!(prepare_world_seed(&disconnected, "茶馆", true)
            .unwrap_err()
            .contains("连接开场"));
    }
    #[test]
    fn legacy_import_does_not_invent_a_guide_position_road_or_completion_rule() {
        let draft = json!({"world":{"geography":["山城","渡口"]},"supportingActors":[{"name":"船夫"}],
            "initialState":{"location":"客栈","task":"追寻真相"}});
        let seed = prepare_world_seed(&draft, "客栈", false).unwrap();
        assert_eq!(seed.locations.len(), 3);
        assert!(seed
            .locations
            .iter()
            .all(|location| location.connections.is_empty()));
        assert!(seed.actor_locations.is_empty());
        assert!(seed.quests.is_empty());
        assert!(!seed.structured);
        assert!(prepare_world_seed(&draft, "客栈", true).is_err());
    }
    #[test]
    fn locked_destination_must_be_unlocked_by_an_earlier_task() {
        let mut locked = draft();
        locked["locations"][1]["unlocked"] = json!(false);
        assert!(prepare_world_seed(&locked, "茶馆", true)
            .unwrap_err()
            .contains("前序任务解锁"));
        locked["initialQuest"]["unlockLocations"] = json!(["药铺"]);
        assert!(prepare_world_seed(&locked, "茶馆", true).is_ok());
    }
}
