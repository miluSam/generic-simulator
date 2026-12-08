//! 新模型世界的游玩结算（架构重设计第 4 阶段）：只做本地、确定的部分，不调用模型。
//!
//! - 步骤进度由事件推出：按顺序重放，当前步骤的条件一成立就算完成，接着看下一步；
//! - 此刻能做的动作：目标就在身边（或物品在身上）的动作，做不了的附原因；
//! - 本轮结果：由这一轮的事件写成，材料与陈述原文照录，是这一轮唯一的事实来源；
//! - 叙述上下文：只放玩家已知的东西（已知层），未揭示的材料、没听到的话、看不到的状态都不进去；
//! - 越界检查：叙述写出了还没揭示的材料或没听到的话、或把身边物件的状态写反，就不采用。
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{json, Value};

use super::chapter::{Chapter, Step};
use super::engine::{availability, WorldState};
use super::known::{known_facts, Known};
use super::input::{Choice, Scene};
use super::{npc, Condition, EffectKind, EntityDef, EntityKind, Event, Place, Verb, Visibility, WorldDef, TIME_ENTITY, TIME_SLOT};
use crate::services::npc_state::NpcStimulus;

/// 交谈：听到这个人物还没听过、此刻条件成立的陈述（第 2 阶段预演也按此计算）。
/// 条件按交谈前的状态判断（问过之后才说的事，下一次交谈才说）；有话因条件不成立没说出时记一笔，只提示不写内容。
/// 多条未听陈述同时成立时，新解锁（带条件）或后加入的新章陈述排在前面；已听过的陈述绝不重发。
pub(crate) fn talk_events(world: &WorldDef, state: &WorldState, actor: &str) -> Vec<Event> {
    let unheard = world.statements.iter().enumerate()
        .filter(|(_, statement)| statement.actor == actor && !state.heard.contains(&statement.id));
    let (mut said, withheld): (Vec<_>, Vec<_>) = unheard
        .partition(|(_, statement)| statement.when.iter().all(|condition| state.holds_condition(world, condition)));
    said.sort_by_key(|(index, statement)| (statement.when.is_empty(), std::cmp::Reverse(*index)));
    let mut events = said.into_iter()
        .map(|(_, statement)| Event::StatementHeard { actor: actor.to_string(), statement: statement.id.clone() })
        .collect::<Vec<_>>();
    if !withheld.is_empty() {
        events.push(Event::StatementsWithheld { actor: actor.to_string() });
    }
    events
}

/// 交谈动作之后：先按玩家的话改他的情绪与关系（没有可靠分类时不改），再听他此刻肯说的话
pub(crate) fn talk_followups(world: &WorldDef, state: &WorldState, actor: &str, stimulus: Option<&NpcStimulus>) -> Vec<Event> {
    let mut after = state.clone();
    let mut events = Vec::new();
    if let Some(event) = stimulus.and_then(|stimulus| npc::react(world, &after, actor, stimulus)) {
        after.apply(&event);
        events.push(event);
    }
    events.extend(talk_events(world, &after, actor));
    events
}

/// 执行一个动作；交谈另外听到对方的陈述。做不了时返回原因。
pub(crate) fn act(world: &WorldDef, state: &WorldState, action_id: &str) -> Result<Vec<Event>, String> {
    perform(world, state, action_id).map(|(events, _)| events)
}

/// 同上，并带回走在半路停下的原因（去不相邻的地点时）。点按钮交谈按平常交谈算。
pub(crate) fn perform(world: &WorldDef, state: &WorldState, action_id: &str) -> Result<(Vec<Event>, Option<String>), String> {
    perform_with(world, state, action_id, Some(&npc::neutral()))
}

/// 交谈时带上玩家这句话的分类；None 表示这一轮不按话语改情绪（判定失败，或稍后与台词一起判定）
pub(crate) fn perform_with(world: &WorldDef, state: &WorldState, action_id: &str, stimulus: Option<&NpcStimulus>)
    -> Result<(Vec<Event>, Option<String>), String> {
    if let Some(action) = world.action(action_id).filter(|action| action.verb == Verb::Go) {
        if let Some(target) = action.target.as_ref().filter(|target| **target != state.location && !state.exits(world).contains(*target)) {
            return travel(world, state, target);
        }
    }
    talk_aware(world, state, action_id, stimulus).map(|events| (events, None))
}

/// 沿走得通的路线去某地的最短一条（不含出发地）；锁着的路不走（设计 4.12）
pub(crate) fn route_to(world: &WorldDef, state: &WorldState, destination: &str, through_locks: bool) -> Option<Vec<String>> {
    let mut previous: BTreeMap<String, String> = BTreeMap::new();
    let mut queue = VecDeque::from([state.location.clone()]);
    while let Some(at) = queue.pop_front() {
        if at == destination {
            let mut path = vec![at.clone()];
            while let Some(before) = previous.get(path.last().unwrap()) {
                if *before == state.location {
                    break;
                }
                path.push(before.clone());
            }
            path.reverse();
            return Some(path);
        }
        for route in world.routes.iter().filter(|route| route.from == at && (through_locks || !route.locked || state.unlocked.contains(&route.to))) {
            if route.to != state.location && !previous.contains_key(&route.to) {
                previous.insert(route.to.clone(), at.clone());
                queue.push_back(route.to.clone());
            }
        }
    }
    None
}

/// 一段段走过去：每一段按那段的前往动作结算（条件、消耗、时间），走不下去就停在半路并说明
pub(crate) fn travel(world: &WorldDef, state: &WorldState, destination: &str) -> Result<(Vec<Event>, Option<String>), String> {
    let place = name(world, destination);
    let Some(path) = route_to(world, state, destination, false) else {
        return Err(if route_to(world, state, destination, true).is_some() { format!("去{place}的路锁着") } else { format!("从这里走不到{place}") });
    };
    let mut working = state.clone();
    let mut events = Vec::new();
    for hop in path {
        let Some(go) = world.actions.iter().find(|action| action.verb == Verb::Go && action.target.as_deref() == Some(hop.as_str())) else {
            return Err(format!("没有去{}的路", name(world, &hop)));
        };
        match super::engine::execute(world, &working, &go.id) {
            Ok(produced) => {
                produced.iter().for_each(|event| working.apply(event));
                events.extend(produced);
            }
            Err(reason) if events.is_empty() => return Err(reason),
            Err(reason) => return Ok((events, Some(format!("走到{}就走不下去了：{reason}", name(world, &working.location))))),
        }
    }
    Ok((events, None))
}

fn talk_aware(world: &WorldDef, state: &WorldState, action_id: &str, stimulus: Option<&NpcStimulus>) -> Result<Vec<Event>, String> {
    let mut events = super::engine::execute(world, state, action_id)?;
    if let Some(action) = world.action(action_id).filter(|action| action.verb == Verb::Talk) {
        let mut after = state.clone();
        for event in &events {
            after.apply(event);
        }
        if let Some(actor) = &action.target {
            events.extend(talk_followups(world, &after, actor, stimulus));
        }
    }
    Ok(events)
}

/// 每一步是否完成：按事件顺序，当前步骤条件成立就前进（同一时刻可连续完成几步）
/// 这一章（从第 start 个事件开始）按顺序完成了几步：章前的事件只决定起始状态
pub(crate) fn steps_done(world: &WorldDef, events: &[Event], start: usize, steps: &[Step]) -> usize {
    let start = start.min(events.len());
    let mut state = WorldState::replay(world, &events[..start]);
    let mut done = 0;
    let advance = |state: &WorldState, done: &mut usize| {
        while *done < steps.len() && state.holds_condition(world, &steps[*done].goal) {
            *done += 1;
        }
    };
    advance(&state, &mut done);
    for event in &events[start..] {
        state.apply(event);
        advance(&state, &mut done);
    }
    done
}

/// 安全提取本回合新完成的步骤描述（钳制上下界，防未来引入步骤回退或异常下标时切片越界 panic）
pub(crate) fn completed_step_descriptions(steps: &[Step], before_done: usize, after_done: usize) -> Vec<String> {
    let from = before_done.min(steps.len());
    let to = after_done.clamp(from, steps.len());
    steps[from..to].iter().map(|step| step.description.clone()).collect()
}

fn name(world: &WorldDef, key: &str) -> String {
    world.entity(key).map_or(key.to_string(), |entity| entity.name.clone())
}

/// 这个效果此刻做了也不会改变什么
fn already(state: &WorldState, effect: &EffectKind) -> bool {
    match effect {
        EffectKind::SetSlot { entity, slot, value } => state.slot(entity, slot) == Some(value.as_str()),
        EffectKind::MoveItem { item, to } => state.items.get(item) == Some(to),
        EffectKind::Reveal { material } => state.revealed.contains(material),
        EffectKind::Unlock { location } => state.unlocked.contains(location),
        EffectKind::AdjustRelation { actor, measure, amount } => state.mood(actor).saturated(*measure, *amount),
        EffectKind::AdvanceProgression { to } => state.progression.as_deref() == Some(to.as_str()),
        EffectKind::GrantAbility { ability, level } => state.ability_level(ability) >= *level,
        EffectKind::ConsumeResource { .. } | EffectKind::RestoreResource { .. } | EffectKind::DamageVital { .. }
        | EffectKind::AdjustAttribute { .. } | EffectKind::ConsumeItem { .. } | EffectKind::AdvanceTime { .. } => false,
    }
}

/// 此刻按钮里显示的动作：目标在身边（物品在身上也算）、或可去的地点、或在场的人。做不了的附原因。
pub(crate) fn actions_here(world: &WorldDef, state: &WorldState) -> Vec<Value> {
    world.actions.iter().filter(|action| match &action.target {
        None => true,
        Some(target) if action.verb == Verb::Go => state.exits(world).contains(target)
            || world.routes.iter().any(|route| route.from == state.location && &route.to == target),
        // 用某物作用于身边的东西（用柴刀砍闸口的树枝）：东西在身边就显示，物品不在身上时附原因
        // 有作用对象时看对象在不在身边（拿着镜头布走到别处，不再显示擦镜片）
        Some(target) => state.location_of(world, action.object.as_ref().unwrap_or(target)).as_deref() == Some(state.location.as_str()),
    }).filter(|action| {
        // 做了也不会改变任何事的不再显示（树枝已经锯开，「锯断树枝」就不再出现）；只取得材料的可以再看
        // 做不了的也一样：效果全都已经是现在的样子（镜片已经擦干净），就不再显示
        action.effects.iter().all(|effect| matches!(effect.kind, EffectKind::Reveal { .. }))
            || !action.effects.iter().all(|effect| already(state, &effect.kind))
    }).filter(|action| {
        // 已经在身上的不显示“拿”；交到别人手里的也不再显示（一开始就在别人身上的是借东西，照常显示）
        !(action.verb == Verb::Take && action.target.as_ref().is_some_and(|item| match state.items.get(item) {
            Some(Place::HeldBy(actor)) => actor == &world.player || world.initial.items.get(item) != state.items.get(item),
            _ => false,
        }))
    }).map(|action| {
        let reason = availability(world, state, action).err();
        json!({"id": action.id, "label": action.label, "verb": action.verb, "target": action.target,
            "targetName": action.target.as_deref().map(|key| name(world, key)), "available": reason.is_none(), "reason": reason})
    }).collect()
}

fn place_text(world: &WorldDef, place: &Place) -> String {
    match place {
        Place::HeldBy(actor) if actor == &world.player => "你身上".into(),
        Place::HeldBy(actor) => format!("{}身上", name(world, actor)),
        Place::At(location) => name(world, location),
        Place::In(fixture) => format!("{}里", name(world, fixture)),
        Place::Gone => "已用掉".into(),
    }
}

/// 这一轮的事件写成给玩家看的结果（一条一行）。材料与陈述原文照录。
pub(crate) fn result_lines(world: &WorldDef, events: &[Event]) -> Vec<Value> {
    events.iter().flat_map(|event| -> Vec<Value> {
        let (kind, text) = match event {
            Event::ActionPerformed { .. } | Event::NpcRemembered { .. }
            | Event::StatusTagTicked { .. } | Event::FieldLocked { .. } | Event::FieldUnlocked { .. }
            | Event::FreeActionSettled { .. }
            | Event::OffscreenActorMoved { .. } | Event::OffscreenSlotChanged { .. }
            | Event::OffscreenItemMoved { .. } | Event::DirectorTicked { .. } => return Vec::new(),
            Event::DirectorArcAdvanced { arc, to, .. } => {
                let Some(def) = world
                    .director
                    .as_ref()
                    .and_then(|d| d.arcs.iter().find(|candidate| &candidate.id == arc))
                    .filter(|def| def.visibility == Visibility::Visible)
                else {
                    return Vec::new();
                };
                ("DIRECTOR_CLOCK", format!("局势推进：{}（{to}/{}）", def.title, def.max_segments))
            }
            Event::KnowledgeUpdated { update } => match update {
                super::director::KnowledgeKind::ActorSpotted { actor, location } => {
                    ("ACTOR_SPOTTED", format!("{}来到了{}", name(world, actor), name(world, location)))
                }
                super::director::KnowledgeKind::ActorLeft { actor, from, to_hint } => {
                    let text = match to_hint.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(hint) => format!("{}离开了{}（{hint}）", name(world, actor), name(world, from)),
                        None => format!("{}离开了{}", name(world, actor), name(world, from)),
                    };
                    ("ACTOR_LEFT", text)
                }
                super::director::KnowledgeKind::ActorMissingFrom { actor, expected_location, trace } => {
                    let text = match trace.as_deref().filter(|s| !s.trim().is_empty()) {
                        Some(hint) => format!("{}已不在{}——现场痕迹：{hint}", name(world, actor), name(world, expected_location)),
                        None => format!("{}已不在{}", name(world, actor), name(world, expected_location)),
                    };
                    ("ACTOR_MISSING", text)
                }
                super::director::KnowledgeKind::ActorRumoredAt { actor, location, source } => {
                    ("RUMOR", format!("听{source}提起：{}似乎去了{}", name(world, actor), name(world, location)))
                }
                super::director::KnowledgeKind::RumorLearned { text, source, .. } => {
                    ("RUMOR", format!("风声（{source}）：{text}"))
                }
            },
            Event::DiceChecked {
                action_summary,
                system,
                dice_expr,
                rng_nonce,
                raw_rolls,
                kept_roll,
                modifiers,
                total,
                target,
                difficulty,
                outcome,
            } => {
                let cmp = if *system == super::modules::DiceSystem::D100Percentile {
                    format!("点数 {total} / 目标 ≤ {target}")
                } else {
                    format!("总计 {total} vs DC {target}")
                };
                let text = format!(
                    "检定「{action_summary}」（{dice_expr} · {}）：{cmp} → {}",
                    difficulty.label(),
                    outcome.label()
                );
                return vec![json!({
                    "kind": "DICE_CHECK",
                    "text": text,
                    "dice": {
                        "actionSummary": action_summary,
                        "system": system,
                        "diceExpr": dice_expr,
                        "rngNonce": rng_nonce,
                        "rawRolls": raw_rolls,
                        "keptRoll": kept_roll,
                        "modifiers": modifiers,
                        "total": total,
                        "target": target,
                        "difficulty": difficulty,
                        "difficultyLabel": difficulty.label(),
                        "outcome": outcome,
                        "outcomeLabel": outcome.label(),
                    }
                })];
            }
            // 情绪与关系不显示数字，只写变化
            Event::NpcMoodChanged { actor, before, after, .. } => {
                return npc::change_lines(&name(world, actor), before, after).into_iter()
                    .map(|text| json!({"kind": "MOOD", "text": text})).collect();
            }
            Event::StatementsWithheld { actor } => ("WITHHELD", format!("{}好像还有话没说", name(world, actor))),
            Event::Arrived { location } => ("ARRIVED", format!("来到{}", name(world, location))),
            Event::SlotChanged { entity, to, .. } if entity == TIME_ENTITY => ("TIME", format!("时间到了：{to}")),
            Event::SlotChanged { entity, slot, to, .. } => ("CHANGED", format!("{}的{slot}：{to}", name(world, entity))),
            Event::SlotObserved { entity, slot, value } => ("OBSERVED", format!("{}的{slot}：{value}", name(world, entity))),
            Event::ContentsSeen { container, items } => ("SEEN", if items.is_empty() {
                format!("{}里没有能拿的东西", name(world, container))
            } else {
                format!("{}里有：{}", name(world, container), items.iter().map(|item| name(world, item)).collect::<Vec<_>>().join("、"))
            }),
            Event::ItemMoved { item, to, .. } => ("ITEM", match to {
                Place::HeldBy(actor) if actor == &world.player => format!("拿到了{}", name(world, item)),
                Place::Gone => format!("{}用掉了", name(world, item)),
                Place::HeldBy(actor) => format!("{}交给了{}", name(world, item), name(world, actor)),
                other => format!("{}放到了{}", name(world, item), place_text(world, other)),
            }),
            Event::MaterialRevealed { material } => {
                return world.materials.iter().find(|m| &m.id == material)
                    .map(|material| json!({"kind": "MATERIAL", "title": material.title, "text": material.content})).into_iter().collect();
            }
            Event::StatementHeard { actor, statement } => {
                return world.statements.iter().find(|s| &s.id == statement)
                    .map(|statement| json!({"kind": "STATEMENT", "speaker": name(world, actor), "text": statement.text})).into_iter().collect();
            }
            Event::ResourceChanged { resource, delta, value } => {
                let label = world
                    .modules
                    .as_ref()
                    .and_then(|m| {
                        m.vital_def(resource)
                            .map(|v| v.label.as_str())
                            .or_else(|| m.currency_def(resource).map(|c| c.name.as_str()))
                    })
                    .unwrap_or(resource.as_str());
                ("RESOURCE", format!("{label} {delta:+}，当前 {value}"))
            }
            Event::Unlocked { location } => ("UNLOCKED", format!("通往{}的路打开了", name(world, location))),
            Event::AttributeChanged { key, delta, value } => {
                let label = world.modules.as_ref().and_then(|m| m.attribute_def(key)).map_or(key.as_str(), |d| d.name.as_str());
                ("ATTRIBUTE", format!("{label} {delta:+}（基础 {value}）"))
            }
            Event::ProgressionChanged { to, .. } => {
                let label = world.modules.as_ref().and_then(|m| m.tier_def(to)).map_or(to.as_str(), |t| t.name.as_str());
                ("PROGRESSION", format!("境界/序列晋升：{label}"))
            }
            Event::AbilityChanged { ability, level } => {
                let label = world.modules.as_ref().and_then(|m| m.ability_def(ability)).map_or(ability.as_str(), |a| a.name.as_str());
                ("ABILITY", format!("习得/提升「{label}」（{level} 级）"))
            }
            Event::StatusTagAdded { tag, .. } => ("STATUS", format!("获得状态：{}", tag.label)),
            Event::StatusTagExpired { label, .. } => ("STATUS_EXPIRED", format!("状态消退：{label}")),
            Event::SheetRowUpserted { sheet, .. } => {
                let Some(def) = world.modules.as_ref().and_then(|m| m.sheet_def(sheet)).filter(|d| d.visibility != Visibility::Hidden) else {
                    return Vec::new();
                };
                ("SHEET", format!("更新了「{}」记录", def.title))
            }
            Event::SheetRowDeleted { sheet, .. } => {
                let Some(def) = world.modules.as_ref().and_then(|m| m.sheet_def(sheet)).filter(|d| d.visibility != Visibility::Hidden) else {
                    return Vec::new();
                };
                ("SHEET", format!("移除了「{}」中的一条记录", def.title))
            }
        };
        vec![json!({"kind": kind, "text": text})]
    }).collect()
}

/// 叙述用的上下文：只有玩家已知的东西
pub(crate) fn known_context(world: &WorldDef, known: &Known, state: &WorldState) -> Value {
    let here = world.entity(&state.location);
    let present = world.entities.iter()
        .filter(|entity| entity.key != world.player && entity.kind != EntityKind::Location
            && entity.kind != EntityKind::Item && state.location_of(world, &entity.key).as_deref() == Some(state.location.as_str()))
        .map(|entity| {
            let slots = entity.slots.keys().filter_map(|slot| known.slots.get(&(entity.key.clone(), slot.clone()))
                .map(|value| {
                    let initial = &entity.slots[slot].initial;
                    // 变过的状态把原来的取值一并给出，旁白才知道哪里不再是描述里的样子
                    if value != initial { json!({"状态": slot, "值": value, "原来": initial}) } else { json!({"状态": slot, "值": value}) }
                })).collect::<Vec<_>>();
            // 状态变过的东西，作者写的描述只是原来的样子（严格读取 known.slots 防止幕后隐藏改动穿帮）
            let changed = entity.slots.iter().any(|(slot, def)| {
                known
                    .slots
                    .get(&(entity.key.clone(), slot.clone()))
                    .is_some_and(|value| value != &def.initial)
            });
            let mut value = json!({"name": entity.name, "kind": entity.kind,
                "role": entity.profile.as_ref().map(|profile| &profile.role), "knownState": slots});
            // 人物此刻的样子（一个词，旁白据此写神态）
            if entity.kind == EntityKind::Actor {
                value["mood"] = json!(npc::mood_word(&state.mood(&entity.key)));
            }
            value[if changed { "descriptionBeforeChanges" } else { "description" }] = json!(entity.description);
            value
        }).collect::<Vec<_>>();
    let items = known.items.iter().filter(|(_, place)| match place {
        Place::HeldBy(actor) => actor == &world.player,
        Place::At(location) => location == &state.location,
        Place::In(fixture) => state.location_of(world, fixture).as_deref() == Some(state.location.as_str()),
        Place::Gone => false,
    }).map(|(item, place)| json!({"name": name(world, item), "at": place_text(world, place),
        "description": world.entity(item).map(|entity| &entity.description)})).collect::<Vec<_>>();
    let materials = world.materials.iter().filter(|m| known.revealed.contains(&m.id))
        .map(|m| json!({"title": m.title, "text": m.content})).collect::<Vec<_>>();
    let heard = world.statements.iter().filter(|s| known.heard.contains(&s.id))
        .map(|s| json!({"speaker": name(world, &s.actor), "text": s.text})).collect::<Vec<_>>();
    let player = world.entity(&world.player);
    let mut ctx = json!({
        // 此刻的时间段（启用时间的世界）
        "time": state.slot(TIME_ENTITY, TIME_SLOT),
        "player": {"name": player.map(|p| &p.name), "description": player.map(|p| &p.description),
            "role": player.and_then(|p| p.profile.as_ref()).map(|profile| &profile.role)},
        "location": {"name": here.map(|l| &l.name), "description": here.map(|l| &l.description)},
        "exits": state.exits(world).iter().map(|key| name(world, key)).collect::<Vec<_>>(),
        // 玩家身上只有这些（空就是两手空空）
        "playerHolding": state.items.iter().filter(|(_, place)| **place == Place::HeldBy(world.player.clone()))
            .map(|(item, _)| name(world, item)).collect::<Vec<_>>(),
        "present": present, "items": items, "resources": state.resources,
        "obtainedMaterials": materials, "heardStatements": heard,
        "visited": known.visited.iter().map(|key| name(world, key)).collect::<Vec<_>>(),
    });
    if let Some(traces) = state.location_traces.get(&state.location).filter(|v| !v.is_empty()) {
        ctx["locationTraces"] = json!(traces);
    }
    if !known.learned_rumors.is_empty() {
        ctx["knownRumors"] = json!(known.learned_rumors);
    }
    ctx
}

/// 玩家此刻的已知层（由全部事件推出）
pub(crate) fn known_now(world: &WorldDef, events: &[Event]) -> Known {
    known_facts(world, events)
}

/// 这一轮旁白用的已知上下文：`heardStatements` 只保留本轮之前听过的旧话，与 `thisTurn.results` 里的新陈述严格分开，防止跨章重背旧话。
pub(crate) fn narrator_context(world: &WorldDef, before_events: &[Event], all_events: &[Event], after: &WorldState) -> Value {
    let known_all = known_now(world, all_events);
    let heard_before = known_now(world, before_events).heard;
    let mut ctx = known_context(world, &known_all, after);
    ctx["heardStatements"] = json!(
        world.statements.iter()
            .filter(|s| heard_before.contains(&s.id))
            .map(|s| json!({"speaker": name(world, &s.actor), "text": s.text}))
            .collect::<Vec<_>>()
    );
    ctx
}

/// 连续 `len` 个字的片段
fn chunks(text: &str, len: usize) -> BTreeSet<String> {
    let chars = text.chars().filter(|c| !c.is_whitespace() && !"，。、；：！？「」“”（）,.;:!?()".contains(*c)).collect::<Vec<_>>();
    chars.windows(len).map(|window| window.iter().collect()).collect()
}

/// 叙述与未公开文本共有的一段；公开文本（名称、描述、已揭示的材料、听过的话）里本来就有的不算
fn shares_chunk(narration: &str, source: &str, public: &BTreeSet<String>, len: usize) -> Option<String> {
    let said = chunks(narration, len);
    chunks(source, len).into_iter().find(|chunk| said.contains(chunk) && !public.contains(chunk))
}

/// 叙述里有“拿着/揣着……某物”：持有动词后 6 个字以内出现这样东西的名字
fn holds(narration: &str, head: &str) -> bool {
    const VERBS: [&str; 9] = ["拿着", "捏着", "揣着", "攥着", "握着", "带着", "提着", "收进", "揣进"];
    VERBS.iter().any(|verb| narration.match_indices(verb).any(|(at, _)| {
        narration[at + verb.len()..].chars().take(6 + head.chars().count()).collect::<String>().contains(head)
    }))
}

/// 叙述与一段文字共有的连续 8 个字（收尾原文被抄进正文）
pub(crate) fn repeats(narration: &str, text: &str) -> Option<String> {
    let said = chunks(narration, 8);
    chunks(text, 8).into_iter().find(|chunk| said.contains(chunk))
}

/// 叙述越界（旁白契约，设计 4.7）：写出还没揭示的材料或没听到的陈述（连续 8 个字相同），
/// 或把身边物件此刻的状态写成另一个取值（「灯座亮着」而灯座是熄的）。返回问题说明。
pub(crate) fn narration_violations(world: &WorldDef, state: &WorldState, narration: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let public = world.entities.iter().flat_map(|e| [e.name.as_str(), e.description.as_str()])
        .chain(world.materials.iter().filter(|m| state.revealed.contains(&m.id)).map(|m| m.content.as_str()))
        .chain(world.statements.iter().filter(|s| state.heard.contains(&s.id)).map(|s| s.text.as_str()))
        .flat_map(|text| chunks(text, 8)).collect::<BTreeSet<_>>();
    for material in world.materials.iter().filter(|m| !state.revealed.contains(&m.id)) {
        if let Some(chunk) = shares_chunk(narration, &material.content, &public, 8) {
            problems.push(format!("写出了还没取得的材料「{}」里的内容（{chunk}）", material.title));
        }
    }
    for statement in world.statements.iter().filter(|s| !state.heard.contains(&s.id)) {
        if let Some(chunk) = shares_chunk(narration, &statement.text, &public, 8) {
            problems.push(format!("写出了{}还没对玩家说过的话（{chunk}）", name(world, &statement.actor)));
        }
    }
    // 把不在身上的东西写成拿着（“你揣着那封信”而信还在袋子里）
    let held = Place::HeldBy(world.player.clone());
    let heads = |entity: &EntityDef| {
        let tail = entity.name.rsplit_once("的").map(|(_, tail)| tail.to_string());
        std::iter::once(entity.name.clone()).chain(entity.aliases.clone()).chain(tail).filter(|head| !head.is_empty()).collect::<Vec<_>>()
    };
    let held_heads = state.items.iter().filter(|(_, place)| **place == held)
        .filter_map(|(item, _)| world.entity(item)).flat_map(heads).collect::<BTreeSet<_>>();
    for (item, _) in state.items.iter().filter(|(_, place)| **place != held && **place != Place::Gone) {
        let Some(entity) = world.entity(item) else { continue };
        for head in heads(entity).into_iter().filter(|head| !held_heads.contains(head)) {
            if holds(narration, &head) {
                problems.push(format!("把{}写成在玩家身上，但玩家没有拿它", entity.name));
                break;
            }
        }
    }
    for entity in world.entities.iter().filter(|e| state.location_of(world, &e.key).as_deref() == Some(state.location.as_str())) {
        for (slot, def) in &entity.slots {
            let Some(current) = state.slot(&entity.key, slot) else { continue };
            for other in def.values.iter().filter(|value| value.as_str() != current && !current.contains(value.as_str())) {
                for subject in std::iter::once(&entity.name).chain(&entity.aliases) {
                    if [format!("{subject}{other}"), format!("{subject}已经{other}"), format!("{subject}已{other}")]
                        .iter().any(|claim| narration.contains(claim.as_str()))
                    {
                        problems.push(format!("把{}的{slot}写成了「{other}」，此刻是「{current}」", entity.name));
                    }
                }
            }
        }
    }
    problems
}

/// 输入理解（第 6 阶段）的场景：此处显示的动作（做了就让当前步骤成立的标为推进）、这里的叫法、
/// 别处的地点（连同玩家认知中在那里的人的名字）与去那里的第一段路
pub(crate) fn input_scene(world: &WorldDef, state: &WorldState, known: &Known, goal: Option<&Condition>) -> Scene {
    let names = |key: &str| world.entity(key).map(|entity| std::iter::once(entity.name.clone()).chain(entity.aliases.clone()).collect::<Vec<_>>())
        .unwrap_or_default();
    let choices = actions_here(world, state).into_iter().filter_map(|shown| {
        let action = world.action(shown["id"].as_str()?)?;
        let advances = shown["available"] == true && goal.is_some_and(|goal| act(world, state, &action.id).is_ok_and(|events| {
            let mut after = state.clone();
            events.iter().for_each(|event| after.apply(event));
            after.holds_condition(world, goal)
        }));
        Some(Choice {
            id: action.id.clone(), label: action.label.clone(), verb: action.verb,
            target: action.target.as_deref().map(names).unwrap_or_default(),
            object: action.object.as_deref().map(names).unwrap_or_default(),
            target_is_place: action.target.as_deref().and_then(|key| world.entity(key)).is_some_and(|entity| entity.kind == EntityKind::Location),
            advances,
        })
    }).collect::<Vec<_>>();
    // 不相邻但走得到的地点：可以一次走过去（设计 4.12），输入「我上灯室去」就是它
    let mut choices = choices;
    let elsewhere = world.entities.iter().filter(|entity| entity.kind == EntityKind::Location && entity.key != state.location).map(|place| {
        let adjacent = choices.iter().find(|choice| choice.verb == Verb::Go && choice.target.first() == Some(&place.name)).map(|choice| choice.id.clone());
        let hop = adjacent.or_else(|| {
            route_to(world, state, &place.key, false)?;
            let go = world.actions.iter().find(|action| action.verb == Verb::Go && action.target.as_deref() == Some(place.key.as_str()))?;
            let advances = goal.is_some_and(|goal| act(world, state, &go.id).is_ok_and(|events| {
                let mut after = state.clone();
                events.iter().for_each(|event| after.apply(event));
                after.holds_condition(world, goal)
            }));
            choices.push(Choice { id: go.id.clone(), label: go.label.clone(), verb: Verb::Go, target: names(&place.key), object: Vec::new(),
                target_is_place: true, advances });
            Some(go.id.clone())
        });
        // 「去找老陈」：仅按玩家已知情报（known.actor_intel）映射，绝不读取动态 state.actors 透视幕后去向
        let residents = world
            .entities
            .iter()
            .filter(|entity| {
                if entity.kind != EntityKind::Actor || entity.key == world.player {
                    return false;
                }
                match known.actor_intel.get(&entity.key) {
                    Some(intel) => {
                        matches!(
                            intel.certainty,
                            super::known::ActorCertainty::Seen | super::known::ActorCertainty::Rumored
                        ) && intel.location == place.key
                    }
                    None => world.director.is_none() && entity.location.as_deref() == Some(place.key.as_str()),
                }
            })
            .flat_map(|entity| names(&entity.key));
        (names(&place.key).into_iter().chain(residents).collect::<Vec<_>>(), hop)
    }).collect();
    let step_look = choices.iter().find(|choice| choice.advances && matches!(choice.verb, Verb::Look | Verb::Search | Verb::Read)).map(|choice| choice.id.clone());
    let here_look = Some(format!("look:{}", state.location)).filter(|id| choices.iter().any(|choice| &choice.id == id));
    let abilities = world
        .modules
        .as_ref()
        .and_then(|m| m.abilities.as_ref())
        .map(|ab| {
            ab.defs
                .iter()
                .filter(|def| state.ability_level(&def.key) >= 1)
                .map(|def| (def.key.clone(), def.name.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Scene { here: names(&state.location), choices, elsewhere, step_look, here_look, abilities }
}

/// 当前章节的进度与收尾
pub(crate) fn chapter_progress(world: &WorldDef, events: &[Event], start: usize, chapter: &Chapter) -> Value {
    let done = steps_done(world, events, start, &chapter.steps);
    if events.len() <= start && !chapter.steps.is_empty() && done > 0 {
        log::warn!(
            "chapter_progress detected pre-satisfied steps at chapter start (chapter_id={}, done={}/{}, start_event={}, total_events={})",
            chapter.id,
            done,
            chapter.steps.len(),
            start,
            events.len()
        );
    }
    let finished = done == chapter.steps.len();
    json!({
        "title": chapter.title, "opening": chapter.opening, "question": chapter.question,
        "steps": chapter.steps.iter().enumerate().map(|(index, step)| json!({"description": step.description, "done": index < done})).collect::<Vec<_>>(),
        "current": (!finished).then_some(done),
        "finished": finished,
        "closing": finished.then(|| json!({"resolution": chapter.resolution, "nextHook": chapter.next_hook,
            "answer": chapter.answer.as_ref().map(|answer| json!({"status": answer.status,
                "values": answer.values.iter().map(|value| json!({"label": value.label, "value": value.value})).collect::<Vec<_>>(),
                "remainingUnknowns": answer.remaining_unknowns}))})),
    })
}

#[cfg(test)]
#[path = "play_tests.rs"]
mod tests;
