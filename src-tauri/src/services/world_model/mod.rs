//! 新世界的核心状态模型（架构重设计第 1 阶段，见 docs/状态机与整体架构重设计.md 第四节）。
//!
//! 世界定义（WorldDef）声明实体、物件、状态槽、物品位置、路线与带效果的动作；状态（WorldState）
//! = 初始状态 + 按顺序重放的事件（Event），不另存第二份。动作只能通过声明的效果改变状态；玩家已知
//! （Known）由事件推出，叙述与续章只用已知部分。本阶段只有模型与执行器，尚未接入游玩流程。
// 第 4 阶段接入游玩结算前，模型只被测试与分支复制使用；接入后删掉这一行
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub(crate) mod chapter;
pub(crate) mod checkpoint;
pub(crate) mod clamp;
pub(crate) mod continuation;
pub(crate) mod dice;
pub(crate) mod director;
pub(crate) mod draft;
pub(crate) mod input;
pub(crate) mod modules;
pub(crate) mod npc;
pub(crate) mod play;
pub(crate) mod recall;
mod engine;
pub(crate) mod known;
pub(crate) mod store;

// 第 4 阶段接入游玩结算后由游玩流程使用；在此之前只有测试与分支复制用到
#[allow(unused_imports)]
pub(crate) use engine::{execute, WorldState};
#[allow(unused_imports)]
pub(crate) use known::known_facts;

#[cfg(test)]
pub(crate) mod tests;

/// 固定的基本动词（设计 4.1）。世界只给出按钮文字与目标，不再自定义 intent。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Verb {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum EntityKind {
    Location,
    Actor,
    Item,
    /// 场景里的固定物件（灯座、抽屉、木箱）：不能拿走，可以有状态槽、材料和容纳物品
    Fixture,
}

/// 状态槽的可见性（设计 4.2）：在场就看得到 / 看过这个物件才知道 / 只能经材料或陈述得知
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Visibility {
    Visible,
    OnLook,
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SlotDef {
    pub values: Vec<String>,
    pub initial: String,
    pub visibility: Visibility,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EntityDef {
    pub key: String,
    pub kind: EntityKind,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// 物件与人物所在的地点（地点本身不填）
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub slots: BTreeMap<String, SlotDef>,
    /// 公开描述：地点、物件、物品的样子，人物的外貌与身份（叙述用，不是机制）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 人物资料（只有人物有）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ActorProfile>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActorProfile {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub biography: String,
    /// 自己的打算（不公开）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agenda: String,
    /// 玩家人物想做成什么
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub motivation: String,
    /// 性情（设计 4.18）：反应多大、多容易消气，0–1，不写按 0.5
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traits: Option<npc::Traits>,
}

/// 物品唯一的位置（设计 4.3）
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "key", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Place {
    HeldBy(String),
    At(String),
    In(String),
    /// 已经用掉
    Gone,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Route {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub locked: bool,
    /// 走这段路要推进几个时间段（只在启用时间的世界；默认不推进）
    #[serde(default, skip_serializing_if = "is_zero")]
    pub time: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// 世界的时间（设计 4.13，可选）：有限的几个时间段，按顺序推进，不会倒回去。
/// 此刻的时间是保留实体 `world` 的状态「时间」，条件可以写 {"type":"SLOT","entity":"world","slot":"时间","value":"入夜"}。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TimeDef {
    pub phases: Vec<String>,
    /// 开场时的时间段，默认第一个
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial: Option<String>,
}

/// 时间所在的保留实体与状态名
pub(crate) const TIME_ENTITY: &str = "world";
pub(crate) const TIME_SLOT: &str = "时间";

impl TimeDef {
    pub(crate) fn start(&self) -> String {
        self.initial.clone().or_else(|| self.phases.first().cloned()).unwrap_or_default()
    }

    /// 从 `current` 往后推进几段（到最后一段为止）
    pub(crate) fn advance(&self, current: &str, segments: i64) -> String {
        let at = self.phases.iter().position(|phase| phase == current).unwrap_or(0);
        let next = (at + segments.max(0) as usize).min(self.phases.len().saturating_sub(1));
        self.phases.get(next).cloned().unwrap_or_else(|| current.to_string())
    }
}

/// 前置条件与目标条件共用（设计 4.4、4.8）
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum Condition {
    At { location: String },
    Slot { entity: String, slot: String, value: String },
    Holds { item: String },
    ItemAt { item: String, place: Place },
    Revealed { material: String },
    Heard { statement: String },
    Resource {
        resource: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_least: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_most: Option<i64>,
    },
    /// 人物此刻的情绪或对玩家的关系（0–100）在范围内（设计 4.18）
    Relation {
        actor: String,
        measure: npc::Measure,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_least: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_most: Option<i64>,
    },
    /// 角色有效属性在范围内（可插拔模块 attributes）
    Attribute {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_least: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_most: Option<i64>,
    },
    /// 生命/精神条当前处于指定阈值区间（可插拔模块 vitals）
    VitalBand { vital: String, band: String },
    /// 境界/序列满足至少某阶或精确等于某阶（可插拔模块 progression）
    Progression {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_least: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exact: Option<String>,
    },
    /// 已习得指定功法/非凡能力且等级达标（可插拔模块 abilities）
    HasAbility {
        ability: String,
        #[serde(default = "default_ability_min_level")]
        min_level: i64,
    },
    /// 局势钟当前进度至少达到某段（需启用 model.director）
    ArcAt { arc: String, at_least: i64 },
    /// 某非玩家人物当前位于指定地点（可用于日程条件或陈述条件）
    ActorAt { actor: String, location: String },
}

fn default_ability_min_level() -> i64 {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum EffectKind {
    SetSlot { entity: String, slot: String, value: String },
    MoveItem { item: String, to: Place },
    Reveal { material: String },
    Unlock { location: String },
    ConsumeResource { resource: String, amount: i64 },
    RestoreResource { resource: String, amount: i64 },
    ConsumeItem { item: String },
    /// 推进时间（只在启用时间的世界）
    AdvanceTime { segments: i64 },
    /// 作者声明的改变关系的办法（送他一壶酒：信任 +15）；单次不超过 npc::MAX_ADJUST
    AdjustRelation { actor: String, measure: npc::Measure, amount: i64 },
    /// 生命/精神条折损（按 [min, effective_max] 钳制落库，不因触底导致动作报错）
    DamageVital { vital: String, amount: i64 },
    /// 调整角色基础属性（按 [min, max] 钳制落库）
    AdjustAttribute { key: String, delta: i64 },
    /// 境界/非凡序列单调晋升（要求目标 rank > 当前 rank 且满足 breakthroughRequires）
    AdvanceProgression { to: String },
    /// 习得或提升功法/非凡能力等级
    GrantAbility { ability: String, level: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Effect {
    #[serde(flatten)]
    pub kind: EffectKind,
    /// 带条件的效果：条件按执行到这一步时的状态判断
    #[serde(default)]
    pub when: Vec<Condition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionDef {
    pub id: String,
    pub verb: Verb,
    #[serde(default)]
    pub target: Option<String>,
    /// 作用对象（用擦镜布擦「透镜」）
    #[serde(default)]
    pub object: Option<String>,
    pub label: String,
    #[serde(default)]
    pub preconditions: Vec<Condition>,
    #[serde(default)]
    pub effects: Vec<Effect>,
}

/// 可观察材料：只写一次，挂在实体上，由 REVEAL 取得（设计 4.9）
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Material {
    pub id: String,
    pub title: String,
    pub content: String,
    pub holder: String,
}

/// 人物的一条陈述（仍是「某人说」，不是世界事实）
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Statement {
    pub id: String,
    pub actor: String,
    pub text: String,
    /// 只有这些条件此刻都成立时交谈才会说出（问过之后才说、信任够了才说）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InitialState {
    pub location: String,
    #[serde(default)]
    pub resources: BTreeMap<String, i64>,
    /// 每件物品的初始位置；每件物品都必须有
    #[serde(default)]
    pub items: BTreeMap<String, Place>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorldDef {
    /// 玩家扮演的人物
    pub player: String,
    pub entities: Vec<EntityDef>,
    #[serde(default)]
    pub routes: Vec<Route>,
    #[serde(default)]
    pub actions: Vec<ActionDef>,
    #[serde(default)]
    pub materials: Vec<Material>,
    #[serde(default)]
    pub statements: Vec<Statement>,
    pub initial: InitialState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<TimeDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<modules::WorldModules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub director: Option<director::DirectorDef>,
}

impl WorldDef {
    pub(crate) fn entity(&self, key: &str) -> Option<&EntityDef> {
        self.entities.iter().find(|entity| entity.key == key)
    }

    pub(crate) fn action(&self, id: &str) -> Option<&ActionDef> {
        self.actions.iter().find(|action| action.id == id)
    }

    fn kind_of(&self, key: &str) -> Option<EntityKind> {
        self.entity(key).map(|entity| entity.kind)
    }

    /// 世界定义本身的一致性：标识唯一、引用存在、状态槽取值合法、每件物品恰好一个位置。
    /// 错误写明是哪个实体、动作或字段，便于作者修订。
    pub(crate) fn validate(&self) -> Result<(), String> {
        let mut keys = BTreeSet::new();
        for entity in &self.entities {
            if entity.key.trim().is_empty() || entity.name.trim().is_empty() {
                return Err("实体的 key 与 name 不能为空".into());
            }
            if !keys.insert(entity.key.as_str()) {
                return Err(format!("实体标识「{}」重复", entity.key));
            }
            match entity.kind {
                EntityKind::Location if entity.location.is_some() => {
                    return Err(format!("地点「{}」不能再写所在地点", entity.name));
                }
                EntityKind::Actor | EntityKind::Fixture => {
                    let place = entity.location.as_deref().ok_or_else(|| format!("「{}」缺少所在地点", entity.name))?;
                    if self.kind_of(place) != Some(EntityKind::Location) {
                        return Err(format!("「{}」所在的「{place}」不是地点", entity.name));
                    }
                }
                EntityKind::Item if entity.location.is_some() => {
                    return Err(format!("物品「{}」的位置只写在 initial.items 里", entity.name));
                }
                _ => {}
            }
            for (slot, def) in &entity.slots {
                if def.values.len() < 2 || def.values.iter().collect::<BTreeSet<_>>().len() != def.values.len() {
                    return Err(format!("「{}」的状态「{slot}」至少要有两个不同的取值", entity.name));
                }
                if !def.values.contains(&def.initial) {
                    return Err(format!("「{}」的状态「{slot}」初始值「{}」不在取值里", entity.name, def.initial));
                }
            }
        }
        if let Some(time) = &self.time {
            if time.phases.len() < 2 || time.phases.iter().collect::<BTreeSet<_>>().len() != time.phases.len() {
                return Err("时间至少要有两个不同的时间段".into());
            }
            if !time.phases.contains(&time.start()) {
                return Err(format!("开场时间「{}」不在时间段里", time.start()));
            }
        }
        if self.entity(TIME_ENTITY).is_some() {
            return Err(format!("「{TIME_ENTITY}」是时间保留的标识，实体换一个 key"));
        }
        let player = self.entity(&self.player).ok_or("缺少玩家人物")?;
        if player.kind != EntityKind::Actor {
            return Err("玩家必须是人物".into());
        }
        if self.kind_of(&self.initial.location) != Some(EntityKind::Location) {
            return Err(format!("玩家初始地点「{}」不是地点", self.initial.location));
        }
        for route in &self.routes {
            if route.time < 0 || (route.time > 0 && self.time.is_none()) {
                return Err("路线的 time 只在启用时间的世界里写，且不能是负数".into());
            }
            for end in [&route.from, &route.to] {
                if self.kind_of(end) != Some(EntityKind::Location) {
                    return Err(format!("路线指向的「{end}」不是地点"));
                }
            }
        }
        for item in self.entities.iter().filter(|entity| entity.kind == EntityKind::Item) {
            let place = self.initial.items.get(&item.key).ok_or_else(|| format!("物品「{}」缺少初始位置", item.name))?;
            self.check_place(place, &item.name)?;
        }
        for key in self.initial.items.keys() {
            if self.kind_of(key) != Some(EntityKind::Item) {
                return Err(format!("initial.items 里的「{key}」不是物品"));
            }
        }
        let mut ids = BTreeSet::new();
        for material in &self.materials {
            if !ids.insert(material.id.as_str()) {
                return Err(format!("材料标识「{}」重复", material.id));
            }
            if self.entity(&material.holder).is_none() {
                return Err(format!("材料「{}」挂在不存在的「{}」上", material.title, material.holder));
            }
        }
        for statement in &self.statements {
            if !ids.insert(statement.id.as_str()) {
                return Err(format!("陈述标识「{}」重复", statement.id));
            }
            if self.kind_of(&statement.actor) != Some(EntityKind::Actor) {
                return Err(format!("陈述「{}」的人物「{}」不存在", statement.id, statement.actor));
            }
        }
        for statement in &self.statements {
            for condition in &statement.when {
                if condition == &(Condition::Heard { statement: statement.id.clone() }) {
                    return Err(format!("陈述「{}」的条件不能是听到它自己", statement.id));
                }
                self.check_condition(condition).map_err(|error| format!("陈述「{}」的条件：{error}", statement.id))?;
            }
        }
        if let Some(modules) = &self.modules {
            modules.validate(&self.initial.resources)?;
            if let Some(progression) = &modules.progression {
                for tier in &progression.tiers {
                    for condition in &tier.breakthrough_requires {
                        self.check_condition(condition)
                            .map_err(|error| format!("阶位「{}」的突破条件：{error}", tier.name))?;
                    }
                }
            }
        }
        if let Some(director) = &self.director {
            director::validate_director(self, director)?;
        }
        let mut action_ids = BTreeSet::new();
        for action in &self.actions {
            if !action_ids.insert(action.id.as_str()) {
                return Err(format!("动作标识「{}」重复", action.id));
            }
            self.check_action(action).map_err(|error| format!("动作「{}」：{error}", action.label))?;
        }
        Ok(())
    }

    fn check_place(&self, place: &Place, what: &str) -> Result<(), String> {
        let ok = match place {
            Place::HeldBy(key) => self.kind_of(key) == Some(EntityKind::Actor),
            Place::At(key) => self.kind_of(key) == Some(EntityKind::Location),
            Place::In(key) => self.kind_of(key) == Some(EntityKind::Fixture),
            Place::Gone => true,
        };
        ok.then_some(()).ok_or_else(|| format!("「{what}」的位置指向不存在或类型不对的实体"))
    }

    pub(crate) fn check_slot_value(&self, entity: &str, slot: &str, value: &str) -> Result<(), String> {
        self.check_slot(entity, slot, value)
    }

    fn check_slot(&self, entity: &str, slot: &str, value: &str) -> Result<(), String> {
        if entity == TIME_ENTITY && slot == TIME_SLOT {
            let time = self.time.as_ref().ok_or("这个世界没有启用时间（model.time）")?;
            return time.phases.iter().any(|phase| phase == value).then_some(())
                .ok_or_else(|| format!("时间里没有「{value}」这一段"));
        }
        let def = self.entity(entity).ok_or_else(|| format!("引用了不存在的「{entity}」"))?
            .slots.get(slot).ok_or_else(|| format!("「{entity}」没有状态「{slot}」"))?;
        def.values.iter().any(|candidate| candidate == value).then_some(())
            .ok_or_else(|| format!("「{entity}」的状态「{slot}」没有取值「{value}」"))
    }

    pub(crate) fn check_condition(&self, condition: &Condition) -> Result<(), String> {
        match condition {
            Condition::At { location } => (self.kind_of(location) == Some(EntityKind::Location)).then_some(())
                .ok_or_else(|| format!("「{location}」不是地点")),
            Condition::Slot { entity, slot, value } => self.check_slot(entity, slot, value),
            Condition::Holds { item } => (self.kind_of(item) == Some(EntityKind::Item)).then_some(())
                .ok_or_else(|| format!("「{item}」不是物品")),
            Condition::ItemAt { item, place } => {
                if self.kind_of(item) != Some(EntityKind::Item) {
                    return Err(format!("「{item}」不是物品"));
                }
                self.check_place(place, item)
            }
            Condition::Revealed { material } => self.materials.iter().any(|m| &m.id == material).then_some(())
                .ok_or_else(|| format!("材料「{material}」不存在")),
            Condition::Heard { statement } => self.statements.iter().any(|s| &s.id == statement).then_some(())
                .ok_or_else(|| format!("陈述「{statement}」不存在")),
            Condition::Resource { resource, at_least, at_most } => {
                if resource.trim().is_empty() {
                    return Err("资源条件的 resource 不能为空".into());
                }
                match (at_least, at_most) {
                    (None, None) => Err("资源条件要写 atLeast 或 atMost".into()),
                    (Some(least), Some(most)) if least > most => Err("资源条件的 atLeast 不能大于 atMost".into()),
                    _ => Ok(()),
                }
            }
            Condition::Relation { actor, at_least, at_most, .. } => {
                if self.kind_of(actor) != Some(EntityKind::Actor) || actor == &self.player {
                    return Err(format!("关系条件的「{actor}」不是玩家以外的人物"));
                }
                let in_range = |value: &Option<i64>| value.is_none_or(|value| (0..=100).contains(&value));
                match (at_least, at_most) {
                    (None, None) => Err("关系条件要写 atLeast 或 atMost".into()),
                    _ if !in_range(at_least) || !in_range(at_most) => Err("关系条件的取值在 0 到 100 之间".into()),
                    (Some(least), Some(most)) if least > most => Err("关系条件的 atLeast 不能大于 atMost".into()),
                    _ => Ok(()),
                }
            }
            Condition::Attribute { key, at_least, at_most } => {
                let Some(modules) = &self.modules else {
                    return Err("使用属性条件要先启用 model.modules.attributes".into());
                };
                if modules.attribute_def(key).is_none() {
                    return Err(format!("属性「{key}」不存在"));
                }
                match (at_least, at_most) {
                    (None, None) => Err("属性条件要写 atLeast 或 atMost".into()),
                    (Some(least), Some(most)) if least > most => Err("属性条件的 atLeast 不能大于 atMost".into()),
                    _ => Ok(()),
                }
            }
            Condition::VitalBand { vital, band } => {
                let Some(modules) = &self.modules else {
                    return Err("使用状态条区间条件要先启用 model.modules.vitals".into());
                };
                let def = modules.vital_def(vital).ok_or_else(|| format!("状态条「{vital}」不存在"))?;
                def.band(band)
                    .map(|_| ())
                    .ok_or_else(|| format!("状态条「{}」没有区间「{band}」", def.label))
            }
            Condition::Progression { at_least, exact } => {
                let Some(modules) = &self.modules else {
                    return Err("使用境界/序列条件要先启用 model.modules.progression".into());
                };
                if at_least.is_none() && exact.is_none() {
                    return Err("境界/序列条件要写 atLeast 或 exact".into());
                }
                if let Some(key) = at_least {
                    if modules.tier_def(key).is_none() {
                        return Err(format!("阶位「{key}」不存在"));
                    }
                }
                if let Some(key) = exact {
                    if modules.tier_def(key).is_none() {
                        return Err(format!("阶位「{key}」不存在"));
                    }
                }
                Ok(())
            }
            Condition::HasAbility { ability, min_level } => {
                let Some(modules) = &self.modules else {
                    return Err("使用功法/能力条件要先启用 model.modules.abilities".into());
                };
                let def = modules.ability_def(ability).ok_or_else(|| format!("功法/能力「{ability}」不存在"))?;
                if *min_level < 1 || *min_level > def.max_level {
                    return Err(format!("功法/能力「{}」要求的等级需在 1 到 {} 之间", def.name, def.max_level));
                }
                Ok(())
            }
            Condition::ArcAt { arc, at_least } => {
                let Some(director) = &self.director else {
                    return Err("使用局势钟条件要先启用 model.director".into());
                };
                let def = director
                    .arcs
                    .iter()
                    .find(|candidate| &candidate.id == arc)
                    .ok_or_else(|| format!("局势钟「{arc}」不存在"))?;
                if *at_least < 1 || *at_least > def.max_segments {
                    return Err(format!("局势钟「{}」的 atLeast 需在 1 到 {} 之间", def.title, def.max_segments));
                }
                Ok(())
            }
            Condition::ActorAt { actor, location } => {
                if self.kind_of(actor) != Some(EntityKind::Actor) || actor == &self.player {
                    return Err(format!("人物位置条件的「{actor}」不是玩家以外的人物"));
                }
                if self.kind_of(location) != Some(EntityKind::Location) {
                    return Err(format!("人物位置条件的「{location}」不是地点"));
                }
                Ok(())
            }
        }
    }

    fn check_action(&self, action: &ActionDef) -> Result<(), String> {
        if action.label.trim().is_empty() {
            return Err("按钮文字不能为空".into());
        }
        let target_kind = match &action.target {
            Some(target) => Some(self.kind_of(target).ok_or_else(|| format!("目标「{target}」不存在"))?),
            None => None,
        };
        let allowed: &[EntityKind] = match action.verb {
            Verb::Go => &[EntityKind::Location],
            Verb::Talk => &[EntityKind::Actor],
            Verb::Look | Verb::Search => &[EntityKind::Location, EntityKind::Fixture, EntityKind::Item, EntityKind::Actor],
            Verb::Read => &[EntityKind::Item, EntityKind::Fixture],
            Verb::Use | Verb::Take | Verb::Put | Verb::Give => &[EntityKind::Item],
            Verb::Operate => &[EntityKind::Fixture],
            Verb::Rest | Verb::Wait => &[],
        };
        match (target_kind, allowed.is_empty()) {
            (None, true) => {}
            (Some(kind), false) if allowed.contains(&kind) => {}
            (None, false) => return Err("缺少目标".into()),
            _ => return Err("目标类型与动词不符".into()),
        }
        if let Some(object) = &action.object {
            if self.entity(object).is_none() {
                return Err(format!("作用对象「{object}」不存在"));
            }
        }
        for condition in &action.preconditions {
            self.check_condition(condition)?;
        }
        for effect in &action.effects {
            self.check_effect(effect)?;
        }
        Ok(())
    }

    pub(crate) fn check_effect(&self, effect: &Effect) -> Result<(), String> {
        for condition in &effect.when {
            self.check_condition(condition)?;
        }
        match &effect.kind {
                EffectKind::SetSlot { entity, slot, value } => self.check_slot(entity, slot, value)?,
                EffectKind::MoveItem { item, to } => {
                    if self.kind_of(item) != Some(EntityKind::Item) {
                        return Err(format!("「{item}」不是物品"));
                    }
                    self.check_place(to, item)?;
                }
                EffectKind::Reveal { material } => self.check_condition(&Condition::Revealed { material: material.clone() })?,
                EffectKind::Unlock { location } => {
                    if !self.routes.iter().any(|route| route.locked && &route.to == location) {
                        return Err(format!("没有通往「{location}」的锁住路线可解锁"));
                    }
                }
                EffectKind::ConsumeResource { amount, .. } | EffectKind::RestoreResource { amount, .. } if *amount <= 0 => {
                    return Err("资源变化量必须为正数".into());
                }
                EffectKind::ConsumeItem { item } if self.kind_of(item) != Some(EntityKind::Item) => {
                    return Err(format!("「{item}」不是物品"));
                }
                EffectKind::AdjustRelation { actor, amount, .. } => {
                    if self.kind_of(actor) != Some(EntityKind::Actor) || actor == &self.player {
                        return Err(format!("改变关系的「{actor}」不是玩家以外的人物"));
                    }
                    if *amount == 0 || amount.abs() > npc::MAX_ADJUST {
                        return Err(format!("一次改变关系的量在 1 到 {} 之间（可以是负数）", npc::MAX_ADJUST));
                    }
                }
                EffectKind::AdvanceTime { segments } => {
                    if self.time.is_none() {
                        return Err("推进时间要先在 model.time 里写时间段".into());
                    }
                    if *segments <= 0 {
                        return Err("推进时间的段数必须为正数".into());
                    }
                }
                EffectKind::DamageVital { vital, amount } => {
                    let Some(modules) = &self.modules else {
                        return Err("扣减状态条要先启用 model.modules.vitals".into());
                    };
                    if modules.vital_def(vital).is_none() {
                        return Err(format!("状态条「{vital}」不存在"));
                    }
                    if *amount <= 0 {
                        return Err("状态条折损量必须为正数".into());
                    }
                }
                EffectKind::AdjustAttribute { key, delta } => {
                    let Some(modules) = &self.modules else {
                        return Err("调整属性要先启用 model.modules.attributes".into());
                    };
                    if modules.attribute_def(key).is_none() {
                        return Err(format!("属性「{key}」不存在"));
                    }
                    if *delta == 0 {
                        return Err("属性变化量不能为 0".into());
                    }
                }
                EffectKind::AdvanceProgression { to } => {
                    let Some(modules) = &self.modules else {
                        return Err("晋升境界/序列要先启用 model.modules.progression".into());
                    };
                    if modules.tier_def(to).is_none() {
                        return Err(format!("目标阶位「{to}」不存在"));
                    }
                }
                EffectKind::GrantAbility { ability, level } => {
                    let Some(modules) = &self.modules else {
                        return Err("授予功法/能力要先启用 model.modules.abilities".into());
                    };
                    let def = modules.ability_def(ability).ok_or_else(|| format!("功法/能力「{ability}」不存在"))?;
                    if *level < 1 || *level > def.max_level {
                        return Err(format!("授予功法/能力「{}」的等级需在 1 到 {} 之间", def.name, def.max_level));
                    }
                }
                _ => {}
            }
        Ok(())
    }
}

/// 结算产生的事件（设计 4.5）。用实体 key 记录，分支派生时原样复制，不需要换算数据库 id。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum Event {
    ActionPerformed { action: String, verb: Verb, target: Option<String> },
    Arrived { location: String },
    SlotChanged { entity: String, slot: String, from: String, to: String },
    SlotObserved { entity: String, slot: String, value: String },
    ContentsSeen { container: String, items: Vec<String> },
    ItemMoved { item: String, from: Place, to: Place },
    MaterialRevealed { material: String },
    StatementHeard { actor: String, statement: String },
    ResourceChanged { resource: String, delta: i64, value: i64 },
    Unlocked { location: String },
    /// 人物的情绪与对玩家的关系变了（设计 4.18）。stimulus：玩家话语的分类，或 ACTION（作者声明的效果）、TIME（随时间淡去）
    NpcMoodChanged { actor: String, stimulus: String, before: npc::Mood, after: npc::Mood },
    /// 交谈时这个人还有陈述因条件不成立没说出（只提示，不写内容）
    StatementsWithheld { actor: String },
    /// 人物私有的一条记忆：只进这个人以后的对话
    NpcRemembered { actor: String, player_said: String, npc_said: String, stimulus: String },
    /// 角色基础属性变化
    AttributeChanged { key: String, delta: i64, value: i64 },
    /// 境界/非凡序列晋升
    ProgressionChanged { from: String, to: String },
    /// 习得或提升功法/非凡能力
    AbilityChanged { ability: String, level: i64 },
    /// 挂载临时状态标签
    StatusTagAdded { entity: String, tag: modules::StatusTag },
    /// 回合末状态标签剩余回合数衰减
    StatusTagTicked { entity: String, key: String, remaining_turns: u8 },
    /// 临时状态标签到期移除
    StatusTagExpired { entity: String, key: String, label: String },
    /// 自定义扩展表新增或更新行
    SheetRowUpserted { sheet: String, row_id: String, cells: BTreeMap<String, String> },
    /// 自定义扩展表删除行
    SheetRowDeleted { sheet: String, row_id: String },
    /// 玩家锁定某属性/状态槽/扩展表行或格（拦截后续自由行动与导演覆写）
    FieldLocked { target: modules::LockTarget },
    /// 玩家解锁某字段
    FieldUnlocked { target: modules::LockTarget },
    /// 自由行动本地真随机投骰检定记录（重放与分支快照直接复用，绝不二次投骰）
    DiceChecked {
        action_summary: String,
        system: modules::DiceSystem,
        dice_expr: String,
        rng_nonce: String,
        raw_rolls: Vec<u8>,
        kept_roll: u8,
        modifiers: Vec<dice::RollModifier>,
        total: i64,
        target: i64,
        difficulty: dice::DifficultyTier,
        outcome: dice::CheckOutcomeTier,
    },
    /// 自由行动结算收束记录（含钳制说明、发生地点与是否产出资源，用于 C4 同地防刷取审计）
    FreeActionSettled {
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<dice::CheckOutcomeTier>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        location: Option<String>,
        #[serde(default)]
        yielded_resource: bool,
        #[serde(default)]
        state_changed: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        clamp_notes: Vec<String>,
    },
    /// NPC 幕后移动（绝不直接泄露给玩家 Known，除非玩家当场目击或事后到场扑空）
    OffscreenActorMoved {
        actor: String,
        from: String,
        to: String,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace_at_origin: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine_id: Option<String>,
    },
    /// 幕后状态槽变化（绝不直接泄露给玩家 Known）
    OffscreenSlotChanged {
        entity: String,
        slot: String,
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor: Option<String>,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine_id: Option<String>,
    },
    /// 幕后物品移动（绝不直接泄露给玩家 Known）
    OffscreenItemMoved {
        item: String,
        from: Place,
        to: Place,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor: Option<String>,
        reason: String,
    },
    /// 局势钟段数推进
    DirectorArcAdvanced {
        arc: String,
        from: i64,
        to: i64,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        routine_id: Option<String>,
    },
    /// 导演一次节拍结算完成（用于确定性扣除 director_beats）
    DirectorTicked {
        trigger: String,
        beats_consumed: u32,
    },
    /// 玩家在场目击、亲临扑空或听闻传言后显式落库的认知刷新事件
    KnowledgeUpdated {
        update: director::KnowledgeKind,
    },
}
