//! 状态与执行器：状态由初始状态加事件重放得到；动作先判断可不可做，再按顺序执行声明的效果，
//! 产出事件。执行器只读世界定义与当前状态，不写库；写库与重放见 store。
use std::collections::{BTreeMap, BTreeSet};

use super::npc::Mood;
use super::{ActionDef, Condition, EffectKind, EntityKind, Event, Place, Verb, Visibility, WorldDef, TIME_ENTITY, TIME_SLOT};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct WorldState {
    pub location: String,
    pub slots: BTreeMap<(String, String), String>,
    pub items: BTreeMap<String, Place>,
    pub actors: BTreeMap<String, String>,
    pub revealed: BTreeSet<String>,
    pub heard: BTreeSet<String>,
    pub resources: BTreeMap<String, i64>,
    pub unlocked: BTreeSet<String>,
    /// 人物的情绪与关系；没有记录的人按默认（平静、信任 50）
    pub npcs: BTreeMap<String, Mood>,
}

impl WorldState {
    pub(crate) fn initial(world: &WorldDef) -> Self {
        let mut state = WorldState {
            location: world.initial.location.clone(),
            items: world.initial.items.clone(),
            resources: world.initial.resources.clone(),
            ..Default::default()
        };
        if let Some(time) = &world.time {
            state.slots.insert((TIME_ENTITY.to_string(), TIME_SLOT.to_string()), time.start());
        }
        for entity in &world.entities {
            for (slot, def) in &entity.slots {
                state.slots.insert((entity.key.clone(), slot.clone()), def.initial.clone());
            }
            if entity.kind == EntityKind::Actor && entity.key != world.player {
                if let Some(location) = &entity.location {
                    state.actors.insert(entity.key.clone(), location.clone());
                }
            }
        }
        state
    }

    pub(crate) fn replay<'a>(world: &WorldDef, events: impl IntoIterator<Item = &'a Event>) -> Self {
        let mut state = Self::initial(world);
        for event in events {
            state.apply(event);
        }
        state
    }

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Arrived { location } => self.location = location.clone(),
            Event::SlotChanged { entity, slot, to, .. } => {
                self.slots.insert((entity.clone(), slot.clone()), to.clone());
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
            Event::ResourceChanged { resource, value, .. } => {
                self.resources.insert(resource.clone(), *value);
            }
            Event::Unlocked { location } => {
                self.unlocked.insert(location.clone());
            }
            Event::NpcMoodChanged { actor, after, .. } => {
                self.npcs.insert(actor.clone(), *after);
            }
            Event::ActionPerformed { .. } | Event::SlotObserved { .. } | Event::ContentsSeen { .. }
            | Event::StatementsWithheld { .. } | Event::NpcRemembered { .. } => {}
        }
    }

    pub(crate) fn mood(&self, actor: &str) -> Mood {
        self.npcs.get(actor).copied().unwrap_or_default()
    }

    pub(crate) fn slot(&self, entity: &str, slot: &str) -> Option<&str> {
        self.slots.get(&(entity.to_string(), slot.to_string())).map(String::as_str)
    }

    pub(crate) fn holds(&self, world: &WorldDef, item: &str) -> bool {
        self.items.get(item) == Some(&Place::HeldBy(world.player.clone()))
    }

    /// 实体此刻在哪个地点：地点是它自己，人物与物件看位置，物品顺着容器找。
    pub(crate) fn location_of(&self, world: &WorldDef, key: &str) -> Option<String> {
        let entity = world.entity(key)?;
        match entity.kind {
            EntityKind::Location => Some(key.to_string()),
            EntityKind::Actor if key == world.player => Some(self.location.clone()),
            EntityKind::Actor => self.actors.get(key).cloned(),
            EntityKind::Fixture => entity.location.clone(),
            EntityKind::Item => match self.items.get(key)? {
                Place::HeldBy(actor) => self.location_of(world, actor),
                Place::At(location) => Some(location.clone()),
                Place::In(fixture) => self.location_of(world, fixture),
                Place::Gone => None,
            },
        }
    }

    pub(crate) fn holds_condition(&self, world: &WorldDef, condition: &Condition) -> bool {
        match condition {
            Condition::At { location } => &self.location == location,
            Condition::Slot { entity, slot, value } => self.slot(entity, slot) == Some(value.as_str()),
            Condition::Holds { item } => self.holds(world, item),
            Condition::ItemAt { item, place } => self.items.get(item) == Some(place),
            Condition::Revealed { material } => self.revealed.contains(material),
            Condition::Heard { statement } => self.heard.contains(statement),
            Condition::Resource { resource, at_least } => self.resources.get(resource).copied().unwrap_or(0) >= *at_least,
            Condition::Relation { actor, measure, at_least, at_most } => {
                let value = self.mood(actor).get(*measure);
                at_least.is_none_or(|least| value >= least as f64) && at_most.is_none_or(|most| value <= most as f64)
            }
        }
    }

    /// 从当前地点能直接走到的地点：路线开着，或锁住的已解锁
    pub(crate) fn exits(&self, world: &WorldDef) -> Vec<String> {
        world.routes.iter()
            .filter(|route| route.from == self.location && (!route.locked || self.unlocked.contains(&route.to)))
            .map(|route| route.to.clone())
            .collect()
    }
}

/// 动作此刻能不能做；不能做时说明原因（给玩家看）。
pub(crate) fn availability(world: &WorldDef, state: &WorldState, action: &ActionDef) -> Result<(), String> {
    if let Some(target) = &action.target {
        let name = world.entity(target).map_or(target.as_str(), |entity| entity.name.as_str());
        if action.verb == Verb::Go {
            if &state.location == target {
                return Err(format!("你已经在{name}"));
            }
            if !state.exits(world).contains(target) {
                return Err(format!("从这里去不了{name}"));
            }
        } else {
            let kind = world.entity(target).map(|entity| entity.kind);
            // 用某样东西得先拿在手上（锁在柜子里的镜头布不能直接拿来擦镜片）
            if action.verb == Verb::Use && kind == Some(EntityKind::Item) && !state.holds(world, target) {
                return Err(format!("身上没有{name}"));
            }
            let reachable = match kind {
                Some(EntityKind::Item) => state.holds(world, target)
                    || state.location_of(world, target).as_deref() == Some(state.location.as_str()),
                _ => state.location_of(world, target).as_deref() == Some(state.location.as_str()),
            };
            if !reachable {
                return Err(format!("{name}不在这里"));
            }
            if action.verb == Verb::Take && state.holds(world, target) {
                return Err(format!("{name}已经在身上"));
            }
        }
    }
    for condition in &action.preconditions {
        if !state.holds_condition(world, condition) {
            return Err(unmet(world, condition));
        }
    }
    Ok(())
}

fn unmet(world: &WorldDef, condition: &Condition) -> String {
    let name = |key: &str| world.entity(key).map_or(key.to_string(), |entity| entity.name.clone());
    match condition {
        Condition::At { location } => format!("要先到{}", name(location)),
        Condition::Slot { entity, slot, value } => format!("{}的{slot}还不是「{value}」", name(entity)),
        Condition::Holds { item } => format!("身上没有{}", name(item)),
        Condition::ItemAt { item, .. } => format!("{}不在该在的地方", name(item)),
        Condition::Revealed { .. } => "还缺少要先查到的东西".into(),
        Condition::Heard { .. } => "还没听人说起这件事".into(),
        Condition::Resource { resource, at_least } => format!("{resource}不够（需要 {at_least}）"),
        Condition::Relation { actor, measure, at_least, .. } => match at_least {
            Some(_) => format!("{}的{}还不够", name(actor), measure.label()),
            None => format!("{}的{}太高了", name(actor), measure.label()),
        },
    }
}

/// 执行一个动作：可做时按顺序执行效果，返回产生的事件（调用方负责应用与保存）。
/// 带条件的效果按执行到这一步时的状态判断；资源不够或物品不在身上时整个动作不执行。
pub(crate) fn execute(world: &WorldDef, state: &WorldState, action_id: &str) -> Result<Vec<Event>, String> {
    let action = world.action(action_id).ok_or_else(|| format!("没有动作「{action_id}」"))?;
    availability(world, state, action)?;
    let mut working = state.clone();
    let mut events = vec![Event::ActionPerformed { action: action.id.clone(), verb: action.verb, target: action.target.clone() }];
    let push = |working: &mut WorldState, events: &mut Vec<Event>, event: Event| {
        working.apply(&event);
        events.push(event);
    };
    if let (Verb::Go, Some(target)) = (action.verb, &action.target) {
        let from = working.location.clone();
        push(&mut working, &mut events, Event::Arrived { location: target.clone() });
        // 路线声明了要走多久
        let segments = world.routes.iter().find(|route| route.from == from && &route.to == target).map_or(0, |route| route.time);
        for event in time_passes(world, &working, segments) {
            push(&mut working, &mut events, event);
        }
    }
    if let (Verb::Look | Verb::Search | Verb::Read, Some(target)) = (action.verb, &action.target) {
        for event in observe(world, &working, target) {
            push(&mut working, &mut events, event);
        }
    }
    for effect in &action.effects {
        if !effect.when.iter().all(|condition| working.holds_condition(world, condition)) {
            continue;
        }
        let event = match &effect.kind {
            EffectKind::SetSlot { entity, slot, value } => {
                let from = working.slot(entity, slot).unwrap_or_default().to_string();
                if &from == value {
                    continue;
                }
                Event::SlotChanged { entity: entity.clone(), slot: slot.clone(), from, to: value.clone() }
            }
            EffectKind::MoveItem { item, to } => {
                let from = working.items.get(item).cloned().ok_or_else(|| format!("物品「{item}」没有位置"))?;
                if from == Place::Gone {
                    return Err(format!("{}已经用掉了", world.entity(item).map_or(item.as_str(), |e| e.name.as_str())));
                }
                if &from == to {
                    continue;
                }
                Event::ItemMoved { item: item.clone(), from, to: to.clone() }
            }
            EffectKind::Reveal { material } => {
                if working.revealed.contains(material) {
                    continue;
                }
                Event::MaterialRevealed { material: material.clone() }
            }
            EffectKind::Unlock { location } => {
                if working.unlocked.contains(location) {
                    continue;
                }
                Event::Unlocked { location: location.clone() }
            }
            EffectKind::ConsumeResource { resource, amount } => {
                let value = working.resources.get(resource).copied().unwrap_or(0) - amount;
                if value < 0 {
                    return Err(format!("{resource}不够（需要 {amount}）"));
                }
                Event::ResourceChanged { resource: resource.clone(), delta: -amount, value }
            }
            EffectKind::RestoreResource { resource, amount } => {
                let value = working.resources.get(resource).copied().unwrap_or(0) + amount;
                Event::ResourceChanged { resource: resource.clone(), delta: *amount, value }
            }
            EffectKind::AdvanceTime { segments } => {
                for event in time_passes(world, &working, *segments) {
                    push(&mut working, &mut events, event);
                }
                continue;
            }
            EffectKind::AdjustRelation { actor, measure, amount } => {
                let before = working.mood(actor);
                let after = before.adjusted(*measure, *amount);
                if after == before {
                    continue;
                }
                Event::NpcMoodChanged { actor: actor.clone(), stimulus: "ACTION".into(), before, after }
            }
            EffectKind::ConsumeItem { item } => {
                if !working.holds(world, item) {
                    return Err(format!("身上没有{}", world.entity(item).map_or(item.as_str(), |e| e.name.as_str())));
                }
                Event::ItemMoved { item: item.clone(), from: Place::HeldBy(world.player.clone()), to: Place::Gone }
            }
        };
        push(&mut working, &mut events, event);
    }
    Ok(events)
}

/// 时间往后推进几段（没启用时间、或已是最后一段时没有变化）；人物的怒气与害怕随之淡去
fn time_passes(world: &WorldDef, state: &WorldState, segments: i64) -> Vec<Event> {
    let Some(time) = world.time.as_ref().filter(|_| segments > 0) else { return Vec::new() };
    let from = state.slot(TIME_ENTITY, TIME_SLOT).map(str::to_string).unwrap_or_else(|| time.start());
    let to = time.advance(&from, segments);
    if to == from {
        return Vec::new();
    }
    let index = |phase: &str| time.phases.iter().position(|candidate| candidate == phase).unwrap_or(0) as i64;
    let passed = index(&to) - index(&from);
    let mut events = vec![Event::SlotChanged { entity: TIME_ENTITY.into(), slot: TIME_SLOT.into(), from, to }];
    events.extend(super::npc::fade(world, state, passed));
    events
}

/// 看、翻、读一个实体：它「看过才知道」的状态记为已观察；物件或地点里放着的物品记为看到。
fn observe(world: &WorldDef, state: &WorldState, target: &str) -> Vec<Event> {
    let Some(entity) = world.entity(target) else { return Vec::new() };
    let mut events = entity.slots.iter()
        .filter(|(_, def)| def.visibility == Visibility::OnLook)
        .filter_map(|(slot, _)| state.slot(target, slot).map(|value| Event::SlotObserved {
            entity: target.to_string(), slot: slot.clone(), value: value.to_string() }))
        .collect::<Vec<_>>();
    let inside = |place: &Place| match entity.kind {
        EntityKind::Fixture => place == &Place::In(target.to_string()),
        EntityKind::Location => place == &Place::At(target.to_string()),
        _ => false,
    };
    let items = state.items.iter().filter(|(_, place)| inside(place)).map(|(item, _)| item.clone()).collect::<Vec<_>>();
    if matches!(entity.kind, EntityKind::Fixture | EntityKind::Location) {
        events.push(Event::ContentsSeen { container: target.to_string(), items });
    }
    events
}
