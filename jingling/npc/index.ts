/**
 * NPC 状态机
 *
 * 对应规格：spec/04-NPC状态机与动向.md
 *
 * 三块内容：
 *   1. 情绪与关系（五维 + 两记账 + 八种刺激的转移表）
 *   2. 感知（NPC 眼前看到什么）
 *   3. 意图（什么条件下主动做什么）
 *
 * 硬约束：情绪只由本地规则改，模型只负责判断"玩家说了什么"。
 */

import type { Condition } from '../worlddef/types.ts';

// ── 一、情绪与关系 ──────────────────────────────────────────

/** 话语刺激，六种 + 宿主专用的 Unknown */
export type StimulusKind =
  | 'UNKNOWN'   // 宿主专用：判定不可靠
  | 'NEUTRAL'
  | 'APOLOGY'
  | 'COMFORT'
  | 'PRAISE'
  | 'INSULT'
  | 'THREAT';

/** 五维 + 两个记账字段 */
export interface Mood {
  readonly anger: number;
  readonly fear: number;
  readonly warmth: number;
  readonly trust: number;
  readonly affinity: number;
  /** 自上次被冒犯起的道歉次数 */
  readonly apologyCount: number;
  /** 道歉还能修复多少信任，上限 2 */
  readonly repairBudget: number;
}

/** 性情 */
export interface Traits {
  readonly reactivity: number;
  readonly forgiveness: number;
}

/** 一次情绪变化的结果 */
export interface MoodTransition {
  readonly before: Mood;
  readonly after: Mood;
  readonly stimulus: StimulusKind;
  /** 变化量，给审计用 */
  readonly delta: {
    readonly anger: number;
    readonly fear: number;
    readonly warmth: number;
    readonly trust: number;
    readonly affinity: number;
  };
}

/** 默认情绪：平静、信任 50 */
export function defaultMood(): Mood {
  return { anger: 0, fear: 0, warmth: 50, trust: 50, affinity: 50, apologyCount: 0, repairBudget: 0 };
}

/** 默认性情 */
export function defaultTraits(): Traits {
  return { reactivity: 0.5, forgiveness: 0.5 };
}

/** 单次作者可调的关系上限 */
export const MAX_ADJUST = 20;

/** 置信度门槛 */
export const MIN_CONFIDENCE = 0.75;

function clamp(value: number, min: number, max: number): number {
  if (value < min) return min;
  if (value > max) return max;
  return value;
}

function round2(value: number): number {
  return Math.round(value * 100) / 100;
}

/**
 * 应用一次刺激，返回新的情绪状态。
 *
 * 转移表（见 spec/04 §3.3.4）：
 *   reaction = 0.5 + reactivity   [0.5, 1.5]
 *   calming  = 0.5 + forgiveness  [0.5, 1.5]
 */
export function applyStimulus(
  current: Mood,
  traits: Traits,
  stimulus: StimulusKind,
): MoodTransition {
  const reaction = 0.5 + clamp(traits.reactivity, 0, 1);
  const calming = 0.5 + clamp(traits.forgiveness, 0, 1);

  let anger = current.anger;
  let fear = current.fear;
  let warmth = current.warmth;
  let trust = current.trust;
  let affinity = current.affinity;
  let apologyCount = current.apologyCount;
  let repairBudget = current.repairBudget;

  switch (stimulus) {
    case 'UNKNOWN':
      // 判定不可靠：全部原样返回，不产生任何变化
      break;

    case 'NEUTRAL':
      // 只消气消恐惧，不给信任好感（防闲聊刷分）
      anger -= 3 * calming;
      fear -= 2 * calming;
      break;

    case 'INSULT':
      // 非对称：涨得慢跌得快
      anger += 24 * reaction;
      fear += 2 * reaction;
      warmth -= 12;
      trust -= 12;
      affinity -= 8;
      apologyCount = 0;
      repairBudget = 2;
      break;

    case 'THREAT':
      anger += 18 * reaction;
      fear += 25 * reaction;
      warmth -= 16;
      trust -= 18;
      affinity -= 12;
      apologyCount = 0;
      repairBudget = 1;
      break;

    case 'APOLOGY': {
      // 三重衰减：次数 18→9→3，修复 1.0→0.5→0，且受预算封顶
      const [relief, repair] = apologyCount === 0
        ? [18, 1.0]
        : apologyCount === 1
          ? [9, 0.5]
          : [3, 0];
      anger -= relief * calming;
      fear -= relief * 0.4 * calming;
      const restored = Math.min(repair * calming, repairBudget);
      trust += restored;
      affinity += restored * 0.5;
      warmth += restored * 2;
      repairBudget -= restored;
      apologyCount += 1;
      break;
    }

    case 'COMFORT':
      anger -= 8 * calming;
      fear -= 12 * calming;
      warmth += 4;
      trust += 0.2;
      affinity += 0.5;
      break;

    case 'PRAISE':
      anger -= 4 * calming;
      fear -= 2 * calming;
      warmth += 5;
      trust += 0.1;
      affinity += 0.5;
      break;

    default: {
      const exhaustive: never = stimulus;
      throw new Error(`未知刺激：${String(exhaustive)}`);
    }
  }

  const after: Mood = {
    anger: round2(clamp(anger, 0, 100)),
    fear: round2(clamp(fear, 0, 100)),
    warmth: round2(clamp(warmth, 0, 100)),
    trust: round2(clamp(trust, 0, 100)),
    affinity: round2(clamp(affinity, 0, 100)),
    apologyCount,
    repairBudget: round2(clamp(repairBudget, 0, 2)),
  };

  return {
    before: current,
    after,
    stimulus,
    delta: {
      anger: round2(after.anger - current.anger),
      fear: round2(after.fear - current.fear),
      warmth: round2(after.warmth - current.warmth),
      trust: round2(after.trust - current.trust),
      affinity: round2(after.affinity - current.affinity),
    },
  };
}

/**
 * 时间推进：只消愤怒与恐惧，不动信任好感。
 * 含义：时间能消气，但不能修复关系。
 */
export function fadeMood(current: Mood, traits: Traits, segments: number): MoodTransition {
  if (segments <= 0) {
    return { before: current, after: current, stimulus: 'UNKNOWN', delta: zeroDelta() };
  }

  const calming = 0.5 + clamp(traits.forgiveness, 0, 1);
  const amount = 8 * calming * segments;

  const after: Mood = {
    ...current,
    anger: round2(clamp(current.anger - amount, 0, 100)),
    fear: round2(clamp(current.fear - amount, 0, 100)),
  };

  return {
    before: current,
    after,
    stimulus: 'UNKNOWN',
    delta: {
      anger: round2(after.anger - current.anger),
      fear: round2(after.fear - current.fear),
      warmth: 0,
      trust: 0,
      affinity: 0,
    },
  };
}

function zeroDelta(): MoodTransition['delta'] {
  return { anger: 0, fear: 0, warmth: 0, trust: 0, affinity: 0 };
}

/** 情绪 → 给玩家看的一个词（不显示数字） */
export function moodWord(mood: Mood): string {
  if (mood.anger >= 40) return '恼火';
  if (mood.fear >= 40) return '害怕';
  if (mood.anger >= 15) return '有点恼火';
  if (mood.fear >= 15) return '有点不安';
  if (mood.trust < 40) return '戒备';
  if (mood.warmth >= 65 || mood.trust >= 65) return '亲近';
  return '平静';
}

/** 给 NPC 自己看的三档词 */
export function levelWord(value: number): '高' | '一般' | '低' {
  if (value >= 65) return '高';
  if (value >= 35) return '一般';
  return '低';
}

/** 情绪 → NPC 自己看的描述 */
export function feelingForSelf(mood: Mood): {
  readonly mood: string;
  readonly trustInPlayer: string;
  readonly likesPlayer: string;
  readonly anger: string;
  readonly fear: string;
} {
  return {
    mood: moodWord(mood),
    trustInPlayer: levelWord(mood.trust),
    likesPlayer: levelWord(mood.affinity),
    anger: levelWord(mood.anger),
    fear: levelWord(mood.fear),
  };
}

/** 变化 → 给玩家看的一行话 */
export function describeChange(name: string, delta: MoodTransition['delta']): string | null {
  const parts: string[] = [];

  if (Math.abs(delta.trust) >= 0.5) parts.push(delta.trust > 0 ? '信任上升了' : '信任下降了');
  if (Math.abs(delta.affinity) >= 0.5) parts.push(delta.affinity > 0 ? '好感上升了' : '好感下降了');
  if (Math.abs(delta.anger) >= 0.5) parts.push(delta.anger > 0 ? '更恼火了' : '气消了些');
  if (Math.abs(delta.fear) >= 0.5) parts.push(delta.fear > 0 ? '更害怕了' : '没那么害怕了');

  if (parts.length === 0) return null;

  const joint = (Math.abs(delta.trust) >= 0.5 || Math.abs(delta.affinity) >= 0.5) ? '的' : '';
  return `${name}${joint}${parts.join('，')}`;
}

// ── 二、感知 ────────────────────────────────────────────────

/** 可见状态（只含 VISIBLE 槽） */
export interface VisibleState {
  readonly thing: string;
  readonly state: string;
}

/** NPC 眼前看到的东西 */
export interface NpcPerception {
  readonly placeKey: string;
  readonly placeName: string;
  readonly placeDescription: string;
  readonly time: string | null;
  /** 在场其他人的名字 */
  readonly othersPresent: readonly string[];
  /** 只含 VISIBLE 的状态槽 */
  readonly visibleState: readonly VisibleState[];
  /** 能看到的地面物品 */
  readonly visibleItems: readonly string[];
  /** 本回合在这个地点发生的事，最多 3 条 */
  readonly recentHere: readonly string[];
}

/** 感知输入 */
export interface PerceptionSource {
  readonly placeKey: string;
  readonly placeName: string;
  readonly placeDescription: string;
  readonly time: string | null;
  readonly presentActors: readonly string[];
  readonly slots: readonly {
    readonly entityKey: string;
    readonly entityName: string;
    readonly slotKey: string;
    readonly value: string;
    readonly visibility: 'VISIBLE' | 'ON_LOOK' | 'HIDDEN';
  }[];
  readonly groundItems: readonly string[];
  readonly recentEvents: readonly string[];
}

/**
 * 装配 NPC 的感知。
 *
 * 关键：visibleState 只含 VISIBLE。HIDDEN 绝不出现。
 */
export function buildPerception(source: PerceptionSource, selfKey: string): NpcPerception {
  const visibleState: VisibleState[] = source.slots
    .filter((slot) => slot.visibility === 'VISIBLE')
    .map((slot) => ({
      thing: slot.entityName,
      state: `${slot.slotKey}：${slot.value}`,
    }));

  return {
    placeKey: source.placeKey,
    placeName: source.placeName,
    placeDescription: source.placeDescription,
    time: source.time,
    othersPresent: source.presentActors.filter((actor) => actor !== selfKey),
    visibleState,
    visibleItems: [...source.groundItems],
    recentHere: source.recentEvents.slice(-3),
  };
}

// ── 三、意图 ────────────────────────────────────────────────

/** 意图定义 */
export interface IntentDef {
  readonly intentKey: string;
  readonly description: string;
  /** 满足这个条件时触发 */
  readonly goal: Condition;
  /** 触发时执行的动作 id */
  readonly actionId: string | null;
  readonly priority: number;
  readonly enabled: boolean;
  /** 冷却回合 */
  readonly cooldownTurns: number;
}

/** 意图运行时状态 */
export interface IntentState {
  readonly intentKey: string;
  readonly lastFiredTurn: number | null;
}

/** 意图评估结果 */
export interface IntentFire {
  readonly intentKey: string;
  readonly actionId: string;
}

/**
 * 评估意图，最多触发一个（优先级最高）。
 *
 * 一次触发多个会让玩家看不懂"刚才发生了什么"。
 */
export function evaluateIntents(input: {
  readonly intents: readonly IntentDef[];
  readonly states: readonly IntentState[];
  readonly holds: (condition: Condition) => boolean;
  readonly currentTurn: number;
}): IntentFire | null {
  const stateOf = new Map(input.states.map((state) => [state.intentKey, state]));

  const candidates = input.intents.filter((intent) => {
    if (!intent.enabled) return false;
    if (!intent.actionId) return false;
    if (!input.holds(intent.goal)) return false;

    const state = stateOf.get(intent.intentKey);
    if (state?.lastFiredTurn !== null && state?.lastFiredTurn !== undefined) {
      if (input.currentTurn - state.lastFiredTurn < intent.cooldownTurns) return false;
    }

    return true;
  });

  if (candidates.length === 0) return null;

  const best = candidates.reduce((left, right) => {
    if (right.priority !== left.priority) return right.priority > left.priority ? right : left;
    return left.intentKey.localeCompare(right.intentKey) < 0 ? left : right;
  });

  return { intentKey: best.intentKey, actionId: best.actionId as string };
}

/**
 * 关系对表现的影响。
 * 只影响"说什么"，不改存储值。
 */
export function factionAttitudeModifier(stance: string): number {
  const modifiers: Record<string, number> = {
    HOSTILE: -20,
    UNFRIENDLY: -10,
    NEUTRAL: 0,
    FRIENDLY: 10,
    ALLIED: 20,
  };
  return modifiers[stance] ?? 0;
}

/**
 * 计算"有效信任"：存储值 + 势力立场加成，封顶 0..100。
 * 只用于生成表现，不写回数据库。
 */
export function effectiveTrust(mood: Mood, stance: string): number {
  return clamp(mood.trust + factionAttitudeModifier(stance), 0, 100);
}

/** 校验性情是否合法 */
export function validateTraits(traits: Traits): string[] {
  const problems: string[] = [];
  if (traits.reactivity < 0 || traits.reactivity > 1) {
    problems.push(`reactivity ${traits.reactivity} 超出 0..1`);
  }
  if (traits.forgiveness < 0 || traits.forgiveness > 1) {
    problems.push(`forgiveness ${traits.forgiveness} 超出 0..1`);
  }
  return problems;
}
