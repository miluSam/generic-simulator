/**
 * 世界局势
 *
 * 对应规格：spec/15-世界局势.md
 *
 * 四块：世界变量 / 势力立场 / 玩家声望 / 传闻传播。
 * 核心约束：局势演化极慢，且只能由事件驱动，不自动漂移。
 */

// ── 一、世界变量 ────────────────────────────────────────────

export type SituationValueType = 'TEXT' | 'INT' | 'BOOL';

export interface Situation {
  readonly situationKey: string;
  readonly valueType: SituationValueType;
  readonly valueText: string;
  readonly intValue: number | null;
}

/** 取文本值 */
export function situationText(list: readonly Situation[], key: string): string | null {
  const found = list.find((item) => item.situationKey === key);
  if (!found || found.valueType !== 'TEXT') return null;
  return found.valueText;
}

/** 取整数值 */
export function situationInt(list: readonly Situation[], key: string): number | null {
  const found = list.find((item) => item.situationKey === key);
  if (!found || found.valueType !== 'INT') return null;
  return found.intValue;
}

/** 取布尔值 */
export function situationBool(list: readonly Situation[], key: string): boolean | null {
  const found = list.find((item) => item.situationKey === key);
  if (!found || found.valueType !== 'BOOL') return null;
  return (found.intValue ?? 0) !== 0;
}

/** 校验一条变量 */
export function validateSituation(situation: Situation): string[] {
  const problems: string[] = [];

  if (situation.situationKey.trim().length === 0) {
    problems.push('变量名不能为空');
  }
  if (situation.valueType !== 'TEXT' && situation.intValue === null) {
    problems.push(`变量「${situation.situationKey}」是 ${situation.valueType}，但缺少 intValue`);
  }
  if (situation.valueType === 'BOOL' && situation.intValue !== null
    && situation.intValue !== 0 && situation.intValue !== 1) {
    problems.push(`变量「${situation.situationKey}」是 BOOL，intValue 只能是 0 或 1`);
  }

  return problems;
}

// ── 二、势力立场 ────────────────────────────────────────────

export type Stance = 'HOSTILE' | 'UNFRIENDLY' | 'NEUTRAL' | 'FRIENDLY' | 'ALLIED';

/** 立场顺序，用于"一次最多移一档" */
const STANCE_ORDER: readonly Stance[] = ['HOSTILE', 'UNFRIENDLY', 'NEUTRAL', 'FRIENDLY', 'ALLIED'];

export interface Faction {
  readonly factionKey: string;
  readonly name: string;
  readonly description: string;
  readonly stance: Stance;
  readonly influence: number;
  readonly wealth: number;
}

/**
 * 移动立场。**一次最多一档**，不允许跨档跳变。
 *
 * 为什么：玩家会失去因果感——"我什么都没做，他们怎么恨我了？"
 */
export function shiftStance(current: Stance, delta: number): Stance {
  const index = STANCE_ORDER.indexOf(current);
  if (index < 0) return current;

  const step = delta > 0 ? 1 : delta < 0 ? -1 : 0;
  const next = Math.min(STANCE_ORDER.length - 1, Math.max(0, index + step));
  // next 一定在 [0, length-1] 内，?? current 只为满足 noUncheckedIndexedAccess
  return STANCE_ORDER[next] ?? current;
}

/** 立场 → 对 NPC 表现的修正 */
export function stanceModifier(stance: Stance): number {
  const modifiers: Record<Stance, number> = {
    HOSTILE: -20,
    UNFRIENDLY: -10,
    NEUTRAL: 0,
    FRIENDLY: 10,
    ALLIED: 20,
  };
  return modifiers[stance];
}

/** 立场可读名 */
export function describeStance(stance: Stance): string {
  const labels: Record<Stance, string> = {
    HOSTILE: '敌对',
    UNFRIENDLY: '冷淡',
    NEUTRAL: '中立',
    FRIENDLY: '友好',
    ALLIED: '同盟',
  };
  return labels[stance];
}

/** 校验势力 */
export function validateFaction(faction: Faction): string[] {
  const problems: string[] = [];
  if (faction.factionKey.trim().length === 0) problems.push('势力标识不能为空');
  if (faction.name.trim().length === 0) problems.push('势力名称不能为空');
  if (faction.influence < 0 || faction.influence > 100) {
    problems.push(`影响力 ${faction.influence} 超出 0..100`);
  }
  if (faction.wealth < 0 || faction.wealth > 100) {
    problems.push(`财富 ${faction.wealth} 超出 0..100`);
  }
  return problems;
}

// ── 三、玩家声望 ────────────────────────────────────────────

export type ReputationScope = 'GLOBAL' | 'FACTION' | 'LOCATION';

export interface Reputation {
  readonly scopeType: ReputationScope;
  readonly scope: string;
  readonly value: number;
}

/** 三层权重：全局最重 */
export const REPUTATION_WEIGHTS = { global: 0.5, faction: 0.3, location: 0.2 } as const;

/**
 * 计算有效声望：三层加权。
 */
export function effectiveReputation(input: {
  readonly global: number;
  readonly faction?: number;
  readonly location?: number;
}): number {
  const global = input.global * REPUTATION_WEIGHTS.global;
  const faction = (input.faction ?? 0) * REPUTATION_WEIGHTS.faction;
  const location = (input.location ?? 0) * REPUTATION_WEIGHTS.location;
  return Math.round(global + faction + location);
}

/** 校验声望 */
export function validateReputation(reputation: Reputation): string[] {
  const problems: string[] = [];

  if (reputation.value < -100 || reputation.value > 100) {
    problems.push(`声望 ${reputation.value} 超出 -100..100`);
  }
  if (reputation.scopeType === 'GLOBAL' && reputation.scope !== 'GLOBAL') {
    problems.push('GLOBAL 范围的 scope 必须是字面量 GLOBAL');
  }
  if (reputation.scopeType !== 'GLOBAL' && reputation.scope.trim().length === 0) {
    problems.push(`${reputation.scopeType} 范围必须指定具体对象`);
  }

  return problems;
}

/** 声望档次 */
export function reputationTier(value: number): 'HATED' | 'DISLIKED' | 'NEUTRAL' | 'LIKED' | 'REVERED' {
  if (value <= -50) return 'HATED';
  if (value <= -15) return 'DISLIKED';
  if (value < 15) return 'NEUTRAL';
  if (value < 50) return 'LIKED';
  return 'REVERED';
}

/** 声望档次可读名 */
export function describeReputation(tier: ReturnType<typeof reputationTier>): string {
  const labels: Record<string, string> = {
    HATED: '人人避着走',
    DISLIKED: '不太受欢迎',
    NEUTRAL: '没人特别注意',
    LIKED: '有人愿意帮忙',
    REVERED: '被当成自己人',
  };
  return labels[tier] ?? tier;
}

// ── 四、传闻 ────────────────────────────────────────────────

export interface Rumor {
  readonly rumorKey: string;
  readonly content: string;
  readonly sourceFactKey: string | null;
  readonly distortion: number;
  readonly isTrue: boolean;
  readonly createdRevision: number;
  readonly spreadCount: number;
}

/** 传闻变体：作者写好多个版本，按失真度选 */
export interface RumorVariant {
  readonly rumorKey: string;
  readonly distortion: number;
  readonly content: string;
}

/** 最多失真到 5 */
export const MAX_DISTORTION = 5;

/** 每次传播的失真概率 */
export const DISTORTION_CHANCE = 0.3;

/**
 * 传播一次传闻。
 *
 * @param roll 0..1 的随机数（由外部用确定性种子得出）
 */
export function spreadRumor(input: {
  readonly rumor: Rumor;
  readonly variants: readonly RumorVariant[];
  readonly roll: number;
}): Rumor {
  const { rumor, variants, roll } = input;

  const canDistort = rumor.distortion < MAX_DISTORTION;
  const distorts = canDistort && roll < DISTORTION_CHANCE;

  if (!distorts) {
    return { ...rumor, spreadCount: rumor.spreadCount + 1 };
  }

  const nextDistortion = rumor.distortion + 1;
  const variant = variants.find((item) => item.distortion === nextDistortion);

  return {
    ...rumor,
    // 有作者写的变体就用变体；没有就保留原文，只升级失真度
    content: variant?.content ?? rumor.content,
    distortion: nextDistortion,
    spreadCount: rumor.spreadCount + 1,
  };
}

/** 校验传闻 */
export function validateRumor(rumor: Rumor): string[] {
  const problems: string[] = [];
  if (rumor.content.trim().length === 0) problems.push('传闻内容不能为空');
  if (rumor.distortion < 0 || rumor.distortion > MAX_DISTORTION) {
    problems.push(`失真度 ${rumor.distortion} 超出 0..${MAX_DISTORTION}`);
  }
  if (rumor.spreadCount < 0) problems.push('传播次数不能为负');
  return problems;
}

/** 校验变体集：失真度必须连续且从 1 开始 */
export function validateVariants(variants: readonly RumorVariant[]): string[] {
  const problems: string[] = [];
  const levels = variants.map((variant) => variant.distortion).sort((a, b) => a - b);

  for (let index = 0; index < levels.length; index += 1) {
    if (levels[index] !== index + 1) {
      problems.push(`变体的失真度必须从 1 开始连续，当前是 ${levels.join(',')}`);
      break;
    }
  }
  if (levels.length > MAX_DISTORTION) {
    problems.push(`变体最多 ${MAX_DISTORTION} 个`);
  }

  return problems;
}

/**
 * 玩家做的事会不会变成传闻。
 * 只有"显眼"且有目击者时才成立。
 */
export function becomesRumor(input: {
  readonly notable: boolean;
  readonly witnessCount: number;
}): boolean {
  return input.notable && input.witnessCount > 0;
}

/**
 * 传闻能否传给某人：他必须在这个地点。
 */
export function canHearRumor(input: {
  readonly rumorLocation: string;
  readonly listenerLocation: string;
}): boolean {
  return input.rumorLocation === input.listenerLocation;
}
