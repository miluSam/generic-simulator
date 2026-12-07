//! 世界定义
//!
//! `spec/01-世界定义与共创.md` 的 Rust 实现。
//!
//! 只包含引擎需要的部分：实体、状态槽、动作、效果、条件。
//! 校验逻辑（13 条不变量）在 TS 侧的 `worlddef/validate.ts`，此处未移植。

use std::collections::HashSet;

/// 实体种类
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Location,
    Actor,
    Item,
    Fixture,
}

/// 状态槽定义
#[derive(Clone, Debug)]
pub struct SlotDef {
    pub slot_key: String,
    pub values: Vec<String>,
    pub initial_value: String,
}

/// 实体定义
#[derive(Clone, Debug)]
pub struct EntityDef {
    pub entity_key: String,
    pub kind: EntityKind,
    pub name: String,
    pub location_key: Option<String>,
    pub slots: Vec<SlotDef>,
}

/// 物品位置（与 `state::Position` 同构，这里是定义层的表达）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    HeldBy(String),
    At(String),
    In(String),
    Gone,
}

/// 条件，完整 8 种
#[derive(Clone, Debug)]
pub enum Condition {
    At {
        location: String,
    },
    Slot {
        entity: String,
        slot: String,
        value: String,
    },
    Holds {
        item: String,
    },
    ItemAt {
        item: String,
        place: Place,
    },
    Revealed {
        material: String,
    },
    Heard {
        statement: String,
    },
    Resource {
        resource: String,
        at_least: i32,
    },
    Relation {
        actor: String,
        measure: crate::state::RelationMeasure,
        at_least: Option<i32>,
        at_most: Option<i32>,
    },
}

/// 效果，声明式
///
/// 与 TS 侧 `worlddef/types.ts` 的 `Effect` 一一对应。
#[derive(Clone, Debug)]
pub enum Effect {
    SetSlot {
        entity: String,
        slot: String,
        value: String,
    },
    MoveItem {
        item: String,
        to: Place,
    },
    MoveActor {
        actor: String,
        to: String,
    },
    Reveal {
        material: String,
    },
    Unlock {
        location: String,
    },
    ConsumeResource {
        resource: String,
        amount: i32,
    },
    RestoreResource {
        resource: String,
        amount: i32,
    },
    ConsumeItem {
        item: String,
    },
    AdvanceTime {
        segments: i32,
    },
    AdjustRelation {
        actor: String,
        measure: crate::state::RelationMeasure,
        amount: i32,
    },
}

/// 带条件的效果
#[derive(Clone, Debug)]
pub struct ActionEffect {
    pub effect: Effect,
    pub when: Vec<Condition>,
}

/// 动作定义
#[derive(Clone, Debug)]
pub struct ActionDef {
    pub action_id: String,
    pub label: String,
    pub target_key: Option<String>,
    pub preconditions: Vec<Condition>,
    pub effects: Vec<ActionEffect>,
}

/// 世界定义
#[derive(Clone, Debug)]
pub struct WorldDef {
    pub worldbook_id: i64,
    pub name: String,
    pub player_key: String,
    pub initial_location: String,
    pub entities: Vec<EntityDef>,
    pub actions: Vec<ActionDef>,
}

impl WorldDef {
    /// 按 key 找实体
    pub fn entity(&self, key: &str) -> Option<&EntityDef> {
        self.entities.iter().find(|entity| entity.entity_key == key)
    }

    /// 实体是否存在
    pub fn has_entity(&self, key: &str) -> bool {
        self.entity(key).is_some()
    }

    /// 取实体名，找不到返回 key 本身
    pub fn name_of(&self, key: &str) -> String {
        self.entity(key)
            .map(|entity| entity.name.clone())
            .unwrap_or_else(|| key.to_string())
    }

    /// 按 id 找动作
    pub fn action(&self, action_id: &str) -> Option<&ActionDef> {
        self.actions
            .iter()
            .find(|action| action.action_id == action_id)
    }

    /// 所有实体 key 的集合，供批量校验用
    pub fn entity_keys(&self) -> HashSet<&str> {
        self.entities
            .iter()
            .map(|entity| entity.entity_key.as_str())
            .collect()
    }
}

/// 构造一个最小可用的世界定义（测试与演示用）
///
/// 对应 TS 侧的 `buildMillWorld()`，但只保留引擎需要的最少实体。
pub fn build_mill_world() -> WorldDef {
    let location = |key: &str, name: &str| EntityDef {
        entity_key: key.to_string(),
        kind: EntityKind::Location,
        name: name.to_string(),
        location_key: None,
        slots: Vec::new(),
    };

    let actor = |key: &str, name: &str, at: &str| EntityDef {
        entity_key: key.to_string(),
        kind: EntityKind::Actor,
        name: name.to_string(),
        location_key: Some(at.to_string()),
        slots: Vec::new(),
    };

    let slot = |key: &str, values: &[&str], initial: &str| SlotDef {
        slot_key: key.to_string(),
        values: values.iter().map(|value| value.to_string()).collect(),
        initial_value: initial.to_string(),
    };

    WorldDef {
        worldbook_id: 1,
        name: "河湾磨坊".to_string(),
        player_key: "xiaoman".to_string(),
        initial_location: "yard".to_string(),
        entities: vec![
            location("yard", "磨坊院子"),
            location("millroom", "磨房"),
            location("sluice", "上游闸口"),
            actor("xiaoman", "小满", "yard"),
            actor("zhoubo", "周伯", "millroom"),
            EntityDef {
                entity_key: "gate".to_string(),
                kind: EntityKind::Fixture,
                name: "闸门".to_string(),
                location_key: Some("sluice".to_string()),
                slots: vec![
                    slot("channel", &["堵着", "通了"], "堵着"),
                    slot("position", &["放下", "拉起"], "放下"),
                ],
            },
            EntityDef {
                entity_key: "wheel".to_string(),
                kind: EntityKind::Fixture,
                name: "水轮".to_string(),
                location_key: Some("millroom".to_string()),
                slots: vec![slot("status", &["停着", "转着"], "停着")],
            },
            EntityDef {
                entity_key: "toolrack".to_string(),
                kind: EntityKind::Fixture,
                name: "工具架".to_string(),
                location_key: Some("yard".to_string()),
                slots: Vec::new(),
            },
            EntityDef {
                entity_key: "sickle".to_string(),
                kind: EntityKind::Item,
                name: "柴刀".to_string(),
                location_key: None,
                slots: Vec::new(),
            },
        ],
        actions: vec![
            ActionDef {
                action_id: "take-sickle".to_string(),
                label: "从工具架上取下柴刀".to_string(),
                target_key: Some("sickle".to_string()),
                preconditions: Vec::new(),
                effects: vec![ActionEffect {
                    effect: Effect::MoveItem {
                        item: "sickle".to_string(),
                        to: Place::HeldBy("xiaoman".to_string()),
                    },
                    when: Vec::new(),
                }],
            },
            ActionDef {
                action_id: "clear-branches".to_string(),
                label: "用柴刀砍开堵住闸口的树枝".to_string(),
                target_key: Some("gate".to_string()),
                preconditions: vec![Condition::At {
                    location: "sluice".to_string(),
                }],
                effects: vec![ActionEffect {
                    effect: Effect::SetSlot {
                        entity: "gate".to_string(),
                        slot: "channel".to_string(),
                        value: "通了".to_string(),
                    },
                    when: Vec::new(),
                }],
            },
            ActionDef {
                action_id: "raise-gate".to_string(),
                label: "转动绞盘拉起闸门".to_string(),
                target_key: Some("gate".to_string()),
                preconditions: Vec::new(),
                effects: vec![
                    ActionEffect {
                        effect: Effect::SetSlot {
                            entity: "gate".to_string(),
                            slot: "position".to_string(),
                            value: "拉起".to_string(),
                        },
                        when: Vec::new(),
                    },
                    ActionEffect {
                        effect: Effect::SetSlot {
                            entity: "wheel".to_string(),
                            slot: "status".to_string(),
                            value: "转着".to_string(),
                        },
                        when: vec![Condition::Slot {
                            entity: "gate".to_string(),
                            slot: "channel".to_string(),
                            value: "通了".to_string(),
                        }],
                    },
                ],
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mill_world_has_core_entities() {
        let world = build_mill_world();
        assert!(world.has_entity("xiaoman"));
        assert!(world.has_entity("zhoubo"));
        assert!(world.has_entity("gate"));
        assert!(world.has_entity("sickle"));
        assert_eq!(world.entities.len(), 9);
    }

    #[test]
    fn player_is_actor() {
        let world = build_mill_world();
        let player = world.entity(&world.player_key).expect("玩家应存在");
        assert_eq!(player.kind, EntityKind::Actor);
    }

    #[test]
    fn name_falls_back_to_key() {
        let world = build_mill_world();
        assert_eq!(world.name_of("gate"), "闸门");
        assert_eq!(world.name_of("no-such"), "no-such");
    }

    #[test]
    fn actions_findable() {
        let world = build_mill_world();
        assert!(world.action("take-sickle").is_some());
        assert!(world.action("nope").is_none());
    }

    #[test]
    fn gate_has_two_slots() {
        let world = build_mill_world();
        let gate = world.entity("gate").expect("闸门应存在");
        assert_eq!(gate.slots.len(), 2);
        assert_eq!(gate.slots[0].initial_value, "堵着");
    }
}
