//! 事件池
//!
//! `spec/13` / `spec/14` 的 Rust 实现。
//!
//! 三个入口，对应三种触发源：
//!   `select_by_condition` —— 条件满足即触发
//!   `select_regional`     —— 地区事件池（按权重抽）
//!   `select_timed`        —— 时间事件池（每 N 回合 / 进入某时段）
//!
//! 三条硬约束：
//!   1. 同一 revision 内同一事件只触发一次
//!   2. 单次最多返回 `limit` 个（默认 2），按优先级截断
//!   3. 抽取使用确定性随机，同种子永远同结果

use crate::conditions::{evaluate_all, ConditionContext, TriggerKind};
use crate::rng::{pick_weighted, DeterministicRng};
use crate::seed::derive;
use crate::state::WorldState;
use crate::worlddef::{Condition, Effect};

/// 事件类别
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventCategory {
    Story,
    Ambient,
    Hazard,
    Encounter,
    Rumor,
    World,
}

impl EventCategory {
    /// 写日志用的字符串
    pub fn as_str(self) -> &'static str {
        match self {
            EventCategory::Story => "STORY",
            EventCategory::Ambient => "AMBIENT",
            EventCategory::Hazard => "HAZARD",
            EventCategory::Encounter => "ENCOUNTER",
            EventCategory::Rumor => "RUMOR",
            EventCategory::World => "WORLD",
        }
    }
}

/// 触发器
#[derive(Clone, Debug)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub conditions: Vec<Condition>,
    /// 条件满足后再按概率决定，0.0..=1.0
    pub chance: Option<f64>,
}

/// 链式后继
#[derive(Clone, Debug)]
pub struct NextEvent {
    pub event_key: String,
    /// 延迟回合数，0 表示同回合立即触发
    pub delay_turns: i64,
    pub conditions: Vec<Condition>,
}

/// 事件定义
#[derive(Clone, Debug)]
pub struct EventDefinition {
    pub event_key: String,
    pub title: String,
    pub category: EventCategory,
    pub trigger: Trigger,
    pub effects: Vec<Effect>,
    pub next_events: Vec<NextEvent>,
    pub once_only: bool,
    pub cooldown_turns: i64,
    pub priority: i32,
    pub enabled: bool,
}

/// 一次触发记录
#[derive(Clone, Debug)]
pub struct FireRecord {
    pub event_key: String,
    pub revision: i64,
    pub turn: i64,
}

/// 地区事件池条目
#[derive(Clone, Debug)]
pub struct RegionPoolEntry {
    pub location_key: String,
    pub event_key: String,
    pub weight: u32,
    pub min_turns: i64,
    pub max_turns: i64,
    pub time_of_day: Option<String>,
}

/// 时间事件池条目
#[derive(Clone, Debug)]
pub struct TimedPoolEntry {
    pub event_key: String,
    /// 每 N 回合触发（与 `on_phase` 二选一）
    pub every_turns: Option<i64>,
    /// 进入某时段触发
    pub on_phase: Option<String>,
    pub weight: u32,
    pub requires_location: Option<String>,
}

/// 事件被选中的结果
#[derive(Clone, Debug)]
pub struct EventSelection {
    pub event_key: String,
    pub title: String,
    pub category: EventCategory,
    pub source: TriggerSource,
    pub seed: u64,
}

/// 触发来源
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerSource {
    Timer,
    Phase,
    Location,
    Condition,
    Chain,
    Threshold,
}

impl TriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TriggerSource::Timer => "TIMER",
            TriggerSource::Phase => "PHASE",
            TriggerSource::Location => "LOCATION",
            TriggerSource::Condition => "CONDITION",
            TriggerSource::Chain => "CHAIN",
            TriggerSource::Threshold => "THRESHOLD",
        }
    }
}

/// 单次推演允许触发的上限
pub const DEFAULT_EVENT_LIMIT: usize = 2;

/// 种子派生上下文
pub struct SeedContext {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub revision: i64,
    pub salt: Option<String>,
}

/// 事件池查询上下文
pub struct PoolQuery<'a> {
    pub definitions: &'a [EventDefinition],
    pub fired: &'a [FireRecord],
    pub state: &'a WorldState,
    pub region_pool: &'a [RegionPoolEntry],
    pub timed_pool: &'a [TimedPoolEntry],
    pub turns_here: i64,
    pub time_of_day: Option<String>,
    pub location_key: String,
    pub turn: i64,
    pub player_key: String,
}

/// 判断某事件是否已经触发过
pub fn has_fired_once(event_key: &str, fired: &[FireRecord]) -> bool {
    fired.iter().any(|record| record.event_key == event_key)
}

/// 判断是否仍在冷却中
pub fn is_in_cooldown(
    definition: &EventDefinition,
    fired: &[FireRecord],
    current_turn: i64,
) -> bool {
    if definition.cooldown_turns <= 0 {
        return false;
    }
    let last = fired
        .iter()
        .filter(|record| record.event_key == definition.event_key)
        .map(|record| record.turn)
        .max();
    match last {
        Some(turn) => current_turn - turn < definition.cooldown_turns,
        None => false,
    }
}

/// 判断事件此刻是否可被考虑（不看条件，只看生命周期）
pub fn is_eligible(definition: &EventDefinition, fired: &[FireRecord], current_turn: i64) -> bool {
    if !definition.enabled {
        return false;
    }
    if definition.once_only && has_fired_once(&definition.event_key, fired) {
        return false;
    }
    !is_in_cooldown(definition, fired, current_turn)
}

/// 条件驱动的事件
pub fn select_by_condition(
    query: &PoolQuery,
    seed_context: &SeedContext,
    limit: usize,
) -> Vec<EventSelection> {
    let context = ConditionContext::new(&query.player_key, query.turn);
    let mut candidates = Vec::new();

    for definition in query.definitions {
        if !is_eligible(definition, query.fired, query.turn) {
            continue;
        }
        // 没有触发条件的事件不参与条件扫描
        if definition.trigger.conditions.is_empty() {
            continue;
        }

        if !evaluate_all(
            query.state,
            &definition.trigger.conditions,
            definition.trigger.kind,
            &context,
        ) {
            continue;
        }

        let seed = derive(
            seed_context.worldbook_id,
            seed_context.branch_id,
            seed_context.revision,
            &format!("condition:{}", definition.event_key),
            seed_context.salt.as_deref(),
        );

        if let Some(chance) = definition.trigger.chance {
            let mut rng = DeterministicRng::new(seed);
            if !rng.chance(chance) {
                continue;
            }
        }

        candidates.push(EventSelection {
            event_key: definition.event_key.clone(),
            title: definition.title.clone(),
            category: definition.category,
            source: TriggerSource::Condition,
            seed,
        });
    }

    rank_and_limit(query.definitions, candidates, limit)
}

/// 地区事件池：按权重抽一个
pub fn select_regional(
    query: &PoolQuery,
    seed_context: &SeedContext,
    location_key: &str,
) -> Option<EventSelection> {
    let eligible: Vec<&RegionPoolEntry> = query
        .region_pool
        .iter()
        .filter(|entry| entry.location_key == location_key)
        .filter(|entry| query.turns_here >= entry.min_turns && query.turns_here <= entry.max_turns)
        .filter(|entry| match &entry.time_of_day {
            Some(required) => query.time_of_day.as_deref() == Some(required.as_str()),
            None => true,
        })
        .filter(|entry| {
            query
                .definitions
                .iter()
                .find(|definition| definition.event_key == entry.event_key)
                .map(|definition| is_eligible(definition, query.fired, query.turn))
                .unwrap_or(false)
        })
        .collect();

    if eligible.is_empty() {
        return None;
    }

    let seed = derive(
        seed_context.worldbook_id,
        seed_context.branch_id,
        seed_context.revision,
        &format!("region:{}", location_key),
        seed_context.salt.as_deref(),
    );

    let weights: Vec<u32> = eligible.iter().map(|entry| entry.weight).collect();
    let mut rng = DeterministicRng::new(seed);
    let index = pick_weighted(&mut rng, &weights)?;
    let picked = eligible.get(index)?;

    let definition = query
        .definitions
        .iter()
        .find(|item| item.event_key == picked.event_key)?;

    Some(EventSelection {
        event_key: definition.event_key.clone(),
        title: definition.title.clone(),
        category: definition.category,
        source: TriggerSource::Location,
        seed,
    })
}

/// 时间事件池
pub fn select_timed(
    query: &PoolQuery,
    seed_context: &SeedContext,
    phase_just_changed: bool,
) -> Option<EventSelection> {
    let eligible: Vec<&TimedPoolEntry> = query
        .timed_pool
        .iter()
        .filter(|entry| match &entry.requires_location {
            Some(required) => required == &query.location_key,
            None => true,
        })
        .filter(|entry| {
            let matches_turn = entry
                .every_turns
                .map(|step| step > 0 && query.turn > 0 && query.turn % step == 0)
                .unwrap_or(false);

            let matches_phase = entry
                .on_phase
                .as_ref()
                .map(|phase| {
                    phase_just_changed && query.time_of_day.as_deref() == Some(phase.as_str())
                })
                .unwrap_or(false);

            matches_turn || matches_phase
        })
        .filter(|entry| {
            query
                .definitions
                .iter()
                .find(|definition| definition.event_key == entry.event_key)
                .map(|definition| is_eligible(definition, query.fired, query.turn))
                .unwrap_or(false)
        })
        .collect();

    if eligible.is_empty() {
        return None;
    }

    let seed = derive(
        seed_context.worldbook_id,
        seed_context.branch_id,
        seed_context.revision,
        &format!(
            "timed:{}:{}",
            query.turn,
            query.time_of_day.as_deref().unwrap_or("none")
        ),
        seed_context.salt.as_deref(),
    );

    let weights: Vec<u32> = eligible.iter().map(|entry| entry.weight).collect();
    let mut rng = DeterministicRng::new(seed);
    let index = pick_weighted(&mut rng, &weights)?;
    let picked = eligible.get(index)?;

    let definition = query
        .definitions
        .iter()
        .find(|item| item.event_key == picked.event_key)?;

    let source = if picked.on_phase.is_some() && phase_just_changed {
        TriggerSource::Phase
    } else {
        TriggerSource::Timer
    };

    Some(EventSelection {
        event_key: definition.event_key.clone(),
        title: definition.title.clone(),
        category: definition.category,
        source,
        seed,
    })
}

/// 链式后继里延迟为 0 的
pub fn immediate_successors(
    definition: &EventDefinition,
    state: &WorldState,
    context: &ConditionContext,
) -> Vec<String> {
    definition
        .next_events
        .iter()
        .filter(|next| next.delay_turns == 0)
        .filter(|next| evaluate_all(state, &next.conditions, TriggerKind::All, context))
        .map(|next| next.event_key.clone())
        .collect()
}

/// 链式深度上限。防止 A→B→A 烧穿。
pub const MAX_CHAIN_DEPTH: usize = 3;

/// 按优先级排序后截断
fn rank_and_limit(
    definitions: &[EventDefinition],
    mut selections: Vec<EventSelection>,
    limit: usize,
) -> Vec<EventSelection> {
    let priority_of = |key: &str| -> i32 {
        definitions
            .iter()
            .find(|definition| definition.event_key == key)
            .map(|definition| definition.priority)
            .unwrap_or(0)
    };

    selections.sort_by(|left, right| {
        let left_priority = priority_of(&left.event_key);
        let right_priority = priority_of(&right.event_key);
        if right_priority != left_priority {
            return right_priority.cmp(&left_priority);
        }
        // 优先级相同时按 key 字典序，保证结果稳定
        left.event_key.cmp(&right.event_key)
    });

    selections.truncate(limit);
    selections
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::WorldState;

    fn definition(key: &str, priority: i32) -> EventDefinition {
        EventDefinition {
            event_key: key.to_string(),
            title: key.to_string(),
            category: EventCategory::Story,
            trigger: Trigger {
                kind: TriggerKind::All,
                conditions: vec![],
                chance: None,
            },
            effects: vec![],
            next_events: vec![],
            once_only: false,
            cooldown_turns: 0,
            priority,
            enabled: true,
        }
    }

    fn state() -> WorldState {
        WorldState::initial("xiaoman", "millroom")
    }

    #[test]
    fn eligible_when_enabled() {
        let event = definition("e1", 50);
        assert!(is_eligible(&event, &[], 0));
    }

    #[test]
    fn disabled_is_not_eligible() {
        let mut event = definition("e1", 50);
        event.enabled = false;
        assert!(!is_eligible(&event, &[], 0));
    }

    #[test]
    fn once_only_respects_history() {
        let mut event = definition("e1", 50);
        event.once_only = true;

        let fired = vec![FireRecord {
            event_key: "e1".to_string(),
            revision: 1,
            turn: 1,
        }];
        assert!(!is_eligible(&event, &fired, 5));
    }

    #[test]
    fn cooldown_blocks() {
        let mut event = definition("e1", 50);
        event.cooldown_turns = 5;

        let fired = vec![FireRecord {
            event_key: "e1".to_string(),
            revision: 1,
            turn: 2,
        }];

        assert!(is_in_cooldown(&event, &fired, 4), "第 4 回合应在冷却中");
        assert!(!is_in_cooldown(&event, &fired, 7), "第 7 回合冷却已过");
    }

    #[test]
    fn priority_truncates() {
        let definitions = vec![definition("low", 10), definition("high", 90)];
        let selections = vec![
            EventSelection {
                event_key: "low".to_string(),
                title: "low".to_string(),
                category: EventCategory::Story,
                source: TriggerSource::Condition,
                seed: 1,
            },
            EventSelection {
                event_key: "high".to_string(),
                title: "high".to_string(),
                category: EventCategory::Story,
                source: TriggerSource::Condition,
                seed: 2,
            },
        ];

        let ranked = rank_and_limit(&definitions, selections, 1);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].event_key, "high");
    }

    #[test]
    fn regional_respects_turn_window() {
        let definitions = vec![definition("coin", 40)];
        let state = state();
        let region_pool = vec![RegionPoolEntry {
            location_key: "millroom".to_string(),
            event_key: "coin".to_string(),
            weight: 100,
            min_turns: 3,
            max_turns: 999,
            time_of_day: None,
        }];

        // 待 1 回合：不到 min_turns，抽不到
        let query = PoolQuery {
            definitions: &definitions,
            fired: &[],
            state: &state,
            region_pool: &region_pool,
            timed_pool: &[],
            turns_here: 1,
            time_of_day: None,
            location_key: "millroom".to_string(),
            turn: 1,
            player_key: "xiaoman".to_string(),
        };
        let seed_context = SeedContext {
            worldbook_id: 1,
            branch_id: 1,
            revision: 1,
            salt: None,
        };
        assert!(select_regional(&query, &seed_context, "millroom").is_none());

        // 待 5 回合：可以抽到
        let query2 = PoolQuery {
            turns_here: 5,
            ..query
        };
        assert!(select_regional(&query2, &seed_context, "millroom").is_some());
    }

    #[test]
    fn regional_respects_time_of_day() {
        let definitions = vec![definition("beasts", 65)];
        let state = state();
        let region_pool = vec![RegionPoolEntry {
            location_key: "forest".to_string(),
            event_key: "beasts".to_string(),
            weight: 100,
            min_turns: 0,
            max_turns: 999,
            time_of_day: Some("夜晚".to_string()),
        }];

        let query = PoolQuery {
            definitions: &definitions,
            fired: &[],
            state: &state,
            region_pool: &region_pool,
            timed_pool: &[],
            turns_here: 1,
            time_of_day: Some("白天".to_string()),
            location_key: "forest".to_string(),
            turn: 1,
            player_key: "xiaoman".to_string(),
        };
        let seed_context = SeedContext {
            worldbook_id: 1,
            branch_id: 1,
            revision: 1,
            salt: None,
        };

        assert!(
            select_regional(&query, &seed_context, "forest").is_none(),
            "白天不该出现夜间事件"
        );

        let query2 = PoolQuery {
            time_of_day: Some("夜晚".to_string()),
            ..query
        };
        assert!(select_regional(&query2, &seed_context, "forest").is_some());
    }

    #[test]
    fn regional_weight_distribution() {
        let definitions = vec![definition("a", 50), definition("b", 50)];
        let state = state();
        let region_pool = vec![
            RegionPoolEntry {
                location_key: "loc".to_string(),
                event_key: "a".to_string(),
                weight: 100,
                min_turns: 0,
                max_turns: 999,
                time_of_day: None,
            },
            RegionPoolEntry {
                location_key: "loc".to_string(),
                event_key: "b".to_string(),
                weight: 100,
                min_turns: 0,
                max_turns: 999,
                time_of_day: None,
            },
        ];

        let mut count_a = 0;
        let mut count_b = 0;

        for revision in 1..=100 {
            let query = PoolQuery {
                definitions: &definitions,
                fired: &[],
                state: &state,
                region_pool: &region_pool,
                timed_pool: &[],
                turns_here: 5,
                time_of_day: None,
                location_key: "loc".to_string(),
                turn: 1,
                player_key: "xiaoman".to_string(),
            };
            let seed_context = SeedContext {
                worldbook_id: 1,
                branch_id: 1,
                revision,
                salt: None,
            };
            match select_regional(&query, &seed_context, "loc") {
                Some(selection) if selection.event_key == "a" => count_a += 1,
                Some(_) => count_b += 1,
                None => {}
            }
        }

        assert!(
            count_a > 20 && count_b > 20,
            "两候选都应被抽到: a={} b={}",
            count_a,
            count_b
        );
    }

    #[test]
    fn timed_every_n_turns() {
        let definitions = vec![definition("timer", 50)];
        let state = state();
        let timed_pool = vec![TimedPoolEntry {
            event_key: "timer".to_string(),
            every_turns: Some(5),
            on_phase: None,
            weight: 100,
            requires_location: None,
        }];

        let seed_context = SeedContext {
            worldbook_id: 1,
            branch_id: 1,
            revision: 1,
            salt: None,
        };

        for turn in [1, 4, 6, 9] {
            let query = PoolQuery {
                definitions: &definitions,
                fired: &[],
                state: &state,
                region_pool: &[],
                timed_pool: &timed_pool,
                turns_here: 1,
                time_of_day: None,
                location_key: "millroom".to_string(),
                turn,
                player_key: "xiaoman".to_string(),
            };
            assert!(
                select_timed(&query, &seed_context, false).is_none(),
                "第 {} 回合不该触发",
                turn
            );
        }

        let query = PoolQuery {
            definitions: &definitions,
            fired: &[],
            state: &state,
            region_pool: &[],
            timed_pool: &timed_pool,
            turns_here: 1,
            time_of_day: None,
            location_key: "millroom".to_string(),
            turn: 5,
            player_key: "xiaoman".to_string(),
        };
        assert!(
            select_timed(&query, &seed_context, false).is_some(),
            "第 5 回合应触发"
        );
    }

    #[test]
    fn immediate_successors_filter_by_delay() {
        let mut event = definition("e1", 50);
        event.next_events = vec![
            NextEvent {
                event_key: "now".to_string(),
                delay_turns: 0,
                conditions: vec![],
            },
            NextEvent {
                event_key: "later".to_string(),
                delay_turns: 3,
                conditions: vec![],
            },
        ];

        let state = state();
        let context = ConditionContext::new("xiaoman", 1);
        let successors = immediate_successors(&event, &state, &context);

        assert_eq!(successors, vec!["now"]);
    }

    #[test]
    fn condition_selection_picks_highest_priority() {
        let mut high = definition("high", 90);
        high.trigger.conditions = vec![Condition::At {
            location: "millroom".to_string(),
        }];
        let mut low = definition("low", 10);
        low.trigger.conditions = vec![Condition::At {
            location: "millroom".to_string(),
        }];

        let definitions = vec![high, low];
        let state = state();
        let query = PoolQuery {
            definitions: &definitions,
            fired: &[],
            state: &state,
            region_pool: &[],
            timed_pool: &[],
            turns_here: 1,
            time_of_day: None,
            location_key: "millroom".to_string(),
            turn: 1,
            player_key: "xiaoman".to_string(),
        };
        let seed_context = SeedContext {
            worldbook_id: 1,
            branch_id: 1,
            revision: 1,
            salt: None,
        };

        let selected = select_by_condition(&query, &seed_context, 1);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].event_key, "high");
    }
}
