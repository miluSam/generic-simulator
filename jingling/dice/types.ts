/**
 * 骰子的共享类型
 *
 * 对应规格：spec/12-骰子与检定内核.md
 */

/** 检定结果等级。两套规则共用，语义按系统解释。 */
export type RollOutcome =
  | 'CRITICAL_SUCCESS'   // DND 自然 20 / COC 掷出 1
  | 'EXTREME_SUCCESS'    // COC 极难成功（≤ 技能/5）
  | 'HARD_SUCCESS'       // COC 困难成功（≤ 技能/2）
  | 'REGULAR_SUCCESS'    // COC 常规成功（≤ 技能）
  | 'SUCCESS'            // DND 达标
  | 'FAILURE'
  | 'CRITICAL_FAILURE'   // DND 自然 1
  | 'FUMBLE';            // COC 大失败

/** 优势/劣势。DND 用，COC 用奖励/惩罚骰表达。 */
export type AdvantageMode = 'NORMAL' | 'ADVANTAGE' | 'DISADVANTAGE';

/** 检定用途，写进审计日志 */
export type RollPurpose =
  | 'SKILL'
  | 'ATTACK'
  | 'SANITY'
  | 'SAVE'
  | 'LUCK'
  | 'TRAVEL'
  | 'OTHER';

/** 一次检定的完整结果 */
export interface RollResult {
  /** 掷出的原始点数，优势/劣势会有两个 */
  readonly dice: readonly number[];
  /** 实际采用的那一枚 */
  readonly kept: number;
  /** 调整值（DND 用，COC 恒为 0） */
  readonly modifier: number;
  /** 最终数值 */
  readonly total: number;
  /** 目标值：DND 是 DC，COC 是技能值 */
  readonly target: number;
  readonly outcome: RollOutcome;
  /** 本次检定用的种子，写入审计可复现 */
  readonly seed: string;
}

/** COC 奖励/惩罚骰：正数为奖励，负数为惩罚，0 为无 */
export type BonusDice = -2 | -1 | 0 | 1 | 2;

/** SAN 检定结果 */
export interface SanityResult {
  readonly roll: number;
  readonly success: boolean;
  /** 实际损失 */
  readonly loss: number;
  /** 检定前的 SAN */
  readonly before: number;
  /** 检定后的 SAN，最低 0 */
  readonly after: number;
  readonly lostAll: boolean;
}

/** 角色属性表。不同系统用不同键，这里用字符串保留扩展性。 */
export interface AttributeSheet {
  readonly [attributeKey: string]: number;
}

/** 技能表 */
export interface SkillSheet {
  readonly [skillKey: string]: number;
}

/** 完整的角色卡 */
export interface ActorSheet {
  readonly actorKey: string;
  readonly system: 'DND' | 'COC';
  readonly attributes: AttributeSheet;
  readonly skills: SkillSheet;
  /** 等级（DND 用熟练加值） */
  readonly level: number;
  /** 熟练技能集合（DND） */
  readonly proficientSkills?: ReadonlySet<string>;
  /** 专精技能集合（DND，熟练加值的两倍） */
  readonly expertiseSkills?: ReadonlySet<string>;
}

/** 结果等级的可读名 */
export function describeOutcome(outcome: RollOutcome): string {
  const labels: Record<RollOutcome, string> = {
    CRITICAL_SUCCESS: '大成功',
    EXTREME_SUCCESS: '极难成功',
    HARD_SUCCESS: '困难成功',
    REGULAR_SUCCESS: '成功',
    SUCCESS: '成功',
    FAILURE: '失败',
    CRITICAL_FAILURE: '大失败',
    FUMBLE: '大失败',
  };
  return labels[outcome];
}

/** 是否算作成功（含所有成功档位） */
export function isSuccess(outcome: RollOutcome): boolean {
  return outcome === 'CRITICAL_SUCCESS'
    || outcome === 'EXTREME_SUCCESS'
    || outcome === 'HARD_SUCCESS'
    || outcome === 'REGULAR_SUCCESS'
    || outcome === 'SUCCESS';
}
