//! 玩家已知（设计 4.6）：由事件按顺序推出，不另存。叙述、续章开场与核验的「已知事实」只用这里，
//! 未揭示的材料与看不到的状态根本不进上下文。
//!
//! - 到过的地点；在场时看得到的状态（VISIBLE）与那里摆着的物品，离开后记着最后看到的样子；
//! - 看过才知道的状态（ON_LOOK）在看过之后；只能经材料得知的（HIDDEN）只有自己改过才知道；
//! - 自己的动作造成的变化都知道；取得的材料、听到的陈述（仍是「某人说」）。
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::director::KnowledgeKind;
use super::engine::slot_map_serde;
use super::{EntityKind, Event, Place, Visibility, WorldDef, WorldState};

/// 玩家对某非玩家人物当前位置的把握程度。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ActorCertainty {
    /// 亲眼见过且尚无反证
    Seen,
    /// 经传闻或他人转述得知
    Rumored,
    /// 亲临预期地点扑空或亲眼目击其离去，去向待查
    Missing,
}

/// 玩家已知的单个 NPC 位置情报（绝不直接暴露 WorldState.actors 真相）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActorIntel {
    pub location: String,
    pub certainty: ActorCertainty,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_trace: Option<String>,
}

/// 玩家已知的一条局势传闻。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LearnedRumor {
    pub arc: String,
    pub at_segment: i64,
    pub text: String,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Known {
    pub visited: BTreeSet<String>,
    #[serde(with = "slot_map_serde")]
    pub slots: BTreeMap<(String, String), String>,
    pub items: BTreeMap<String, Place>,
    pub revealed: BTreeSet<String>,
    pub heard: BTreeSet<String>,
    /// 玩家已可见的自定义扩展表 key 集合（HIDDEN 表未揭示前绝不暴露）
    pub visible_sheets: BTreeSet<String>,
    /// 玩家对各非玩家人物所在位置的已知情报
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actor_intel: BTreeMap<String, ActorIntel>,
    /// 玩家已听闻的局势风声
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learned_rumors: Vec<LearnedRumor>,
    /// 玩家已感知的局势钟段数（公开钟实时同步，暗线钟仅随传闻刷新）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub visible_arcs: BTreeMap<String, i64>,
}

pub(crate) fn initial_known(world: &WorldDef, initial_state: &WorldState) -> Known {
    let mut known = Known::default();
    look_around(world, initial_state, &mut known);
    known
}

/// 单步推进玩家已知层（供 `known_facts` 全量重放与 `checkpoint` 增量尾部重放共用）。
pub(crate) fn step_known(world: &WorldDef, state_after: &WorldState, known: &mut Known, event: &Event) {
    match event {
        Event::Arrived { .. } => {}
        Event::SlotChanged { entity, slot, to, .. } | Event::SlotObserved { entity, slot, value: to } => {
            known.slots.insert((entity.clone(), slot.clone()), to.clone());
        }
        Event::ContentsSeen { container, items } => {
            let place = match world.entity(container).map(|entity| entity.kind) {
                Some(EntityKind::Fixture) => Place::In(container.clone()),
                _ => Place::At(container.clone()),
            };
            // 看过之后没看到的物品，不再记在这里
            known.items.retain(|_, known_place| known_place != &place);
            for item in items {
                known.items.insert(item.clone(), place.clone());
            }
        }
        Event::ItemMoved { item, to, .. } => {
            known.items.insert(item.clone(), to.clone());
        }
        Event::MaterialRevealed { material } => {
            known.revealed.insert(material.clone());
        }
        Event::StatementHeard { statement, .. } => {
            known.heard.insert(statement.clone());
        }
        Event::SheetRowUpserted { sheet, .. } => {
            if world
                .modules
                .as_ref()
                .and_then(|m| m.sheet_def(sheet))
                .is_some_and(|def| def.visibility != Visibility::Hidden)
            {
                known.visible_sheets.insert(sheet.clone());
            }
        }
        Event::OffscreenActorMoved { actor, from, trace_at_origin, .. } => {
            // 仅当玩家恰好身处离开现场时更新为已离去，绝不记录目的地 `to`；异地移动完全静默
            if from == &state_after.location {
                let from_name = world
                    .entity(from)
                    .map_or_else(|| from.clone(), |entity| entity.name.clone());
                known.actor_intel.insert(
                    actor.clone(),
                    ActorIntel {
                        location: from.clone(),
                        certainty: ActorCertainty::Missing,
                        hint: Some(format!("刚离开{from_name}")),
                        missing_trace: trace_at_origin.clone(),
                    },
                );
            }
        }
        Event::DirectorArcAdvanced { arc, to, .. } => {
            let is_public = world
                .director
                .as_ref()
                .and_then(|d| d.arcs.iter().find(|candidate| &candidate.id == arc))
                .is_some_and(|def| def.visibility == Visibility::Visible);
            if is_public {
                known.visible_arcs.insert(arc.clone(), *to);
            }
        }
        Event::KnowledgeUpdated { update } => match update {
            KnowledgeKind::ActorSpotted { actor, location } => {
                known.actor_intel.insert(
                    actor.clone(),
                    ActorIntel {
                        location: location.clone(),
                        certainty: ActorCertainty::Seen,
                        hint: None,
                        missing_trace: None,
                    },
                );
            }
            KnowledgeKind::ActorLeft { actor, from, to_hint } => {
                known.actor_intel.insert(
                    actor.clone(),
                    ActorIntel {
                        location: from.clone(),
                        certainty: ActorCertainty::Missing,
                        hint: to_hint.clone().or_else(|| Some("刚离开此地".into())),
                        missing_trace: state_after
                            .location_traces
                            .get(from)
                            .and_then(|traces| traces.last())
                            .cloned(),
                    },
                );
            }
            KnowledgeKind::ActorMissingFrom { actor, expected_location, trace } => {
                known.actor_intel.insert(
                    actor.clone(),
                    ActorIntel {
                        location: expected_location.clone(),
                        certainty: ActorCertainty::Missing,
                        hint: None,
                        missing_trace: trace.clone(),
                    },
                );
            }
            KnowledgeKind::ActorRumoredAt { actor, location, source } => {
                let physically_here =
                    state_after.location_of(world, actor).as_deref() == Some(state_after.location.as_str());
                if !physically_here {
                    known.actor_intel.insert(
                        actor.clone(),
                        ActorIntel {
                            location: location.clone(),
                            certainty: ActorCertainty::Rumored,
                            hint: Some(format!("听{source}提起")),
                            missing_trace: None,
                        },
                    );
                }
            }
            KnowledgeKind::RumorLearned { arc, at_segment, text, source } => {
                let exists = known
                    .learned_rumors
                    .iter()
                    .any(|r| r.arc == *arc && r.at_segment == *at_segment && r.text == *text);
                if !exists {
                    known.learned_rumors.push(LearnedRumor {
                        arc: arc.clone(),
                        at_segment: *at_segment,
                        text: text.clone(),
                        source: source.clone(),
                    });
                }
                let entry = known.visible_arcs.entry(arc.clone()).or_insert(*at_segment);
                if *at_segment > *entry {
                    *entry = *at_segment;
                }
            }
        },
        Event::ResourceChanged { .. } | Event::Unlocked { .. } | Event::ActionPerformed { .. }
        | Event::NpcMoodChanged { .. } | Event::StatementsWithheld { .. } | Event::NpcRemembered { .. }
        | Event::AttributeChanged { .. } | Event::ProgressionChanged { .. } | Event::AbilityChanged { .. }
        | Event::StatusTagAdded { .. } | Event::StatusTagTicked { .. } | Event::StatusTagExpired { .. }
        | Event::SheetRowDeleted { .. } | Event::FieldLocked { .. } | Event::FieldUnlocked { .. }
        | Event::DiceChecked { .. } | Event::FreeActionSettled { .. }
        | Event::OffscreenSlotChanged { .. } | Event::OffscreenItemMoved { .. } | Event::DirectorTicked { .. } => {}
    }
    // 每个事件之后都看一眼眼前：在场看得到的东西随时都知道
    look_around(world, state_after, known);
}

/// 玩家刚抵达 `arrived_location` 时，对照进入前的 `known_before.actor_intel` 检查是否扑空；
/// 返回待落库的 `KnowledgeUpdated(ActorMissingFrom)` 事件列表。
pub(crate) fn detect_missing_actors(
    world: &WorldDef,
    state_after: &WorldState,
    known_before: &Known,
    arrived_location: &str,
) -> Vec<Event> {
    let mut events = Vec::new();
    for (actor, intel) in &known_before.actor_intel {
        if intel.location != arrived_location || intel.certainty == ActorCertainty::Missing {
            continue;
        }
        if state_after.location_of(world, actor).as_deref() != Some(arrived_location) {
            let trace = state_after
                .location_traces
                .get(arrived_location)
                .and_then(|traces| traces.last())
                .cloned();
            events.push(Event::KnowledgeUpdated {
                update: KnowledgeKind::ActorMissingFrom {
                    actor: actor.clone(),
                    expected_location: arrived_location.to_string(),
                    trace,
                },
            });
        }
    }
    events
}

pub(crate) fn known_facts(world: &WorldDef, events: &[Event]) -> Known {
    let mut state = WorldState::initial(world);
    let mut known = initial_known(world, &state);
    for event in events {
        state.apply(event);
        step_known(world, &state, &mut known, event);
    }
    known
}

fn look_around(world: &WorldDef, state: &WorldState, known: &mut Known) {
    known.visited.insert(state.location.clone());
    // 双向对齐当前房间地面物品：若之前记忆里放在当前房间的物品已在幕后被移走，重返现场时自动清除陈旧记忆
    let here_place = Place::At(state.location.clone());
    known
        .items
        .retain(|item, place| place != &here_place || state.items.get(item) == Some(&here_place));
    // 对照当前房间内玩家以为仍在场的人物：若已不在现场则标记为 Missing 并带出现场留痕
    let latest_trace = state
        .location_traces
        .get(&state.location)
        .and_then(|traces| traces.last())
        .cloned();
    for (actor, intel) in known.actor_intel.iter_mut() {
        if intel.location == state.location
            && intel.certainty != ActorCertainty::Missing
            && state.location_of(world, actor).as_deref() != Some(state.location.as_str())
        {
            intel.certainty = ActorCertainty::Missing;
            if intel.missing_trace.is_none() {
                intel.missing_trace = latest_trace.clone();
            }
        }
    }
    for entity in &world.entities {
        if state.location_of(world, &entity.key).as_deref() != Some(state.location.as_str()) {
            continue;
        }
        if entity.kind == EntityKind::Actor && entity.key != world.player {
            known.actor_intel.insert(
                entity.key.clone(),
                ActorIntel {
                    location: state.location.clone(),
                    certainty: ActorCertainty::Seen,
                    hint: None,
                    missing_trace: None,
                },
            );
        }
        for (slot, def) in &entity.slots {
            if def.visibility == Visibility::Visible {
                if let Some(value) = state.slot(&entity.key, slot) {
                    known.slots.insert((entity.key.clone(), slot.clone()), value.to_string());
                }
            }
        }
    }
    for (item, place) in &state.items {
        let visible = match place {
            Place::HeldBy(actor) => actor == &world.player,
            Place::At(location) => location == &state.location,
            Place::In(_) | Place::Gone => false,
        };
        if visible {
            known.items.insert(item.clone(), place.clone());
        }
    }
    if let Some(sheets) = world.modules.as_ref().and_then(|m| m.sheets.as_ref()) {
        for def in &sheets.defs {
            if def.visibility == Visibility::Visible {
                known.visible_sheets.insert(def.key.clone());
            }
        }
    }
    if let Some(director) = &world.director {
        for arc in &director.arcs {
            if arc.visibility == Visibility::Visible {
                let current = state.arcs.get(&arc.id).copied().unwrap_or(arc.initial_segments);
                known.visible_arcs.insert(arc.id.clone(), current);
            }
        }
    }
}
