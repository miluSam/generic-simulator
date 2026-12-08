//! 按题材可插拔玩法模块（见 docs/四维演进架构设计：自由检定、可插拔模块、幕后导演与小说世界包.md 第四节）。
//!
//! 7 个正交可选子模块挂在 `WorldDef.modules: Option<WorldModules>` 上：
//! - `attributes`：基础角色属性
//! - `vitals`：动态生命/精神条（气血/法力/理智/体力/污染）及阈值区间 `VitalBand`（底层复用 `WorldState.resources`）
//! - `progression`：境界/非凡序列/职阶阶梯与突破加成
//! - `abilities`：功法/法术/非凡能力
//! - `economy`：单货币或多进制复合货币（底层以最小整数单位复用 `WorldState.resources`）
//! - `dice`：掷骰制式与修正公式
//! - `sheets`：自定义结构化世界扩展表（受 `known_facts` 可见性隔离，并支持玩家行/格锁定）
//!
//! 未启用时 `WorldDef.modules` 为 `None`，序列化完全省略，满足「零数据膨胀、零提示词膨胀、零界面噪音」。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Condition, Visibility};

/// 可插拔模块启用掩码（用于按题材动态拼装共创/续章/改道合同，未启用时保证 0 额外提示词 Token）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EnabledModulesMask {
    #[serde(default)]
    pub attributes: bool,
    #[serde(default)]
    pub vitals: bool,
    #[serde(default)]
    pub progression: bool,
    #[serde(default)]
    pub abilities: bool,
    #[serde(default)]
    pub economy: bool,
    #[serde(default)]
    pub dice: bool,
    #[serde(default)]
    pub sheets: bool,
}

impl EnabledModulesMask {
    pub(crate) fn any(&self) -> bool {
        self.attributes
            || self.vitals
            || self.progression
            || self.abilities
            || self.economy
            || self.dice
            || self.sheets
    }

    pub(crate) fn union(&self, other: &Self) -> Self {
        Self {
            attributes: self.attributes || other.attributes,
            vitals: self.vitals || other.vitals,
            progression: self.progression || other.progression,
            abilities: self.abilities || other.abilities,
            economy: self.economy || other.economy,
            dice: self.dice || other.dice,
            sheets: self.sheets || other.sheets,
        }
    }

    pub(crate) fn from_modules(modules: Option<&WorldModules>) -> Self {
        let Some(m) = modules else {
            return Self::default();
        };
        Self {
            attributes: m.attributes.is_some(),
            vitals: m.vitals.is_some(),
            progression: m.progression.is_some(),
            abilities: m.abilities.is_some(),
            economy: m.economy.is_some(),
            dice: m.dice.is_some(),
            sheets: m.sheets.is_some(),
        }
    }

    pub(crate) fn from_draft_value(draft: Option<&serde_json::Value>) -> Self {
        let Some(obj) = draft
            .and_then(|d| d.pointer("/model/modules"))
            .and_then(serde_json::Value::as_object)
        else {
            return Self::default();
        };
        let has = |k: &str| obj.get(k).is_some_and(|v| !v.is_null());
        Self {
            attributes: has("attributes"),
            vitals: has("vitals"),
            progression: has("progression"),
            abilities: has("abilities"),
            economy: has("economy"),
            dice: has("dice"),
            sheets: has("sheets"),
        }
    }

    pub(crate) fn xianxia_preset() -> Self {
        Self {
            attributes: true,
            vitals: true,
            progression: true,
            abilities: true,
            economy: true,
            dice: true,
            sheets: false,
        }
    }

    pub(crate) fn eldritch_preset() -> Self {
        Self {
            attributes: true,
            vitals: true,
            progression: true,
            abilities: true,
            economy: true,
            dice: true,
            sheets: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorldModules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<AttributesModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vitals: Option<VitalsModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progression: Option<ProgressionModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abilities: Option<AbilitiesModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub economy: Option<EconomyModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dice: Option<DiceModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheets: Option<CustomSheetsModule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttributesModule {
    #[serde(default)]
    pub defs: Vec<AttributeDef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttributeDef {
    pub key: String,
    pub name: String,
    pub min: i64,
    pub max: i64,
    pub initial: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum VitalStyle {
    Health,
    Mana,
    Sanity,
    Stamina,
    Corruption,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VitalBand {
    pub id: String,
    pub label: String,
    pub min_inclusive: i64,
    pub max_inclusive: i64,
    #[serde(default)]
    pub check_modifier: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VitalDef {
    pub key: String,
    pub label: String,
    pub min: i64,
    pub max: i64,
    pub initial: i64,
    pub style: VitalStyle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<VitalBand>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VitalsModule {
    #[serde(default)]
    pub defs: Vec<VitalDef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProgressionTier {
    pub key: String,
    pub name: String,
    pub rank: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breakthrough_requires: Vec<Condition>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attribute_bonuses: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vital_max_bonuses: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProgressionModule {
    pub label: String,
    pub initial: String,
    #[serde(default)]
    pub tiers: Vec<ProgressionTier>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AbilityDef {
    pub key: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub initial_level: i64,
    #[serde(default = "default_one")]
    pub max_level: i64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cost: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling_attribute: Option<String>,
    #[serde(default)]
    pub check_bonus: i64,
}

fn default_one() -> i64 {
    1
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AbilitiesModule {
    pub label: String,
    #[serde(default)]
    pub defs: Vec<AbilityDef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Denomination {
    pub unit: String,
    pub divisor: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CurrencyDef {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub initial: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denominations: Vec<Denomination>,
    #[serde(default)]
    pub free_action_delta_cap: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EconomyModule {
    #[serde(default)]
    pub currencies: Vec<CurrencyDef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum DiceSystem {
    #[serde(rename = "D20_MODIFIER")]
    D20Modifier,
    #[serde(rename = "D100_PERCENTILE")]
    D100Percentile,
    #[serde(rename = "NARRATIVE_2D6")]
    Narrative2d6,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModifierFormula {
    Direct,
    DndStandard,
    PercentileTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiceModule {
    pub system: DiceSystem,
    pub modifier_formula: ModifierFormula,
    #[serde(default)]
    pub allow_advantage: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SheetColumnKind {
    Text,
    Number,
    Enum,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SheetColumnDef {
    pub key: String,
    pub label: String,
    pub kind: SheetColumnKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SheetRow {
    pub id: String,
    #[serde(default)]
    pub cells: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SheetDef {
    pub key: String,
    pub title: String,
    pub visibility: Visibility,
    #[serde(default)]
    pub columns: Vec<SheetColumnDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub initial_rows: Vec<SheetRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomSheetsModule {
    #[serde(default)]
    pub defs: Vec<SheetDef>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum TagPolarity {
    Buff,
    Debuff,
    #[default]
    Neutral,
}

/// 临时状态标签（如「经脉轻微反噬」「灵视开启」「精神惊悸」），存于 `WorldState.status_tags`。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusTag {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub polarity: TagPolarity,
    #[serde(default)]
    pub check_modifier: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_turns: Option<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// 玩家显式锁定的目标字段（用于 ClampPolicy C10 与导演覆写守卫）。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", rename_all_fields = "camelCase")]
pub(crate) enum LockTarget {
    Attribute { key: String },
    Slot { entity: String, slot: String },
    SheetRow { sheet: String, row_id: String },
    SheetCell { sheet: String, row_id: String, column: String },
}

impl VitalDef {
    /// 纯函数推导当前数值命中的阈值区间（按声明顺序取第一条命中的区间）。
    pub(crate) fn band_for(&self, value: i64) -> Option<&VitalBand> {
        self.bands
            .iter()
            .find(|band| value >= band.min_inclusive && value <= band.max_inclusive)
    }

    pub(crate) fn band(&self, id: &str) -> Option<&VitalBand> {
        self.bands.iter().find(|band| band.id == id)
    }
}

impl CurrencyDef {
    /// 按复合货币进位规则格式化金额（例如 546 便士 -> `2 金镑 5 苏勒 6 便士`）。
    pub(crate) fn format_amount(&self, amount: i64) -> String {
        if self.denominations.is_empty() {
            return format!("{amount} {}", self.name);
        }
        let sign = if amount < 0 { "-" } else { "" };
        let mut remaining = amount.unsigned_abs();
        let mut sorted = self.denominations.iter().collect::<Vec<_>>();
        sorted.sort_by(|a, b| b.divisor.cmp(&a.divisor));
        let mut parts = Vec::new();
        for denom in &sorted {
            if denom.divisor <= 0 {
                continue;
            }
            let div = denom.divisor as u64;
            let count = remaining / div;
            remaining %= div;
            if count > 0 {
                parts.push(format!("{count} {}", denom.unit));
            }
        }
        if parts.is_empty() {
            let smallest = sorted.last().map(|d| d.unit.as_str()).unwrap_or(self.name.as_str());
            return format!("0 {smallest}");
        }
        format!("{sign}{}", parts.join(" "))
    }
}

impl WorldModules {
    pub(crate) fn is_empty(&self) -> bool {
        self.attributes.is_none()
            && self.vitals.is_none()
            && self.progression.is_none()
            && self.abilities.is_none()
            && self.economy.is_none()
            && self.dice.is_none()
            && self.sheets.is_none()
    }

    pub(crate) fn attribute_def(&self, key: &str) -> Option<&AttributeDef> {
        self.attributes.as_ref()?.defs.iter().find(|def| def.key == key)
    }

    pub(crate) fn vital_def(&self, key: &str) -> Option<&VitalDef> {
        self.vitals.as_ref()?.defs.iter().find(|def| def.key == key)
    }

    pub(crate) fn tier_def(&self, key: &str) -> Option<&ProgressionTier> {
        self.progression.as_ref()?.tiers.iter().find(|tier| tier.key == key)
    }

    pub(crate) fn ability_def(&self, key: &str) -> Option<&AbilityDef> {
        self.abilities.as_ref()?.defs.iter().find(|def| def.key == key)
    }

    pub(crate) fn currency_def(&self, key: &str) -> Option<&CurrencyDef> {
        self.economy.as_ref()?.currencies.iter().find(|def| def.key == key)
    }

    pub(crate) fn sheet_def(&self, key: &str) -> Option<&SheetDef> {
        self.sheets.as_ref()?.defs.iter().find(|def| def.key == key)
    }

    /// 已被 `vitals` 或 `economy` 接管的资源键集合（供前端状态栏去重隐藏普通 resources 列表）。
    pub(crate) fn managed_resource_keys(&self) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        if let Some(vitals) = &self.vitals {
            for def in &vitals.defs {
                keys.insert(def.key.clone());
            }
        }
        if let Some(economy) = &self.economy {
            for def in &economy.currencies {
                keys.insert(def.key.clone());
            }
        }
        keys
    }

    /// 计算当前境界对指定属性的加成。
    pub(crate) fn attribute_bonus(&self, current_progression: Option<&str>, attr_key: &str) -> i64 {
        let Some(tier_key) = current_progression else { return 0 };
        self.tier_def(tier_key)
            .and_then(|tier| tier.attribute_bonuses.get(attr_key).copied())
            .unwrap_or(0)
    }

    /// 计算当前境界下指定生命/精神条的有效上限。
    pub(crate) fn effective_vital_max(&self, current_progression: Option<&str>, vital_key: &str) -> Option<i64> {
        let def = self.vital_def(vital_key)?;
        let bonus = current_progression
            .and_then(|tier_key| self.tier_def(tier_key))
            .and_then(|tier| tier.vital_max_bonuses.get(vital_key).copied())
            .unwrap_or(0);
        Some((def.max + bonus).max(def.min))
    }

    /// 按模块声明的公式计算属性对掷骰检定的修正值。
    pub(crate) fn attribute_check_modifier(&self, effective_value: i64) -> i64 {
        let formula = self
            .dice
            .as_ref()
            .map(|dice| dice.modifier_formula)
            .unwrap_or(ModifierFormula::Direct);
        match formula {
            ModifierFormula::Direct => effective_value,
            ModifierFormula::DndStandard => (effective_value - 10).div_euclid(2),
            ModifierFormula::PercentileTarget => effective_value,
        }
    }

    /// 校验模块内部定义一致性（键唯一、范围合法、引用存在、与 initial.resources 不冲突）。
    pub(crate) fn validate(&self, initial_resources: &BTreeMap<String, i64>) -> Result<(), String> {
        let mut attr_keys = BTreeSet::new();
        if let Some(attributes) = &self.attributes {
            for def in &attributes.defs {
                if def.key.trim().is_empty() || def.name.trim().is_empty() {
                    return Err("属性的 key 与 name 不能为空".into());
                }
                if !attr_keys.insert(def.key.as_str()) {
                    return Err(format!("属性标识「{}」重复", def.key));
                }
                if def.min > def.max {
                    return Err(format!("属性「{}」的最小值不能大于最大值", def.name));
                }
                if def.initial < def.min || def.initial > def.max {
                    return Err(format!("属性「{}」的初始值 {} 超出 [{}, {}]", def.name, def.initial, def.min, def.max));
                }
            }
        }

        let mut managed_resources = BTreeMap::<&str, i64>::new();
        let mut vital_keys = BTreeSet::new();
        if let Some(vitals) = &self.vitals {
            for def in &vitals.defs {
                if def.key.trim().is_empty() || def.label.trim().is_empty() {
                    return Err("状态条的 key 与 label 不能为空".into());
                }
                if !vital_keys.insert(def.key.as_str()) {
                    return Err(format!("状态条标识「{}」重复", def.key));
                }
                if def.min > def.max {
                    return Err(format!("状态条「{}」的最小值不能大于最大值", def.label));
                }
                if def.initial < def.min || def.initial > def.max {
                    return Err(format!("状态条「{}」的初始值 {} 超出 [{}, {}]", def.label, def.initial, def.min, def.max));
                }
                if let Some(&existing) = initial_resources.get(&def.key) {
                    if existing != def.initial {
                        return Err(format!(
                            "initial.resources 中的「{}」初始值（{existing}）与 modules.vitals（{}）冲突",
                            def.key, def.initial
                        ));
                    }
                }
                managed_resources.insert(def.key.as_str(), def.initial);
                let mut band_ids = BTreeSet::new();
                for band in &def.bands {
                    if band.id.trim().is_empty() || band.label.trim().is_empty() {
                        return Err(format!("状态条「{}」的区间 id 与 label 不能为空", def.label));
                    }
                    if !band_ids.insert(band.id.as_str()) {
                        return Err(format!("状态条「{}」的区间标识「{}」重复", def.label, band.id));
                    }
                    if band.min_inclusive > band.max_inclusive {
                        return Err(format!("状态条「{}」的区间「{}」上下限倒置", def.label, band.label));
                    }
                }
            }
        }

        if let Some(economy) = &self.economy {
            let mut currency_keys = BTreeSet::new();
            for def in &economy.currencies {
                if def.key.trim().is_empty() || def.name.trim().is_empty() {
                    return Err("货币的 key 与 name 不能为空".into());
                }
                if !currency_keys.insert(def.key.as_str()) {
                    return Err(format!("货币标识「{}」重复", def.key));
                }
                if managed_resources.contains_key(def.key.as_str()) {
                    return Err(format!("货币「{}」与状态条使用了相同的资源键", def.key));
                }
                if def.initial < 0 {
                    return Err(format!("货币「{}」的初始值不能为负数", def.name));
                }
                if def.free_action_delta_cap < 0 {
                    return Err(format!("货币「{}」的自由行动单轮变化上限不能为负数", def.name));
                }
                if let Some(&existing) = initial_resources.get(&def.key) {
                    if existing != def.initial {
                        return Err(format!(
                            "initial.resources 中的「{}」初始值（{existing}）与 modules.economy（{}）冲突",
                            def.key, def.initial
                        ));
                    }
                }
                let mut units = BTreeSet::new();
                let mut divisors = BTreeSet::new();
                for denom in &def.denominations {
                    if denom.unit.trim().is_empty() || denom.divisor <= 0 {
                        return Err(format!("货币「{}」的进位单位不能为空且除数须为正整数", def.name));
                    }
                    if !units.insert(denom.unit.as_str()) || !divisors.insert(denom.divisor) {
                        return Err(format!("货币「{}」存在重复的进位单位或除数", def.name));
                    }
                }
            }
        }

        if let Some(progression) = &self.progression {
            if progression.label.trim().is_empty() {
                return Err("境界/序列模块的 label 不能为空".into());
            }
            if progression.tiers.is_empty() {
                return Err("境界/序列模块至少要定义一个阶位".into());
            }
            let mut tier_keys = BTreeSet::new();
            let mut ranks = BTreeSet::new();
            for tier in &progression.tiers {
                if tier.key.trim().is_empty() || tier.name.trim().is_empty() {
                    return Err("阶位的 key 与 name 不能为空".into());
                }
                if !tier_keys.insert(tier.key.as_str()) {
                    return Err(format!("阶位标识「{}」重复", tier.key));
                }
                if !ranks.insert(tier.rank) {
                    return Err(format!("阶位「{}」的 rank={} 与其他阶位重复", tier.name, tier.rank));
                }
                for attr_key in tier.attribute_bonuses.keys() {
                    if !attr_keys.contains(attr_key.as_str()) {
                        return Err(format!("阶位「{}」引用了不存在的属性「{attr_key}」", tier.name));
                    }
                }
                for vital_key in tier.vital_max_bonuses.keys() {
                    if !vital_keys.contains(vital_key.as_str()) {
                        return Err(format!("阶位「{}」引用了不存在的状态条「{vital_key}」", tier.name));
                    }
                }
            }
            if !tier_keys.contains(progression.initial.as_str()) {
                return Err(format!("初始阶位「{}」不在阶位列表里", progression.initial));
            }
        }

        if let Some(abilities) = &self.abilities {
            if abilities.label.trim().is_empty() {
                return Err("功法/能力模块的 label 不能为空".into());
            }
            let mut ability_keys = BTreeSet::new();
            for def in &abilities.defs {
                if def.key.trim().is_empty() || def.name.trim().is_empty() {
                    return Err("功法/能力的 key 与 name 不能为空".into());
                }
                if !ability_keys.insert(def.key.as_str()) {
                    return Err(format!("功法/能力标识「{}」重复", def.key));
                }
                if def.max_level < 1 {
                    return Err(format!("功法/能力「{}」的 maxLevel 至少为 1", def.name));
                }
                if def.initial_level < 0 || def.initial_level > def.max_level {
                    return Err(format!(
                        "功法/能力「{}」的初始等级 {} 超出 [0, {}]",
                        def.name, def.initial_level, def.max_level
                    ));
                }
                for (res, amount) in &def.cost {
                    if res.trim().is_empty() || *amount <= 0 {
                        return Err(format!("功法/能力「{}」的资源消耗必须为正数", def.name));
                    }
                }
                if let Some(attr_key) = &def.scaling_attribute {
                    if !attr_keys.contains(attr_key.as_str()) {
                        return Err(format!("功法/能力「{}」关联了不存在的属性「{attr_key}」", def.name));
                    }
                }
            }
        }

        if let Some(sheets) = &self.sheets {
            let mut sheet_keys = BTreeSet::new();
            for sheet in &sheets.defs {
                if sheet.key.trim().is_empty() || sheet.title.trim().is_empty() {
                    return Err("扩展表的 key 与 title 不能为空".into());
                }
                if !sheet_keys.insert(sheet.key.as_str()) {
                    return Err(format!("扩展表标识「{}」重复", sheet.key));
                }
                if sheet.columns.is_empty() {
                    return Err(format!("扩展表「{}」至少要有一列定义", sheet.title));
                }
                let mut col_keys = BTreeMap::<&str, &SheetColumnDef>::new();
                for col in &sheet.columns {
                    if col.key.trim().is_empty() || col.label.trim().is_empty() {
                        return Err(format!("扩展表「{}」的列 key 与 label 不能为空", sheet.title));
                    }
                    if col_keys.insert(col.key.as_str(), col).is_some() {
                        return Err(format!("扩展表「{}」的列标识「{}」重复", sheet.title, col.key));
                    }
                    if col.kind == SheetColumnKind::Enum && col.options.is_empty() {
                        return Err(format!("扩展表「{}」的枚举列「{}」必须给出 options", sheet.title, col.label));
                    }
                }
                let mut row_ids = BTreeSet::new();
                for row in &sheet.initial_rows {
                    if row.id.trim().is_empty() {
                        return Err(format!("扩展表「{}」存在空 row id", sheet.title));
                    }
                    if !row_ids.insert(row.id.as_str()) {
                        return Err(format!("扩展表「{}」的行标识「{}」重复", sheet.title, row.id));
                    }
                    for (col_key, cell_val) in &row.cells {
                        let Some(col) = col_keys.get(col_key.as_str()) else {
                            return Err(format!("扩展表「{}」的行「{}」引用了不存在的列「{col_key}」", sheet.title, row.id));
                        };
                        if col.kind == SheetColumnKind::Enum && !cell_val.is_empty() && !col.options.contains(cell_val) {
                            return Err(format!(
                                "扩展表「{}」的行「{}」列「{}」的值「{cell_val}」不在允许选项内",
                                sheet.title, row.id, col.label
                            ));
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
#[path = "modules_tests.rs"]
mod tests;
