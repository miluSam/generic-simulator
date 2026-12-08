//! 剧情导演与 NPC 幕后行动引擎（Layer 1 确定性日程/局势钟 + 毫秒级防软锁沙箱 + 审计日志）。
//!
//! 设计依据：`docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md` 第 5 节。
//! - 未启用（`world.director == None`）时：0 节拍计数、0 触发、0 审计写库、0 UI 渲染。
//! - 启用时：所有幕后变更均以 `Offscreen*` / `DirectorArcAdvanced` / `DirectorTicked` 事件入账，
//!   绝不直接泄露给玩家 `Known`；并逐条经过 C10 锁定守卫、已完成步骤防回退、Layer 3 核心线索人物
//!   强制留痕、以及 `chapter::verify_no_softlock_detail` 毫秒级 BFS 沙箱的一票否决检验。

use std::collections::BTreeSet;
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::chapter::{protected_anchors_with_plan, verify_no_softlock_detail, Step};
use super::known::Known;
use super::modules::LockTarget;
use super::{Condition, Effect, EffectKind, EntityKind, Event, Place, Verb, Visibility, WorldDef, WorldState};

fn default_true() -> bool {
    true
}

fn default_two() -> usize {
    2
}

fn default_three() -> u32 {
    3
}

/// 导演触发节拍配置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectorCadence {
    /// 时间段推进（ADVANCE_TIME 或带 time 的路线移动）时触发（默认 true）
    #[serde(default = "default_true")]
    pub on_time_advance: bool,
    /// 章节完结进入续章前触发一次跨章幕后演进（默认 true）
    #[serde(default = "default_true")]
    pub on_chapter_transition: bool,
    /// 累计多少个实质行动节拍触发一次（默认 3；0 表示不按节拍触发）
    #[serde(default = "default_three")]
    pub substantial_beats_per_tick: u32,
}

impl Default for DirectorCadence {
    fn default() -> Self {
        Self {
            on_time_advance: true,
            on_chapter_transition: true,
            substantial_beats_per_tick: 3,
        }
    }
}

/// 传闻传播范围。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum RumorPropagation {
    /// 公开风声：触发当回合即进入玩家认知
    Public,
    /// 仅在指定地点可听闻或发现
    AtLocation { location: String },
    /// 仅在指定知情人物在场/交谈时听闻
    ViaActor { actor: String },
}

/// 局势钟里程碑定义。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArcMilestoneDef {
    pub at_segment: i64,
    /// 该节点在世界里激起的风声/迹象（供传闻传播，不直接剧透幕后黑手）
    pub rumor_text: String,
    pub propagation: RumorPropagation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
}

/// 局势钟定义（如「值夜者追查笔记本 1/4」「外门大比倒计时 0/3」）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectorArcDef {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_actor: Option<String>,
    pub max_segments: i64,
    #[serde(default)]
    pub initial_segments: i64,
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub halt_when: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<ArcMilestoneDef>,
}

/// Layer 1 纯确定性 NPC 幕后日程（0 Token、<1ms）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NpcRoutineDef {
    pub id: String,
    pub actor: String,
    #[serde(default)]
    pub when: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_to: Option<String>,
    /// 离开原地点时留下的可观察痕迹（玩家到原地点扑空时展示）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_trace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_slot: Option<(String, String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advance_arc: Option<(String, i64)>,
    #[serde(default = "default_true")]
    pub once: bool,
}

/// 剧情导演总配置，挂在 `WorldDef.director: Option<DirectorDef>`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectorDef {
    /// 是否启用 Layer 2 轻量 AI 导演（false 时 Layer 1 确定性日程与局势钟仍可离线运行）
    #[serde(default)]
    pub ai_enabled: bool,
    #[serde(default)]
    pub cadence: DirectorCadence,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arcs: Vec<DirectorArcDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<NpcRoutineDef>,
    /// 单次触发最多允许落地的幕后操作条数（默认 2，防单回合世界剧变）
    #[serde(default = "default_two")]
    pub max_ops_per_tick: usize,
}

impl Default for DirectorDef {
    fn default() -> Self {
        Self {
            ai_enabled: false,
            cadence: DirectorCadence::default(),
            arcs: Vec::new(),
            routines: Vec::new(),
            max_ops_per_tick: 2,
        }
    }
}

/// 玩家亲眼目击、亲临扑空或听闻传言后显式落库的认知刷新事件载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum KnowledgeKind {
    /// NPC 当面走入玩家所在地点，或玩家到达新地点撞见本人
    ActorSpotted { actor: String, location: String },
    /// NPC 在玩家眼皮底下当面离开当前地点
    ActorLeft {
        actor: String,
        from: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_hint: Option<String>,
    },
    /// 异地移动后，玩家稍后到达预期地点扑空并发现现场痕迹
    ActorMissingFrom {
        actor: String,
        expected_location: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace: Option<String>,
    },
    /// 交谈时在场人物顺带告知某人新去向
    ActorRumoredAt { actor: String, location: String, source: String },
    /// 获知局势风声
    RumorLearned { arc: String, at_segment: i64, text: String, source: String },
}

/// 导演单条候选操作的裁决结果（写入 `DirectorAuditLog.decision`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DirectorDecision {
    Applied,
    RejectedSoftlock,
    RejectedLocked,
    RejectedInvalid,
}

impl DirectorDecision {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "APPLIED",
            Self::RejectedSoftlock => "REJECTED_SOFTLOCK",
            Self::RejectedLocked => "REJECTED_LOCKED",
            Self::RejectedInvalid => "REJECTED_INVALID",
        }
    }
}

/// 导演沙箱审计日志条（纯内存收集，随主回合 SQLite 事务原子提交，绝不泄露给前端）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectorAuditEntry {
    pub trigger: String,
    pub source: String,
    pub op_kind: String,
    pub op_json: String,
    pub decision: DirectorDecision,
    pub reason: String,
    pub elapsed_ms: i64,
}

/// 单次 `director::tick` 的纯内存产出。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DirectorTickOutcome {
    pub ticked: bool,
    pub events: Vec<Event>,
    pub audits: Vec<DirectorAuditEntry>,
}

/// 判断一个动作动词是否计入导演实质行动节拍（显式排除纯观察类的 Look / Search / Read）。
pub(crate) fn is_substantial_verb(verb: Verb) -> bool {
    !matches!(verb, Verb::Look | Verb::Search | Verb::Read)
}

/// 校验 `WorldDef.director` 内部定义一致性。
pub(crate) fn validate_director(world: &WorldDef, director: &DirectorDef) -> Result<(), String> {
    if director.max_ops_per_tick == 0 || director.max_ops_per_tick > 8 {
        return Err("director.maxOpsPerTick 必须在 1 到 8 之间".into());
    }
    let mut arc_ids = BTreeSet::new();
    for arc in &director.arcs {
        if arc.id.trim().is_empty() || arc.title.trim().is_empty() {
            return Err("局势钟的 id 与 title 不能为空".into());
        }
        if !arc_ids.insert(arc.id.as_str()) {
            return Err(format!("局势钟标识「{}」重复", arc.id));
        }
        if !(2..=8).contains(&arc.max_segments) {
            return Err(format!("局势钟「{}」的 maxSegments 需在 2 到 8 之间", arc.title));
        }
        if arc.initial_segments < 0 || arc.initial_segments > arc.max_segments {
            return Err(format!(
                "局势钟「{}」的 initialSegments（{}）超出 [0, {}]",
                arc.title, arc.initial_segments, arc.max_segments
            ));
        }
        if let Some(owner) = &arc.owner_actor {
            let is_npc = world.entity(owner).is_some_and(|e| e.kind == EntityKind::Actor) && owner != &world.player;
            if !is_npc {
                return Err(format!("局势钟「{}」的 ownerActor「{owner}」不是玩家以外的人物", arc.title));
            }
        }
        for cond in &arc.halt_when {
            world
                .check_condition(cond)
                .map_err(|e| format!("局势钟「{}」的 haltWhen 条件：{e}", arc.title))?;
        }
        for milestone in &arc.milestones {
            if milestone.at_segment < 1 || milestone.at_segment > arc.max_segments {
                return Err(format!(
                    "局势钟「{}」的里程碑 atSegment（{}）需在 1 到 {} 之间",
                    arc.title, milestone.at_segment, arc.max_segments
                ));
            }
            if milestone.rumor_text.trim().is_empty() {
                return Err(format!("局势钟「{}」里程碑的 rumorText 不能为空", arc.title));
            }
            match &milestone.propagation {
                RumorPropagation::Public => {}
                RumorPropagation::AtLocation { location } => {
                    if world.entity(location).is_none_or(|e| e.kind != EntityKind::Location) {
                        return Err(format!("局势钟「{}」传闻地点「{location}」不是地点", arc.title));
                    }
                }
                RumorPropagation::ViaActor { actor } => {
                    let is_npc =
                        world.entity(actor).is_some_and(|e| e.kind == EntityKind::Actor) && actor != &world.player;
                    if !is_npc {
                        return Err(format!("局势钟「{}」传闻人物「{actor}」不是玩家以外的人物", arc.title));
                    }
                }
            }
            for effect in &milestone.effects {
                world
                    .check_effect(effect)
                    .map_err(|e| format!("局势钟「{}」里程碑效果：{e}", arc.title))?;
            }
        }
    }

    let mut routine_ids = BTreeSet::new();
    for routine in &director.routines {
        if routine.id.trim().is_empty() {
            return Err("NPC 日程的 id 不能为空".into());
        }
        if !routine_ids.insert(routine.id.as_str()) {
            return Err(format!("NPC 日程标识「{}」重复", routine.id));
        }
        let is_npc =
            world.entity(&routine.actor).is_some_and(|e| e.kind == EntityKind::Actor) && routine.actor != world.player;
        if !is_npc {
            return Err(format!("NPC 日程「{}」的人物「{}」不是玩家以外的人物", routine.id, routine.actor));
        }
        if routine.move_to.is_none() && routine.set_slot.is_none() && routine.advance_arc.is_none() {
            return Err(format!(
                "NPC 日程「{}」至少需要声明 moveTo、setSlot 或 advanceArc 之一",
                routine.id
            ));
        }
        for cond in &routine.when {
            world
                .check_condition(cond)
                .map_err(|e| format!("NPC 日程「{}」的条件：{e}", routine.id))?;
        }
        if let Some(target_loc) = &routine.move_to {
            if world.entity(target_loc).is_none_or(|e| e.kind != EntityKind::Location) {
                return Err(format!("NPC 日程「{}」的 moveTo「{target_loc}」不是地点", routine.id));
            }
        }
        if let Some((entity, slot, value)) = &routine.set_slot {
            world
                .check_slot_value(entity, slot, value)
                .map_err(|e| format!("NPC 日程「{}」的 setSlot：{e}", routine.id))?;
        }
        if let Some((arc_id, delta)) = &routine.advance_arc {
            if !arc_ids.contains(arc_id.as_str()) {
                return Err(format!("NPC 日程「{}」引用的局势钟「{arc_id}」不存在", routine.id));
            }
            if *delta <= 0 {
                return Err(format!("NPC 日程「{}」的 advanceArc 增量必须为正数", routine.id));
            }
        }
    }
    Ok(())
}

/// 纯函数执行一次 Layer 1 确定性导演推演（不访问数据库、不发网络请求、毫秒级防软锁沙箱校验）。
pub(crate) fn tick(
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    completed_steps: &[Step],
    remaining_steps: &[Step],
    protected_talk_actor: Option<&str>,
    time_advanced: bool,
    chapter_transition: bool,
) -> DirectorTickOutcome {
    let Some(director) = &world.director else {
        return DirectorTickOutcome::default();
    };
    let beat_threshold = director.cadence.substantial_beats_per_tick;
    let beat_triggered = beat_threshold > 0 && state.director_beats >= beat_threshold;
    let time_triggered = director.cadence.on_time_advance && time_advanced;
    let chapter_triggered = director.cadence.on_chapter_transition && chapter_transition;
    if !beat_triggered && !time_triggered && !chapter_triggered {
        return DirectorTickOutcome::default();
    }

    let trigger = if chapter_triggered {
        "CHAPTER_TRANSITION"
    } else if time_triggered {
        "TIME_ADVANCE"
    } else {
        "BEATS"
    }
    .to_string();
    let beats_consumed = if beat_triggered {
        beat_threshold
    } else {
        state.director_beats
    };

    let anchors = protected_anchors_with_plan(world, state, completed_steps, remaining_steps);
    let max_ops = director.max_ops_per_tick.max(1);
    let mut working = state.clone();
    let mut events = Vec::new();
    let mut audits = Vec::new();
    let mut applied_ops = 0usize;
    let mut arcs_advanced_this_tick = BTreeSet::<String>::new();

    // Pass 1: Layer 1 确定性 NPC 日程
    for routine in &director.routines {
        if applied_ops >= max_ops {
            break;
        }
        if routine.once && working.fired_routines.contains(&routine.id) {
            continue;
        }
        if !routine.when.iter().all(|cond| working.holds_condition(world, cond)) {
            continue;
        }

        // 1a. 人物幕后移动
        if let Some(target_loc) = &routine.move_to {
            if applied_ops >= max_ops {
                break;
            }
            if protected_talk_actor == Some(routine.actor.as_str()) {
                // 玩家本回合正在与该人物交谈：暂缓移动，不标记 fired_routines，下一次 tick 再行评估
                continue;
            }
            let current_loc = working.location_of(world, &routine.actor);
            if let Some(from) = current_loc.filter(|loc| loc != target_loc) {
                let started = Instant::now();
                let trace = routine
                    .leave_trace
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let op_json = json!({
                    "routineId": routine.id,
                    "actor": routine.actor,
                    "from": from,
                    "to": target_loc,
                    "traceAtOrigin": trace,
                })
                .to_string();

                // Layer 3 防体验软锁：核心线索人物离开原地点时强制要求可追踪痕迹 trace_at_origin
                if anchors.critical_actors.contains(&routine.actor) && trace.is_none() {
                    audits.push(DirectorAuditEntry {
                        trigger: trigger.clone(),
                        source: "LAYER1_ROUTINE".into(),
                        op_kind: "OFFSCREEN_ACTOR_MOVED".into(),
                        op_json,
                        decision: DirectorDecision::RejectedSoftlock,
                        reason: format!(
                            "核心线索人物「{}」幕后移动缺少 traceAtOrigin 可追踪线索",
                            entity_name(world, &routine.actor)
                        ),
                        elapsed_ms: started.elapsed().as_millis() as i64,
                    });
                } else {
                    let candidate = Event::OffscreenActorMoved {
                        actor: routine.actor.clone(),
                        from: from.clone(),
                        to: target_loc.clone(),
                        reason: format!("routine:{}", routine.id),
                        trace_at_origin: trace,
                        routine_id: Some(routine.id.clone()),
                    };
                    match verify_no_softlock_detail(world, &working, remaining_steps, std::slice::from_ref(&candidate)) {
                        Ok(()) => {
                            let player_loc = working.location.clone();
                            working.apply(&candidate);
                            events.push(candidate);
                            applied_ops += 1;
                            audits.push(DirectorAuditEntry {
                                trigger: trigger.clone(),
                                source: "LAYER1_ROUTINE".into(),
                                op_kind: "OFFSCREEN_ACTOR_MOVED".into(),
                                op_json,
                                decision: DirectorDecision::Applied,
                                reason: "沙箱校验通过".into(),
                                elapsed_ms: started.elapsed().as_millis() as i64,
                            });
                            // 仅当玩家恰好在现场时发射目击事件，绝不泄露异地去向
                            if from == player_loc {
                                events.push(Event::KnowledgeUpdated {
                                    update: KnowledgeKind::ActorLeft {
                                        actor: routine.actor.clone(),
                                        from: from.clone(),
                                        to_hint: None,
                                    },
                                });
                            } else if target_loc == &player_loc {
                                events.push(Event::KnowledgeUpdated {
                                    update: KnowledgeKind::ActorSpotted {
                                        actor: routine.actor.clone(),
                                        location: target_loc.clone(),
                                    },
                                });
                            }
                        }
                        Err(issue) => {
                            audits.push(DirectorAuditEntry {
                                trigger: trigger.clone(),
                                source: "LAYER1_ROUTINE".into(),
                                op_kind: "OFFSCREEN_ACTOR_MOVED".into(),
                                op_json,
                                decision: DirectorDecision::RejectedSoftlock,
                                reason: issue.message,
                                elapsed_ms: started.elapsed().as_millis() as i64,
                            });
                        }
                    }
                }
            }
        }

        // 1b. 幕后修改状态槽
        if let Some((entity, slot, value)) = &routine.set_slot {
            if applied_ops >= max_ops {
                break;
            }
            let current = working.slot(entity, slot).unwrap_or_default().to_string();
            if &current != value {
                let started = Instant::now();
                let op_json = json!({
                    "routineId": routine.id,
                    "actor": routine.actor,
                    "entity": entity,
                    "slot": slot,
                    "from": current,
                    "to": value,
                })
                .to_string();
                let lock_target = LockTarget::Slot {
                    entity: entity.clone(),
                    slot: slot.clone(),
                };
                if working.is_locked(&lock_target) {
                    audits.push(DirectorAuditEntry {
                        trigger: trigger.clone(),
                        source: "LAYER1_ROUTINE".into(),
                        op_kind: "OFFSCREEN_SLOT_CHANGED".into(),
                        op_json,
                        decision: DirectorDecision::RejectedLocked,
                        reason: format!("状态槽「{entity}.{slot}」已被玩家锁定（C10）"),
                        elapsed_ms: started.elapsed().as_millis() as i64,
                    });
                } else if anchors
                    .locked_completed_slots
                    .get(&(entity.clone(), slot.clone()))
                    .is_some_and(|locked_val| locked_val != value)
                {
                    audits.push(DirectorAuditEntry {
                        trigger: trigger.clone(),
                        source: "LAYER1_ROUTINE".into(),
                        op_kind: "OFFSCREEN_SLOT_CHANGED".into(),
                        op_json,
                        decision: DirectorDecision::RejectedSoftlock,
                        reason: format!("禁止回退已完成步骤的状态槽「{entity}.{slot}」"),
                        elapsed_ms: started.elapsed().as_millis() as i64,
                    });
                } else {
                    let candidate = Event::OffscreenSlotChanged {
                        entity: entity.clone(),
                        slot: slot.clone(),
                        from: current,
                        to: value.clone(),
                        actor: Some(routine.actor.clone()),
                        reason: format!("routine:{}", routine.id),
                        routine_id: Some(routine.id.clone()),
                    };
                    match verify_no_softlock_detail(world, &working, remaining_steps, std::slice::from_ref(&candidate)) {
                        Ok(()) => {
                            working.apply(&candidate);
                            events.push(candidate);
                            applied_ops += 1;
                            audits.push(DirectorAuditEntry {
                                trigger: trigger.clone(),
                                source: "LAYER1_ROUTINE".into(),
                                op_kind: "OFFSCREEN_SLOT_CHANGED".into(),
                                op_json,
                                decision: DirectorDecision::Applied,
                                reason: "沙箱校验通过".into(),
                                elapsed_ms: started.elapsed().as_millis() as i64,
                            });
                        }
                        Err(issue) => {
                            audits.push(DirectorAuditEntry {
                                trigger: trigger.clone(),
                                source: "LAYER1_ROUTINE".into(),
                                op_kind: "OFFSCREEN_SLOT_CHANGED".into(),
                                op_json,
                                decision: DirectorDecision::RejectedSoftlock,
                                reason: issue.message,
                                elapsed_ms: started.elapsed().as_millis() as i64,
                            });
                        }
                    }
                }
            }
        }

        // 1c. 日程驱动局势钟推进
        if let Some((arc_id, delta)) = &routine.advance_arc {
            if applied_ops >= max_ops {
                break;
            }
            if let Some(arc) = director.arcs.iter().find(|a| &a.id == arc_id) {
                if try_advance_arc(
                    world,
                    &mut working,
                    known,
                    arc,
                    *delta,
                    &trigger,
                    "LAYER1_ROUTINE",
                    Some(&routine.id),
                    &anchors,
                    remaining_steps,
                    &mut events,
                    &mut audits,
                ) {
                    applied_ops += 1;
                    arcs_advanced_this_tick.insert(arc.id.clone());
                }
            }
        }
    }

    // Pass 2: 局势钟自然演进（仅在仍有配额且未被本轮日程推进、未被 haltWhen 冻结时 +1）
    for arc in &director.arcs {
        if applied_ops >= max_ops {
            break;
        }
        if arcs_advanced_this_tick.contains(&arc.id) {
            continue;
        }
        if try_advance_arc(
            world,
            &mut working,
            known,
            arc,
            1,
            &trigger,
            "LAYER1_ARC",
            None,
            &anchors,
            remaining_steps,
            &mut events,
            &mut audits,
        ) {
            applied_ops += 1;
            arcs_advanced_this_tick.insert(arc.id.clone());
        }
    }

    let ticked_event = Event::DirectorTicked {
        trigger,
        beats_consumed,
    };
    working.apply(&ticked_event);
    events.push(ticked_event);

    DirectorTickOutcome {
        ticked: true,
        events,
        audits,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_advance_arc(
    world: &WorldDef,
    working: &mut WorldState,
    known: &Known,
    arc: &DirectorArcDef,
    delta: i64,
    trigger: &str,
    source: &str,
    routine_id: Option<&str>,
    anchors: &super::chapter::ProtectedAnchors,
    remaining_steps: &[Step],
    out_events: &mut Vec<Event>,
    audits: &mut Vec<DirectorAuditEntry>,
) -> bool {
    if delta <= 0 {
        return false;
    }
    if !arc.halt_when.is_empty() && arc.halt_when.iter().all(|c| working.holds_condition(world, c)) {
        return false;
    }
    let from = working.arcs.get(&arc.id).copied().unwrap_or(arc.initial_segments);
    let to = (from + delta).clamp(0, arc.max_segments);
    if to <= from {
        return false;
    }

    let started = Instant::now();
    let op_json = json!({
        "arc": arc.id,
        "from": from,
        "to": to,
        "routineId": routine_id,
    })
    .to_string();

    let mut bundle = vec![Event::DirectorArcAdvanced {
        arc: arc.id.clone(),
        from,
        to,
        reason: routine_id
            .map(|id| format!("routine:{id}"))
            .unwrap_or_else(|| format!("tick:{trigger}")),
        routine_id: routine_id.map(str::to_string),
    }];

    // 临时沙箱状态用于串联校验里程碑的 `effect.when` 条件
    let mut trial = working.clone();
    trial.apply(&bundle[0]);

    let mut triggered_milestones = Vec::new();
    for milestone in &arc.milestones {
        if milestone.at_segment <= from || milestone.at_segment > to {
            continue;
        }
        triggered_milestones.push(milestone);
        for effect in &milestone.effects {
            if !effect.when.iter().all(|c| trial.holds_condition(world, c)) {
                continue;
            }
            match translate_offscreen_effect(world, &trial, arc, effect, anchors) {
                Ok(Some(ev)) => {
                    trial.apply(&ev);
                    bundle.push(ev);
                }
                Ok(None) => {}
                Err((decision, reason)) => {
                    audits.push(DirectorAuditEntry {
                        trigger: trigger.to_string(),
                        source: "LAYER1_MILESTONE".into(),
                        op_kind: "DIRECTOR_ARC_ADVANCED".into(),
                        op_json,
                        decision,
                        reason,
                        elapsed_ms: started.elapsed().as_millis() as i64,
                    });
                    return false;
                }
            }
        }
    }

    match verify_no_softlock_detail(world, working, remaining_steps, &bundle) {
        Ok(()) => {
            for ev in &bundle {
                working.apply(ev);
            }
            out_events.extend(bundle);
            audits.push(DirectorAuditEntry {
                trigger: trigger.to_string(),
                source: source.to_string(),
                op_kind: "DIRECTOR_ARC_ADVANCED".into(),
                op_json,
                decision: DirectorDecision::Applied,
                reason: "沙箱校验通过".into(),
                elapsed_ms: started.elapsed().as_millis() as i64,
            });
            for milestone in triggered_milestones {
                if let Some(rumor_source) = rumor_reachable_now(world, working, &milestone.propagation) {
                    let already = known.learned_rumors.iter().any(|r| {
                        r.arc == arc.id && r.at_segment == milestone.at_segment && r.text == milestone.rumor_text
                    });
                    if !already {
                        out_events.push(Event::KnowledgeUpdated {
                            update: KnowledgeKind::RumorLearned {
                                arc: arc.id.clone(),
                                at_segment: milestone.at_segment,
                                text: milestone.rumor_text.clone(),
                                source: rumor_source,
                            },
                        });
                    }
                }
            }
            true
        }
        Err(issue) => {
            audits.push(DirectorAuditEntry {
                trigger: trigger.to_string(),
                source: source.to_string(),
                op_kind: "DIRECTOR_ARC_ADVANCED".into(),
                op_json,
                decision: DirectorDecision::RejectedSoftlock,
                reason: issue.message,
                elapsed_ms: started.elapsed().as_millis() as i64,
            });
            false
        }
    }
}

fn translate_offscreen_effect(
    world: &WorldDef,
    state: &WorldState,
    arc: &DirectorArcDef,
    effect: &Effect,
    anchors: &super::chapter::ProtectedAnchors,
) -> Result<Option<Event>, (DirectorDecision, String)> {
    match &effect.kind {
        EffectKind::SetSlot { entity, slot, value } => {
            let lock_target = LockTarget::Slot {
                entity: entity.clone(),
                slot: slot.clone(),
            };
            if state.is_locked(&lock_target) {
                return Err((
                    DirectorDecision::RejectedLocked,
                    format!("局势钟「{}」里程碑试图改写已锁定状态槽「{entity}.{slot}」（C10）", arc.title),
                ));
            }
            if anchors
                .locked_completed_slots
                .get(&(entity.clone(), slot.clone()))
                .is_some_and(|locked_val| locked_val != value)
            {
                return Err((
                    DirectorDecision::RejectedSoftlock,
                    format!("局势钟「{}」里程碑试图回退已完成步骤状态槽「{entity}.{slot}」", arc.title),
                ));
            }
            let from = state.slot(entity, slot).unwrap_or_default().to_string();
            if &from == value {
                return Ok(None);
            }
            Ok(Some(Event::OffscreenSlotChanged {
                entity: entity.clone(),
                slot: slot.clone(),
                from,
                to: value.clone(),
                actor: arc.owner_actor.clone(),
                reason: format!("arc:{}", arc.id),
                routine_id: None,
            }))
        }
        EffectKind::MoveItem { item, to } => {
            let from = state
                .items
                .get(item)
                .cloned()
                .ok_or_else(|| (DirectorDecision::RejectedInvalid, format!("物品「{item}」无当前位置")))?;
            if from == Place::HeldBy(world.player.clone()) {
                return Err((
                    DirectorDecision::RejectedSoftlock,
                    format!("局势钟「{}」禁止夺取玩家随身物品「{item}」", arc.title),
                ));
            }
            if from == Place::Gone {
                return Err((
                    DirectorDecision::RejectedInvalid,
                    format!("物品「{item}」已消耗，无法幕后移动"),
                ));
            }
            if anchors.referenced_items.contains(item) {
                return Err((
                    DirectorDecision::RejectedSoftlock,
                    format!("局势钟「{}」禁止幕后移动受保护的关键物品「{item}」", arc.title),
                ));
            }
            if &from == to {
                return Ok(None);
            }
            Ok(Some(Event::OffscreenItemMoved {
                item: item.clone(),
                from,
                to: to.clone(),
                actor: arc.owner_actor.clone(),
                reason: format!("arc:{}", arc.id),
            }))
        }
        other => Err((
            DirectorDecision::RejectedInvalid,
            format!("幕后局势钟里程碑不支持直接执行前台效果 {:?}", other),
        )),
    }
}

fn rumor_reachable_now(world: &WorldDef, state: &WorldState, propagation: &RumorPropagation) -> Option<String> {
    match propagation {
        RumorPropagation::Public => Some("传闻".into()),
        RumorPropagation::AtLocation { location } if location == &state.location => {
            Some(entity_name(world, location))
        }
        RumorPropagation::ViaActor { actor }
            if state.location_of(world, actor).as_deref() == Some(state.location.as_str()) =>
        {
            Some(entity_name(world, actor))
        }
        _ => None,
    }
}

/// 当玩家新到达某地点或与某人物交谈时，检索尚未听闻但已达到里程碑且在当前地点/人物可传播的潜伏传闻。
pub(crate) fn collect_latent_rumors(
    world: &WorldDef,
    state: &WorldState,
    known: &Known,
    talked_actor: Option<&str>,
) -> Vec<Event> {
    let Some(director) = &world.director else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for arc in &director.arcs {
        let current = state.arcs.get(&arc.id).copied().unwrap_or(arc.initial_segments);
        if current <= 0 {
            continue;
        }
        for milestone in &arc.milestones {
            if milestone.at_segment > current {
                continue;
            }
            let already = known.learned_rumors.iter().any(|r| {
                r.arc == arc.id && r.at_segment == milestone.at_segment && r.text == milestone.rumor_text
            });
            if already {
                continue;
            }
            let source = match &milestone.propagation {
                RumorPropagation::Public => Some("传闻".into()),
                RumorPropagation::AtLocation { location } if location == &state.location => {
                    Some(entity_name(world, location))
                }
                RumorPropagation::ViaActor { actor } if talked_actor == Some(actor.as_str()) => {
                    Some(entity_name(world, actor))
                }
                _ => None,
            };
            if let Some(source) = source {
                out.push(Event::KnowledgeUpdated {
                    update: KnowledgeKind::RumorLearned {
                        arc: arc.id.clone(),
                        at_segment: milestone.at_segment,
                        text: milestone.rumor_text.clone(),
                        source,
                    },
                });
            }
        }
    }
    out
}

/// 在主回合 SQLite 事务内原子写入导演审计日志（随 `commit_turn` 一起提交或回滚）。
pub(crate) fn insert_audit_logs(
    connection: &Connection,
    worldbook_id: i64,
    branch_id: i64,
    turn_id: Option<i64>,
    entries: &[DirectorAuditEntry],
) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    for entry in entries {
        connection
            .execute(
                r#"INSERT INTO DirectorAuditLog
                   (worldbookId, branchId, turnId, trigger, source, opKind, opJson, decision, reason, elapsedMs)
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"#,
                params![
                    worldbook_id,
                    branch_id,
                    turn_id,
                    entry.trigger,
                    entry.source,
                    entry.op_kind,
                    entry.op_json,
                    entry.decision.as_str(),
                    entry.reason,
                    entry.elapsed_ms,
                ],
            )
            .map_err(|error| format!("写入 DirectorAuditLog 失败：{error}"))?;
    }
    Ok(())
}

fn entity_name(world: &WorldDef, key: &str) -> String {
    world
        .entity(key)
        .map_or_else(|| key.to_string(), |e| e.name.clone())
}

#[cfg(test)]
#[path = "director_tests.rs"]
mod tests;
