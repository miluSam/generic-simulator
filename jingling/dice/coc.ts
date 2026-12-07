/**
 * COC 7e 检定
 *
 * 规则要点（见 spec/12 §3.4）：
 *   1d100 vs 技能值
 *   掷出 1        → 大成功
 *   ≤ 技能/5      → 极难成功
 *   ≤ 技能/2      → 困难成功
 *   ≤ 技能        → 常规成功
 *   100           → 大失败
 *   96-99 且技能<50 → 大失败
 *   其余          → 失败
 *
 * 奖励/惩罚骰：多掷几个十位，取有利/不利的。
 */

import { DeterministicRng } from '../world/rng.ts';
import { seedToStorageString } from '../world/seed.ts';
import type { BonusDice, RollOutcome, RollResult, SanityResult } from './types.ts';

/** 技能值的三个档位门槛 */
export function cocThresholds(skillValue: number): {
  readonly extreme: number;
  readonly hard: number;
  readonly regular: number;
} {
  const regular = Math.max(1, skillValue);
  return {
    extreme: Math.max(1, Math.floor(skillValue / 5)),
    hard: Math.max(1, Math.floor(skillValue / 2)),
    regular,
  };
}

/**
 * 掷一次 COC 检定。
 *
 * @param bonusDice 奖励骰（正）或惩罚骰（负），范围 -2..2
 */
export function cocCheck(input: {
  readonly seed: bigint;
  readonly skillValue: number;
  readonly bonusDice?: BonusDice;
}): RollResult {
  const rng = new DeterministicRng(input.seed);
  const bonus = input.bonusDice ?? 0;
  const extraDice = Math.abs(bonus);

  // 掷 1 + extraDice 个 d100，按奖励/惩罚取优/取劣
  const dice = rng.rollMany(1 + extraDice, 100);
  // dice 至少有一个元素（rollMany 保证），?? 1 只为满足 noUncheckedIndexedAccess
  const kept = bonus > 0
    ? Math.min(...dice)
    : bonus < 0
      ? Math.max(...dice)
      : (dice[0] ?? 1);

  const thresholds = cocThresholds(input.skillValue);

  let outcome: RollOutcome;
  if (kept === 1) {
    outcome = 'CRITICAL_SUCCESS';
  } else if (kept <= thresholds.extreme) {
    outcome = 'EXTREME_SUCCESS';
  } else if (kept <= thresholds.hard) {
    outcome = 'HARD_SUCCESS';
  } else if (kept <= thresholds.regular) {
    outcome = 'REGULAR_SUCCESS';
  } else if (kept === 100) {
    outcome = 'FUMBLE';
  } else if (kept >= 96 && input.skillValue < 50) {
    outcome = 'FUMBLE';
  } else {
    outcome = 'FAILURE';
  }

  return {
    dice,
    kept,
    modifier: 0,
    total: kept,
    target: input.skillValue,
    outcome,
    seed: seedToStorageString(input.seed),
  };
}

/**
 * 从字符串解析骰子表达式，用于 SAN 损失。
 * 支持 "0"、"1"、"1d4"、"1d6"、"1d10"、"1d100"、"1d3"。
 */
export function parseDiceExpression(expression: string): { count: number; sides: number } {
  const normalized = expression.trim().toLowerCase();

  if (normalized === '0' || normalized === '') {
    return { count: 0, sides: 0 };
  }

  const match = /^(\d+)d(\d+)$/.exec(normalized);
  if (match) {
    // 正则已保证两个捕获组存在；?? '0' 只为满足 noUncheckedIndexedAccess
    const count = Number.parseInt(match[1] ?? '0', 10);
    const sides = Number.parseInt(match[2] ?? '0', 10);
    if (count < 0 || sides < 1) {
      throw new Error(`非法骰子表达式：${expression}`);
    }
    return { count, sides };
  }

  const flat = Number.parseInt(normalized, 10);
  if (Number.isFinite(flat)) {
    if (flat < 0) {
      throw new Error(`损失不能为负：${expression}`);
    }
    return { count: 0, sides: 0 };
  }

  throw new Error(`无法解析的骰子表达式：${expression}`);
}

/**
 * 按表达式掷出损失值。
 * 用与主检定不同的派生种子，保证可复现但不与主检定相关。
 */
function rollLoss(seed: bigint, expression: string): number {
  const normalized = expression.trim().toLowerCase();

  // 纯数字直接返回
  const flat = /^\d+$/.test(normalized) ? Number.parseInt(normalized, 10) : null;
  if (flat !== null) {
    return flat;
  }

  const parsed = parseDiceExpression(expression);
  if (parsed.count === 0) return 0;

  const rng = new DeterministicRng(seed);
  return rng.rollMany(parsed.count, parsed.sides).reduce((sum, value) => sum + value, 0);
}

/**
 * SAN 检定。
 *
 * @param lossOnSuccess 成功时的损失表达式，例如 "0" 或 "1d4"
 * @param lossOnFailure 失败时的损失表达式，例如 "1d6"
 */
export function sanityCheck(input: {
  readonly seed: bigint;
  readonly currentSan: number;
  readonly lossOnSuccess: string;
  readonly lossOnFailure: string;
}): SanityResult {
  const rng = new DeterministicRng(input.seed);
  const roll = rng.roll(100);
  const success = roll <= input.currentSan;

  // 用不同派生种子掷损失，避免与主检定共用序列
  const lossSeed = input.seed ^ 0x5a5a5a5a5a5a5a5an;
  const expression = success ? input.lossOnSuccess : input.lossOnFailure;
  const rawLoss = rollLoss(lossSeed, expression);

  const loss = Math.min(rawLoss, input.currentSan);
  const after = Math.max(0, input.currentSan - loss);

  return {
    roll,
    success,
    loss,
    before: input.currentSan,
    after,
    lostAll: after <= 0,
  };
}

/**
 * SAN 归零后的后果分级。
 * 只给建议，实际后果由作者定义。
 */
export function insanitySeverity(currentSan: number): 'NONE' | 'SHAKEN' | 'TEMPORARY' | 'PERMANENT' {
  if (currentSan > 30) return 'NONE';
  if (currentSan > 10) return 'SHAKEN';
  if (currentSan > 0) return 'TEMPORARY';
  return 'PERMANENT';
}
