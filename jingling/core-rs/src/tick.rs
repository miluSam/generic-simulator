//! 世界推演内核
//!
//! `spec/20 §5.1` 的 Rust 实现。一个回合的完整顺序：
//!
//! ```text
//! ① 时钟推进   ② 压力增长   ③ 阈值触发
//! ④ 事件选择   ⑤ 事件效果   ⑥ 任务推进
//! ```
//!
//! 全部纯函数：同样的输入 + 同样的种子，永远得到同样的结果。

use std::collections::HashMap;

use crate::clock::{advance_clock, ClockConfig, ClockState, ClockTick};
use crate::conditions::ConditionContext;
use crate::effects::{apply_effects, EffectContext};
use crate::event_pool::{
    select_by_condition, select_regional, select_timed, EventCategory, EventDefinition,
    EventSelection, FireRecord, PoolQuery, RegionPoolEntry, SeedContext, TimedPoolEntry,
    DEFAULT_EVENT_LIMIT,
};
use crate::pressure::{apply_relief, crossed_thresholds, forecast, PressureTrack};
use crate::quest_pool::{
    activate_available, evaluate_failure, evaluate_objectives, is_completable, is_deadline_reached,
    QuestDefinition, QuestState, QuestStatus, MAX_ACTIVE_QUESTS,
};
use crate::state::{Event, WorldState};
use crate::worlddef::WorldDef;

/// 世界内容：作者写的定义，推演期间只读
pub struct WorldContent {
    pub clock_config: ClockConfig,
    pub events: Vec<EventDefinition>,
    pub region_pool: Vec<RegionPoolEntry>,
    pub timed_pool: Vec<TimedPoolEntry>,
    pub pressure_tracks: Vec<PressureTrack>,
    pub quests: Vec<QuestDefinition>,
}

/// 世界快照：世界级状态，与 `WorldState` 不重叠
///
/// `WorldState` 管实体（槽位/物品/资源/关系/已知），
/// `WorldSnapshot` 管世界（时钟/压力/任务/已触发）。
#[derive(Clone, Debug)]
pub struct WorldSnapshot {
    pub clock: ClockState,
    pub location_key: String,
    pub turns_here: i64,
    pub pressure: HashMap<String, PressureTrack>,
    pub quests: HashMap<String, QuestState>,
    pub fired: Vec<FireRecord>,
}

impl WorldSnapshot {
    /// 从内容构造初始快照
    pub fn new(content: &WorldContent, location_key: &str) -> Self {
        let pressure = content
            .pressure_tracks
            .iter()
            .map(|track| (track.track_key.clone(), track.clone()))
            .collect();

        let quests = content
            .quests
            .iter()
            .map(|quest| (quest.quest_key.clone(), QuestState::new(&quest.quest_key)))
            .collect();

        Self {
            clock: ClockState::new(),
            location_key: location_key.to_string(),
            turns_here: 0,
            pressure,
            quests,
            fired: Vec::new(),
        }
    }
}

/// 推演参数
pub struct TickOptions {
    pub worldbook_id: i64,
    pub branch_id: i64,
    pub revision: i64,
    pub salt: Option<String>,
    pub forecast_horizon: i64,
}

/// 一个任务的目标推进记录
#[derive(Clone, Debug)]
pub struct ObjectiveProgress {
    pub quest_key: String,
    pub objective_key: String,
    pub description: String,
}

/// 任务失败记录
#[derive(Clone, Debug)]
pub struct QuestFailure {
    pub quest_key: String,
    pub reason: String,
}

/// 单回合推演结果
#[derive(Clone, Debug)]
pub struct TickResult {
    pub snapshot: WorldSnapshot,
    pub state: WorldState,
    pub clock_tick: ClockTick,
    pub triggered_events: Vec<EventSelection>,
    pub state_events: Vec<Event>,
    pub activated_quests: Vec<String>,
    pub objective_progress: Vec<ObjectiveProgress>,
    pub completed_quests: Vec<String>,
    pub failed_quests: Vec<QuestFailure>,
    pub warnings: Vec<String>,
    pub log: Vec<String>,
}

/// 推演一个回合
///
/// 纯函数：不修改任何入参。
pub fn tick_world(
    snapshot: &WorldSnapshot,
    content: &WorldContent,
    world: &WorldDef,
    state: &WorldState,
    options: &TickOptions,
) -> TickResult {
    let mut log = Vec::new();
    let mut warnings = Vec::new();
    let mut state_events = Vec::new();

    let mut next_snapshot = snapshot.clone();
    let mut current_state = state.clone();

    // ── ① 时钟推进 ─────────────────────────────────────────
    let clock_tick = advance_clock(snapshot.clock, &content.clock_config);
    next_snapshot.clock = clock_tick.clock;
    next_snapshot.turns_here += 1;

    log.push(format!(
        "[CLOCK] turn={} day={} phase={}{}{}",
        clock_tick.clock.turn,
        clock_tick.clock.day,
        clock_tick.phase,
        if clock_tick.phase_changed {
            " (跨时段)"
        } else {
            ""
        },
        if clock_tick.day_changed {
            " (跨天)"
        } else {
            ""
        }
    ));

    // ── ② 压力增长 ─────────────────────────────────────────
    for track in content.pressure_tracks.iter() {
        let Some(current) = next_snapshot.pressure.get(&track.track_key).cloned() else {
            continue;
        };

        let Some(change) = crate::pressure::tick(&current, clock_tick.phase_changed) else {
            continue;
        };

        let mut updated = current.clone();
        updated.current_value = change.to_value;
        next_snapshot
            .pressure
            .insert(track.track_key.clone(), updated);

        log.push(format!(
            "[PRESSURE] {} {}→{}/{}",
            track.track_key, change.from_value, change.to_value, change.max_value
        ));

        // ── ③ 阈值触发 ────────────────────────────────────
        let mut threshold_events: Vec<EventSelection> = Vec::new();
        for threshold in crossed_thresholds(track, &change) {
            log.push(format!(
                "[THRESHOLD] {}@{} 跨过",
                track.track_key, threshold.at_value
            ));
            if let Some(event_key) = &threshold.event_key {
                threshold_events.push(EventSelection {
                    event_key: event_key.clone(),
                    title: threshold
                        .message
                        .clone()
                        .unwrap_or_else(|| event_key.clone()),
                    category: EventCategory::World,
                    source: crate::event_pool::TriggerSource::Threshold,
                    seed: 0,
                });
            }
        }

        // 阈值事件直接并入本轮触发列表
        for selection in threshold_events {
            if !next_snapshot
                .fired
                .iter()
                .any(|record| record.event_key == selection.event_key)
            {
                next_snapshot.fired.push(FireRecord {
                    event_key: selection.event_key.clone(),
                    revision: options.revision,
                    turn: clock_tick.clock.turn,
                });
                apply_event_effects(
                    &mut current_state,
                    content,
                    world,
                    &selection,
                    &mut state_events,
                    &mut warnings,
                    &mut log,
                );
            }
        }
    }

    // ── ④ 事件选择 ─────────────────────────────────────────
    let seed_context = SeedContext {
        worldbook_id: options.worldbook_id,
        branch_id: options.branch_id,
        revision: options.revision,
        salt: options.salt.clone(),
    };

    let phase_name = content
        .clock_config
        .phase_name(clock_tick.clock.phase_index)
        .to_string();

    let query = PoolQuery {
        definitions: &content.events,
        fired: &next_snapshot.fired,
        state: &current_state,
        region_pool: &content.region_pool,
        timed_pool: &content.timed_pool,
        turns_here: next_snapshot.turns_here,
        time_of_day: Some(phase_name.clone()),
        location_key: next_snapshot.location_key.clone(),
        turn: clock_tick.clock.turn,
        player_key: current_state.player_key.clone(),
    };

    let mut selected = select_by_condition(&query, &seed_context, DEFAULT_EVENT_LIMIT);

    if let Some(regional) = select_regional(&query, &seed_context, &next_snapshot.location_key) {
        selected.push(regional);
    }
    if let Some(timed) = select_timed(&query, &seed_context, clock_tick.phase_changed) {
        selected.push(timed);
    }

    // 去重后按优先级截断
    let triggered = dedupe_and_limit(&content.events, selected, DEFAULT_EVENT_LIMIT);

    // ── ⑤ 事件效果 ─────────────────────────────────────────
    for selection in &triggered {
        next_snapshot.fired.push(FireRecord {
            event_key: selection.event_key.clone(),
            revision: options.revision,
            turn: clock_tick.clock.turn,
        });
        apply_event_effects(
            &mut current_state,
            content,
            world,
            selection,
            &mut state_events,
            &mut warnings,
            &mut log,
        );
    }

    // ── ⑥ 任务推进 ─────────────────────────────────────────
    let mut activated = Vec::new();
    let mut progress = Vec::new();
    let mut completed = Vec::new();
    let mut failed = Vec::new();

    let active_count = next_snapshot
        .quests
        .values()
        .filter(|state| state.status == QuestStatus::Active)
        .count();

    // 6.1 解锁
    let unlockable = activate_available(
        &content.quests,
        &next_snapshot.quests,
        clock_tick.clock.turn,
        active_count,
        MAX_ACTIVE_QUESTS,
    );
    for quest_key in unlockable {
        if let Some(state) = next_snapshot.quests.get_mut(&quest_key) {
            state.status = QuestStatus::Active;
            state.started_turn = Some(clock_tick.clock.turn);
            activated.push(quest_key.clone());
            log.push(format!("[QUEST] {} 激活", quest_key));
        }
    }

    // 6.2 目标 / 完成 / 失败
    let context = ConditionContext::new(&current_state.player_key, clock_tick.clock.turn);

    for quest in &content.quests {
        let Some(quest_state) = next_snapshot.quests.get(&quest.quest_key).cloned() else {
            continue;
        };
        if quest_state.status != QuestStatus::Active {
            continue;
        }

        // 失败优先
        if let Some(reason) = evaluate_failure(quest, &quest_state, &current_state, &context) {
            if let Some(state) = next_snapshot.quests.get_mut(&quest.quest_key) {
                state.status = QuestStatus::Failed;
                state.finished_turn = Some(clock_tick.clock.turn);
                state.failed_reason = Some(reason.clone());
            }
            failed.push(QuestFailure {
                quest_key: quest.quest_key.clone(),
                reason: reason.clone(),
            });
            log.push(format!("[QUEST] {} 失败：{}", quest.quest_key, reason));
            continue;
        }

        if is_deadline_reached(quest, clock_tick.clock.turn) {
            let reason = "时间到了。".to_string();
            if let Some(state) = next_snapshot.quests.get_mut(&quest.quest_key) {
                state.status = QuestStatus::Failed;
                state.finished_turn = Some(clock_tick.clock.turn);
                state.failed_reason = Some(reason.clone());
            }
            failed.push(QuestFailure {
                quest_key: quest.quest_key.clone(),
                reason,
            });
            log.push(format!("[QUEST] {} 超时", quest.quest_key));
            continue;
        }

        let newly_done = evaluate_objectives(quest, &quest_state, &current_state, &context);
        if newly_done.is_empty() {
            continue;
        }

        let mut updated_state = quest_state.clone();
        for objective in &newly_done {
            updated_state
                .completed_objectives
                .insert(objective.objective_key.clone());
            progress.push(ObjectiveProgress {
                quest_key: quest.quest_key.clone(),
                objective_key: objective.objective_key.clone(),
                description: objective.description.clone(),
            });
            log.push(format!(
                "[OBJECTIVE] {}.{} 完成",
                quest.quest_key, objective.objective_key
            ));
        }

        if is_completable(quest, &updated_state) {
            updated_state.status = QuestStatus::Completed;
            updated_state.finished_turn = Some(clock_tick.clock.turn);
            completed.push(quest.quest_key.clone());
            log.push(format!("[QUEST] {} 完成", quest.quest_key));
        }

        next_snapshot
            .quests
            .insert(quest.quest_key.clone(), updated_state);
    }

    TickResult {
        snapshot: next_snapshot,
        state: current_state,
        clock_tick,
        triggered_events: triggered,
        state_events,
        activated_quests: activated,
        objective_progress: progress,
        completed_quests: completed,
        failed_quests: failed,
        warnings,
        log,
    }
}

/// 应用一个事件的后果
fn apply_event_effects(
    state: &mut WorldState,
    content: &WorldContent,
    world: &WorldDef,
    selection: &EventSelection,
    state_events: &mut Vec<Event>,
    warnings: &mut Vec<String>,
    log: &mut Vec<String>,
) {
    let Some(definition) = content
        .events
        .iter()
        .find(|event| event.event_key == selection.event_key)
    else {
        warnings.push(format!("事件「{}」没有定义", selection.event_key));
        return;
    };

    log.push(format!(
        "[EVENT] {}（{}）来源={}",
        definition.event_key,
        definition.title,
        selection.source.as_str()
    ));

    let context = EffectContext { world };
    let applied = apply_effects(state, &definition.effects, &context);
    *state = applied.state;
    state_events.extend(applied.events);
    warnings.extend(applied.warnings);
}

/// 去重并按优先级截断
fn dedupe_and_limit(
    definitions: &[EventDefinition],
    selections: Vec<EventSelection>,
    limit: usize,
) -> Vec<EventSelection> {
    let mut seen = std::collections::HashSet::new();
    let mut unique = Vec::new();

    for selection in selections {
        if seen.insert(selection.event_key.clone()) {
            unique.push(selection);
        }
    }

    unique.sort_by(|left, right| {
        let left_priority = definitions
            .iter()
            .find(|item| item.event_key == left.event_key)
            .map(|item| item.priority)
            .unwrap_or(0);
        let right_priority = definitions
            .iter()
            .find(|item| item.event_key == right.event_key)
            .map(|item| item.priority)
            .unwrap_or(0);
        if right_priority != left_priority {
            return right_priority.cmp(&left_priority);
        }
        left.event_key.cmp(&right.event_key)
    });

    unique.truncate(limit);
    unique
}

/// 应用一次压制（任务完成 / 事件结束等）
pub fn apply_relief_to_snapshot(
    snapshot: &WorldSnapshot,
    content: &WorldContent,
    delta_by_track: &HashMap<String, i32>,
) -> WorldSnapshot {
    let mut next = snapshot.clone();

    for track in &content.pressure_tracks {
        let Some(delta) = delta_by_track.get(&track.track_key) else {
            continue;
        };
        let Some(current) = next.pressure.get(&track.track_key).cloned() else {
            continue;
        };
        if let Some(change) = apply_relief(&current, *delta) {
            let mut updated = current;
            updated.current_value = change.to_value;
            next.pressure.insert(track.track_key.clone(), updated);
        }
    }

    next
}

/// 生成时间轴预告
pub fn forecast_all(
    snapshot: &WorldSnapshot,
    content: &WorldContent,
    horizon: i64,
) -> Vec<crate::pressure::ForecastEntry> {
    let mut entries = Vec::new();

    for track in &content.pressure_tracks {
        let Some(current) = snapshot.pressure.get(&track.track_key) else {
            continue;
        };
        entries.extend(forecast(current, snapshot.clock.turn, horizon));
    }

    entries.sort_by_key(|entry| entry.due_turn);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conditions::TriggerKind;
    use crate::event_pool::{EventCategory, NextEvent, Trigger};
    use crate::worlddef::{build_mill_world, Effect};

    fn content() -> WorldContent {
        WorldContent {
            clock_config: ClockConfig::default(),
            events: vec![EventDefinition {
                event_key: "lamp-dims".to_string(),
                title: "灯油见底".to_string(),
                category: EventCategory::Ambient,
                trigger: Trigger {
                    kind: TriggerKind::All,
                    conditions: vec![],
                    chance: None,
                },
                effects: vec![Effect::SetSlot {
                    entity: "millroom".to_string(),
                    slot: "light".to_string(),
                    value: "昏暗".to_string(),
                }],
                next_events: vec![NextEvent {
                    event_key: "lamp-out".to_string(),
                    delay_turns: 2,
                    conditions: vec![],
                }],
                once_only: false,
                cooldown_turns: 0,
                priority: 60,
                enabled: true,
            }],
            region_pool: vec![],
            timed_pool: vec![TimedPoolEntry {
                event_key: "lamp-dims".to_string(),
                every_turns: Some(3),
                on_phase: None,
                weight: 100,
                requires_location: None,
            }],
            pressure_tracks: vec![PressureTrack::new("chaos", 10)],
            quests: vec![],
        }
    }

    fn options() -> TickOptions {
        TickOptions {
            worldbook_id: 1,
            branch_id: 1,
            revision: 1,
            salt: None,
            forecast_horizon: 5,
        }
    }

    #[test]
    fn clock_advances() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let snapshot = WorldSnapshot::new(&content, "yard");

        let result = tick_world(&snapshot, &content, &world, &state, &options());
        assert_eq!(result.snapshot.clock.turn, 1);
        assert_eq!(result.snapshot.turns_here, 1);
    }

    #[test]
    fn pressure_grows() {
        let mut content = content();
        content.pressure_tracks[0].rate_per_turn = 2;

        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let snapshot = WorldSnapshot::new(&content, "yard");

        let result = tick_world(&snapshot, &content, &world, &state, &options());
        let chaos = result.snapshot.pressure.get("chaos").expect("应存在");
        assert_eq!(chaos.current_value, 2);
    }

    #[test]
    fn timed_event_fires_on_schedule() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let mut snapshot = WorldSnapshot::new(&content, "yard");

        // 第 3 回合应触发
        for revision in 1..=3 {
            let mut options = options();
            options.revision = revision;
            let result = tick_world(&snapshot, &content, &world, &state, &options);
            snapshot = result.snapshot;

            if revision == 3 {
                assert!(
                    result
                        .triggered_events
                        .iter()
                        .any(|event| event.event_key == "lamp-dims"),
                    "第 3 回合应触发定时事件"
                );
            }
        }
    }

    #[test]
    fn event_effect_changes_state() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let mut snapshot = WorldSnapshot::new(&content, "yard");

        let mut fired_state = state.clone();
        for revision in 1..=3 {
            let mut options = options();
            options.revision = revision;
            let result = tick_world(&snapshot, &content, &world, &fired_state, &options);
            snapshot = result.snapshot;
            fired_state = result.state;
        }

        assert_eq!(
            fired_state.slots.get("millroom|light").map(String::as_str),
            Some("昏暗"),
            "事件效果应改到状态里"
        );
    }

    #[test]
    fn state_events_collected() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let mut snapshot = WorldSnapshot::new(&content, "yard");
        let mut any_event = false;

        for revision in 1..=3 {
            let mut options = options();
            options.revision = revision;
            let result = tick_world(&snapshot, &content, &world, &state, &options);
            snapshot = result.snapshot;
            if !result.state_events.is_empty() {
                any_event = true;
            }
        }

        assert!(any_event, "应产生状态事件");
    }

    #[test]
    fn tick_is_pure() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let snapshot = WorldSnapshot::new(&content, "yard");

        let before_turn = snapshot.clock.turn;
        let before_revision = state.revision;

        let _ = tick_world(&snapshot, &content, &world, &state, &options());

        assert_eq!(snapshot.clock.turn, before_turn);
        assert_eq!(state.revision, before_revision);
    }

    #[test]
    fn fired_records_accumulate() {
        let content = content();
        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let mut snapshot = WorldSnapshot::new(&content, "yard");

        for revision in 1..=3 {
            let mut options = options();
            options.revision = revision;
            let result = tick_world(&snapshot, &content, &world, &state, &options);
            snapshot = result.snapshot;
        }

        assert!(!snapshot.fired.is_empty(), "已触发记录应累积");
    }

    #[test]
    fn quest_activates_when_unlockable() {
        let mut content = content();
        content.quests = vec![QuestDefinition {
            quest_key: "q1".to_string(),
            title: "任务一".to_string(),
            requires: vec![],
            objectives: vec![],
            deadline_turn: None,
            failure_conditions: vec![],
            priority: 50,
        }];

        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let snapshot = WorldSnapshot::new(&content, "yard");

        let result = tick_world(&snapshot, &content, &world, &state, &options());
        assert_eq!(result.activated_quests, vec!["q1"]);
        assert_eq!(
            result.snapshot.quests.get("q1").map(|state| state.status),
            Some(QuestStatus::Active)
        );
    }

    #[test]
    fn relief_lowers_pressure() {
        let mut content = content();
        content.pressure_tracks[0].rate_per_turn = 5;

        let world = build_mill_world();
        let state = WorldState::initial("xiaoman", "yard");
        let snapshot = WorldSnapshot::new(&content, "yard");
        let after_tick = tick_world(&snapshot, &content, &world, &state, &options()).snapshot;

        let mut deltas = HashMap::new();
        deltas.insert("chaos".to_string(), -2);

        let relieved = apply_relief_to_snapshot(&after_tick, &content, &deltas);
        let chaos = relieved.pressure.get("chaos").expect("应存在");
        assert_eq!(chaos.current_value, 3, "5 - 2 = 3");
    }

    #[test]
    fn forecast_returns_entries() {
        let mut content = content();
        content.pressure_tracks[0].rate_per_turn = 1;
        content.pressure_tracks[0].thresholds = vec![crate::pressure::PressureThreshold {
            at_value: 3,
            event_key: None,
            message: Some("路上开始有流民了".to_string()),
        }];

        let snapshot = WorldSnapshot::new(&content, "yard");
        let entries = forecast_all(&snapshot, &content, 5);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].due_turn, 3);
    }
}
