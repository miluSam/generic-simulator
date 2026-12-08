//! 自由行动 AI 提案协议与十大硬钳制器（`ClampPolicy C1–C10`，见 docs/四维演进架构设计 第 3.3–3.4 节）。
//!
//! 任何 AI 裁定提案都绝不直接落库：
//! - C1/C6 编译期白名单：`ProposedEffect` 物理不含 `Reveal`/`Heard`/`Unlock`/`MoveItem`/`ConsumeItem`/`AdvanceProgression`/`GrantAbility`；
//! - C2 必经机关防跳关 + 禁止触碰 `TIME_ENTITY` 与 `Hidden` 槽；
//! - C3 动态条比例上限 + `HEALTH`/`SANITY` 防暴毙锁血底线（绝不从 0 误回血至 1）；
//! - C4 货币与普通资源同地单章防刷取（基于 `FreeActionSettled.location + yielded_resource`）；
//! - C5 NPC 关系单轮/单章双封顶（同回合累计防多条叠加绕过）；
//! - C7 临时状态标签最多 3 个（淘汰最旧发 `StatusTagExpired`）、幅值与 1..=3 回合钳制、回合末统一衰减（跳过本回合新建标签）；
//! - C8 功法/非凡能力消耗在投骰前强制预扣并先过防软锁校验；
//! - C9 `chapter::verify_no_softlock` 终极沙箱剥离任何导致剩余步骤无解的资源/槽位/关系变动；
//! - C10 玩家锁定守卫（`LockTarget`）100% 拦截对已锁定状态槽、属性或扩展表行/单元格的覆写。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::chapter::{protected_anchors, verify_no_softlock, Step};
use super::dice::{CheckOutcomeTier, Circumstance, DifficultyTier, RollModifier};
use super::modules::{DiceSystem, LockTarget, StatusTag, TagPolarity, VitalStyle};
use super::{npc, EntityKind, Event, Visibility, WorldDef, WorldState, TIME_ENTITY};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AdjudicationVerdict {
    Check,
    AutoSettle,
    RejectImpossible,
    NeedsReroute,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum ProposedEffect {
    ModifyResource { resource: String, delta: i64 },
    AdjustRelation { actor: String, measure: npc::Measure, amount: i64 },
    AddStatusTag {
        entity: String,
        key: String,
        label: String,
        #[serde(default)]
        polarity: TagPolarity,
        #[serde(default)]
        check_modifier: i64,
        #[serde(default = "default_tag_turns")]
        turns: u8,
    },
    ClearStatusTag { entity: String, key: String },
    SetSlot { entity: String, slot: String, value: String },
}

fn default_tag_turns() -> u8 {
    2
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdjudicationProposal {
    pub verdict: AdjudicationVerdict,
    #[serde(default)]
    pub action_summary: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub attribute: Option<String>,
    #[serde(default)]
    pub ability: Option<String>,
    #[serde(default)]
    pub difficulty: DifficultyTier,
    #[serde(default)]
    pub circumstance: Circumstance,
    #[serde(default)]
    pub on_success: Vec<ProposedEffect>,
    #[serde(default)]
    pub on_partial: Vec<ProposedEffect>,
    #[serde(default)]
    pub on_failure: Vec<ProposedEffect>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ClampOutput {
    pub events: Vec<Event>,
    pub clamp_notes: Vec<String>,
    pub yielded_resource: bool,
    pub newly_added_tags: BTreeSet<(String, String)>,
}

/// C10 通用锁定守卫（供自由行动与阶段 D 幕后导演共用）。
pub(crate) fn check_lock_guard(state: &WorldState, target: &LockTarget) -> Result<(), String> {
    if state.is_locked(target) {
        return Err(format!("C10 锁定守卫拦截：目标 {:?} 已被玩家锁定，禁止改写", target));
    }
    Ok(())
}

/// 组装一次检定的全部合法本地修正项（属性修正 + 功法加值 + VitalBand 修正 + 玩家活跃 StatusTag 修正）。
pub(crate) fn collect_check_modifiers(
    world: &WorldDef,
    state: &WorldState,
    attribute_key: Option<&str>,
    ability_key: Option<&str>,
) -> Vec<RollModifier> {
    let mut modifiers = Vec::new();
    let Some(modules) = &world.modules else {
        return modifiers;
    };

    if let Some(attr_key) = attribute_key {
        if let Some(attr_def) = modules.attribute_def(attr_key) {
            let effective = state.effective_attribute(world, attr_key);
            let value = modules.attribute_check_modifier(effective);
            if value != 0 {
                modifiers.push(RollModifier {
                    label: attr_def.name.clone(),
                    value,
                });
            }
        }
    }

    if let Some(ab_key) = ability_key {
        if state.ability_level(ab_key) >= 1 {
            if let Some(ab_def) = modules.ability_def(ab_key) {
                if ab_def.check_bonus != 0 {
                    modifiers.push(RollModifier {
                        label: ab_def.name.clone(),
                        value: ab_def.check_bonus,
                    });
                }
            }
        }
    }

    if let Some(vitals) = &modules.vitals {
        for vdef in &vitals.defs {
            if let Some(band) = state.vital_band(world, &vdef.key) {
                if band.check_modifier != 0 {
                    modifiers.push(RollModifier {
                        label: band.label.clone(),
                        value: band.check_modifier,
                    });
                }
            }
        }
    }

    if let Some(tags) = state.status_tags.get(&world.player) {
        for tag in tags {
            if tag.check_modifier != 0 {
                modifiers.push(RollModifier {
                    label: tag.label.clone(),
                    value: tag.check_modifier,
                });
            }
        }
    }

    modifiers
}

/// C8：若自由行动动用了已习得功法/非凡能力，在投骰前强制预扣 `AbilityDef.cost` 并先通过防软锁检验。
pub(crate) fn deduct_ability_cost(
    world: &WorldDef,
    state: &WorldState,
    remaining_steps: &[Step],
    ability_key: Option<&str>,
) -> Result<(Vec<Event>, Option<String>), String> {
    let Some(ab_key) = ability_key else {
        return Ok((Vec::new(), None));
    };
    let Some(ab_def) = world.modules.as_ref().and_then(|m| m.ability_def(ab_key)) else {
        return Ok((Vec::new(), None));
    };
    if state.ability_level(ab_key) <= 0 {
        return Err(format!("尚未习得「{}」，无法施展", ab_def.name));
    }
    let mut events = Vec::new();
    let mut working = state.clone();
    for (res, &amount) in &ab_def.cost {
        if amount <= 0 {
            continue;
        }
        let label = world
            .modules
            .as_ref()
            .and_then(|m| {
                m.vital_def(res)
                    .map(|v| v.label.as_str())
                    .or_else(|| m.currency_def(res).map(|c| c.name.as_str()))
            })
            .unwrap_or(res.as_str());
        let floor = world
            .modules
            .as_ref()
            .and_then(|m| m.vital_def(res))
            .map_or(0, |v| v.min);
        let current = working.resources.get(res).copied().unwrap_or(0);
        if current - amount < floor {
            return Err(format!("{label}不足（施展「{}」需要 {amount} 点{label}）", ab_def.name));
        }
        let ev = Event::ResourceChanged {
            resource: res.clone(),
            delta: -amount,
            value: current - amount,
        };
        working.apply(&ev);
        events.push(ev);
    }
    if !events.is_empty() && !verify_no_softlock(world, state, remaining_steps, &events) {
        return Err(format!("此刻保留资源为推进本章所必需，暂不可消耗资源施展「{}」", ab_def.name));
    }
    Ok((events, Some(ab_def.key.clone())))
}

/// 统计本章在当前地点是否已发生过自由行动正向资源产出（C4）。
fn has_yielded_resource_here_in_chapter(chapter_events: &[Event], location: &str) -> bool {
    chapter_events.iter().any(|ev| {
        matches!(
            ev,
            Event::FreeActionSettled {
                location: Some(loc),
                yielded_resource: true,
                ..
            } if loc == location
        )
    })
}

/// 统计本章对指定 NPC 由自由行动带来的正向信任/好感累计增量（C5）。
fn chapter_free_action_relation_gain(chapter_events: &[Event], actor: &str, measure: npc::Measure) -> i64 {
    chapter_events
        .iter()
        .filter_map(|ev| match ev {
            Event::NpcMoodChanged {
                actor: a,
                stimulus,
                before,
                after,
            } if a == actor && stimulus == "FREE_ACTION" => {
                let diff = (after.get(measure) - before.get(measure)).round() as i64;
                (diff > 0).then_some(diff)
            }
            _ => None,
        })
        .sum()
}

/// 执行 `ClampPolicy C1–C10`，把 AI 候选效果列表安全转化为通过防软锁检验的合法 `Event` 列表。
pub(crate) fn clamp_proposed_effects(
    world: &WorldDef,
    state_after_cost: &WorldState,
    chapter_events: &[Event],
    remaining_steps: &[Step],
    outcome: Option<CheckOutcomeTier>,
    proposed: &[ProposedEffect],
    action_source: &str,
) -> ClampOutput {
    let mut out = ClampOutput::default();
    let mut working = state_after_cost.clone();
    let anchors = protected_anchors(world, state_after_cost, remaining_steps);
    let already_yielded_here = has_yielded_resource_here_in_chapter(chapter_events, &state_after_cost.location);

    let is_crit_success = outcome == Some(CheckOutcomeTier::CriticalSuccess);
    let is_crit_failure = outcome == Some(CheckOutcomeTier::CriticalFailure);
    let is_d100 = world
        .modules
        .as_ref()
        .and_then(|m| m.dice.as_ref())
        .is_some_and(|d| d.system == DiceSystem::D100Percentile);

    // 同回合累计账本：防单轮多条同类提案叠加绕过上限
    let mut turn_vital_pos = BTreeMap::<String, i64>::new();
    let mut turn_vital_neg = BTreeMap::<String, i64>::new();
    let mut turn_res_pos = BTreeMap::<String, i64>::new();
    let mut turn_res_neg = BTreeMap::<String, i64>::new();
    let mut turn_rel_pos = BTreeMap::<(String, u8), i64>::new();
    let mut turn_rel_neg = BTreeMap::<(String, u8), i64>::new();

    for effect in proposed {
        match effect {
            ProposedEffect::SetSlot { entity, slot, value } => {
                if entity == TIME_ENTITY {
                    out.clamp_notes.push("C2 拦截：自由行动禁止直接篡改时间状态".into());
                    continue;
                }
                let Some(ent) = world.entity(entity) else {
                    out.clamp_notes.push(format!("C2 忽略：实体「{entity}」不存在"));
                    continue;
                };
                let reachable = entity == &world.player
                    || working.holds(world, entity)
                    || working.location_of(world, entity).as_deref() == Some(working.location.as_str());
                if !reachable {
                    out.clamp_notes.push(format!("C2 拦截：「{}」不在当前场景，不可修改其状态", ent.name));
                    continue;
                }
                let Some(slot_def) = ent.slots.get(slot) else {
                    out.clamp_notes.push(format!("C2 忽略：「{}」没有状态槽「{slot}」", ent.name));
                    continue;
                };
                if slot_def.visibility == Visibility::Hidden {
                    out.clamp_notes.push(format!("C2 拦截：禁止通过自由行动修改隐藏状态槽「{}.{slot}」", ent.name));
                    continue;
                }
                if !slot_def.values.contains(value) {
                    out.clamp_notes.push(format!("C2 忽略：「{}.{slot}」不支持取值「{value}」", ent.name));
                    continue;
                }
                // C10 玩家锁定守卫
                let lock_target = LockTarget::Slot { entity: entity.clone(), slot: slot.clone() };
                if let Err(note) = check_lock_guard(&working, &lock_target) {
                    out.clamp_notes.push(note);
                    continue;
                }
                // C2 必经机关防跳关
                let slot_key = (entity.clone(), slot.clone());
                if let Some(protected_values) = anchors.protected_slot_goals.get(&slot_key) {
                    if protected_values.contains(value) {
                        out.clamp_notes.push(format!(
                            "C2 防跳关拦截：「{}.{slot} -> {value}」为当前章受前置保护的步骤目标",
                            ent.name
                        ));
                        continue;
                    }
                }
                let from = working.slot(entity, slot).unwrap_or_default().to_string();
                if &from == value {
                    continue;
                }
                let ev = Event::SlotChanged {
                    entity: entity.clone(),
                    slot: slot.clone(),
                    from,
                    to: value.clone(),
                };
                working.apply(&ev);
                out.events.push(ev);
            }

            ProposedEffect::ModifyResource { resource, delta } => {
                if *delta == 0 {
                    continue;
                }
                // 分支 1：VitalDef 动态条（C3）
                if let Some(vdef) = world.modules.as_ref().and_then(|m| m.vital_def(resource)) {
                    let eff_max = working.effective_vital_max(world, resource).unwrap_or(vdef.max);
                    let current = working.resources.get(resource).copied().unwrap_or(vdef.initial);
                    if *delta > 0 {
                        let base_cap = ((eff_max * 15) / 100).max(2);
                        let cap = if is_crit_success { (base_cap * 3 + 1) / 2 } else { base_cap };
                        let used = *turn_vital_pos.get(resource).unwrap_or(&0);
                        let allow = (cap - used).max(0);
                        let applied_delta = (*delta).min(allow);
                        if applied_delta < *delta {
                            out.clamp_notes.push(format!("C3 钳制：「{}」单轮正向恢复上限 +{cap}", vdef.label));
                        }
                        if applied_delta <= 0 {
                            continue;
                        }
                        let next = (current + applied_delta).min(eff_max);
                        let actual = next - current;
                        if actual == 0 {
                            continue;
                        }
                        *turn_vital_pos.entry(resource.clone()).or_insert(0) += actual;
                        let ev = Event::ResourceChanged { resource: resource.clone(), delta: actual, value: next };
                        working.apply(&ev);
                        out.events.push(ev);
                    } else {
                        let pct = if is_crit_failure { 35 } else { 25 };
                        let cap = ((eff_max * pct) / 100).max(3);
                        let used = *turn_vital_neg.get(resource).unwrap_or(&0);
                        let allow = (cap - used).max(0);
                        let mag = (-*delta).min(allow);
                        if mag < (-*delta) {
                            out.clamp_notes.push(format!("C3 钳制：「{}」单轮负向损耗上限 -{cap}", vdef.label));
                        }
                        if mag <= 0 {
                            continue;
                        }
                        let is_lethal_vital = matches!(vdef.style, VitalStyle::Health | VitalStyle::Sanity);
                        let floor = if is_lethal_vital { (vdef.min + 1).max(1) } else { vdef.min };
                        let mut hit_floor = false;
                        let next = if is_lethal_vital {
                            if current > floor {
                                let clamped = (current - mag).max(floor);
                                if current - mag < floor {
                                    hit_floor = true;
                                }
                                clamped
                            } else {
                                // 已处于锁血线以下时不误回血，也不继续致死
                                hit_floor = true;
                                current
                            }
                        } else {
                            (current - mag).max(vdef.min)
                        };
                        let actual = next - current;
                        if actual != 0 {
                            *turn_vital_neg.entry(resource.clone()).or_insert(0) += -actual;
                            let ev = Event::ResourceChanged { resource: resource.clone(), delta: actual, value: next };
                            working.apply(&ev);
                            out.events.push(ev);
                        }
                        if hit_floor {
                            out.clamp_notes.push(format!("C3 锁血保护：「{}」触及安全底线 {floor}，转为危急状态标签", vdef.label));
                            let (tag_key, tag_label, penalty) = match vdef.style {
                                VitalStyle::Sanity => ("sanity_verge", "耳畔狂语", if is_d100 { -15 } else { -2 }),
                                _ => ("vital_critical", "气血濒危", if is_d100 { -15 } else { -2 }),
                            };
                            attach_status_tag(
                                &mut working,
                                &mut out,
                                &world.player,
                                StatusTag {
                                    key: tag_key.into(),
                                    label: tag_label.into(),
                                    polarity: TagPolarity::Debuff,
                                    check_modifier: penalty,
                                    remaining_turns: Some(2),
                                    source: "锁血保护".into(),
                                },
                            );
                        }
                    }
                    continue;
                }

                // 分支 2：CurrencyDef 货币（C4）
                if let Some(cdef) = world.modules.as_ref().and_then(|m| m.currency_def(resource)) {
                    let current = working.resources.get(resource).copied().unwrap_or(cdef.initial);
                    if *delta > 0 {
                        if already_yielded_here || out.yielded_resource {
                            out.clamp_notes.push(format!("C4 防刷取拦截：本章在当前地点已获得过资源收益，屏蔽「{}」产出", cdef.name));
                            continue;
                        }
                        let base_cap = cdef.free_action_delta_cap.max(0);
                        let cap = if is_crit_success && base_cap > 0 {
                            (base_cap * 3 + 1) / 2
                        } else {
                            base_cap
                        };
                        let used = *turn_res_pos.get(resource).unwrap_or(&0);
                        let allow = (cap - used).max(0);
                        let actual = (*delta).min(allow);
                        if actual < *delta {
                            out.clamp_notes.push(format!("C4 钳制：「{}」单轮正向收益上限 +{cap}", cdef.name));
                        }
                        if actual <= 0 {
                            continue;
                        }
                        *turn_res_pos.entry(resource.clone()).or_insert(0) += actual;
                        out.yielded_resource = true;
                        let next = current + actual;
                        let ev = Event::ResourceChanged { resource: resource.clone(), delta: actual, value: next };
                        working.apply(&ev);
                        out.events.push(ev);
                    } else {
                        let neg_cap = cdef.free_action_delta_cap.max(2);
                        let used = *turn_res_neg.get(resource).unwrap_or(&0);
                        let allow = (neg_cap - used).max(0);
                        let mag = (-*delta).min(allow).min(current.max(0));
                        if mag <= 0 {
                            continue;
                        }
                        *turn_res_neg.entry(resource.clone()).or_insert(0) += mag;
                        let ev = Event::ResourceChanged { resource: resource.clone(), delta: -mag, value: current - mag };
                        working.apply(&ev);
                        out.events.push(ev);
                    }
                    continue;
                }

                // 分支 3：普通已有资源（C4，禁止凭空造键）
                let Some(&current) = working.resources.get(resource) else {
                    out.clamp_notes.push(format!("C4 拦截：禁止自由行动凭空创建未声明资源「{resource}」"));
                    continue;
                };
                if *delta > 0 {
                    if already_yielded_here || out.yielded_resource {
                        out.clamp_notes.push(format!("C4 防刷取拦截：本章在当前地点已获得过资源收益，屏蔽「{resource}」产出"));
                        continue;
                    }
                    let used = *turn_res_pos.get(resource).unwrap_or(&0);
                    let allow = (1 - used).max(0);
                    let actual = (*delta).min(allow);
                    if actual < *delta {
                        out.clamp_notes.push(format!("C4 钳制：普通资源「{resource}」单轮正向增量上限 +1"));
                    }
                    if actual <= 0 {
                        continue;
                    }
                    *turn_res_pos.entry(resource.clone()).or_insert(0) += actual;
                    out.yielded_resource = true;
                    let ev = Event::ResourceChanged { resource: resource.clone(), delta: actual, value: current + actual };
                    working.apply(&ev);
                    out.events.push(ev);
                } else {
                    let used = *turn_res_neg.get(resource).unwrap_or(&0);
                    let allow = (2 - used).max(0);
                    let mag = (-*delta).min(allow).min(current.max(0));
                    if mag < (-*delta) {
                        out.clamp_notes.push(format!("C4 钳制：普通资源「{resource}」单轮消耗上限 -2"));
                    }
                    if mag <= 0 {
                        continue;
                    }
                    *turn_res_neg.entry(resource.clone()).or_insert(0) += mag;
                    let ev = Event::ResourceChanged { resource: resource.clone(), delta: -mag, value: current - mag };
                    working.apply(&ev);
                    out.events.push(ev);
                }
            }

            ProposedEffect::AdjustRelation { actor, measure, amount } => {
                if *amount == 0 {
                    continue;
                }
                let Some(ent) = world.entity(actor).filter(|e| e.kind == EntityKind::Actor && e.key != world.player) else {
                    out.clamp_notes.push(format!("C5 忽略：目标人物「{actor}」不存在"));
                    continue;
                };
                if working.location_of(world, actor).as_deref() != Some(working.location.as_str()) {
                    out.clamp_notes.push(format!("C5 拦截：「{}」不在当前场景，不可修改关系", ent.name));
                    continue;
                }
                let m_id = measure_id(*measure);
                let key = (actor.clone(), m_id);
                let clamped = if *amount > 0 {
                    let per_turn_cap = if is_crit_success { 8 } else { 5 };
                    let used_turn = *turn_rel_pos.get(&key).unwrap_or(&0);
                    let mut allow = (per_turn_cap - used_turn).max(0);
                    if matches!(measure, npc::Measure::Trust | npc::Measure::Affinity) {
                        let used_chapter = chapter_free_action_relation_gain(chapter_events, actor, *measure) + used_turn;
                        allow = allow.min((10 - used_chapter).max(0));
                    }
                    let actual = (*amount).min(allow);
                    if actual < *amount {
                        out.clamp_notes.push(format!(
                            "C5 钳制：「{}」的{}受单轮/单章自由行动上限约束（实际 +{actual}）",
                            ent.name,
                            measure.label()
                        ));
                    }
                    if actual <= 0 {
                        continue;
                    }
                    *turn_rel_pos.entry(key).or_insert(0) += actual;
                    actual
                } else {
                    let per_turn_cap = if is_crit_failure { 12 } else { 8 };
                    let used_turn = *turn_rel_neg.get(&key).unwrap_or(&0);
                    let allow = (per_turn_cap - used_turn).max(0);
                    let mag = (-*amount).min(allow);
                    if mag < (-*amount) {
                        out.clamp_notes.push(format!(
                            "C5 钳制：「{}」的{}负向幅度上限 -{per_turn_cap}",
                            ent.name,
                            measure.label()
                        ));
                    }
                    if mag <= 0 {
                        continue;
                    }
                    *turn_rel_neg.entry(key).or_insert(0) += mag;
                    -mag
                };
                let before = working.mood(actor);
                let after = before.adjusted(*measure, clamped);
                if after == before {
                    continue;
                }
                let ev = Event::NpcMoodChanged {
                    actor: actor.clone(),
                    stimulus: "FREE_ACTION".into(),
                    before,
                    after,
                };
                working.apply(&ev);
                out.events.push(ev);
            }

            ProposedEffect::AddStatusTag { entity, key, label, polarity, check_modifier, turns } => {
                if key.trim().is_empty() || label.trim().is_empty() {
                    continue;
                }
                let Some(ent) = world.entity(entity) else {
                    out.clamp_notes.push(format!("C7 忽略：实体「{entity}」不存在"));
                    continue;
                };
                let reachable = entity == &world.player
                    || working.location_of(world, entity).as_deref() == Some(working.location.as_str());
                if !reachable {
                    out.clamp_notes.push(format!("C7 拦截：「{}」不在场，不可挂载状态标签", ent.name));
                    continue;
                }
                let max_mod = if is_d100 { 15 } else { 2 };
                let clamped_mod = (*check_modifier).clamp(-max_mod, max_mod);
                if clamped_mod != *check_modifier {
                    out.clamp_notes.push(format!("C7 钳制：状态标签「{label}」修正值已钳制到 [{}, +{}]", -max_mod, max_mod));
                }
                let clamped_turns = (*turns).clamp(1, 3);
                if clamped_turns != *turns {
                    out.clamp_notes.push(format!("C7 钳制：状态标签「{label}」持续回合已钳制到 1–3 回合"));
                }
                attach_status_tag(
                    &mut working,
                    &mut out,
                    entity,
                    StatusTag {
                        key: key.trim().to_string(),
                        label: label.trim().to_string(),
                        polarity: *polarity,
                        check_modifier: clamped_mod,
                        remaining_turns: Some(clamped_turns),
                        source: action_source.to_string(),
                    },
                );
            }

            ProposedEffect::ClearStatusTag { entity, key } => {
                let Some(existing) = working
                    .status_tags
                    .get(entity)
                    .and_then(|list| list.iter().find(|t| t.key == *key))
                    .cloned()
                else {
                    continue;
                };
                let ev = Event::StatusTagExpired {
                    entity: entity.clone(),
                    key: existing.key,
                    label: existing.label,
                };
                working.apply(&ev);
                out.events.push(ev);
            }
        }
    }

    // C9：终极 chapter::simulate() 防软锁沙箱兜底（剥离任何导致剩余步骤无解的资源/槽位/关系事件）
    if !out.events.is_empty() && !verify_no_softlock(world, state_after_cost, remaining_steps, &out.events) {
        let mut kept = Vec::new();
        let mut running = state_after_cost.clone();
        for ev in out.events.drain(..) {
            let risky = matches!(
                ev,
                Event::ResourceChanged { .. } | Event::SlotChanged { .. } | Event::NpcMoodChanged { .. }
            );
            if risky && !verify_no_softlock(world, &running, remaining_steps, std::slice::from_ref(&ev)) {
                out.clamp_notes.push(format!("C9 防软锁拦截：已剥离可能导致本章剩余步骤无解的状态变更（{:?}）", ev));
                continue;
            }
            running.apply(&ev);
            kept.push(ev);
        }
        // 兜底复核整体组合（防两项事件叠加触发软锁）
        if !verify_no_softlock(world, state_after_cost, remaining_steps, &kept) {
            kept.retain(|ev| !matches!(ev, Event::ResourceChanged { .. } | Event::SlotChanged { .. } | Event::NpcMoodChanged { .. }));
            out.clamp_notes.push("C9 防软锁兜底：组合效果影响本章可达性，已剥离高危状态变更".into());
        }
        out.events = kept;
    }

    out
}

fn attach_status_tag(working: &mut WorldState, out: &mut ClampOutput, entity: &str, tag: StatusTag) {
    let existing_list = working.status_tags.get(entity);
    let already_has_key = existing_list.is_some_and(|list| list.iter().any(|t| t.key == tag.key));
    if !already_has_key {
        if let Some(oldest) = existing_list.filter(|list| list.len() >= 3).and_then(|list| list.first()).cloned() {
            let expire = Event::StatusTagExpired {
                entity: entity.to_string(),
                key: oldest.key,
                label: oldest.label,
            };
            working.apply(&expire);
            out.events.push(expire);
        }
    }
    out.newly_added_tags.insert((entity.to_string(), tag.key.clone()));
    let add = Event::StatusTagAdded {
        entity: entity.to_string(),
        tag,
    };
    working.apply(&add);
    out.events.push(add);
}

fn measure_id(measure: npc::Measure) -> u8 {
    match measure {
        npc::Measure::Trust => 0,
        npc::Measure::Affinity => 1,
        npc::Measure::Warmth => 2,
        npc::Measure::Anger => 3,
        npc::Measure::Fear => 4,
    }
}

/// C7：在实质行动或自由行动回合末尾统一执行一次状态标签衰减（多段 `travel()` 单回合仅计 1 次；跳过本回合刚挂载的新标签）。
pub(crate) fn tick_status_tags(
    state: &WorldState,
    newly_added: &BTreeSet<(String, String)>,
    clear_debuffs: bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    for (entity, tags) in &state.status_tags {
        for tag in tags {
            if newly_added.contains(&(entity.clone(), tag.key.clone())) {
                continue;
            }
            if clear_debuffs && (tag.polarity == TagPolarity::Debuff || tag.check_modifier < 0) {
                events.push(Event::StatusTagExpired {
                    entity: entity.clone(),
                    key: tag.key.clone(),
                    label: tag.label.clone(),
                });
                continue;
            }
            let Some(rem) = tag.remaining_turns else {
                continue;
            };
            if rem <= 1 {
                events.push(Event::StatusTagExpired {
                    entity: entity.clone(),
                    key: tag.key.clone(),
                    label: tag.label.clone(),
                });
            } else {
                events.push(Event::StatusTagTicked {
                    entity: entity.clone(),
                    key: tag.key.clone(),
                    remaining_turns: rem - 1,
                });
            }
        }
    }
    events
}
