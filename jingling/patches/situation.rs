//! 势力与声望 —— 补丁草案（供协作者复用）
//!
//! # 这个补丁补的是什么
//!
//! 项目现在有 `Worldbook.factions` 字段，但它只是**一个字符串数组，从未被任何逻辑读取**。
//!
//! 本补丁把它变成真的：
//!
//! ```text
//! 势力   立场（5 档）+ 影响力 + 财富 + 成员
//! 声望   三层（全局 / 势力 / 地点）加权 + 五档
//! ```
//!
//! # 与《四维演进架构设计》的关系
//!
//! 那份文档（`docs/四维演进架构设计…md`）覆盖了**传闻传播**（`ActorRumoredAt` 事件 +
//! 认知迷雾 `Known.actor_intel`），本补丁**不重复实现**，只在 `can_hear_rumor` 处
//! 保留一个最小钩子。
//!
//! 但文档**完全没有**涉及势力立场与三层声望 —— 关键词 `势力` / `声望` / `faction` /
//! `reputation` 全文 0 命中。这是真空白。
//!
//! # 接入点
//!
//! ```text
//! 新增  src-tauri/src/services/world_model/situation.rs
//! 修改  src-tauri/src/services/world_model/mod.rs
//!         · 加 `pub(crate) mod situation;`
//!         · `WorldDef` 加 `factions: Vec<FactionDef>`（默认空，零开销）
//!         · `Event` 加 `FactionStanceChanged` / `ReputationChanged`
//!         · `WorldState` 加 `factions` / `reputations` 两个 BTreeMap
//!         · `WorldState::apply` 加对应分支
//! ```
//!
//! # 三条设计原则
//!
//! 1. **立场只由事件改，不自动漂移** —— 玩家要有因果感
//! 2. **声望只影响表现，不写回 `Mood`** —— `Mood` 的领域归 `react()` / `fade()`
//! 3. **一次最多移一档** —— 从敌对直接跳同盟会让玩家觉得荒谬

use std::collections::BTreeMap;

use super::Visibility;

// ════════════════════════════════════════════════════════════
// 一、势力立场
// ════════════════════════════════════════════════════════════

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stance {
    Hostile,
    Unfriendly,
    Neutral,
    Friendly,
    Allied,
}

impl Stance {
    /// 顺序数组，用于"一次最多移一档"
    const ORDER: [Stance; 5] = [
        Stance::Hostile,
        Stance::Unfriendly,
        Stance::Neutral,
        Stance::Friendly,
        Stance::Allied,
    ];

    fn index(self) -> usize {
        match self {
            Stance::Hostile => 0,
            Stance::Unfriendly => 1,
            Stance::Neutral => 2,
            Stance::Friendly => 3,
            Stance::Allied => 4,
        }
    }

    /// 给玩家看的立场词
    ///
    /// 与项目现有规范一致：`view()` 返回 `moodWord` 而非 `trust` 数值。
    pub(crate) fn label(self) -> &'static str {
        match self {
            Stance::Hostile => "敌对",
            Stance::Unfriendly => "冷淡",
            Stance::Neutral => "中立",
            Stance::Friendly => "友好",
            Stance::Allied => "同盟",
        }
    }

    /// 写事件流用的稳定字符串（跨版本不变）
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Stance::Hostile => "HOSTILE",
            Stance::Unfriendly => "UNFRIENDLY",
            Stance::Neutral => "NEUTRAL",
            Stance::Friendly => "FRIENDLY",
            Stance::Allied => "ALLIED",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "HOSTILE" => Some(Stance::Hostile),
            "UNFRIENDLY" => Some(Stance::Unfriendly),
            "NEUTRAL" => Some(Stance::Neutral),
            "FRIENDLY" => Some(Stance::Friendly),
            "ALLIED" => Some(Stance::Allied),
            _ => None,
        }
    }
}

/// 移动立场
///
/// **一次最多一档，不允许跨档跳变。**
///
/// 为什么：玩家会失去因果感——
/// "我什么都没做，他们怎么从敌对变同盟了？"
///
/// 更重要的：如果允许跨档，`delta` 的数值就失去意义了。
/// 作者写 `+5` 和 `+1` 效果一样，那为什么要写数字？
pub(crate) fn shift_stance(current: Stance, delta: i32) -> Stance {
    let index = current.index() as i32;
    let step = if delta > 0 {
        1
    } else if delta < 0 {
        -1
    } else {
        0
    };
    let next = (index + step).clamp(0, Stance::ORDER.len() as i32 - 1) as usize;
    Stance::ORDER[next]
}

/// 立场 → 对 NPC 表现的修正
///
/// ⚠️ **只影响"说什么"，不改 `Mood` 的存储值。**
///
/// 项目 `npc.rs` 的 `Mood` 只由三条路径改：
/// `react()`（话语刺激）/ `fade()`（时间淡去）/ `ADJUST_RELATION`（作者声明的效果）。
///
/// 如果立场再去改 `Mood`，就会和这三条路径打架，
/// 导致"同一个 NPC 在同一个回合里情绪前后不一致"。
pub(crate) fn stance_modifier(stance: Stance) -> i32 {
    match stance {
        Stance::Hostile => -20,
        Stance::Unfriendly => -10,
        Stance::Neutral => 0,
        Stance::Friendly => 10,
        Stance::Allied => 20,
    }
}

/// 势力定义（作者写的）
#[derive(Clone, Debug)]
pub(crate) struct FactionDef {
    pub key: String,
    pub name: String,
    pub description: String,
    /// 初始立场
    pub initial_stance: Stance,
    /// 0..=100
    pub influence: i32,
    /// 0..=100
    pub wealth: i32,
    /// 成员 actor key
    pub members: Vec<String>,
    /// 复用项目现有的 `Visibility`
    pub visibility: Visibility,
}

impl FactionDef {
    pub(crate) fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();

        if self.key.trim().is_empty() {
            problems.push("势力标识不能为空".to_string());
        }
        if self.name.trim().is_empty() {
            problems.push("势力名称不能为空".to_string());
        }
        if !(0..=100).contains(&self.influence) {
            problems.push(format!("影响力 {} 超出 0..100", self.influence));
        }
        if !(0..=100).contains(&self.wealth) {
            problems.push(format!("财富 {} 超出 0..100", self.wealth));
        }
        if self.members.is_empty() {
            problems.push(format!("势力「{}」没有成员", self.name));
        }

        problems
    }
}

/// 势力运行时状态
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FactionState {
    pub stance: Stance,
    pub influence: i32,
    pub wealth: i32,
}

impl FactionState {
    pub(crate) fn from_def(def: &FactionDef) -> Self {
        Self {
            stance: def.initial_stance,
            influence: def.influence,
            wealth: def.wealth,
        }
    }
}

// ════════════════════════════════════════════════════════════
// 二、玩家声望
// ════════════════════════════════════════════════════════════

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ReputationScope {
    Global,
    Faction,
    Location,
}

impl ReputationScope {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ReputationScope::Global => "GLOBAL",
            ReputationScope::Faction => "FACTION",
            ReputationScope::Location => "LOCATION",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "GLOBAL" => Some(ReputationScope::Global),
            "FACTION" => Some(ReputationScope::Faction),
            "LOCATION" => Some(ReputationScope::Location),
            _ => None,
        }
    }
}

/// 三层权重：全局最重
///
/// 为什么全局占一半：玩家在村里做的事，应该传到下一个村子。
/// 如果地点权重最高，"声望"就退化成"本地好感度"，失去世界感。
pub(crate) const REPUTATION_WEIGHT_GLOBAL: f64 = 0.5;
pub(crate) const REPUTATION_WEIGHT_FACTION: f64 = 0.3;
pub(crate) const REPUTATION_WEIGHT_LOCATION: f64 = 0.2;

/// 计算有效声望
///
/// ⚠️ **只用于"表现"，不写回数据库。**
///
/// 三层加权是"读时计算"，不是"写时同步"。
/// 如果每次改声望都同步三层，会有一致性问题——
/// 玩家换了个地点，本地声望该不该重置？同步派就答不上来。
pub(crate) fn effective_reputation(
    global: i32,
    faction: Option<i32>,
    location: Option<i32>,
) -> i32 {
    let weighted = global as f64 * REPUTATION_WEIGHT_GLOBAL
        + faction.unwrap_or(0) as f64 * REPUTATION_WEIGHT_FACTION
        + location.unwrap_or(0) as f64 * REPUTATION_WEIGHT_LOCATION;
    weighted.round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReputationTier {
    Hated,
    Disliked,
    Neutral,
    Liked,
    Revered,
}

/// 声望档次
pub(crate) fn reputation_tier(value: i32) -> ReputationTier {
    if value <= -50 {
        ReputationTier::Hated
    } else if value <= -15 {
        ReputationTier::Disliked
    } else if value < 15 {
        ReputationTier::Neutral
    } else if value < 50 {
        ReputationTier::Liked
    } else {
        ReputationTier::Revered
    }
}

/// 声望档次 → 给玩家看的话
///
/// 注意：**不显示数字**。与项目 `view()` 返回 `moodWord` 而非 `trust` 的做法一致。
pub(crate) fn describe_reputation(tier: ReputationTier) -> &'static str {
    match tier {
        ReputationTier::Hated => "人人避着走",
        ReputationTier::Disliked => "不太受欢迎",
        ReputationTier::Neutral => "没人特别注意",
        ReputationTier::Liked => "有人愿意帮忙",
        ReputationTier::Revered => "被当成自己人",
    }
}

/// 校验一条声望记录
pub(crate) fn validate_reputation(scope: ReputationScope, key: &str, value: i32) -> Vec<String> {
    let mut problems = Vec::new();

    if !(-100..=100).contains(&value) {
        problems.push(format!("声望 {} 超出 -100..100", value));
    }
    if scope == ReputationScope::Global && key != "GLOBAL" {
        problems.push("GLOBAL 范围的键必须是字面量 GLOBAL".to_string());
    }
    if scope != ReputationScope::Global && key.trim().is_empty() {
        problems.push(format!("{:?} 范围必须指定具体对象", scope));
    }

    problems
}

// ════════════════════════════════════════════════════════════
// 三、传闻钩子（最小实现）
// ════════════════════════════════════════════════════════════

/// 传闻能否传给某人：他必须在这个地点
///
/// 《四维演进架构设计》里 `ActorRumoredAt` 事件的判定条件之一。
/// 本函数只是把这个条件单独提出来，方便单元测试。
pub(crate) fn can_hear_rumor(rumor_location: &str, listener_location: &str) -> bool {
    rumor_location == listener_location
}

/// 玩家做的事会不会变成传闻
///
/// 只有"显眼"且有目击者时才成立。
///
/// 为什么要求目击者：没有目击者的事，只能靠玩家自己说。
/// 那就成了 `Tell` 型知识，不是传闻。
pub(crate) fn becomes_rumor(notable: bool, witness_count: usize) -> bool {
    notable && witness_count > 0
}

// ════════════════════════════════════════════════════════════
// 四、整块状态
// ════════════════════════════════════════════════════════════

/// 势力与声望的持久化结构
///
/// 建议序列化进 `WorldModel.definition` 的 `situation` 字段，
/// 不必新建表——它与世界定义同生命周期。
///
/// 只有 `reputations` 需要单独一张表（因为它随玩家行为变化频繁）。
#[derive(Clone, Debug, Default)]
pub(crate) struct SituationState {
    pub factions: BTreeMap<String, FactionState>,
    /// 键为 `(scope, key)`，例如 `(Faction, "town-guard")`
    pub reputations: BTreeMap<(ReputationScope, String), i32>,
}

impl SituationState {
    /// 从定义初始化
    ///
    /// ⚠️ **现有 `factions: Vec<String>` 不进这里** —— 见下面的迁移建议。
    pub(crate) fn from_defs(defs: &[FactionDef]) -> Self {
        Self {
            factions: defs
                .iter()
                .map(|def| (def.key.clone(), FactionState::from_def(def)))
                .collect(),
            reputations: BTreeMap::new(),
        }
    }

    /// 取某个势力对玩家的立场
    pub(crate) fn stance_of(&self, faction_key: &str) -> Stance {
        self.factions
            .get(faction_key)
            .map(|state| state.stance)
            .unwrap_or(Stance::Neutral)
    }

    /// 计算玩家在某势力 / 地点下的有效声望
    pub(crate) fn reputation_at(&self, faction: Option<&str>, location: Option<&str>) -> i32 {
        let global = self
            .reputations
            .get(&(ReputationScope::Global, "GLOBAL".to_string()))
            .copied()
            .unwrap_or(0);

        let faction_value = faction.and_then(|key| {
            self.reputations
                .get(&(ReputationScope::Faction, key.to_string()))
                .copied()
        });

        let location_value = location.and_then(|key| {
            self.reputations
                .get(&(ReputationScope::Location, key.to_string()))
                .copied()
        });

        effective_reputation(global, faction_value, location_value)
    }
}

// ════════════════════════════════════════════════════════════
// 五、迁移建议
// ════════════════════════════════════════════════════════════

// 项目现有：
// ```rust
// pub(crate) struct Worldbook { /* ... */ pub factions: Vec<String> }
// ```
//
// 三种处理方式，按代价排序：
//
// **A. 保留 factions，新增 faction_defs（推荐）**
//    ```rust
//    pub factions: Vec<String>,          // 现有字段，不动
//    pub faction_defs: Vec<FactionDef>,  // 新增，带 serde(default)
//    ```
//    老世界 `faction_defs` 为空 → 行为完全不变。
//    新世界两个都写，用 `faction_defs`。
//    **符合设计文档 §7.2 的 "存量世界 100% 兼容矩阵"。**
//
// **B. 原地升级 factions 类型**
//    `Vec<String>` → `Vec<FactionDef>`，需要 DB 迁移，风险高。
//
// **C. 废弃 factions，只读 faction_defs**
//    最干净，但会让老存档的 factions 数据丢失。
//
// **建议 A**：零风险，渐进迁移。

// ════════════════════════════════════════════════════════════
// 六、六个禁止事项
// ════════════════════════════════════════════════════════════

// ❌ 1. 禁止让 factions 继续当字符串数组
//    它是死字段，从未被任何逻辑读取。要么接入，要么从 schema 删掉。
//    **留着不接入比删掉更糟**：作者会以为它有用，写进去，然后发现没效果。
//
// ❌ 2. 禁止立场每回合自动漂移
//    stance = shift_stance(stance, random_delta);
//    → 玩家会失去因果感。立场只由**事件**改变。
//
// ❌ 3. 禁止声望直接改 NPC 情绪
//    mood.trust += reputation_delta;
//    → `Mood` 的领域只由 `react()` / `fade()` / `ADJUST_RELATION` 改。
//    → 声望只影响 `effective_trust` 的表现，不写回存储值。
//
// ❌ 4. 禁止显示声望数字
//    json!({"reputation": 37})
//    → 改成 json!({"reputationWord": "有人愿意帮忙"})
//
// ❌ 5. 禁止传闻失真改事实
//    rumor.content = distorted;
//    state.slots.insert(("mill", "status"), "burned");  ← 事实被改了
//    → 传闻 ≠ 事实。磨坊没烧，只是有人说烧了。
//    → 这一点设计文档 §5.4 已经写清楚了，本补丁不重复实现。
//
// ❌ 6. 禁止势力成员列表与实体 key 脱节
//    members: ["zhang"]  而 world.entities 里只有 "zhang-san"
//    → 建世界时必须校验 members 全部存在于 entities

// ════════════════════════════════════════════════════════════
// 七、测试
// ════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stance_moves_one_step() {
        assert_eq!(shift_stance(Stance::Neutral, 1), Stance::Friendly);
        assert_eq!(shift_stance(Stance::Neutral, -1), Stance::Unfriendly);
        assert_eq!(shift_stance(Stance::Neutral, 0), Stance::Neutral);
    }

    #[test]
    fn stance_never_skips() {
        // 关键：不能跨档跳变
        assert_eq!(
            shift_stance(Stance::Hostile, 5),
            Stance::Unfriendly,
            "加 5 也只走一档"
        );
        assert_eq!(shift_stance(Stance::Allied, -9), Stance::Friendly);
    }

    #[test]
    fn stance_clamps_at_ends() {
        assert_eq!(shift_stance(Stance::Hostile, -1), Stance::Hostile);
        assert_eq!(shift_stance(Stance::Allied, 1), Stance::Allied);
    }

    #[test]
    fn stance_roundtrip() {
        for stance in Stance::ORDER {
            assert_eq!(Stance::parse(stance.as_str()), Some(stance));
            assert!(!stance.label().is_empty());
        }
    }

    #[test]
    fn stance_modifiers() {
        assert_eq!(stance_modifier(Stance::Hostile), -20);
        assert_eq!(stance_modifier(Stance::Neutral), 0);
        assert_eq!(stance_modifier(Stance::Allied), 20);
    }

    #[test]
    fn reputation_weights_sum_to_one() {
        let sum = REPUTATION_WEIGHT_GLOBAL + REPUTATION_WEIGHT_FACTION + REPUTATION_WEIGHT_LOCATION;
        assert!((sum - 1.0).abs() < 1e-9);
    }

    #[test]
    fn effective_reputation_layers() {
        assert_eq!(effective_reputation(100, None, None), 50);
        assert_eq!(effective_reputation(100, Some(100), Some(100)), 100);
        assert_eq!(effective_reputation(-100, Some(-100), Some(-100)), -100);
        // 50*0.5 + 20*0.3 + (-10)*0.2 = 25 + 6 - 2 = 29
        assert_eq!(effective_reputation(50, Some(20), Some(-10)), 29);
    }

    #[test]
    fn reputation_tiers() {
        assert_eq!(reputation_tier(80), ReputationTier::Revered);
        assert_eq!(reputation_tier(30), ReputationTier::Liked);
        assert_eq!(reputation_tier(0), ReputationTier::Neutral);
        assert_eq!(reputation_tier(-30), ReputationTier::Disliked);
        assert_eq!(reputation_tier(-80), ReputationTier::Hated);
    }

    #[test]
    fn reputation_descriptions_avoid_numbers() {
        for tier in [
            ReputationTier::Hated,
            ReputationTier::Disliked,
            ReputationTier::Neutral,
            ReputationTier::Liked,
            ReputationTier::Revered,
        ] {
            let text = describe_reputation(tier);
            assert!(
                !text.chars().any(|ch| ch.is_numeric()),
                "「{}」含数字，违反不显示数值的规范",
                text
            );
        }
    }

    #[test]
    fn reputation_validation() {
        assert!(validate_reputation(ReputationScope::Global, "GLOBAL", 0).is_empty());

        assert!(!validate_reputation(ReputationScope::Global, "GLOBAL", 200).is_empty());
        assert!(!validate_reputation(ReputationScope::Global, "village", 0).is_empty());
        assert!(!validate_reputation(ReputationScope::Faction, "", 0).is_empty());
    }

    #[test]
    fn faction_validation() {
        let good = FactionDef {
            key: "guard".to_string(),
            name: "守卫".to_string(),
            description: String::new(),
            initial_stance: Stance::Neutral,
            influence: 60,
            wealth: 40,
            members: vec!["zhoubo".to_string()],
            visibility: Visibility::Visible,
        };
        assert!(good.validate().is_empty(), "{:?}", good.validate());

        let bad = FactionDef {
            influence: 150,
            ..good.clone()
        };
        assert!(!bad.validate().is_empty());

        let no_members = FactionDef {
            members: vec![],
            ..good
        };
        assert!(!no_members.validate().is_empty());
    }

    #[test]
    fn state_from_defs() {
        let defs = vec![FactionDef {
            key: "guard".to_string(),
            name: "守卫".to_string(),
            description: String::new(),
            initial_stance: Stance::Friendly,
            influence: 60,
            wealth: 40,
            members: vec!["zhoubo".to_string()],
            visibility: Visibility::Visible,
        }];

        let state = SituationState::from_defs(&defs);
        assert_eq!(state.stance_of("guard"), Stance::Friendly);
        assert_eq!(state.stance_of("unknown"), Stance::Neutral);
    }

    #[test]
    fn reputation_at_combines_layers() {
        let mut state = SituationState::default();
        state
            .reputations
            .insert((ReputationScope::Global, "GLOBAL".to_string()), 60);
        state
            .reputations
            .insert((ReputationScope::Faction, "guard".to_string()), 40);
        state
            .reputations
            .insert((ReputationScope::Location, "village".to_string()), 20);

        // 60*0.5 + 40*0.3 + 20*0.2 = 30 + 12 + 4 = 46
        assert_eq!(state.reputation_at(Some("guard"), Some("village")), 46);
        // 只有全局：60*0.5 = 30
        assert_eq!(state.reputation_at(None, None), 30);
    }

    #[test]
    fn rumor_needs_witness() {
        assert!(becomes_rumor(true, 2));
        assert!(!becomes_rumor(true, 0), "无人看到不成传闻");
        assert!(!becomes_rumor(false, 3), "不显眼不成传闻");
    }

    #[test]
    fn rumor_needs_same_location() {
        assert!(can_hear_rumor("village", "village"));
        assert!(!can_hear_rumor("village", "forest"));
    }
}
