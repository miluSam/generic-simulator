//! 回合引擎
//!
//! `spec/20 §5.1` 的 Rust 实现（玩家侧）。
//!
//! **不含世界推演**：时钟推进、压力增长、事件池抽取属于 `tick` 层，
//! Rust 侧尚未移植——TS 版的 `world/tick.ts` 是完整实现。
//!
//! 已移植的五步：
//! ```text
//! ① 动作查找      ② 前置条件求值    ③ 效果执行
//! ④ 情绪衰减 + 刺激                ⑤ 记忆写入
//! ```

use std::collections::HashMap;

use crate::effects::{apply_effects, EffectContext};
use crate::memory::{build_memory, BuildMemory, MemoryEntry, MemoryOrigin, SourceKind};
use crate::npc::{apply_stimulus, fade_mood, Mood, StimulusKind, Traits};
use crate::state::{apply, Event, WorldState};
use crate::worlddef::{ActionDef, Condition, WorldDef};

/// 回合输入
pub struct TurnInput<'a> {
    /// 已解析好的动作 id；`None` 表示本回合没有可执行动作
    pub action_id: Option<&'a str>,
    /// 玩家原始输入，用于推断话语刺激
    pub player_text: Option<&'a str>,
    pub world: &'a WorldDef,
    pub state: &'a WorldState,
    pub moods: &'a HashMap<String, Mood>,
    pub memories: Vec<MemoryEntry>,
    pub revision: i64,
    pub turn: i64,
}

/// 回合结果
#[derive(Clone, Debug)]
pub struct TurnResult {
    pub state: WorldState,
    pub moods: HashMap<String, Mood>,
    pub memories: Vec<MemoryEntry>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
    pub log: Vec<String>,
    pub action_id: Option<String>,
    pub blocked: bool,
    pub hint: Option<String>,
}

/// 执行一个回合
///
/// 纯函数：不修改任何入参。
pub fn play_turn(input: TurnInput) -> TurnResult {
    let mut log = Vec::new();
    let mut warnings = Vec::new();

    let mut state = input.state.clone();
    let mut events: Vec<Event> = Vec::new();

    let context = EffectContext { world: input.world };

    // ── ① 动作查找 ─────────────────────────────────────────
    let action: Option<&ActionDef> = input.action_id.and_then(|id| input.world.action(id));

    if input.action_id.is_some() && action.is_none() {
        warnings.push(format!("动作「{}」不存在", input.action_id.unwrap_or("")));
        log.push("[ACTION] 未找到动作定义".to_string());
    }

    if let Some(action) = action {
        log.push(format!("[ACTION] {}", action.label));

        // ── ② 前置条件 ───────────────────────────────────
        let permitted = action
            .preconditions
            .iter()
            .all(|condition| holds_condition(&state, condition, input.world));

        if !permitted {
            warnings.push(format!("「{}」的前置条件不满足", action.label));
            log.push("[ACTION] 前置条件不满足，跳过效果".to_string());
        } else {
            let performed = Event::ActionPerformed {
                action_id: action.action_id.clone(),
                actor_key: state.player_key.clone(),
            };
            state = apply(&state, &performed);
            events.push(performed);
            log.push("[ACTION] 已执行".to_string());

            // ── ③ 效果执行 ───────────────────────────────
            for entry in &action.effects {
                let gate = entry.when.is_empty()
                    || entry
                        .when
                        .iter()
                        .all(|condition| holds_condition(&state, condition, input.world));
                if !gate {
                    continue;
                }

                let applied = apply_effects(&state, std::slice::from_ref(&entry.effect), &context);
                state = applied.state;
                events.extend(applied.events);
                warnings.extend(applied.warnings);
            }
        }
    }

    // ── ④ 情绪 ─────────────────────────────────────────────
    let mut moods = input.moods.clone();

    // 先衰减
    for (actor_key, mood) in input.moods.iter() {
        let traits = traits_of(input.world, actor_key);
        moods.insert(actor_key.clone(), fade_mood(*mood, traits, 1));
    }

    // 再看话语刺激
    if let Some(text) = input.player_text {
        let stimulus = StimulusKind::from_text(text);

        // 触发条件二选一：
        //   ① 文本里有社交动词（说/问/骂…）
        //   ② 刺激判定不是 Neutral（例如"你这个废物"没有动词，但明显是辱骂）
        if is_social(text) || stimulus != StimulusKind::Neutral {
            for (actor_key, mood) in input.moods.iter() {
                if *actor_key == state.player_key {
                    continue;
                }
                let traits = traits_of(input.world, actor_key);

                // ★ 必须基于**衰减后**的情绪，不能用原始值——
                //   否则第 ④ 步的衰减会被这一步覆盖掉。
                let current = moods.get(actor_key).copied().unwrap_or(*mood);

                let (after, delta) = apply_stimulus(current, traits, stimulus);
                moods.insert(actor_key.clone(), after);
                log.push(format!(
                    "[MOOD] {} {:?} Δtrust={:.1}",
                    actor_key, stimulus, delta.trust
                ));
            }
        }
    }

    // ── ⑤ 记忆 ─────────────────────────────────────────────
    let mut memories = input.memories;

    if let Some(action) = action {
        let memory_id = input.turn * 1000 + memories.len() as i64 + 1;
        if let Some(entry) = build_memory(BuildMemory {
            id: memory_id,
            actor_key: &state.player_key,
            player_said: input.player_text,
            npc_said: None,
            content: &action.label,
            origin: MemoryOrigin::Authored,
            source_kind: SourceKind::Event,
            source_id: Some(&action.action_id),
            stimulus: input
                .player_text
                .map(|_| stimulus_label(input.player_text.unwrap_or(""))),
            category: Some("STORY"),
            turn_id: input.turn,
            revision: input.revision,
            location_key: Some(&state.location_key),
        }) {
            memories.push(entry);
            log.push("[MEMORY] 新增 1 条".to_string());
        }
    }

    TurnResult {
        state,
        moods,
        memories,
        events,
        warnings,
        log,
        action_id: action.map(|item| item.action_id.clone()),
        blocked: false,
        hint: None,
    }
}

/// 构造一个"被拦截"的回合（不做任何事）
pub fn blocked_turn(input: TurnInput, hint: &str) -> TurnResult {
    let state = input.state.clone();
    TurnResult {
        state,
        moods: input.moods.clone(),
        memories: input.memories,
        events: Vec::new(),
        warnings: Vec::new(),
        log: vec![format!("[BLOCKED] {}", hint)],
        action_id: None,
        blocked: true,
        hint: Some(hint.to_string()),
    }
}

/// 创建初始情绪表（每个 NPC 一份默认情绪）
pub fn initial_moods(world: &WorldDef) -> HashMap<String, Mood> {
    let mut moods = HashMap::new();
    for entity in &world.entities {
        if entity.kind != crate::worlddef::EntityKind::Actor {
            continue;
        }
        if entity.entity_key == world.player_key {
            continue;
        }
        moods.insert(entity.entity_key.clone(), Mood::default());
    }
    moods
}

/// 条件求值
///
/// 支持 `At` / `Slot` / `Resource` / `Relation` 四种；
/// `Holds` / `ItemAt` / `Revealed` / `Heard` 需要额外数据，此处返回 false。
pub fn holds_condition(state: &WorldState, condition: &Condition, world: &WorldDef) -> bool {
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

        // 需要材料/陈述/物品位置查询，Rust 侧暂不支持
        Condition::Holds { .. }
        | Condition::ItemAt { .. }
        | Condition::Revealed { .. }
        | Condition::Heard { .. } => {
            let _ = world;
            false
        }
    }
}

/// 判断一段文本是否属于社交行为
fn is_social(text: &str) -> bool {
    const SOCIAL: [&str; 11] = [
        "说", "问", "喊", "告诉", "交谈", "骂", "道歉", "夸", "安慰", "谢", "劝",
    ];
    SOCIAL.iter().any(|word| text.contains(word))
}

/// 刺激的中文标签，写进记忆的 stimulus 字段
fn stimulus_label(text: &str) -> &'static str {
    match StimulusKind::from_text(text) {
        StimulusKind::Insult => "INSULT",
        StimulusKind::Threat => "THREAT",
        StimulusKind::Apology => "APOLOGY",
        StimulusKind::Comfort => "COMFORT",
        StimulusKind::Praise => "PRAISE",
        StimulusKind::Neutral => "NEUTRAL",
        StimulusKind::Unknown => "UNKNOWN",
    }
}

/// 取 NPC 的性情
fn traits_of(world: &WorldDef, _actor_key: &str) -> Traits {
    // 定义层目前没有存 traits，用默认值；
    // 需要差异化时在 `EntityDef` 里加 `traits` 字段。
    let _ = world;
    Traits::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worlddef::build_mill_world;

    fn base_state() -> WorldState {
        let mut state = WorldState::initial("xiaoman", "yard");
        state
            .slots
            .insert("gate|channel".to_string(), "堵着".to_string());
        state.items.insert(
            "sickle".to_string(),
            crate::state::Position::In("toolrack".to_string()),
        );
        state
    }

    fn run(action_id: Option<&str>, text: Option<&str>) -> TurnResult {
        let world = build_mill_world();
        let state = base_state();
        let moods = initial_moods(&world);
        play_turn(TurnInput {
            action_id,
            player_text: text,
            world: &world,
            state: &state,
            moods: &moods,
            memories: Vec::new(),
            revision: 1,
            turn: 1,
        })
    }

    #[test]
    fn take_sickle_moves_item() {
        let result = run(Some("take-sickle"), Some("拿起柴刀"));
        assert_eq!(
            result.state.items.get("sickle"),
            Some(&crate::state::Position::HeldBy("xiaoman".to_string()))
        );
        assert!(result
            .events
            .iter()
            .any(|event| matches!(event, Event::ItemMoved { .. })));
    }

    #[test]
    fn action_appends_performed_event() {
        let result = run(Some("take-sickle"), None);
        assert!(result
            .events
            .iter()
            .any(|event| matches!(event, Event::ActionPerformed { .. })));
    }

    #[test]
    fn precondition_blocks_action() {
        // clear-branches 要求玩家在 sluice，但初始在 yard
        let result = run(Some("clear-branches"), None);
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("前置条件")));
        assert!(result.events.is_empty());
        assert_eq!(
            result.state.slots.get("gate|channel").map(String::as_str),
            Some("堵着"),
            "条件不满足时不该改状态"
        );
    }

    #[test]
    fn conditional_effect_skipped_when_gate_fails() {
        // raise-gate 的第二个效果要求 channel = 通了，初始是堵着
        let result = run(Some("raise-gate"), None);
        // 第一个效果（position → 拉起）应生效，第二个（wheel 转着）跳过
        assert_eq!(
            result.state.slots.get("gate|position").map(String::as_str),
            Some("拉起")
        );
        assert_eq!(
            result.state.slots.get("wheel|status"),
            None,
            "有条件的第二个效果不该生效"
        );
    }

    #[test]
    fn unknown_action_warns() {
        let result = run(Some("no-such-action"), None);
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("不存在")));
        assert!(result.action_id.is_none());
    }

    #[test]
    fn moods_decay() {
        let world = build_mill_world();
        let mut moods = initial_moods(&world);
        moods.insert(
            "zhoubo".to_string(),
            Mood {
                anger: 60.0,
                fear: 40.0,
                ..Mood::default()
            },
        );
        let state = base_state();

        let result = play_turn(TurnInput {
            action_id: None,
            player_text: None,
            world: &world,
            state: &state,
            moods: &moods,
            memories: Vec::new(),
            revision: 1,
            turn: 1,
        });

        let after = result.moods.get("zhoubo").expect("周伯应有情绪");
        assert!(after.anger < 60.0, "愤怒应衰减");
        assert!(after.fear < 40.0, "恐惧应衰减");
    }

    #[test]
    fn insult_lowers_trust() {
        let world = build_mill_world();
        let moods = initial_moods(&world);
        let state = base_state();

        let result = play_turn(TurnInput {
            action_id: None,
            player_text: Some("你这个废物"),
            world: &world,
            state: &state,
            moods: &moods,
            memories: Vec::new(),
            revision: 1,
            turn: 1,
        });

        let after = result.moods.get("zhoubo").expect("周伯应有情绪");
        assert!(after.trust < 50.0, "辱骂后信任应下降，实际 {}", after.trust);
        assert!(after.anger > 0.0);
    }

    #[test]
    fn memories_written_for_action() {
        let result = run(Some("take-sickle"), Some("拿起柴刀"));
        assert!(!result.memories.is_empty());
        assert_eq!(result.memories[0].actor_key, "xiaoman");
    }

    #[test]
    fn play_turn_is_pure() {
        let world = build_mill_world();
        let state = base_state();
        let moods = initial_moods(&world);
        let before_revision = state.revision;

        let _ = play_turn(TurnInput {
            action_id: Some("take-sickle"),
            player_text: None,
            world: &world,
            state: &state,
            moods: &moods,
            memories: Vec::new(),
            revision: 1,
            turn: 1,
        });

        assert_eq!(state.revision, before_revision, "入参不该被修改");
        assert_eq!(
            state.items.get("sickle"),
            Some(&crate::state::Position::In("toolrack".to_string()))
        );
    }

    #[test]
    fn blocked_turn_changes_nothing() {
        let world = build_mill_world();
        let state = base_state();
        let moods = initial_moods(&world);

        let result = blocked_turn(
            TurnInput {
                action_id: None,
                player_text: Some("我飞起来"),
                world: &world,
                state: &state,
                moods: &moods,
                memories: Vec::new(),
                revision: 1,
                turn: 1,
            },
            "你飞不起来。",
        );

        assert!(result.blocked);
        assert!(result.events.is_empty(), "被拦截时不产生事件");
        assert_eq!(result.state.revision, state.revision);
    }

    #[test]
    fn condition_evaluation() {
        let world = build_mill_world();
        let state = base_state();

        assert!(holds_condition(
            &state,
            &Condition::At {
                location: "yard".to_string()
            },
            &world
        ));

        assert!(!holds_condition(
            &state,
            &Condition::At {
                location: "sluice".to_string()
            },
            &world
        ));

        assert!(holds_condition(
            &state,
            &Condition::Slot {
                entity: "gate".to_string(),
                slot: "channel".to_string(),
                value: "堵着".to_string()
            },
            &world
        ));

        assert!(!holds_condition(
            &state,
            &Condition::Resource {
                resource: "coin".to_string(),
                at_least: 1
            },
            &world
        ));
    }

    #[test]
    fn initial_moods_excludes_player() {
        let world = build_mill_world();
        let moods = initial_moods(&world);
        assert!(!moods.contains_key("xiaoman"), "玩家不该有 NPC 情绪");
        assert!(moods.contains_key("zhoubo"));
    }
}
