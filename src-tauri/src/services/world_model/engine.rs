//! 状态与执行器：状态由初始状态加事件重放得到；动作先判断可不可做，再按顺序执行声明的效果，
//! 产出事件。执行器只读世界定义与当前状态，不写库；写库与重放见 store。
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::modules::{LockTarget, StatusTag, VitalBand};
use super::npc::Mood;
use super::{ActionDef, Condition, EffectKind, EntityKind, Event, Place, Verb, Visibility, WorldDef, TIME_ENTITY, TIME_SLOT};

/// JSON 对象键只能为字符串，因此将 `(entity, slot) -> value` 映射序列化为按 BTreeMap 顺序排列的数组，无分隔符冲突且 100% 确定性。
pub(crate) mod slot_map_serde {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        map: &BTreeMap<(String, String), String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let entries = map
            .iter()
            .map(|((entity, slot), value)| (entity.as_str(), slot.as_str(), value.as_str()))
            .collect::<Vec<_>>();
        entries.serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<(String, String), String>, D::Error> {
        let entries = Vec::<(String, String, String)>::deserialize(deserializer)?;
        Ok(entries
            .into_iter()
            .map(|(entity, slot, value)| ((entity, slot), value))
            .collect())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorldState {
    pub location: String,
    #[serde(with = "slot_map_serde")]
    pub slots: BTreeMap<(String, String), String>,
    pub items: BTreeMap<String, Place>,
    pub actors: BTreeMap<String, String>,
    pub revealed: BTreeSet<String>,
    pub heard: BTreeSet<String>,
    pub resources: BTreeMap<String, i64>,
    pub unlocked: BTreeSet<String>,
    /// 人物的情绪与关系；没有记录的人按默认（平静、信任 50）
    pub npcs: BTreeMap<String, Mood>,
    /// 角色基础属性（启用 modules.attributes 时初始化）
    pub attributes: BTreeMap<String, i64>,
    /// 当前境界/非凡序列 key（启用 modules.progression 时初始化）
    pub progression: Option<String>,
    /// 已习得功法/非凡能力等级（0 或缺省表示未习得）
    pub abilities: BTreeMap<String, i64>,
    /// 实体身上挂载的临时状态标签
    pub status_tags: BTreeMap<String, Vec<StatusTag>>,
    /// 自定义结构化扩展表运行时数据：sheet_key -> row_id -> (col_key -> value)
    pub sheets: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>,
    /// 玩家显式锁定的字段集合（供 ClampPolicy C10 与导演覆写守卫检查）
    pub locked_fields: BTreeSet<LockTarget>,
    /// 局势钟当前推进段数（arc_id -> current_segments）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub arcs: BTreeMap<String, i64>,
    /// 已触发的一次性 NPC 日程 id
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub fired_routines: BTreeSet<String>,
    /// 各地点遗留的可观察痕迹（location_key -> traces）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub location_traces: BTreeMap<String, Vec<String>>,
    /// 累计尚未消费的导演实质行动节拍（仅在 director_active 为 true 时递增）
    #[serde(default)]
    pub director_beats: u32,
    /// 当前世界是否启用了导演模块（用于 WorldState::apply 零节拍守卫）
    #[serde(default)]
    pub director_active: bool,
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
        if let Some(modules) = &world.modules {
            if let Some(attributes) = &modules.attributes {
                for def in &attributes.defs {
                    state.attributes.insert(def.key.clone(), def.initial);
                }
            }
            if let Some(vitals) = &modules.vitals {
                for def in &vitals.defs {
                    state.resources.entry(def.key.clone()).or_insert(def.initial);
                }
            }
            if let Some(economy) = &modules.economy {
                for def in &economy.currencies {
                    state.resources.entry(def.key.clone()).or_insert(def.initial);
                }
            }
            if let Some(progression) = &modules.progression {
                state.progression = Some(progression.initial.clone());
            }
            if let Some(abilities) = &modules.abilities {
                for def in &abilities.defs {
                    if def.initial_level > 0 {
                        state.abilities.insert(def.key.clone(), def.initial_level);
                    }
                }
            }
            if let Some(sheets) = &modules.sheets {
                for sheet in &sheets.defs {
                    let rows = sheet
                        .initial_rows
                        .iter()
                        .map(|row| (row.id.clone(), row.cells.clone()))
                        .collect::<BTreeMap<_, _>>();
                    state.sheets.insert(sheet.key.clone(), rows);
                }
            }
        }
        if let Some(director) = &world.director {
            state.director_active = true;
            for arc in &director.arcs {
                state.arcs.insert(arc.id.clone(), arc.initial_segments);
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
            Event::AttributeChanged { key, value, .. } => {
                self.attributes.insert(key.clone(), *value);
            }
            Event::ProgressionChanged { to, .. } => {
                self.progression = Some(to.clone());
            }
            Event::AbilityChanged { ability, level } => {
                if *level <= 0 {
                    self.abilities.remove(ability);
                } else {
                    self.abilities.insert(ability.clone(), *level);
                }
            }
            Event::StatusTagAdded { entity, tag } => {
                let list = self.status_tags.entry(entity.clone()).or_default();
                if let Some(existing) = list.iter_mut().find(|item| item.key == tag.key) {
                    *existing = tag.clone();
                } else {
                    list.push(tag.clone());
                }
            }
            Event::StatusTagTicked { entity, key, remaining_turns } => {
                if let Some(list) = self.status_tags.get_mut(entity) {
                    if let Some(existing) = list.iter_mut().find(|item| item.key == *key) {
                        existing.remaining_turns = Some(*remaining_turns);
                    }
                }
            }
            Event::StatusTagExpired { entity, key, .. } => {
                if let Some(list) = self.status_tags.get_mut(entity) {
                    list.retain(|item| item.key != *key);
                    if list.is_empty() {
                        self.status_tags.remove(entity);
                    }
                }
            }
            Event::SheetRowUpserted { sheet, row_id, cells } => {
                self.sheets
                    .entry(sheet.clone())
                    .or_default()
                    .insert(row_id.clone(), cells.clone());
            }
            Event::SheetRowDeleted { sheet, row_id } => {
                if let Some(rows) = self.sheets.get_mut(sheet) {
                    rows.remove(row_id);
                }
            }
            Event::FieldLocked { target } => {
                self.locked_fields.insert(target.clone());
            }
            Event::FieldUnlocked { target } => {
                self.locked_fields.remove(target);
            }
            Event::ActionPerformed { verb, .. } => {
                if self.director_active && super::director::is_substantial_verb(*verb) {
                    self.director_beats = self.director_beats.saturating_add(1);
                }
            }
            Event::FreeActionSettled { state_changed, .. } => {
                if self.director_active && *state_changed {
                    self.director_beats = self.director_beats.saturating_add(1);
                }
            }
            Event::OffscreenActorMoved { actor, from, to, trace_at_origin, routine_id, .. } => {
                self.actors.insert(actor.clone(), to.clone());
                if let Some(trace) = trace_at_origin.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let list = self.location_traces.entry(from.clone()).or_default();
                    if !list.iter().any(|existing| existing == trace) {
                        list.push(trace.to_string());
                    }
                }
                if let Some(id) = routine_id {
                    self.fired_routines.insert(id.clone());
                }
            }
            Event::OffscreenSlotChanged { entity, slot, to, routine_id, .. } => {
                self.slots.insert((entity.clone(), slot.clone()), to.clone());
                if let Some(id) = routine_id {
                    self.fired_routines.insert(id.clone());
                }
            }
            Event::OffscreenItemMoved { item, to, .. } => {
                self.items.insert(item.clone(), to.clone());
            }
            Event::DirectorArcAdvanced { arc, to, routine_id, .. } => {
                self.arcs.insert(arc.clone(), *to);
                if let Some(id) = routine_id {
                    self.fired_routines.insert(id.clone());
                }
            }
            Event::DirectorTicked { beats_consumed, .. } => {
                self.director_beats = self.director_beats.saturating_sub(*beats_consumed);
            }
            Event::SlotObserved { .. } | Event::ContentsSeen { .. }
            | Event::StatementsWithheld { .. } | Event::NpcRemembered { .. }
            | Event::DiceChecked { .. } | Event::KnowledgeUpdated { .. } => {}
        }
    }

    pub(crate) fn base_attribute(&self, world: &WorldDef, key: &str) -> i64 {
        self.attributes.get(key).copied().unwrap_or_else(|| {
            world
                .modules
                .as_ref()
                .and_then(|m| m.attribute_def(key))
                .map_or(0, |def| def.initial)
        })
    }

    pub(crate) fn effective_attribute(&self, world: &WorldDef, key: &str) -> i64 {
        let base = self.base_attribute(world, key);
        let bonus = world
            .modules
            .as_ref()
            .map_or(0, |m| m.attribute_bonus(self.progression.as_deref(), key));
        base + bonus
    }

    pub(crate) fn ability_level(&self, ability: &str) -> i64 {
        self.abilities.get(ability).copied().unwrap_or(0)
    }

    pub(crate) fn effective_vital_max(&self, world: &WorldDef, vital: &str) -> Option<i64> {
        world
            .modules
            .as_ref()?
            .effective_vital_max(self.progression.as_deref(), vital)
    }

    pub(crate) fn vital_band<'a>(&self, world: &'a WorldDef, vital: &str) -> Option<&'a VitalBand> {
        let def = world.modules.as_ref()?.vital_def(vital)?;
        let value = self.resources.get(vital).copied().unwrap_or(def.initial);
        def.band_for(value)
    }

    pub(crate) fn is_locked(&self, target: &LockTarget) -> bool {
        if self.locked_fields.contains(target) {
            return true;
        }
        if let LockTarget::SheetCell { sheet, row_id, .. } = target {
            return self.locked_fields.contains(&LockTarget::SheetRow {
                sheet: sheet.clone(),
                row_id: row_id.clone(),
            });
        }
        false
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
            Condition::Resource { resource, at_least, at_most } => {
                let value = self.resources.get(resource).copied().unwrap_or(0);
                at_least.is_none_or(|least| value >= least) && at_most.is_none_or(|most| value <= most)
            }
            Condition::Relation { actor, measure, at_least, at_most } => {
                let value = self.mood(actor).get(*measure);
                at_least.is_none_or(|least| value >= least as f64) && at_most.is_none_or(|most| value <= most as f64)
            }
            Condition::Attribute { key, at_least, at_most } => {
                let value = self.effective_attribute(world, key);
                at_least.is_none_or(|least| value >= least) && at_most.is_none_or(|most| value <= most)
            }
            Condition::VitalBand { vital, band } => {
                self.vital_band(world, vital).is_some_and(|current| current.id == *band)
            }
            Condition::Progression { at_least, exact } => {
                let Some(modules) = &world.modules else { return false };
                let Some(current_key) = self.progression.as_deref() else { return false };
                let Some(current_tier) = modules.tier_def(current_key) else { return false };
                let ok_exact = exact.as_deref().is_none_or(|wanted| current_key == wanted);
                let ok_least = at_least.as_deref().is_none_or(|wanted| {
                    modules.tier_def(wanted).is_some_and(|min_tier| current_tier.rank >= min_tier.rank)
                });
                ok_exact && ok_least
            }
            Condition::HasAbility { ability, min_level } => self.ability_level(ability) >= *min_level,
            Condition::ArcAt { arc, at_least } => {
                let current = self.arcs.get(arc).copied().unwrap_or_else(|| {
                    world
                        .director
                        .as_ref()
                        .and_then(|d| d.arcs.iter().find(|a| &a.id == arc))
                        .map_or(0, |a| a.initial_segments)
                });
                current >= *at_least
            }
            Condition::ActorAt { actor, location } => {
                self.location_of(world, actor).as_deref() == Some(location.as_str())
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
    for effect in &action.effects {
        if !effect.when.is_empty() {
            continue;
        }
        if let EffectKind::AdvanceProgression { to } = &effect.kind {
            check_progression_advance(world, state, to)?;
        }
    }
    Ok(())
}

fn check_progression_advance(world: &WorldDef, state: &WorldState, to: &str) -> Result<(), String> {
    let modules = world.modules.as_ref().ok_or("世界未启用境界/序列模块")?;
    let target = modules.tier_def(to).ok_or_else(|| format!("阶位「{to}」不存在"))?;
    if let Some(current_key) = state.progression.as_deref() {
        if let Some(current) = modules.tier_def(current_key) {
            if target.rank <= current.rank {
                return Err(format!("当前已是「{}」，无法晋升至「{}」", current.name, target.name));
            }
        }
    }
    for condition in &target.breakthrough_requires {
        if !state.holds_condition(world, condition) {
            return Err(format!("未满足突破条件：{}", unmet(world, condition)));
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
        Condition::Resource { resource, at_least, at_most } => {
            let label = world
                .modules
                .as_ref()
                .and_then(|m| {
                    m.vital_def(resource)
                        .map(|v| v.label.as_str())
                        .or_else(|| m.currency_def(resource).map(|c| c.name.as_str()))
                })
                .unwrap_or(resource.as_str());
            match (at_least, at_most) {
                (Some(least), None) => format!("{label}不够（需要 {least}）"),
                (None, Some(most)) => format!("{label}过高（需不超过 {most}）"),
                (Some(least), Some(most)) => format!("{label}需在 {least}–{most} 之间"),
                (None, None) => format!("{label}条件未满足"),
            }
        }
        Condition::Relation { actor, measure, at_least, .. } => match at_least {
            Some(_) => format!("{}的{}还不够", name(actor), measure.label()),
            None => format!("{}的{}太高了", name(actor), measure.label()),
        },
        Condition::Attribute { key, at_least, at_most } => {
            let label = world
                .modules
                .as_ref()
                .and_then(|m| m.attribute_def(key))
                .map_or(key.as_str(), |d| d.name.as_str());
            match (at_least, at_most) {
                (Some(least), None) => format!("{label}不够（需要 {least}）"),
                (None, Some(most)) => format!("{label}过高（需不超过 {most}）"),
                (Some(least), Some(most)) => format!("{label}需在 {least}–{most} 之间"),
                (None, None) => format!("{label}条件未满足"),
            }
        }
        Condition::VitalBand { vital, band } => {
            let vital_def = world.modules.as_ref().and_then(|m| m.vital_def(vital));
            let vlabel = vital_def.map_or(vital.as_str(), |d| d.label.as_str());
            let blabel = vital_def.and_then(|d| d.band(band)).map_or(band.as_str(), |b| b.label.as_str());
            format!("{vlabel}尚未处于「{blabel}」状态")
        }
        Condition::Progression { at_least, exact } => {
            let key = exact.as_deref().or(at_least.as_deref()).unwrap_or_default();
            let tlabel = world
                .modules
                .as_ref()
                .and_then(|m| m.tier_def(key))
                .map_or(key, |t| t.name.as_str());
            if exact.is_some() {
                format!("当前境界/序列还不是「{tlabel}」")
            } else {
                format!("尚未达到「{tlabel}」")
            }
        }
        Condition::HasAbility { ability, min_level } => {
            let alabel = world
                .modules
                .as_ref()
                .and_then(|m| m.ability_def(ability))
                .map_or(ability.as_str(), |a| a.name.as_str());
            if *min_level <= 1 {
                format!("尚未习得「{alabel}」")
            } else {
                format!("「{alabel}」等级不足（需要 {min_level} 级）")
            }
        }
        Condition::ArcAt { arc, at_least } => {
            let title = world
                .director
                .as_ref()
                .and_then(|d| d.arcs.iter().find(|a| &a.id == arc))
                .map_or(arc.as_str(), |a| a.title.as_str());
            format!("局势「{title}」尚未推进到第 {at_least} 阶段")
        }
        Condition::ActorAt { actor, location } => format!("{}此刻不在{}", name(actor), name(location)),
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
                let floor = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.vital_def(resource))
                    .map_or(0, |def| def.min);
                let current = working.resources.get(resource).copied().unwrap_or(0);
                let value = current - amount;
                if value < floor {
                    return Err(format!("{resource}不够（需要 {amount}）"));
                }
                Event::ResourceChanged { resource: resource.clone(), delta: -amount, value }
            }
            EffectKind::RestoreResource { resource, amount } => {
                let current = working.resources.get(resource).copied().unwrap_or(0);
                let raw = current + amount;
                let value = match working.effective_vital_max(world, resource) {
                    Some(max_val) => raw.min(max_val),
                    None => raw,
                };
                if value == current {
                    continue;
                }
                Event::ResourceChanged { resource: resource.clone(), delta: value - current, value }
            }
            EffectKind::DamageVital { vital, amount } => {
                let def = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.vital_def(vital))
                    .ok_or_else(|| format!("状态条「{vital}」不存在"))?;
                let effective_max = working.effective_vital_max(world, vital).unwrap_or(def.max);
                let current = working.resources.get(vital).copied().unwrap_or(def.initial);
                let value = (current - amount).clamp(def.min, effective_max);
                if value == current {
                    continue;
                }
                Event::ResourceChanged { resource: vital.clone(), delta: value - current, value }
            }
            EffectKind::AdjustAttribute { key, delta } => {
                let def = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.attribute_def(key))
                    .ok_or_else(|| format!("属性「{key}」不存在"))?;
                let current = working.base_attribute(world, key);
                let value = (current + delta).clamp(def.min, def.max);
                if value == current {
                    continue;
                }
                Event::AttributeChanged { key: key.clone(), delta: value - current, value }
            }
            EffectKind::AdvanceProgression { to } => {
                check_progression_advance(world, &working, to)?;
                let from = working.progression.clone().unwrap_or_default();
                Event::ProgressionChanged { from, to: to.clone() }
            }
            EffectKind::GrantAbility { ability, level } => {
                let def = world
                    .modules
                    .as_ref()
                    .and_then(|m| m.ability_def(ability))
                    .ok_or_else(|| format!("功法/能力「{ability}」不存在"))?;
                let current = working.ability_level(ability);
                let target = (*level).clamp(1, def.max_level);
                if target <= current {
                    continue;
                }
                Event::AbilityChanged { ability: ability.clone(), level: target }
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
