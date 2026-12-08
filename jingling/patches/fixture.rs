//! 项目类型的最小复刻（编译验证用）
//!
//! 这个模块**不是补丁的一部分**，只是让补丁能在等价环境下编译和测试。
//!
//! 每个类型都照抄项目 `services/world_model/mod.rs` 的真实签名：
//! - `WorldState` 的字段顺序、`BTreeMap` / `BTreeSet` 的选择
//! - `Event` 的 13 个变体
//! - `Condition` 的 8 个变体
//! - `Step` 的字段
//!
//! **合并到项目时不要带这个文件。**

use std::collections::{BTreeMap, BTreeSet};

// ════════════════════════════════════════════════════════════
// Place / EntityKind / Verb
// ════════════════════════════════════════════════════════════

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    HeldBy(String),
    At(String),
    In(String),
    Gone,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntityKind {
    #[default]
    Location,
    Actor,
    Item,
    Fixture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Go,
    Look,
    Search,
    Read,
    Talk,
    Use,
    Operate,
    Take,
    Put,
    Give,
    Rest,
    Wait,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    OnLook,
    Hidden,
}

// ════════════════════════════════════════════════════════════
// Condition（8 个变体，与项目一致）
// ════════════════════════════════════════════════════════════

#[derive(Clone, Debug, PartialEq, Eq)]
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
        at_least: i64,
    },
    Relation {
        actor: String,
        measure: String,
        at_least: Option<i32>,
        at_most: Option<i32>,
    },
}

// ════════════════════════════════════════════════════════════
// Mood / EffectKind / ActionDef / Step / Chapter
// ════════════════════════════════════════════════════════════

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mood {
    pub anger: i32,
    pub fear: i32,
    pub warmth: i32,
    pub trust: i32,
    pub affinity: i32,
}

#[derive(Clone, Debug)]
pub enum EffectKind {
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
        amount: i64,
    },
    RestoreResource {
        resource: String,
        amount: i64,
    },
    ConsumeItem {
        item: String,
    },
    AdvanceTime {
        segments: i64,
    },
    AdjustRelation {
        actor: String,
        measure: String,
        amount: i32,
    },
}

#[derive(Clone, Debug)]
pub struct Step {
    pub key: String,
    pub description: String,
    pub goal: Condition,
}

#[derive(Clone, Debug)]
pub struct Chapter {
    pub title: String,
    pub opening: String,
    pub question: String,
    pub steps: Vec<Step>,
    pub resolution: String,
    pub next_hook: String,
}

// ════════════════════════════════════════════════════════════
// Event（13 个变体，与项目一致）
// ════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub enum Event {
    ActionPerformed {
        action: String,
        verb: Verb,
        target: Option<String>,
    },
    Arrived {
        location: String,
    },
    SlotChanged {
        entity: String,
        slot: String,
        from: String,
        to: String,
    },
    SlotObserved {
        entity: String,
        slot: String,
        value: String,
    },
    ContentsSeen {
        container: String,
        items: Vec<String>,
    },
    ItemMoved {
        item: String,
        from: Place,
        to: Place,
    },
    MaterialRevealed {
        material: String,
    },
    StatementHeard {
        actor: String,
        statement: String,
    },
    ResourceChanged {
        resource: String,
        delta: i64,
        value: i64,
    },
    Unlocked {
        location: String,
    },
    NpcMoodChanged {
        actor: String,
        stimulus: String,
        before: Mood,
        after: Mood,
    },
    StatementsWithheld {
        actor: String,
    },
    NpcRemembered {
        actor: String,
        player_said: String,
        npc_said: String,
        stimulus: String,
    },
}

// ════════════════════════════════════════════════════════════
// WorldState（字段与项目一致）
// ════════════════════════════════════════════════════════════

pub const TIME_ENTITY: &str = "world";
pub const TIME_SLOT: &str = "时间";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldState {
    pub location: String,
    pub slots: BTreeMap<(String, String), String>,
    pub items: BTreeMap<String, Place>,
    pub actors: BTreeMap<String, String>,
    pub revealed: BTreeSet<String>,
    pub heard: BTreeSet<String>,
    pub resources: BTreeMap<String, i64>,
    pub unlocked: BTreeSet<String>,
    pub npcs: BTreeMap<String, Mood>,
}

impl WorldState {
    /// 从世界定义构造初始状态（与项目 `WorldState::initial` 同构）
    pub fn initial(world: &WorldDef) -> Self {
        let mut state = WorldState::default();
        if let Some(entity) = world.entity(&world.player) {
            state.location = entity.location.clone().unwrap_or_default();
        }
        for entity in &world.entities {
            for (slot, def) in &entity.slots {
                state
                    .slots
                    .insert((entity.key.clone(), slot.clone()), def.initial.clone());
            }
            if entity.kind == EntityKind::Actor && entity.key != world.player {
                if let Some(location) = &entity.location {
                    state.actors.insert(entity.key.clone(), location.clone());
                }
            }
        }
        state
    }

    /// 重放（与项目 `WorldState::replay` 同构）
    pub fn replay<'a>(world: &WorldDef, events: impl IntoIterator<Item = &'a Event>) -> Self {
        let mut state = Self::initial(world);
        for event in events {
            state.apply(event);
        }
        state
    }

    /// 应用一个事件（与项目 `WorldState::apply` 同构）
    pub fn apply(&mut self, event: &Event) {
        match event {
            Event::Arrived { location } => self.location = location.clone(),
            Event::SlotChanged {
                entity, slot, to, ..
            } => {
                self.slots
                    .insert((entity.clone(), slot.clone()), to.clone());
            }
            Event::ItemMoved { item, to, .. } => {
                self.items.insert(item.clone(), to.clone());
            }
            Event::MaterialRevealed { material } => {
                self.revealed.insert(material.clone());
            }
            Event::StatementHeard { statement, .. } => {
                self.heard.insert(statement.clone());
            }
            Event::ResourceChanged {
                resource, value, ..
            } => {
                self.resources.insert(resource.clone(), *value);
            }
            Event::Unlocked { location } => {
                self.unlocked.insert(location.clone());
            }
            Event::NpcMoodChanged { actor, after, .. } => {
                self.npcs.insert(actor.clone(), *after);
            }
            Event::ActionPerformed { .. }
            | Event::SlotObserved { .. }
            | Event::ContentsSeen { .. }
            | Event::StatementsWithheld { .. }
            | Event::NpcRemembered { .. } => {}
        }
    }

    pub fn slot(&self, entity: &str, slot: &str) -> Option<&str> {
        self.slots
            .get(&(entity.to_string(), slot.to_string()))
            .map(String::as_str)
    }

    pub fn holds(&self, world: &WorldDef, item: &str) -> bool {
        self.items.get(item) == Some(&Place::HeldBy(world.player.clone()))
    }

    /// 条件求值（与项目 `holds_condition` 同构）
    pub fn holds_condition(&self, world: &WorldDef, condition: &Condition) -> bool {
        match condition {
            Condition::At { location } => &self.location == location,
            Condition::Slot {
                entity,
                slot,
                value,
            } => self.slot(entity, slot) == Some(value.as_str()),
            Condition::Holds { item } => self.holds(world, item),
            Condition::ItemAt { item, place } => self.items.get(item) == Some(place),
            Condition::Revealed { material } => self.revealed.contains(material),
            Condition::Heard { statement } => self.heard.contains(statement),
            Condition::Resource { resource, at_least } => {
                self.resources.get(resource).copied().unwrap_or(0) >= *at_least
            }
            Condition::Relation {
                actor,
                at_least,
                at_most,
                ..
            } => {
                let mood = self.npcs.get(actor).copied().unwrap_or_default();
                let value = mood.trust;
                let above = at_least.map(|bound| value >= bound).unwrap_or(true);
                let below = at_most.map(|bound| value <= bound).unwrap_or(true);
                above && below
            }
        }
    }
}

// ════════════════════════════════════════════════════════════
// WorldDef（最小版）
// ════════════════════════════════════════════════════════════

#[derive(Clone, Debug, Default)]
pub struct EntityDef {
    pub key: String,
    pub kind: EntityKind,
    pub name: String,
    pub location: Option<String>,
    pub slots: BTreeMap<String, SlotDef>,
}

#[derive(Clone, Debug)]
pub struct SlotDef {
    pub initial: String,
    pub values: Vec<String>,
    pub visibility: Visibility,
}

#[derive(Clone, Debug, Default)]
pub struct WorldDef {
    pub player: String,
    pub entities: Vec<EntityDef>,
    pub actions: Vec<ActionDef>,
}

impl WorldDef {
    pub fn entity(&self, key: &str) -> Option<&EntityDef> {
        self.entities.iter().find(|entity| entity.key == key)
    }

    pub fn action(&self, id: &str) -> Option<&ActionDef> {
        self.actions.iter().find(|action| action.id == id)
    }
}

#[derive(Clone, Debug)]
pub struct ActionDef {
    pub id: String,
    pub label: String,
    pub verb: Verb,
    pub target: Option<String>,
    pub preconditions: Vec<Condition>,
    pub effects: Vec<EffectKind>,
}

// ════════════════════════════════════════════════════════════
// 示例世界（测试用）
// ════════════════════════════════════════════════════════════

/// 河湾磨坊的最小版本
pub fn mill() -> WorldDef {
    fn slot(initial: &str, values: &[&str]) -> SlotDef {
        SlotDef {
            initial: initial.to_string(),
            values: values.iter().map(|value| value.to_string()).collect(),
            visibility: Visibility::Visible,
        }
    }

    let mut gate_slots = BTreeMap::new();
    gate_slots.insert("channel".to_string(), slot("堵着", &["堵着", "通了"]));
    gate_slots.insert("position".to_string(), slot("放下", &["放下", "拉起"]));

    let mut wheel_slots = BTreeMap::new();
    wheel_slots.insert("status".to_string(), slot("停着", &["停着", "转着"]));

    WorldDef {
        player: "xiaoman".to_string(),
        entities: vec![
            EntityDef {
                key: "yard".to_string(),
                kind: EntityKind::Location,
                name: "磨坊院子".to_string(),
                location: None,
                slots: BTreeMap::new(),
            },
            EntityDef {
                key: "sluice".to_string(),
                kind: EntityKind::Location,
                name: "上游闸口".to_string(),
                location: None,
                slots: BTreeMap::new(),
            },
            EntityDef {
                key: "xiaoman".to_string(),
                kind: EntityKind::Actor,
                name: "小满".to_string(),
                location: Some("yard".to_string()),
                slots: BTreeMap::new(),
            },
            EntityDef {
                key: "zhoubo".to_string(),
                kind: EntityKind::Actor,
                name: "周伯".to_string(),
                location: Some("yard".to_string()),
                slots: BTreeMap::new(),
            },
            EntityDef {
                key: "gate".to_string(),
                kind: EntityKind::Fixture,
                name: "闸门".to_string(),
                location: Some("sluice".to_string()),
                slots: gate_slots,
            },
            EntityDef {
                key: "wheel".to_string(),
                kind: EntityKind::Fixture,
                name: "水轮".to_string(),
                location: Some("yard".to_string()),
                slots: wheel_slots,
            },
        ],
        actions: vec![],
    }
}
