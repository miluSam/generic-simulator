//! 条件求值
//!
//! `spec/02` / `spec/05` 的 Rust 实现，完整支持 8 种条件。
//!
//! 所有函数都是纯函数：同样的输入永远得到同样的结果。

use crate::state::{Position, WorldState};
use crate::worlddef::Condition;

/// 条件求值所需的额外上下文
///
/// 有些条件需要知道"谁在听"（`Heard`）或"谁在看"（`Holds`）。
pub struct ConditionContext<'a> {
    /// 玩家 key，用于 `Holds` 判断"是否在玩家手上"
    pub player_key: &'a str,
    /// 当前回合，供时间类条件使用
    pub turn: i64,
}

impl<'a> ConditionContext<'a> {
    pub fn new(player_key: &'a str, turn: i64) -> Self {
        Self { player_key, turn }
    }
}

/// 求值单个条件
pub fn evaluate(state: &WorldState, condition: &Condition, context: &ConditionContext) -> bool {
    match condition {
        Condition::At { location } => state.location_key == *location,

        Condition::Slot {
            entity,
            slot,
            value,
        } => state
            .slots
            .get(&format!("{}|{}", entity, slot))
            .map(|actual| actual == value)
            .unwrap_or(false),

        Condition::Holds { item } => state
            .items
            .get(item)
            .map(|position| matches!(position, Position::HeldBy(key) if key == context.player_key))
            .unwrap_or(false),

        Condition::ItemAt { item, place } => state
            .items
            .get(item)
            .map(|position| position_matches(position, place))
            .unwrap_or(false),

        Condition::Revealed { material } => state.revealed_materials.contains(material),

        Condition::Heard { statement } => {
            // 键是 `listener|statementId`，玩家听到即可
            state
                .heard_statements
                .contains(&format!("{}|{}", context.player_key, statement))
        }

        Condition::Resource { resource, at_least } => {
            state.resources.get(resource).copied().unwrap_or(0) >= *at_least
        }

        Condition::Relation {
            actor,
            measure,
            at_least,
            at_most,
        } => {
            let relation = state.relations.get(actor).copied().unwrap_or_default();
            let value = relation.get(*measure);
            let above = at_least.map(|bound| value >= bound).unwrap_or(true);
            let below = at_most.map(|bound| value <= bound).unwrap_or(true);
            above && below
        }
    }
}

/// 按组合方式求值
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerKind {
    /// 全部满足
    All,
    /// 任一满足
    Any,
    /// 全部不满足
    None,
}

/// 批量求值
///
/// 空条件列表在 `All` 下为真（"没有前置"），在 `Any` 下为假。
pub fn evaluate_all(
    state: &WorldState,
    conditions: &[Condition],
    kind: TriggerKind,
    context: &ConditionContext,
) -> bool {
    match kind {
        TriggerKind::All => conditions
            .iter()
            .all(|condition| evaluate(state, condition, context)),
        TriggerKind::Any => conditions
            .iter()
            .any(|condition| evaluate(state, condition, context)),
        TriggerKind::None => conditions
            .iter()
            .all(|condition| !evaluate(state, condition, context)),
    }
}

/// 位置是否匹配
fn position_matches(actual: &Position, expected: &crate::worlddef::Place) -> bool {
    match (actual, expected) {
        (Position::HeldBy(left), crate::worlddef::Place::HeldBy(right)) => left == right,
        (Position::At(left), crate::worlddef::Place::At(right)) => left == right,
        (Position::In(left), crate::worlddef::Place::In(right)) => left == right,
        (Position::Gone, crate::worlddef::Place::Gone) => true,
        _ => false,
    }
}

/// 构造 slot 的复合键
pub fn slot_key(entity_key: &str, slot_key: &str) -> String {
    format!("{}|{}", entity_key, slot_key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{RelationMeasure, WorldState};

    fn base() -> WorldState {
        let mut state = WorldState::initial("xiaoman", "yard");
        state
            .slots
            .insert("gate|channel".to_string(), "堵着".to_string());
        state
            .items
            .insert("sickle".to_string(), Position::In("toolrack".to_string()));
        state.resources.insert("oil".to_string(), 2);
        state
    }

    fn ctx() -> ConditionContext<'static> {
        ConditionContext::new("xiaoman", 1)
    }

    #[test]
    fn at_matches() {
        let state = base();
        assert!(evaluate(
            &state,
            &Condition::At {
                location: "yard".to_string()
            },
            &ctx()
        ));
        assert!(!evaluate(
            &state,
            &Condition::At {
                location: "sluice".to_string()
            },
            &ctx()
        ));
    }

    #[test]
    fn slot_matches() {
        let state = base();
        assert!(evaluate(
            &state,
            &Condition::Slot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "堵着".to_string()
            },
            &ctx()
        ));
        assert!(!evaluate(
            &state,
            &Condition::Slot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "通了".to_string()
            },
            &ctx()
        ));
    }

    #[test]
    fn holds_checks_player() {
        let mut state = base();
        assert!(!evaluate(
            &state,
            &Condition::Holds {
                item: "sickle".to_string()
            },
            &ctx()
        ));

        state.items.insert(
            "sickle".to_string(),
            Position::HeldBy("xiaoman".to_string()),
        );
        assert!(evaluate(
            &state,
            &Condition::Holds {
                item: "sickle".to_string()
            },
            &ctx()
        ));

        // 别人拿着不算
        state
            .items
            .insert("sickle".to_string(), Position::HeldBy("zhoubo".to_string()));
        assert!(!evaluate(
            &state,
            &Condition::Holds {
                item: "sickle".to_string()
            },
            &ctx()
        ));
    }

    #[test]
    fn item_at_matches_place() {
        let state = base();
        assert!(evaluate(
            &state,
            &Condition::ItemAt {
                item: "sickle".to_string(),
                place: crate::worlddef::Place::In("toolrack".to_string())
            },
            &ctx()
        ));
        assert!(!evaluate(
            &state,
            &Condition::ItemAt {
                item: "sickle".to_string(),
                place: crate::worlddef::Place::At("yard".to_string())
            },
            &ctx()
        ));
    }

    #[test]
    fn revealed_matches() {
        let mut state = base();
        assert!(!evaluate(
            &state,
            &Condition::Revealed {
                material: "ledger".to_string()
            },
            &ctx()
        ));

        state.revealed_materials.insert("ledger".to_string());
        assert!(evaluate(
            &state,
            &Condition::Revealed {
                material: "ledger".to_string()
            },
            &ctx()
        ));
    }

    #[test]
    fn heard_is_per_listener() {
        let mut state = base();
        state.heard_statements.insert("xiaoman|s1".to_string());

        assert!(evaluate(
            &state,
            &Condition::Heard {
                statement: "s1".to_string()
            },
            &ctx()
        ));

        // 换个人听
        let other = ConditionContext::new("zhoubo", 1);
        assert!(!evaluate(
            &state,
            &Condition::Heard {
                statement: "s1".to_string()
            },
            &other
        ));
    }

    #[test]
    fn resource_threshold() {
        let state = base();
        assert!(evaluate(
            &state,
            &Condition::Resource {
                resource: "oil".to_string(),
                at_least: 2
            },
            &ctx()
        ));
        assert!(!evaluate(
            &state,
            &Condition::Resource {
                resource: "oil".to_string(),
                at_least: 3
            },
            &ctx()
        ));
    }

    #[test]
    fn relation_bounds() {
        let mut state = base();
        state.relations.insert(
            "zhoubo".to_string(),
            crate::state::Relation {
                trust: 55,
                ..Default::default()
            },
        );

        assert!(evaluate(
            &state,
            &Condition::Relation {
                actor: "zhoubo".to_string(),
                measure: RelationMeasure::Trust,
                at_least: Some(50),
                at_most: None
            },
            &ctx()
        ));

        assert!(!evaluate(
            &state,
            &Condition::Relation {
                actor: "zhoubo".to_string(),
                measure: RelationMeasure::Trust,
                at_least: Some(60),
                at_most: None
            },
            &ctx()
        ));

        assert!(evaluate(
            &state,
            &Condition::Relation {
                actor: "zhoubo".to_string(),
                measure: RelationMeasure::Trust,
                at_least: Some(50),
                at_most: Some(60)
            },
            &ctx()
        ));
    }

    #[test]
    fn trigger_kinds() {
        let state = base();
        let at_yard = Condition::At {
            location: "yard".to_string(),
        };
        let at_sluice = Condition::At {
            location: "sluice".to_string(),
        };

        assert!(evaluate_all(
            &state,
            std::slice::from_ref(&at_yard),
            TriggerKind::All,
            &ctx()
        ));
        assert!(!evaluate_all(
            &state,
            &[at_yard.clone(), at_sluice.clone()],
            TriggerKind::All,
            &ctx()
        ));
        assert!(evaluate_all(
            &state,
            &[at_yard.clone(), at_sluice.clone()],
            TriggerKind::Any,
            &ctx()
        ));
        assert!(evaluate_all(
            &state,
            &[at_sluice],
            TriggerKind::None,
            &ctx()
        ));
    }

    #[test]
    fn empty_conditions() {
        let state = base();
        assert!(
            evaluate_all(&state, &[], TriggerKind::All, &ctx()),
            "空条件在 All 下为真"
        );
        assert!(
            !evaluate_all(&state, &[], TriggerKind::Any, &ctx()),
            "空条件在 Any 下为假"
        );
    }

    #[test]
    fn slot_key_format() {
        assert_eq!(slot_key("gate", "channel"), "gate|channel");
    }
}
