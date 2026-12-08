//! 操作系统密码学真随机无偏投骰与检定求值器（见 docs/四维演进架构设计 第 3.2 节）。
//!
//! 铁律：
//! 1. 严禁由 LLM 输出骰面点数；所有投骰均在 Rust 本地通过 `getrandom::fill` + 拒绝采样无模偏差生成；
//! 2. `D100_PERCENTILE` 为越低越好（`roll <= target`），优势取低（`2d100kl1`）、劣势取高（`2d100kh1`），四档目标均钳制在 `[5, 95]`；
//! 3. 投骰结果封装为 `Event::DiceChecked` 持久化至 `SimulationEvent`，重放与分支快照绝不二次投骰。

use serde::{Deserialize, Serialize};

use super::modules::{DiceModule, DiceSystem};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DifficultyTier {
    Easy,
    #[default]
    Normal,
    Hard,
    Extreme,
}

impl DifficultyTier {
    pub(crate) fn label(self) -> &'static str {
        match self {
            DifficultyTier::Easy => "简单",
            DifficultyTier::Normal => "普通",
            DifficultyTier::Hard => "困难",
            DifficultyTier::Extreme => "极难",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Circumstance {
    Advantage,
    #[default]
    Normal,
    Disadvantage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum CheckOutcomeTier {
    CriticalSuccess,
    Success,
    PartialSuccess,
    Failure,
    CriticalFailure,
}

impl CheckOutcomeTier {
    pub(crate) fn label(self) -> &'static str {
        match self {
            CheckOutcomeTier::CriticalSuccess => "大成功",
            CheckOutcomeTier::Success => "成功",
            CheckOutcomeTier::PartialSuccess => "代价成功",
            CheckOutcomeTier::Failure => "失败",
            CheckOutcomeTier::CriticalFailure => "大失败",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RollModifier {
    pub label: String,
    pub value: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiceCheckResult {
    pub system: DiceSystem,
    pub dice_expr: String,
    pub rng_nonce: String,
    pub raw_rolls: Vec<u8>,
    pub kept_roll: u8,
    pub modifiers: Vec<RollModifier>,
    pub total: i64,
    pub target: i64,
    pub difficulty: DifficultyTier,
    pub outcome: CheckOutcomeTier,
}

/// 使用 OS CSPRNG (`getrandom`) 生成 `1..=sides` 的严格均匀分布骰面（拒绝采样消除模偏差）。
pub(crate) fn roll_die_unbiased(sides: u8) -> Result<(u8, [u8; 4]), String> {
    if sides < 2 {
        return Err("骰子面数至少为 2".into());
    }
    let sides_u16 = u16::from(sides);
    let limit: u16 = 256 - (256 % sides_u16);
    let mut nonce = [0u8; 4];
    getrandom::fill(&mut nonce).map_err(|e| format!("读取系统随机数失败：{e}"))?;
    loop {
        let mut byte = [0u8; 1];
        getrandom::fill(&mut byte).map_err(|e| format!("读取系统随机数失败：{e}"))?;
        if u16::from(byte[0]) < limit {
            return Ok((byte[0] % sides + 1, nonce));
        }
    }
}

/// 基于给定原始骰面做纯函数检定求值（方便单测 100% 确定性覆测边界档位）。
pub(crate) fn evaluate_rolls(
    module: &DiceModule,
    difficulty: DifficultyTier,
    circumstance: Circumstance,
    modifiers: Vec<RollModifier>,
    raw_rolls: Vec<u8>,
    rng_nonce: String,
) -> DiceCheckResult {
    let eff_circ = if module.allow_advantage {
        circumstance
    } else {
        Circumstance::Normal
    };
    let mod_sum: i64 = modifiers.iter().map(|m| m.value).sum();

    match module.system {
        DiceSystem::D20Modifier => {
            let (dice_expr, kept) = match (eff_circ, raw_rolls.as_slice()) {
                (Circumstance::Advantage, [a, b, ..]) => ("2d20kh1".to_string(), (*a).max(*b)),
                (Circumstance::Disadvantage, [a, b, ..]) => ("2d20kl1".to_string(), (*a).min(*b)),
                _ => ("1d20".to_string(), raw_rolls.first().copied().unwrap_or(10)),
            };
            let target = match difficulty {
                DifficultyTier::Easy => 10,
                DifficultyTier::Normal => 13,
                DifficultyTier::Hard => 16,
                DifficultyTier::Extreme => 19,
            };
            let total = i64::from(kept) + mod_sum;
            let outcome = if kept == 20 || total >= target + 5 {
                CheckOutcomeTier::CriticalSuccess
            } else if kept == 1 && total < target {
                CheckOutcomeTier::CriticalFailure
            } else if total >= target {
                CheckOutcomeTier::Success
            } else if total >= target - 3 {
                CheckOutcomeTier::PartialSuccess
            } else {
                CheckOutcomeTier::Failure
            };
            DiceCheckResult {
                system: module.system,
                dice_expr,
                rng_nonce,
                raw_rolls,
                kept_roll: kept,
                modifiers,
                total,
                target,
                difficulty,
                outcome,
            }
        }
        DiceSystem::D100Percentile => {
            // D100 越低越好：优势取低 (2d100kl1)，劣势取高 (2d100kh1)
            let (dice_expr, kept) = match (eff_circ, raw_rolls.as_slice()) {
                (Circumstance::Advantage, [a, b, ..]) => ("2d100kl1".to_string(), (*a).min(*b)),
                (Circumstance::Disadvantage, [a, b, ..]) => ("2d100kh1".to_string(), (*a).max(*b)),
                _ => ("1d100".to_string(), raw_rolls.first().copied().unwrap_or(50)),
            };
            let base = mod_sum;
            let raw_target = match difficulty {
                DifficultyTier::Easy => base + 20,
                DifficultyTier::Normal => base,
                DifficultyTier::Hard => base / 2,
                DifficultyTier::Extreme => base / 5,
            };
            let target = raw_target.clamp(5, 95);
            let roll = i64::from(kept);
            let crit_threshold = (target / 5).max(1);
            let partial_limit = (target + 15).min(95);
            let outcome = if roll == 1 || roll <= crit_threshold {
                CheckOutcomeTier::CriticalSuccess
            } else if roll >= 96 && roll > target {
                CheckOutcomeTier::CriticalFailure
            } else if roll <= target {
                CheckOutcomeTier::Success
            } else if roll <= partial_limit {
                CheckOutcomeTier::PartialSuccess
            } else {
                CheckOutcomeTier::Failure
            };
            DiceCheckResult {
                system: module.system,
                dice_expr,
                rng_nonce,
                raw_rolls,
                kept_roll: kept,
                modifiers,
                total: roll,
                target,
                difficulty,
                outcome,
            }
        }
        DiceSystem::Narrative2d6 => {
            let (dice_expr, kept_sum) = match (eff_circ, raw_rolls.as_slice()) {
                (Circumstance::Advantage, [a, b, c, ..]) => {
                    let mut v = [*a, *b, *c];
                    v.sort_unstable();
                    ("3d6kh2".to_string(), v[1] + v[2])
                }
                (Circumstance::Disadvantage, [a, b, c, ..]) => {
                    let mut v = [*a, *b, *c];
                    v.sort_unstable();
                    ("3d6kl2".to_string(), v[0] + v[1])
                }
                (_, [a, b, ..]) => ("2d6".to_string(), *a + *b),
                _ => ("2d6".to_string(), raw_rolls.first().copied().unwrap_or(7)),
            };
            let diff_mod = match difficulty {
                DifficultyTier::Easy => 1,
                DifficultyTier::Normal => 0,
                DifficultyTier::Hard => -1,
                DifficultyTier::Extreme => -2,
            };
            let mut full_mods = modifiers;
            if diff_mod != 0 {
                full_mods.push(RollModifier {
                    label: format!("难度({})", difficulty.label()),
                    value: diff_mod,
                });
            }
            let total = i64::from(kept_sum) + mod_sum + diff_mod;
            let target = 10;
            let outcome = if total >= 12 {
                CheckOutcomeTier::CriticalSuccess
            } else if total >= 10 {
                CheckOutcomeTier::Success
            } else if total >= 7 {
                CheckOutcomeTier::PartialSuccess
            } else if total <= 5 {
                CheckOutcomeTier::CriticalFailure
            } else {
                CheckOutcomeTier::Failure
            };
            DiceCheckResult {
                system: module.system,
                dice_expr,
                rng_nonce,
                raw_rolls,
                kept_roll: kept_sum,
                modifiers: full_mods,
                total,
                target,
                difficulty,
                outcome,
            }
        }
    }
}

/// 真随机执行一次检定。
pub(crate) fn roll_check(
    module: &DiceModule,
    difficulty: DifficultyTier,
    circumstance: Circumstance,
    modifiers: Vec<RollModifier>,
) -> Result<DiceCheckResult, String> {
    let eff_circ = if module.allow_advantage {
        circumstance
    } else {
        Circumstance::Normal
    };
    let (sides, count) = match (module.system, eff_circ) {
        (DiceSystem::D20Modifier, Circumstance::Normal) => (20u8, 1usize),
        (DiceSystem::D20Modifier, _) => (20u8, 2usize),
        (DiceSystem::D100Percentile, Circumstance::Normal) => (100u8, 1usize),
        (DiceSystem::D100Percentile, _) => (100u8, 2usize),
        (DiceSystem::Narrative2d6, Circumstance::Normal) => (6u8, 2usize),
        (DiceSystem::Narrative2d6, _) => (6u8, 3usize),
    };
    let mut raw_rolls = Vec::with_capacity(count);
    let mut nonce_hex = String::new();
    for i in 0..count {
        let (r, nonce) = roll_die_unbiased(sides)?;
        raw_rolls.push(r);
        if i == 0 {
            nonce_hex = hex::encode(nonce);
        }
    }
    Ok(evaluate_rolls(module, difficulty, eff_circ, modifiers, raw_rolls, nonce_hex))
}
