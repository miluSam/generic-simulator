//! 骰子检定
//!
//! `spec/12-骰子与检定内核.md` 的 Rust 实现。
//! DND d20 与 COC d100 两套规则，共用确定性 RNG。

use crate::rng::DeterministicRng;

/// 检定结果等级
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollOutcome {
    CriticalSuccess,
    ExtremeSuccess,
    HardSuccess,
    RegularSuccess,
    Success,
    Failure,
    CriticalFailure,
    Fumble,
}

impl RollOutcome {
    pub fn is_success(self) -> bool {
        matches!(
            self,
            RollOutcome::CriticalSuccess
                | RollOutcome::ExtremeSuccess
                | RollOutcome::HardSuccess
                | RollOutcome::RegularSuccess
                | RollOutcome::Success
        )
    }

    /// 中文可读名
    pub fn label(self) -> &'static str {
        match self {
            RollOutcome::CriticalSuccess => "大成功",
            RollOutcome::ExtremeSuccess => "极难成功",
            RollOutcome::HardSuccess => "困难成功",
            RollOutcome::RegularSuccess => "成功",
            RollOutcome::Success => "成功",
            RollOutcome::Failure => "失败",
            RollOutcome::CriticalFailure => "大失败",
            RollOutcome::Fumble => "大失败",
        }
    }
}

/// 优势模式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvantageMode {
    Normal,
    Advantage,
    Disadvantage,
}

/// 一次检定的结果
#[derive(Clone, Debug)]
pub struct RollResult {
    pub dice: Vec<u32>,
    pub kept: u32,
    pub modifier: i32,
    pub total: i32,
    pub target: i32,
    pub outcome: RollOutcome,
    pub seed: u64,
}

// ── DND ────────────────────────────────────────────────────

/// 属性值 → 调整值
pub fn ability_modifier(score: i32) -> i32 {
    (score - 10).div_euclid(2)
}

/// 等级 → 熟练加值
pub fn proficiency_bonus(level: i32) -> i32 {
    if level < 1 {
        return 2;
    }
    2 + (level - 1).div_euclid(4)
}

/// 计算 DND 检定调整值
pub fn compute_modifier(
    attribute_score: i32,
    level: i32,
    proficient: bool,
    expertise: bool,
    extra: i32,
) -> i32 {
    let base = ability_modifier(attribute_score);
    let prof = if proficient {
        proficiency_bonus(level)
    } else {
        0
    };
    let exp = if expertise {
        proficiency_bonus(level)
    } else {
        0
    };
    base + prof + exp + extra
}

/// DND 检定参数
pub struct DndCheck {
    pub seed: u64,
    pub modifier: i32,
    pub dc: i32,
    pub mode: AdvantageMode,
}

/// 掷一次 DND 检定
///
/// 自然 20 大成功、自然 1 大失败，都无视 DC。
pub fn dnd_check(input: DndCheck) -> RollResult {
    let mut rng = DeterministicRng::new(input.seed);

    let dice = match input.mode {
        AdvantageMode::Normal => vec![rng.roll(20)],
        _ => rng.roll_many(2, 20),
    };

    let kept = match input.mode {
        AdvantageMode::Normal => dice[0],
        AdvantageMode::Advantage => *dice.iter().max().unwrap_or(&1),
        AdvantageMode::Disadvantage => *dice.iter().min().unwrap_or(&1),
    };

    let total = kept as i32 + input.modifier;

    let outcome = if kept == 20 {
        RollOutcome::CriticalSuccess
    } else if kept == 1 {
        RollOutcome::CriticalFailure
    } else if total >= input.dc {
        RollOutcome::Success
    } else {
        RollOutcome::Failure
    };

    RollResult {
        dice,
        kept,
        modifier: input.modifier,
        total,
        target: input.dc,
        outcome,
        seed: input.seed,
    }
}

// ── COC ────────────────────────────────────────────────────

/// COC 技能值的三个门槛
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CocThresholds {
    pub extreme: u32,
    pub hard: u32,
    pub regular: u32,
}

/// 计算 COC 门槛
pub fn coc_thresholds(skill_value: u32) -> CocThresholds {
    CocThresholds {
        extreme: (skill_value / 5).max(1),
        hard: (skill_value / 2).max(1),
        regular: skill_value.max(1),
    }
}

/// COC 检定参数
pub struct CocCheck {
    pub seed: u64,
    pub skill_value: u32,
    /// 奖励骰（正）或惩罚骰（负），范围 -2..=2
    pub bonus_dice: i8,
}

/// 掷一次 COC 检定
pub fn coc_check(input: CocCheck) -> RollResult {
    let mut rng = DeterministicRng::new(input.seed);

    let extra = input.bonus_dice.unsigned_abs() as usize;
    let dice = rng.roll_many(1 + extra, 100);

    let kept = if input.bonus_dice > 0 {
        *dice.iter().min().unwrap_or(&100)
    } else if input.bonus_dice < 0 {
        *dice.iter().max().unwrap_or(&1)
    } else {
        dice[0]
    };

    let thresholds = coc_thresholds(input.skill_value);

    // 大失败的两种情形合并写：掷出 100，或 96-99 且技能 < 50
    let outcome = if kept == 1 {
        RollOutcome::CriticalSuccess
    } else if kept <= thresholds.extreme {
        RollOutcome::ExtremeSuccess
    } else if kept <= thresholds.hard {
        RollOutcome::HardSuccess
    } else if kept <= thresholds.regular {
        RollOutcome::RegularSuccess
    } else if kept == 100 || (kept >= 96 && input.skill_value < 50) {
        RollOutcome::Fumble
    } else {
        RollOutcome::Failure
    };

    RollResult {
        dice,
        kept,
        modifier: 0,
        total: kept as i32,
        target: input.skill_value as i32,
        outcome,
        seed: input.seed,
    }
}

/// SAN 检定结果
#[derive(Clone, Copy, Debug)]
pub struct SanityResult {
    pub roll: u32,
    pub success: bool,
    pub loss: u32,
    pub before: u32,
    pub after: u32,
}

/// SAN 检定
///
/// 损失用 `(count, sides)` 表示；`(0, 0)` 表示不损失。
pub fn sanity_check(
    seed: u64,
    current_san: u32,
    loss_on_success: (u32, u32),
    loss_on_failure: (u32, u32),
) -> SanityResult {
    let mut rng = DeterministicRng::new(seed);
    let roll = rng.roll(100);
    let success = roll <= current_san;

    let (count, sides) = if success {
        loss_on_success
    } else {
        loss_on_failure
    };
    let raw_loss: u32 = if count == 0 || sides == 0 {
        0
    } else {
        rng.roll_many(count as usize, sides).iter().sum()
    };

    let loss = raw_loss.min(current_san);

    SanityResult {
        roll,
        success,
        loss,
        before: current_san,
        after: current_san - loss,
    }
}

/// SAN 归零后的后果分级
pub fn insanity_severity(current_san: u32) -> &'static str {
    if current_san > 30 {
        "NONE"
    } else if current_san > 10 {
        "SHAKEN"
    } else if current_san > 0 {
        "TEMPORARY"
    } else {
        "PERMANENT"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ability_modifier_table() {
        assert_eq!(ability_modifier(10), 0);
        assert_eq!(ability_modifier(16), 3);
        assert_eq!(ability_modifier(8), -1);
        assert_eq!(ability_modifier(20), 5);
        assert_eq!(ability_modifier(1), -5);
    }

    #[test]
    fn proficiency_scales() {
        assert_eq!(proficiency_bonus(1), 2);
        assert_eq!(proficiency_bonus(4), 2);
        assert_eq!(proficiency_bonus(5), 3);
        assert_eq!(proficiency_bonus(9), 4);
        assert_eq!(proficiency_bonus(17), 6);
    }

    #[test]
    fn dnd_natural_twenty_always_succeeds() {
        // 找一个掷出 20 的种子
        for seed in 0..200_000u64 {
            let result = dnd_check(DndCheck {
                seed,
                modifier: -20,
                dc: 99,
                mode: AdvantageMode::Normal,
            });
            if result.kept == 20 {
                assert_eq!(result.outcome, RollOutcome::CriticalSuccess);
                return;
            }
        }
        panic!("找不到掷出 20 的种子");
    }

    #[test]
    fn dnd_natural_one_always_fails() {
        for seed in 0..200_000u64 {
            let result = dnd_check(DndCheck {
                seed,
                modifier: 20,
                dc: 5,
                mode: AdvantageMode::Normal,
            });
            if result.kept == 1 {
                assert_eq!(result.outcome, RollOutcome::CriticalFailure);
                return;
            }
        }
        panic!("找不到掷出 1 的种子");
    }

    #[test]
    fn advantage_takes_max() {
        let result = dnd_check(DndCheck {
            seed: 12345,
            modifier: 0,
            dc: 10,
            mode: AdvantageMode::Advantage,
        });
        assert_eq!(result.dice.len(), 2);
        assert_eq!(result.kept, *result.dice.iter().max().unwrap());
    }

    #[test]
    fn disadvantage_takes_min() {
        let result = dnd_check(DndCheck {
            seed: 12345,
            modifier: 0,
            dc: 10,
            mode: AdvantageMode::Disadvantage,
        });
        assert_eq!(result.dice.len(), 2);
        assert_eq!(result.kept, *result.dice.iter().min().unwrap());
    }

    #[test]
    fn coc_thresholds_for_65() {
        let thresholds = coc_thresholds(65);
        assert_eq!(thresholds.extreme, 13);
        assert_eq!(thresholds.hard, 32);
        assert_eq!(thresholds.regular, 65);
    }

    #[test]
    fn coc_five_tiers() {
        let cases = [
            (1u32, RollOutcome::CriticalSuccess),
            (13, RollOutcome::ExtremeSuccess),
            (14, RollOutcome::HardSuccess),
            (32, RollOutcome::HardSuccess),
            (33, RollOutcome::RegularSuccess),
            (65, RollOutcome::RegularSuccess),
            (66, RollOutcome::Failure),
            (100, RollOutcome::Fumble),
        ];

        for (target_roll, expected) in cases {
            let mut found = false;
            for seed in 0..300_000u64 {
                let result = coc_check(CocCheck {
                    seed,
                    skill_value: 65,
                    bonus_dice: 0,
                });
                if result.kept != target_roll {
                    continue;
                }
                assert_eq!(
                    result.outcome, expected,
                    "掷 {} 技能 65 期望 {:?} 实际 {:?}",
                    target_roll, expected, result.outcome
                );
                found = true;
                break;
            }
            assert!(found, "找不到掷出 {} 的种子", target_roll);
        }
    }

    #[test]
    fn coc_low_skill_fumbles_at_96() {
        let mut found = false;
        for seed in 0..300_000u64 {
            let result = coc_check(CocCheck {
                seed,
                skill_value: 40,
                bonus_dice: 0,
            });
            if result.kept == 97 {
                assert_eq!(result.outcome, RollOutcome::Fumble);
                found = true;
                break;
            }
        }
        assert!(found);
    }

    #[test]
    fn coc_high_skill_does_not_fumble_at_96() {
        let mut found = false;
        for seed in 0..300_000u64 {
            let result = coc_check(CocCheck {
                seed,
                skill_value: 60,
                bonus_dice: 0,
            });
            if result.kept == 97 {
                assert_eq!(result.outcome, RollOutcome::Failure);
                found = true;
                break;
            }
        }
        assert!(found);
    }

    #[test]
    fn sanity_loss_capped_at_current() {
        // 即使掷出高损失，也不会扣成负数
        for seed in 0..1000u64 {
            let result = sanity_check(seed, 3, (0, 0), (10, 10));
            assert!(result.after <= 3);
            assert!(result.loss <= 3);
        }
    }

    #[test]
    fn sanity_success_uses_success_loss() {
        for seed in 0..10_000u64 {
            let result = sanity_check(seed, 60, (0, 0), (1, 10));
            if result.success {
                assert_eq!(result.loss, 0, "成功时不该有损失");
                return;
            }
        }
        panic!("找不到成功样本");
    }

    #[test]
    fn insanity_tiers() {
        assert_eq!(insanity_severity(50), "NONE");
        assert_eq!(insanity_severity(20), "SHAKEN");
        assert_eq!(insanity_severity(5), "TEMPORARY");
        assert_eq!(insanity_severity(0), "PERMANENT");
    }

    #[test]
    fn reproducible() {
        let a = dnd_check(DndCheck {
            seed: 777,
            modifier: 3,
            dc: 15,
            mode: AdvantageMode::Normal,
        });
        let b = dnd_check(DndCheck {
            seed: 777,
            modifier: 3,
            dc: 15,
            mode: AdvantageMode::Normal,
        });
        assert_eq!(a.kept, b.kept);
        assert_eq!(a.total, b.total);
    }
}
