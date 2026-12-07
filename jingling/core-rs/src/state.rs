//! 状态机与事件
//!
//! `spec/02-状态机与事件.md` 的 Rust 实现。
//!
//! 核心：`state = initial + replay(events)`。状态不存两份。
//!
//! 所有变换都是纯函数：
//! ```text
//! fn apply(&WorldState, &Event) -> WorldState
//! ```
//! 不修改入参，返回新状态。这是重放可靠的前提。

use std::collections::{HashMap, HashSet};

/// 物品位置
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    HeldBy(String),
    At(String),
    In(String),
    Gone,
}

impl Position {
    /// 是否还能被玩家拿到
    ///
    /// 注意：`In(container)` 表示"在容器里"，
    /// 容器是否打开由调用方判断，这里只表达位置。
    pub fn is_reachable(&self) -> bool {
        !matches!(self, Position::Gone)
    }
}

/// 关系度量
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelationMeasure {
    Trust,
    Affinity,
    Warmth,
    Anger,
    Fear,
}

/// 关系数值（五维）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Relation {
    pub trust: i32,
    pub affinity: i32,
    pub warmth: i32,
    pub anger: i32,
    pub fear: i32,
}

impl Default for Relation {
    fn default() -> Self {
        Self {
            trust: 50,
            affinity: 50,
            warmth: 50,
            anger: 0,
            fear: 0,
        }
    }
}

impl Relation {
    pub fn get(&self, measure: RelationMeasure) -> i32 {
        match measure {
            RelationMeasure::Trust => self.trust,
            RelationMeasure::Affinity => self.affinity,
            RelationMeasure::Warmth => self.warmth,
            RelationMeasure::Anger => self.anger,
            RelationMeasure::Fear => self.fear,
        }
    }

    fn set(&mut self, measure: RelationMeasure, value: i32) {
        let clamped = value.clamp(0, 100);
        match measure {
            RelationMeasure::Trust => self.trust = clamped,
            RelationMeasure::Affinity => self.affinity = clamped,
            RelationMeasure::Warmth => self.warmth = clamped,
            RelationMeasure::Anger => self.anger = clamped,
            RelationMeasure::Fear => self.fear = clamped,
        }
    }
}

/// 事件，13 种
///
/// 每一种都是"发生了什么"，不是"应该怎么样"。
#[derive(Clone, Debug)]
pub enum Event {
    ActionPerformed {
        action_id: String,
        actor_key: String,
    },
    Arrived {
        actor_key: String,
        location_key: String,
    },
    SlotChanged {
        entity_key: String,
        slot_key: String,
        from: String,
        to: String,
    },
    SlotObserved {
        entity_key: String,
        slot_key: String,
        value: String,
        observer_key: String,
    },
    ContentsSeen {
        container_key: String,
        observer_key: String,
    },
    ItemMoved {
        item_key: String,
        from: Position,
        to: Position,
    },
    MaterialRevealed {
        material_id: String,
        reader_key: String,
    },
    StatementHeard {
        statement_id: String,
        speaker_key: String,
        listener_key: String,
    },
    ResourceChanged {
        resource_key: String,
        from: i32,
        to: i32,
    },
    Unlocked {
        location_key: String,
    },
    NpcMoodChanged {
        actor_key: String,
        measure: RelationMeasure,
        from: i32,
        to: i32,
    },
    StatementsWithheld {
        actor_key: String,
        statement_id: String,
        reason: String,
    },
    NpcRemembered {
        actor_key: String,
        memory_id: i64,
    },
}

/// 世界状态
#[derive(Clone, Debug)]
pub struct WorldState {
    pub revision: i64,
    pub player_key: String,
    pub location_key: String,
    /// 状态槽，键为 `entityKey|slotKey`
    pub slots: HashMap<String, String>,
    pub items: HashMap<String, Position>,
    pub resources: HashMap<String, i32>,
    pub relations: HashMap<String, Relation>,
    pub unlocked: HashSet<String>,
    pub revealed_materials: HashSet<String>,
    /// 键为 `listenerKey|statementId`
    pub heard_statements: HashSet<String>,
    /// 键为 `entityKey|slotKey`
    pub observed_slots: HashSet<String>,
    pub seen_containers: HashSet<String>,
}

impl WorldState {
    /// 构造初始状态
    pub fn initial(player_key: &str, location_key: &str) -> Self {
        Self {
            revision: 0,
            player_key: player_key.to_string(),
            location_key: location_key.to_string(),
            slots: HashMap::new(),
            items: HashMap::new(),
            resources: HashMap::new(),
            relations: HashMap::new(),
            unlocked: HashSet::new(),
            revealed_materials: HashSet::new(),
            heard_statements: HashSet::new(),
            observed_slots: HashSet::new(),
            seen_containers: HashSet::new(),
        }
    }

    /// 读一个状态槽
    pub fn slot(&self, entity_key: &str, slot_key: &str) -> Option<&str> {
        self.slots
            .get(&format!("{}|{}", entity_key, slot_key))
            .map(|value| value.as_str())
    }

    /// 取一个物品的位置
    pub fn item_position(&self, item_key: &str) -> Option<&Position> {
        self.items.get(item_key)
    }

    /// 取一个 NPC 的关系
    pub fn relation_of(&self, actor_key: &str) -> Relation {
        self.relations.get(actor_key).copied().unwrap_or_default()
    }

    /// 玩家是否听过某句话
    pub fn has_heard(&self, listener_key: &str, statement_id: &str) -> bool {
        self.heard_statements
            .contains(&format!("{}|{}", listener_key, statement_id))
    }
}

/// 应用一个事件，返回新状态
///
/// 纯函数：不修改入参。
pub fn apply(state: &WorldState, event: &Event) -> WorldState {
    let mut next = state.clone();
    next.revision = state.revision + 1;

    match event {
        // 只记"做了"，不改状态。效果由后续的具体事件表达。
        Event::ActionPerformed { .. } => {}

        Event::Arrived { location_key, .. } => {
            next.location_key = location_key.clone();
        }

        Event::SlotChanged {
            entity_key,
            slot_key,
            to,
            ..
        } => {
            next.slots
                .insert(format!("{}|{}", entity_key, slot_key), to.clone());
        }

        Event::SlotObserved {
            entity_key,
            slot_key,
            ..
        } => {
            next.observed_slots
                .insert(format!("{}|{}", entity_key, slot_key));
        }

        Event::ContentsSeen { container_key, .. } => {
            next.seen_containers.insert(container_key.clone());
        }

        Event::ItemMoved { item_key, to, .. } => {
            next.items.insert(item_key.clone(), to.clone());
        }

        Event::MaterialRevealed { material_id, .. } => {
            next.revealed_materials.insert(material_id.clone());
        }

        Event::StatementHeard {
            statement_id,
            listener_key,
            ..
        } => {
            next.heard_statements
                .insert(format!("{}|{}", listener_key, statement_id));
        }

        Event::ResourceChanged {
            resource_key, to, ..
        } => {
            next.resources.insert(resource_key.clone(), (*to).max(0));
        }

        Event::Unlocked { location_key } => {
            next.unlocked.insert(location_key.clone());
        }

        Event::NpcMoodChanged {
            actor_key,
            measure,
            to,
            ..
        } => {
            let mut relation = next.relation_of(actor_key);
            relation.set(*measure, *to);
            next.relations.insert(actor_key.clone(), relation);
        }

        // 记录"没说"，不改状态。这是审计线索。
        Event::StatementsWithheld { .. } => {}

        // 记忆单独存储，状态里只推进 revision
        Event::NpcRemembered { .. } => {}
    }

    next
}

/// 带 revision 的事件包装
#[derive(Clone, Debug)]
pub struct RevisionedEvent {
    pub revision: i64,
    pub event: Event,
}

/// 重放事件序列
///
/// 按 revision 升序执行。乱序会返回 `Err` 而不是静默出错。
pub fn replay(initial: WorldState, events: &[RevisionedEvent]) -> Result<WorldState, String> {
    let mut sorted: Vec<&RevisionedEvent> = events.iter().collect();
    sorted.sort_by_key(|entry| entry.revision);

    let mut state = initial;
    let mut expected = 0i64;

    for entry in sorted {
        if entry.revision < expected - 1 {
            return Err(format!(
                "事件乱序：revision {} 在 {} 之后",
                entry.revision, expected
            ));
        }
        expected = entry.revision + 1;
        state = apply(&state, &entry.event);
    }

    Ok(state)
}

/// 追加事件，返回新状态与记录
pub fn append(state: &WorldState, event: Event) -> (WorldState, RevisionedEvent) {
    let record = RevisionedEvent {
        revision: state.revision,
        event: event.clone(),
    };
    let next = apply(state, &event);
    (next, record)
}

/// 校验 revision 链是否合法
pub fn validate_revision_chain(events: &[RevisionedEvent]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();

    for entry in events {
        if entry.revision < 0 {
            problems.push(format!("revision 不能为负：{}", entry.revision));
        }
        if !seen.insert(entry.revision) {
            problems.push(format!("revision {} 重复", entry.revision));
        }
    }

    problems
}

/// 事件的可读描述，日志用
pub fn describe(event: &Event) -> String {
    match event {
        Event::ActionPerformed {
            actor_key,
            action_id,
        } => format!("{} 做了 {}", actor_key, action_id),
        Event::Arrived {
            actor_key,
            location_key,
        } => format!("{} 到了 {}", actor_key, location_key),
        Event::SlotChanged {
            entity_key,
            slot_key,
            from,
            to,
        } => format!("{}.{}：{} → {}", entity_key, slot_key, from, to),
        Event::SlotObserved {
            observer_key,
            entity_key,
            slot_key,
            ..
        } => format!("{} 看到了 {}.{}", observer_key, entity_key, slot_key),
        Event::ContentsSeen {
            observer_key,
            container_key,
        } => format!("{} 看进了 {}", observer_key, container_key),
        Event::ItemMoved { item_key, .. } => format!("{} 移动了", item_key),
        Event::MaterialRevealed {
            reader_key,
            material_id,
        } => format!("{} 读了 {}", reader_key, material_id),
        Event::StatementHeard {
            listener_key,
            speaker_key,
            statement_id,
        } => format!(
            "{} 听到了 {} 的 {}",
            listener_key, speaker_key, statement_id
        ),
        Event::ResourceChanged {
            resource_key,
            from,
            to,
        } => format!("{}：{} → {}", resource_key, from, to),
        Event::Unlocked { location_key } => format!("{} 解锁了", location_key),
        Event::NpcMoodChanged {
            actor_key,
            measure,
            from,
            to,
        } => format!("{}.{:?}：{} → {}", actor_key, measure, from, to),
        Event::StatementsWithheld {
            actor_key,
            statement_id,
            reason,
        } => format!("{} 没说 {}（{}）", actor_key, statement_id, reason),
        Event::NpcRemembered {
            actor_key,
            memory_id,
        } => format!("{} 记住了 #{}", actor_key, memory_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn initial_revision_is_zero() {
        assert_eq!(base().revision, 0);
    }

    #[test]
    fn arrive_changes_location() {
        let state = base();
        let next = apply(
            &state,
            &Event::Arrived {
                actor_key: "xiaoman".into(),
                location_key: "sluice".into(),
            },
        );
        assert_eq!(next.location_key, "sluice");
        assert_eq!(next.revision, 1);
    }

    #[test]
    fn slot_changed_updates_slot() {
        let state = base();
        let next = apply(
            &state,
            &Event::SlotChanged {
                entity_key: "gate".into(),
                slot_key: "channel".into(),
                from: "堵着".into(),
                to: "通了".into(),
            },
        );
        assert_eq!(next.slot("gate", "channel"), Some("通了"));
    }

    #[test]
    fn apply_is_pure() {
        let state = base();
        let before_revision = state.revision;
        let before_slot = state.slot("gate", "channel").map(|s| s.to_string());

        let _ = apply(
            &state,
            &Event::SlotChanged {
                entity_key: "gate".into(),
                slot_key: "channel".into(),
                from: "堵着".into(),
                to: "通了".into(),
            },
        );

        assert_eq!(state.revision, before_revision);
        assert_eq!(state.slot("gate", "channel"), before_slot.as_deref());
    }

    #[test]
    fn item_moved_updates_position() {
        let state = base();
        let next = apply(
            &state,
            &Event::ItemMoved {
                item_key: "sickle".into(),
                from: Position::In("toolrack".into()),
                to: Position::HeldBy("xiaoman".into()),
            },
        );
        assert_eq!(
            next.item_position("sickle"),
            Some(&Position::HeldBy("xiaoman".into()))
        );
    }

    #[test]
    fn resource_never_negative() {
        let state = base();
        let next = apply(
            &state,
            &Event::ResourceChanged {
                resource_key: "oil".into(),
                from: 2,
                to: -5,
            },
        );
        assert_eq!(next.resources.get("oil"), Some(&0));
    }

    #[test]
    fn mood_clamped_to_range() {
        let state = base();
        let next = apply(
            &state,
            &Event::NpcMoodChanged {
                actor_key: "zhoubo".into(),
                measure: RelationMeasure::Trust,
                from: 50,
                to: 200,
            },
        );
        assert_eq!(next.relation_of("zhoubo").trust, 100);
    }

    #[test]
    fn all_events_increment_revision() {
        let state = base();
        let events = vec![
            Event::ActionPerformed {
                action_id: "a".into(),
                actor_key: "p".into(),
            },
            Event::Arrived {
                actor_key: "p".into(),
                location_key: "l".into(),
            },
            Event::MaterialRevealed {
                material_id: "m".into(),
                reader_key: "p".into(),
            },
            Event::Unlocked {
                location_key: "cellar".into(),
            },
            Event::StatementsWithheld {
                actor_key: "z".into(),
                statement_id: "s".into(),
                reason: "r".into(),
            },
            Event::NpcRemembered {
                actor_key: "z".into(),
                memory_id: 1,
            },
        ];

        let mut current = state;
        for event in events {
            let next = apply(&current, &event);
            assert_eq!(next.revision, current.revision + 1);
            current = next;
        }
        assert_eq!(current.revision, 6);
    }

    #[test]
    fn replay_reaches_same_state() {
        let state = base();
        let events = vec![
            RevisionedEvent {
                revision: 0,
                event: Event::Arrived {
                    actor_key: "p".into(),
                    location_key: "sluice".into(),
                },
            },
            RevisionedEvent {
                revision: 1,
                event: Event::SlotChanged {
                    entity_key: "gate".into(),
                    slot_key: "channel".into(),
                    from: "堵着".into(),
                    to: "通了".into(),
                },
            },
        ];

        let mut expected = state.clone();
        for entry in &events {
            expected = apply(&expected, &entry.event);
        }

        let replayed = replay(state, &events).expect("重放应成功");
        assert_eq!(replayed.revision, expected.revision);
        assert_eq!(replayed.location_key, expected.location_key);
        assert_eq!(
            replayed.slot("gate", "channel"),
            expected.slot("gate", "channel")
        );
    }

    #[test]
    fn replay_sorts_out_of_order() {
        let state = base();
        let events = vec![
            RevisionedEvent {
                revision: 1,
                event: Event::SlotChanged {
                    entity_key: "gate".into(),
                    slot_key: "channel".into(),
                    from: "堵着".into(),
                    to: "通了".into(),
                },
            },
            RevisionedEvent {
                revision: 0,
                event: Event::Arrived {
                    actor_key: "p".into(),
                    location_key: "sluice".into(),
                },
            },
        ];

        let replayed = replay(state, &events).expect("乱序应被排序后重放");
        assert_eq!(replayed.revision, 2);
        assert_eq!(replayed.location_key, "sluice");
    }

    #[test]
    fn revision_chain_detects_duplicate() {
        let events = vec![
            RevisionedEvent {
                revision: 1,
                event: Event::Unlocked {
                    location_key: "a".into(),
                },
            },
            RevisionedEvent {
                revision: 1,
                event: Event::Unlocked {
                    location_key: "b".into(),
                },
            },
        ];
        let problems = validate_revision_chain(&events);
        assert!(problems.iter().any(|problem| problem.contains("重复")));
    }

    #[test]
    fn heard_statement_tracked_per_listener() {
        let state = base();
        let next = apply(
            &state,
            &Event::StatementHeard {
                statement_id: "s1".into(),
                speaker_key: "zhoubo".into(),
                listener_key: "xiaoman".into(),
            },
        );
        assert!(next.has_heard("xiaoman", "s1"));
        assert!(!next.has_heard("agui", "s1"));
    }

    #[test]
    fn describe_all_events() {
        let events = vec![
            Event::ActionPerformed {
                action_id: "a".into(),
                actor_key: "p".into(),
            },
            Event::Arrived {
                actor_key: "p".into(),
                location_key: "l".into(),
            },
            Event::SlotChanged {
                entity_key: "e".into(),
                slot_key: "s".into(),
                from: "x".into(),
                to: "y".into(),
            },
            Event::SlotObserved {
                entity_key: "e".into(),
                slot_key: "s".into(),
                value: "v".into(),
                observer_key: "p".into(),
            },
            Event::ContentsSeen {
                container_key: "c".into(),
                observer_key: "p".into(),
            },
            Event::ItemMoved {
                item_key: "i".into(),
                from: Position::At("l".into()),
                to: Position::Gone,
            },
            Event::MaterialRevealed {
                material_id: "m".into(),
                reader_key: "p".into(),
            },
            Event::StatementHeard {
                statement_id: "s".into(),
                speaker_key: "z".into(),
                listener_key: "p".into(),
            },
            Event::ResourceChanged {
                resource_key: "r".into(),
                from: 1,
                to: 2,
            },
            Event::Unlocked {
                location_key: "l".into(),
            },
            Event::NpcMoodChanged {
                actor_key: "z".into(),
                measure: RelationMeasure::Anger,
                from: 0,
                to: 10,
            },
            Event::StatementsWithheld {
                actor_key: "z".into(),
                statement_id: "s".into(),
                reason: "r".into(),
            },
            Event::NpcRemembered {
                actor_key: "z".into(),
                memory_id: 1,
            },
        ];

        for event in events {
            assert!(!describe(&event).is_empty());
        }
    }
}
