//! Effect 解释器
//!
//! 把 `worlddef::Effect` 翻译成 `state::Event` 并应用。
//!
//! 设计要点：**不重新实现状态变更逻辑**，每种 Effect 翻译成 state 事件后
//! 交给 `state::apply` 处理——"状态怎么变"只有一处实现。

use crate::state::{apply, Event, Position, RelationMeasure, WorldState};
use crate::worlddef::{Effect, Place, WorldDef};

/// 效果应用上下文
pub struct EffectContext<'a> {
    pub world: &'a WorldDef,
}

/// 一次效果应用的结果
#[derive(Clone, Debug)]
pub struct EffectResult {
    pub state: WorldState,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

/// 把单个 Effect 翻译成 state 事件
///
/// 返回 `None` 表示不产生状态事件（例如推进时间由时钟处理）。
pub fn effect_to_event(
    effect: &Effect,
    state: &WorldState,
    _context: &EffectContext,
) -> Option<Event> {
    match effect {
        Effect::SetSlot {
            entity,
            slot,
            value,
        } => {
            let from = state
                .slots
                .get(&format!("{}|{}", entity, slot))
                .cloned()
                .unwrap_or_default();
            if from == *value {
                return None;
            }
            Some(Event::SlotChanged {
                entity_key: entity.clone(),
                slot_key: slot.clone(),
                from,
                to: value.clone(),
            })
        }

        Effect::MoveItem { item, to } => {
            let from = state.items.get(item).cloned().unwrap_or(Position::Gone);
            Some(Event::ItemMoved {
                item_key: item.clone(),
                from,
                to: to_position(to),
            })
        }

        Effect::MoveActor { actor, to } => Some(Event::Arrived {
            actor_key: actor.clone(),
            location_key: to.clone(),
        }),

        Effect::Reveal { material } => {
            if state.revealed_materials.contains(material) {
                return None;
            }
            Some(Event::MaterialRevealed {
                material_id: material.clone(),
                reader_key: state.player_key.clone(),
            })
        }

        Effect::Unlock { location } => {
            if state.unlocked.contains(location) {
                return None;
            }
            Some(Event::Unlocked {
                location_key: location.clone(),
            })
        }

        Effect::ConsumeResource { resource, amount } => {
            let from = *state.resources.get(resource).unwrap_or(&0);
            let to = (from - amount).max(0);
            if to == from {
                return None;
            }
            Some(Event::ResourceChanged {
                resource_key: resource.clone(),
                from,
                to,
            })
        }

        Effect::RestoreResource { resource, amount } => {
            let from = *state.resources.get(resource).unwrap_or(&0);
            Some(Event::ResourceChanged {
                resource_key: resource.clone(),
                from,
                to: from + amount,
            })
        }

        Effect::ConsumeItem { item } => {
            let from = state.items.get(item).cloned().unwrap_or(Position::Gone);
            if from == Position::Gone {
                return None;
            }
            Some(Event::ItemMoved {
                item_key: item.clone(),
                from,
                to: Position::Gone,
            })
        }

        // 时间由 WorldClock 推进，这里不产生状态事件
        Effect::AdvanceTime { .. } => None,

        Effect::AdjustRelation {
            actor,
            measure,
            amount,
        } => {
            let relation = state.relations.get(actor).copied().unwrap_or_default();
            let from = relation.get(*measure);
            let to = (from + amount).clamp(0, 100);
            if to == from {
                return None;
            }
            Some(Event::NpcMoodChanged {
                actor_key: actor.clone(),
                measure: *measure,
                from,
                to,
            })
        }
    }
}

/// 批量应用效果
///
/// 宽容策略：目标实体不存在时记 warning 并跳过，不中断整个回合。
/// 理由：事件效果可能引用尚未创建的实体，硬失败会让世界卡死。
pub fn apply_effects(
    state: &WorldState,
    effects: &[Effect],
    context: &EffectContext,
) -> EffectResult {
    let mut current = state.clone();
    let mut events = Vec::new();
    let mut warnings = Vec::new();

    for effect in effects {
        if let Some(warning) = check_targets(effect, context) {
            warnings.push(warning);
            continue;
        }

        if let Some(event) = effect_to_event(effect, &current, context) {
            current = apply(&current, &event);
            events.push(event);
        }
    }

    EffectResult {
        state: current,
        events,
        warnings,
    }
}

/// 检查效果引用的实体是否存在
fn check_targets(effect: &Effect, context: &EffectContext) -> Option<String> {
    let world = context.world;

    match effect {
        Effect::SetSlot { entity, .. } => {
            if world.has_entity(entity) {
                None
            } else {
                Some(format!("SET_SLOT 目标实体「{}」不存在", entity))
            }
        }
        Effect::MoveItem { item, .. } => {
            if world.has_entity(item) {
                None
            } else {
                Some(format!("MOVE_ITEM 物品「{}」不存在", item))
            }
        }
        Effect::MoveActor { actor, to } => {
            if !world.has_entity(actor) {
                Some(format!("MOVE_ACTOR 人物「{}」不存在", actor))
            } else if !world.has_entity(to) {
                Some(format!("MOVE_ACTOR 目标地点「{}」不存在", to))
            } else {
                None
            }
        }
        Effect::Unlock { location } => {
            if world.has_entity(location) {
                None
            } else {
                Some(format!("UNLOCK 地点「{}」不存在", location))
            }
        }
        Effect::AdjustRelation { actor, .. } => {
            if world.has_entity(actor) {
                None
            } else {
                Some(format!("ADJUST_RELATION 人物「{}」不存在", actor))
            }
        }
        // 材料表不在 entities 里，不做存在性检查
        Effect::Reveal { .. } => None,
        _ => None,
    }
}

/// worlddef 的 Place → state 的 Position
fn to_position(place: &Place) -> Position {
    match place {
        Place::HeldBy(key) => Position::HeldBy(key.clone()),
        Place::At(key) => Position::At(key.clone()),
        Place::In(key) => Position::In(key.clone()),
        Place::Gone => Position::Gone,
    }
}

/// 供外部使用的常量：默认关系（与 `npc::Mood::default` 一致）
pub const DEFAULT_RELATION: RelationMeasure = RelationMeasure::Trust;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worlddef::build_mill_world;

    fn fresh_state() -> WorldState {
        let mut state = WorldState::initial("xiaoman", "yard");
        state
            .slots
            .insert("gate|channel".to_string(), "堵着".to_string());
        state
            .items
            .insert("sickle".to_string(), Position::In("toolrack".to_string()));
        state.resources.insert("coin".to_string(), 0);
        state
    }

    #[test]
    fn set_slot_becomes_slot_changed() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let event = effect_to_event(
            &Effect::SetSlot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "通了".to_string(),
            },
            &state,
            &context,
        );

        match event {
            Some(Event::SlotChanged { from, to, .. }) => {
                assert_eq!(from, "堵着");
                assert_eq!(to, "通了");
            }
            other => panic!("期望 SlotChanged，实际 {:?}", other),
        }
    }

    #[test]
    fn same_value_produces_no_event() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let event = effect_to_event(
            &Effect::SetSlot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "堵着".to_string(),
            },
            &state,
            &context,
        );
        assert!(event.is_none());
    }

    #[test]
    fn move_item_becomes_item_moved() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let event = effect_to_event(
            &Effect::MoveItem {
                item: "sickle".to_string(),
                to: Place::HeldBy("xiaoman".to_string()),
            },
            &state,
            &context,
        );

        match event {
            Some(Event::ItemMoved { from, to, .. }) => {
                assert_eq!(from, Position::In("toolrack".to_string()));
                assert_eq!(to, Position::HeldBy("xiaoman".to_string()));
            }
            other => panic!("期望 ItemMoved，实际 {:?}", other),
        }
    }

    #[test]
    fn advance_time_produces_nothing() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();
        assert!(effect_to_event(&Effect::AdvanceTime { segments: 1 }, &state, &context).is_none());
    }

    #[test]
    fn adjust_relation_clamped() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let event = effect_to_event(
            &Effect::AdjustRelation {
                actor: "zhoubo".to_string(),
                measure: RelationMeasure::Trust,
                amount: 200,
            },
            &state,
            &context,
        );

        match event {
            Some(Event::NpcMoodChanged { to, .. }) => assert_eq!(to, 100),
            other => panic!("期望 NpcMoodChanged，实际 {:?}", other),
        }
    }

    #[test]
    fn batch_applies_all() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let result = apply_effects(
            &state,
            &[
                Effect::SetSlot {
                    entity: "gate".to_string(),
                    slot: "channel".to_string(),
                    value: "通了".to_string(),
                },
                Effect::RestoreResource {
                    resource: "coin".to_string(),
                    amount: 2,
                },
            ],
            &context,
        );

        assert_eq!(result.events.len(), 2);
        assert_eq!(
            result.state.slots.get("gate|channel").map(String::as_str),
            Some("通了")
        );
        assert_eq!(result.state.resources.get("coin"), Some(&2));
        assert_eq!(result.state.revision, state.revision + 2);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn unknown_entity_warns_but_continues() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();

        let result = apply_effects(
            &state,
            &[
                Effect::SetSlot {
                    entity: "no-such-thing".to_string(),
                    slot: "x".to_string(),
                    value: "y".to_string(),
                },
                Effect::RestoreResource {
                    resource: "coin".to_string(),
                    amount: 1,
                },
            ],
            &context,
        );

        assert_eq!(result.events.len(), 1);
        assert_eq!(result.warnings.len(), 1);
        assert_eq!(result.state.resources.get("coin"), Some(&1));
    }

    #[test]
    fn apply_does_not_mutate_input() {
        let world = build_mill_world();
        let context = EffectContext { world: &world };
        let state = fresh_state();
        let before = state.revision;

        let _ = apply_effects(
            &state,
            &[Effect::RestoreResource {
                resource: "coin".to_string(),
                amount: 5,
            }],
            &context,
        );

        assert_eq!(state.revision, before);
        assert_eq!(state.resources.get("coin"), Some(&0));
    }
}
