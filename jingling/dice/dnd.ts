/**
 * DND 5e 检定
 *
 * 规则要点（见 spec/12 §3.3）：
 *   1d20 + 调整值 vs DC
 *   自然 20 = 大成功（无视 DC）
 *   自然 1  = 大失败（无视 DC）
 *   优势：掷 2d20 取高
 *   劣势：掷 2d20 取低
 */

import { DeterministicRng } from '../world/rng.ts';
import { seedToStorageString } from '../world/seed.ts';
import type { AdvantageMode, RollOutcome, RollResult } from './types.ts';

/** 自然 20 与自然 1 的判定值 */
export const DND_CRITICAL_HIT = 20;
export const DND_CRITICAL_MISS = 1;

/** 属性值 → 调整值：floor((score - 10) / 2) */
export function abilityModifier(score: number): number {
  return Math.floor((score - 10) / 2);
}

/**
 * 等级 → 熟练加值。
 * 1-4 级 +2，5-8 级 +3，9-12 级 +4，13-16 级 +5，17+ 级 +6。
 */
export function proficiencyBonus(level: number): number {
  if (level < 1) return 2;
  return 2 + Math.floor((level - 1) / 4);
}

/**
 * 计算一次 DND 检定的总调整值。
 * 属性调整 + 熟练（若熟练）+ 额外熟练（若专精则再加一次）。
 */
export function computeModifier(input: {
  readonly attributeScore: number;
  readonly level: number;
  readonly proficient: boolean;
  readonly expertise?: boolean;
  readonly extra?: number;
}): number {
  const base = abilityModifier(input.attributeScore);
  const prof = input.proficient ? proficiencyBonus(input.level) : 0;
  const expertiseBonus = input.expertise ? proficiencyBonus(input.level) : 0;
  return base + prof + expertiseBonus + (input.extra ?? 0);
}

/**
 * 掷一次 DND 检定。
 *
 * @param seed 确定性种子，同样的种子永远同样的结果
 */
export function dndCheck(input: {
  readonly seed: bigint;
  readonly modifier: number;
  readonly dc: number;
  readonly mode: AdvantageMode;
  /** 可选：覆盖暴击/大失败值，默认 20 / 1 */
  readonly criticalHit?: number;
  readonly criticalMiss?: number;
}): RollResult {
  const rng = new DeterministicRng(input.seed);
  const criticalHit = input.criticalHit ?? DND_CRITICAL_HIT;
  const criticalMiss = input.criticalMiss ?? DND_CRITICAL_MISS;

  const diceCount = input.mode === 'NORMAL' ? 1 : 2;
  const dice = rng.rollMany(diceCount, 20);

  // dice 至少一个元素（rollMany 保证），?? 1 只为满足 noUncheckedIndexedAccess
  const kept = input.mode === 'NORMAL'
    ? (dice[0] ?? 1)
    : input.mode === 'ADVANTAGE'
      ? Math.max(...dice)
      : Math.min(...dice);

  const total = kept + input.modifier;

  let outcome: RollOutcome;
  if (kept === criticalHit) {
    outcome = 'CRITICAL_SUCCESS';
  } else if (kept === criticalMiss) {
    outcome = 'CRITICAL_FAILURE';
  } else if (total >= input.dc) {
    outcome = 'SUCCESS';
  } else {
    outcome = 'FAILURE';
  }

  return {
    dice,
    kept,
    modifier: input.modifier,
    total,
    target: input.dc,
    outcome,
    seed: seedToStorageString(input.seed),
  };
}

/**
 * 对抗检定：双方各掷一次，比较总值。
 * 平局时按 DND 规则视为"防御方胜"（即挑战者失败）。
 */
export function dndContest(input: {
  readonly seed: bigint;
  readonly attackerModifier: number;
  readonly defenderModifier: number;
}): { readonly attacker: RollResult; readonly defender: RollResult; readonly attackerWins: boolean } {
  const attackerSeed = input.seed;
  const defenderSeed = input.seed ^ 0xa5a5a5a5a5a5a5a5n;

  const attacker = dndCheck({
    seed: attackerSeed,
    modifier: input.attackerModifier,
    dc: 0,
    mode: 'NORMAL',
  });
  const defender = dndCheck({
    seed: defenderSeed,
    modifier: input.defenderModifier,
    dc: 0,
    mode: 'NORMAL',
  });

  return {
    attacker,
    defender,
    attackerWins: attacker.total > defender.total,
  };
}

/**
 * 被动检定值：10 + 调整值。
 * 用于"不掷骰，直接看角色够不够格"的场景。
 */
export function passiveScore(modifier: number): number {
  return 10 + modifier;
}
