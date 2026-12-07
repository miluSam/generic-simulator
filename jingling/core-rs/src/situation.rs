//! 世界局势
//!
//! `spec/15-世界局势.md` 的 Rust 实现。
//!
//! 四块：世界变量 / 势力立场 / 玩家声望 / 传闻传播。
//!
//! 核心约束：**局势演化极慢，且只能由事件驱动，不自动漂移。**

/// 世界变量类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SituationValueType {
    Text,
    Int,
    Bool,
}

/// 一条世界变量
#[derive(Clone, Debug)]
pub struct Situation {
    pub situation_key: String,
    pub value_type: SituationValueType,
    pub value_text: String,
    pub int_value: Option<i64>,
}

/// 取文本值
pub fn situation_text<'a>(list: &'a [Situation], key: &str) -> Option<&'a str> {
    list.iter()
        .find(|item| item.situation_key == key)
        .filter(|item| item.value_type == SituationValueType::Text)
        .map(|item| item.value_text.as_str())
}

/// 取整数值
pub fn situation_int(list: &[Situation], key: &str) -> Option<i64> {
    list.iter()
        .find(|item| item.situation_key == key)
        .filter(|item| item.value_type == SituationValueType::Int)
        .and_then(|item| item.int_value)
}

/// 取布尔值
pub fn situation_bool(list: &[Situation], key: &str) -> Option<bool> {
    list.iter()
        .find(|item| item.situation_key == key)
        .filter(|item| item.value_type == SituationValueType::Bool)
        .and_then(|item| item.int_value)
        .map(|value| value != 0)
}

/// 校验一条变量
pub fn validate_situation(situation: &Situation) -> Vec<String> {
    let mut problems = Vec::new();

    if situation.situation_key.trim().is_empty() {
        problems.push("变量名不能为空".to_string());
    }
    if situation.value_type != SituationValueType::Text && situation.int_value.is_none() {
        problems.push(format!(
            "变量「{}」是 {:?}，但缺少 int_value",
            situation.situation_key, situation.value_type
        ));
    }
    if situation.value_type == SituationValueType::Bool {
        if let Some(value) = situation.int_value {
            if value != 0 && value != 1 {
                problems.push(format!(
                    "变量「{}」是 BOOL，int_value 只能是 0 或 1",
                    situation.situation_key
                ));
            }
        }
    }

    problems
}

// ── 二、势力立场 ────────────────────────────────────────────

/// 立场
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stance {
    Hostile,
    Unfriendly,
    Neutral,
    Friendly,
    Allied,
}

impl Stance {
    /// 立场顺序，用于"一次最多移一档"
    pub const ORDER: [Stance; 5] = [
        Stance::Hostile,
        Stance::Unfriendly,
        Stance::Neutral,
        Stance::Friendly,
        Stance::Allied,
    ];

    pub fn index(self) -> usize {
        match self {
            Stance::Hostile => 0,
            Stance::Unfriendly => 1,
            Stance::Neutral => 2,
            Stance::Friendly => 3,
            Stance::Allied => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Stance::Hostile => "敌对",
            Stance::Unfriendly => "冷淡",
            Stance::Neutral => "中立",
            Stance::Friendly => "友好",
            Stance::Allied => "同盟",
        }
    }
}

/// 移动立场
///
/// **一次最多一档**，不允许跨档跳变。
///
/// 为什么：玩家会失去因果感——"我什么都没做，他们怎么恨我了？"
pub fn shift_stance(current: Stance, delta: i32) -> Stance {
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
pub fn stance_modifier(stance: Stance) -> i32 {
    match stance {
        Stance::Hostile => -20,
        Stance::Unfriendly => -10,
        Stance::Neutral => 0,
        Stance::Friendly => 10,
        Stance::Allied => 20,
    }
}

/// 势力
#[derive(Clone, Debug)]
pub struct Faction {
    pub faction_key: String,
    pub name: String,
    pub description: String,
    pub stance: Stance,
    pub influence: i32,
    pub wealth: i32,
}

/// 校验势力
pub fn validate_faction(faction: &Faction) -> Vec<String> {
    let mut problems = Vec::new();

    if faction.faction_key.trim().is_empty() {
        problems.push("势力标识不能为空".to_string());
    }
    if faction.name.trim().is_empty() {
        problems.push("势力名称不能为空".to_string());
    }
    if !(0..=100).contains(&faction.influence) {
        problems.push(format!("影响力 {} 超出 0..100", faction.influence));
    }
    if !(0..=100).contains(&faction.wealth) {
        problems.push(format!("财富 {} 超出 0..100", faction.wealth));
    }

    problems
}

// ── 三、玩家声望 ────────────────────────────────────────────

/// 声望作用范围
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReputationScope {
    Global,
    Faction,
    Location,
}

/// 三层权重：全局最重
pub const REPUTATION_WEIGHT_GLOBAL: f64 = 0.5;
pub const REPUTATION_WEIGHT_FACTION: f64 = 0.3;
pub const REPUTATION_WEIGHT_LOCATION: f64 = 0.2;

/// 一条声望记录
#[derive(Clone, Debug)]
pub struct Reputation {
    pub scope_type: ReputationScope,
    pub scope: String,
    pub current_value: i32,
}

/// 计算有效声望：三层加权
pub fn effective_reputation(global: i32, faction: Option<i32>, location: Option<i32>) -> i32 {
    let weighted = global as f64 * REPUTATION_WEIGHT_GLOBAL
        + faction.unwrap_or(0) as f64 * REPUTATION_WEIGHT_FACTION
        + location.unwrap_or(0) as f64 * REPUTATION_WEIGHT_LOCATION;
    weighted.round() as i32
}

/// 校验声望
pub fn validate_reputation(reputation: &Reputation) -> Vec<String> {
    let mut problems = Vec::new();

    if !(-100..=100).contains(&reputation.current_value) {
        problems.push(format!("声望 {} 超出 -100..100", reputation.current_value));
    }
    if reputation.scope_type == ReputationScope::Global && reputation.scope != "GLOBAL" {
        problems.push("GLOBAL 范围的 scope 必须是字面量 GLOBAL".to_string());
    }
    if reputation.scope_type != ReputationScope::Global && reputation.scope.trim().is_empty() {
        problems.push(format!("{:?} 范围必须指定具体对象", reputation.scope_type));
    }

    problems
}

/// 声望档次
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReputationTier {
    Hated,
    Disliked,
    Neutral,
    Liked,
    Revered,
}

/// 计算声望档次
pub fn reputation_tier(value: i32) -> ReputationTier {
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

/// 声望档次的可读名
pub fn describe_reputation(tier: ReputationTier) -> &'static str {
    match tier {
        ReputationTier::Hated => "人人避着走",
        ReputationTier::Disliked => "不太受欢迎",
        ReputationTier::Neutral => "没人特别注意",
        ReputationTier::Liked => "有人愿意帮忙",
        ReputationTier::Revered => "被当成自己人",
    }
}

// ── 四、传闻 ────────────────────────────────────────────────

/// 一条传闻
#[derive(Clone, Debug)]
pub struct Rumor {
    pub rumor_key: String,
    pub content: String,
    pub source_fact_key: Option<String>,
    pub distortion: i32,
    pub is_true: bool,
    pub created_revision: i64,
    pub spread_count: i64,
}

/// 传闻变体：作者写好多个版本，按失真度选
#[derive(Clone, Debug)]
pub struct RumorVariant {
    pub rumor_key: String,
    pub distortion: i32,
    pub content: String,
}

/// 最多失真到 5
pub const MAX_DISTORTION: i32 = 5;

/// 每次传播的失真概率
pub const DISTORTION_CHANCE: f64 = 0.3;

/// 传播一次传闻
///
/// `roll` 是 0.0..1.0 的随机数，由上层用确定性种子得出。
pub fn spread_rumor(rumor: &Rumor, variants: &[RumorVariant], roll: f64) -> Rumor {
    let can_distort = rumor.distortion < MAX_DISTORTION;
    let distorts = can_distort && roll < DISTORTION_CHANCE;

    if !distorts {
        return Rumor {
            spread_count: rumor.spread_count + 1,
            ..rumor.clone()
        };
    }

    let next_distortion = rumor.distortion + 1;
    let variant = variants
        .iter()
        .find(|item| item.distortion == next_distortion);

    Rumor {
        // 有作者写的变体就用变体；没有就保留原文，只升级失真度
        content: variant
            .map(|item| item.content.clone())
            .unwrap_or_else(|| rumor.content.clone()),
        distortion: next_distortion,
        spread_count: rumor.spread_count + 1,
        ..rumor.clone()
    }
}

/// 校验传闻
pub fn validate_rumor(rumor: &Rumor) -> Vec<String> {
    let mut problems = Vec::new();

    if rumor.content.trim().is_empty() {
        problems.push("传闻内容不能为空".to_string());
    }
    if !(0..=MAX_DISTORTION).contains(&rumor.distortion) {
        problems.push(format!(
            "失真度 {} 超出 0..{}",
            rumor.distortion, MAX_DISTORTION
        ));
    }
    if rumor.spread_count < 0 {
        problems.push("传播次数不能为负".to_string());
    }

    problems
}

/// 校验变体集：失真度必须连续且从 1 开始
pub fn validate_variants(variants: &[RumorVariant]) -> Vec<String> {
    let mut problems = Vec::new();

    let mut levels: Vec<i32> = variants.iter().map(|item| item.distortion).collect();
    levels.sort_unstable();

    for (index, level) in levels.iter().enumerate() {
        if *level != index as i32 + 1 {
            problems.push(format!(
                "变体的失真度必须从 1 开始连续，当前是 {:?}",
                levels
            ));
            break;
        }
    }
    if levels.len() > MAX_DISTORTION as usize {
        problems.push(format!("变体最多 {} 个", MAX_DISTORTION));
    }

    problems
}

/// 玩家做的事会不会变成传闻
///
/// 只有"显眼"且有目击者时才成立。
pub fn becomes_rumor(notable: bool, witness_count: usize) -> bool {
    notable && witness_count > 0
}

/// 传闻能否传给某人：他必须在这个地点
pub fn can_hear_rumor(rumor_location: &str, listener_location: &str) -> bool {
    rumor_location == listener_location
}

#[cfg(test)]
mod tests {
    use super::*;

    fn situation(
        key: &str,
        value_type: SituationValueType,
        text: &str,
        int: Option<i64>,
    ) -> Situation {
        Situation {
            situation_key: key.to_string(),
            value_type,
            value_text: text.to_string(),
            int_value: int,
        }
    }

    #[test]
    fn read_text_value() {
        let list = vec![
            situation("season", SituationValueType::Text, "秋", None),
            situation("rumor", SituationValueType::Int, "", Some(3)),
        ];
        assert_eq!(situation_text(&list, "season"), Some("秋"));
        assert_eq!(situation_text(&list, "rumor"), None, "类型不符应返回 None");
        assert_eq!(situation_text(&list, "nope"), None);
    }

    #[test]
    fn read_int_value() {
        let list = vec![situation("rumor", SituationValueType::Int, "", Some(3))];
        assert_eq!(situation_int(&list, "rumor"), Some(3));
        assert_eq!(situation_int(&list, "season"), None);
    }

    #[test]
    fn read_bool_value() {
        let list = vec![situation("war", SituationValueType::Bool, "", Some(0))];
        assert_eq!(situation_bool(&list, "war"), Some(false));
    }

    #[test]
    fn validate_catches_missing_int() {
        let bad = situation("x", SituationValueType::Int, "", None);
        assert!(!validate_situation(&bad).is_empty());

        let good = situation("x", SituationValueType::Text, "a", None);
        assert!(validate_situation(&good).is_empty());
    }

    #[test]
    fn validate_catches_bad_bool() {
        let bad = situation("x", SituationValueType::Bool, "", Some(5));
        assert!(!validate_situation(&bad).is_empty());
    }

    #[test]
    fn stance_moves_one_step() {
        assert_eq!(shift_stance(Stance::Neutral, 1), Stance::Friendly);
        assert_eq!(shift_stance(Stance::Neutral, -1), Stance::Unfriendly);
        assert_eq!(shift_stance(Stance::Neutral, 0), Stance::Neutral);
    }

    #[test]
    fn stance_clamps_at_ends() {
        assert_eq!(shift_stance(Stance::Hostile, -1), Stance::Hostile);
        assert_eq!(shift_stance(Stance::Allied, 1), Stance::Allied);
    }

    #[test]
    fn stance_never_skips() {
        // 关键：不能跨档跳变
        assert_eq!(shift_stance(Stance::Hostile, 5), Stance::Unfriendly);
        assert_eq!(shift_stance(Stance::Allied, -9), Stance::Friendly);
    }

    #[test]
    fn stance_modifiers() {
        assert_eq!(stance_modifier(Stance::Hostile), -20);
        assert_eq!(stance_modifier(Stance::Neutral), 0);
        assert_eq!(stance_modifier(Stance::Allied), 20);
    }

    #[test]
    fn stance_labels() {
        assert_eq!(Stance::Unfriendly.label(), "冷淡");
    }

    #[test]
    fn faction_validation() {
        let good = Faction {
            faction_key: "guard".to_string(),
            name: "守卫".to_string(),
            description: String::new(),
            stance: Stance::Neutral,
            influence: 60,
            wealth: 40,
        };
        assert!(validate_faction(&good).is_empty());

        let bad = Faction {
            influence: 150,
            ..good
        };
        assert!(!validate_faction(&bad).is_empty());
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
    fn reputation_tier_labels() {
        assert_eq!(describe_reputation(ReputationTier::Revered), "被当成自己人");
    }

    #[test]
    fn reputation_validation() {
        let good = Reputation {
            scope_type: ReputationScope::Global,
            scope: "GLOBAL".to_string(),
            current_value: 0,
        };
        assert!(validate_reputation(&good).is_empty());

        let out_of_range = Reputation {
            current_value: 200,
            ..good.clone()
        };
        assert!(!validate_reputation(&out_of_range).is_empty());

        let wrong_scope = Reputation {
            scope: "village".to_string(),
            ..good
        };
        assert!(!validate_reputation(&wrong_scope).is_empty());
    }

    fn base_rumor() -> Rumor {
        Rumor {
            rumor_key: "mill-ghost".to_string(),
            content: "磨房里闹鬼".to_string(),
            source_fact_key: None,
            distortion: 0,
            is_true: false,
            created_revision: 1,
            spread_count: 0,
        }
    }

    fn variants() -> Vec<RumorVariant> {
        vec![
            RumorVariant {
                rumor_key: "mill-ghost".to_string(),
                distortion: 1,
                content: "磨房那边有动静".to_string(),
            },
            RumorVariant {
                rumor_key: "mill-ghost".to_string(),
                distortion: 2,
                content: "听说磨房不太平".to_string(),
            },
            RumorVariant {
                rumor_key: "mill-ghost".to_string(),
                distortion: 3,
                content: "磨房出过事".to_string(),
            },
            RumorVariant {
                rumor_key: "mill-ghost".to_string(),
                distortion: 4,
                content: "磨房害过人".to_string(),
            },
            RumorVariant {
                rumor_key: "mill-ghost".to_string(),
                distortion: 5,
                content: "磨房烧了".to_string(),
            },
        ]
    }

    #[test]
    fn spread_without_distortion() {
        let rumor = spread_rumor(&base_rumor(), &variants(), 0.9);
        assert_eq!(rumor.distortion, 0);
        assert_eq!(rumor.spread_count, 1);
        assert_eq!(rumor.content, "磨房里闹鬼");
    }

    #[test]
    fn spread_with_distortion() {
        let rumor = spread_rumor(&base_rumor(), &variants(), 0.1);
        assert_eq!(rumor.distortion, 1);
        assert_eq!(rumor.content, "磨房那边有动静");
        assert_eq!(rumor.spread_count, 1);
    }

    #[test]
    fn distortion_caps_at_max() {
        let mut rumor = base_rumor();
        for _ in 0..10 {
            rumor = spread_rumor(&rumor, &variants(), 0.1);
        }
        assert_eq!(rumor.distortion, MAX_DISTORTION);
        assert_eq!(rumor.content, "磨房烧了");
        assert_eq!(rumor.spread_count, 10);
    }

    #[test]
    fn distortion_keeps_fact_source() {
        let mut rumor = base_rumor();
        rumor.source_fact_key = Some("fact-1".to_string());
        rumor.is_true = false;

        let spread = spread_rumor(&rumor, &variants(), 0.1);
        assert_eq!(spread.source_fact_key.as_deref(), Some("fact-1"));
        assert!(!spread.is_true, "失真不改真假标记");
    }

    #[test]
    fn spread_is_pure() {
        let rumor = base_rumor();
        let _ = spread_rumor(&rumor, &variants(), 0.1);
        assert_eq!(rumor.distortion, 0);
        assert_eq!(rumor.spread_count, 0);
    }

    #[test]
    fn rumor_validation() {
        assert!(validate_rumor(&base_rumor()).is_empty());

        let empty = Rumor {
            content: " ".to_string(),
            ..base_rumor()
        };
        assert!(!validate_rumor(&empty).is_empty());

        let bad_distortion = Rumor {
            distortion: 9,
            ..base_rumor()
        };
        assert!(!validate_rumor(&bad_distortion).is_empty());
    }

    #[test]
    fn variants_validation() {
        assert!(validate_variants(&variants()).is_empty());

        let gap = vec![
            RumorVariant {
                rumor_key: "x".to_string(),
                distortion: 1,
                content: "a".to_string(),
            },
            RumorVariant {
                rumor_key: "x".to_string(),
                distortion: 3,
                content: "c".to_string(),
            },
        ];
        assert!(!validate_variants(&gap).is_empty());

        let starts_at_two = vec![RumorVariant {
            rumor_key: "x".to_string(),
            distortion: 2,
            content: "b".to_string(),
        }];
        assert!(!validate_variants(&starts_at_two).is_empty());
    }

    #[test]
    fn rumor_creation_rules() {
        assert!(becomes_rumor(true, 2));
        assert!(!becomes_rumor(true, 0), "无人看到不成传闻");
        assert!(!becomes_rumor(false, 3), "不显眼不成传闻");
    }

    #[test]
    fn rumor_spread_needs_same_location() {
        assert!(can_hear_rumor("village", "village"));
        assert!(!can_hear_rumor("village", "forest"));
    }

    #[test]
    fn distortion_chance_constant() {
        assert!((DISTORTION_CHANCE - 0.3).abs() < 1e-9);
    }
}
