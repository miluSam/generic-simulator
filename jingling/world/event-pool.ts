/**
 * 事件池
 *
 * 三个入口，对应三种触发源：
 *   selectByCondition — 条件满足即触发（剧情/危险事件）
 *   selectRegional    — 地区事件池（进入/停留某地时按权重抽）
 *   selectTimed       — 时间事件池（每 N 回合 / 进入某时段）
 *
 * 三条硬约束（见 spec/13、spec/14）：
 *   1. 同一 revision 内同一事件只触发一次
 *   2. 单次最多返回 limit 个（默认 2），按优先级截断
 *   3. 抽取使用确定性随机，同样的种子永远得到同样的结果
 */

import { DeterministicRng, pickWeighted } from './rng.ts';
import { evaluateTrigger } from './conditions.ts';
import { deriveSeed, seedToStorageString } from './seed.ts';
import type {
  ConditionContext,
  EventDefinition,
  EventFireRecord,
  EventSelection,
  RegionalPoolEntry,
  TimedPoolEntry,
  TriggerSource,
} from './types.ts';

/** 单次推演允许触发的上限。超过会让玩家看不懂"刚才发生了什么"。 */
export const DEFAULT_EVENT_LIMIT = 2;

/** 种子派生所需的上下文 */
export interface SeedContext {
  readonly worldbookId: number;
  readonly branchId: number;
  readonly revision: number;
  readonly salt?: string;
}

/** 事件池查询上下文 */
export interface EventPoolQuery {
  readonly definitions: readonly EventDefinition[];
  readonly firedRecords: readonly EventFireRecord[];
  readonly conditionContext: ConditionContext;
  readonly revision: number;
  readonly regionPool: readonly RegionalPoolEntry[];
  readonly timedPool: readonly TimedPoolEntry[];
  /** 在当前地点已停留的回合数 */
  readonly turnsHere: number;
  /** 当前时段，null 表示世界未启用时段 */
  readonly timeOfDay: string | null;
}

/** 判断某事件是否已经触发过（onceOnly） */
export function hasFiredOnce(
  eventKey: string,
  firedRecords: readonly EventFireRecord[],
): boolean {
  return firedRecords.some((record) => record.eventKey === eventKey);
}

/**
 * 判断是否仍在冷却中。
 * 冷却按回合计算：距上次触发的回合数小于 cooldownTurns 就算冷却。
 */
export function isInCooldown(
  definition: EventDefinition,
  firedRecords: readonly EventFireRecord[],
  currentTurn: number,
): boolean {
  if (definition.cooldownTurns <= 0) return false;

  const lastTurn = firedRecords
    .filter((record) => record.eventKey === definition.eventKey)
    .reduce<number | null>(
      (latest, record) => (latest === null || record.turn > latest ? record.turn : latest),
      null,
    );

  if (lastTurn === null) return false;
  return currentTurn - lastTurn < definition.cooldownTurns;
}

/** 判断该事件此刻是否"可被考虑"（不考虑条件，只看生命周期） */
export function isEligible(
  definition: EventDefinition,
  firedRecords: readonly EventFireRecord[],
  currentTurn: number,
): boolean {
  if (!definition.enabled) return false;

  if (definition.onceOnly && hasFiredOnce(definition.eventKey, firedRecords)) {
    return false;
  }

  return !isInCooldown(definition, firedRecords, currentTurn);
}

/** 把候选按优先级排序后截断 */
function rankAndLimit(
  selections: readonly EventSelection[],
  definitions: readonly EventDefinition[],
  limit: number,
): EventSelection[] {
  const priorityOf = new Map(definitions.map((item) => [item.eventKey, item.priority]));

  const sorted = [...selections].sort((left, right) => {
    const leftPriority = priorityOf.get(left.eventKey) ?? 0;
    const rightPriority = priorityOf.get(right.eventKey) ?? 0;
    if (rightPriority !== leftPriority) return rightPriority - leftPriority;
    // 优先级相同时按 key 字典序，保证结果稳定
    return left.eventKey.localeCompare(right.eventKey);
  });

  if (sorted.length <= limit) return sorted;

  const kept = sorted.slice(0, limit);
  const winner = kept[0]?.eventKey ?? '';
  return kept.map((item) => ({ ...item, suppressedBy: winner }));
}

/**
 * 条件驱动的事件：扫描全部定义，返回满足条件且通过概率判定的。
 */
export function selectByCondition(
  query: EventPoolQuery,
  seedContext: SeedContext,
  limit: number = DEFAULT_EVENT_LIMIT,
): EventSelection[] {
  const { definitions, firedRecords, conditionContext } = query;
  const currentTurn = conditionContext.turn;
  const candidates: EventSelection[] = [];

  for (const definition of definitions) {
    if (!isEligible(definition, firedRecords, currentTurn)) continue;

    const { kind, conditions, chance } = definition.trigger;
    // 没有任何触发条件的事件不参与条件扫描，只能被池或链式触发
    if (conditions.length === 0) continue;

    if (!evaluateTrigger(kind, conditions, conditionContext)) continue;

    const seed = deriveSeed({
      worldbookId: seedContext.worldbookId,
      branchId: seedContext.branchId,
      revision: seedContext.revision,
      key: `condition:${definition.eventKey}`,
      salt: seedContext.salt,
    });

    if (chance !== undefined) {
      const rng = new DeterministicRng(seed);
      if (!rng.chance(chance)) continue;
    }

    candidates.push({
      eventKey: definition.eventKey,
      title: definition.title,
      category: definition.category,
      source: 'CONDITION',
      seed: seedToStorageString(seed),
    });
  }

  return rankAndLimit(candidates, definitions, limit);
}

/**
 * 地区事件池：按权重抽一个。
 * 过滤规则：enabled、未 onceOnly、未冷却、turnsHere 落在 [minTurns, maxTurns]、时段匹配。
 */
export function selectRegional(
  query: EventPoolQuery,
  seedContext: SeedContext,
  locationKey: string,
): EventSelection | null {
  const { definitions, firedRecords, regionPool, turnsHere, timeOfDay } = query;
  const currentTurn = query.conditionContext.turn;
  const definitionOf = new Map(definitions.map((item) => [item.eventKey, item]));

  const candidates = regionPool.filter((entry) => {
    if (entry.locationKey !== locationKey) return false;
    if (turnsHere < entry.minTurns || turnsHere > entry.maxTurns) return false;
    if (entry.timeOfDay !== null && entry.timeOfDay !== timeOfDay) return false;

    const definition = definitionOf.get(entry.eventKey);
    if (!definition) return false;

    return isEligible(definition, firedRecords, currentTurn);
  });

  if (candidates.length === 0) return null;

  const seed = deriveSeed({
    worldbookId: seedContext.worldbookId,
    branchId: seedContext.branchId,
    revision: seedContext.revision,
    key: `region:${locationKey}`,
    salt: seedContext.salt,
  });

  const picked = pickWeighted(new DeterministicRng(seed), candidates, (entry) => entry.weight);
  if (!picked) return null;

  const definition = definitionOf.get(picked.eventKey);
  if (!definition) return null;

  return {
    eventKey: picked.eventKey,
    title: definition.title,
    category: definition.category,
    source: 'LOCATION',
    seed: seedToStorageString(seed),
  };
}

/**
 * 时间事件池：按 everyTurns 或 onPhase 触发。
 * 传入 phaseJustChanged 表示本回合刚跨过时段。
 */
export function selectTimed(
  query: EventPoolQuery,
  seedContext: SeedContext,
  options: { readonly turn: number; readonly phaseJustChanged: boolean },
): EventSelection | null {
  const { definitions, firedRecords, timedPool, timeOfDay } = query;
  const definitionOf = new Map(definitions.map((item) => [item.eventKey, item]));

  const candidates = timedPool.filter((entry) => {
    if (entry.requiresLocation !== null && entry.requiresLocation !== query.conditionContext.locationKey) {
      return false;
    }

    const matchesTurn = entry.everyTurns !== null
      && entry.everyTurns > 0
      && options.turn > 0
      && options.turn % entry.everyTurns === 0;

    const matchesPhase = entry.onPhase !== null
      && options.phaseJustChanged
      && entry.onPhase === timeOfDay;

    if (!matchesTurn && !matchesPhase) return false;

    const definition = definitionOf.get(entry.eventKey);
    if (!definition) return false;

    return isEligible(definition, firedRecords, options.turn);
  });

  if (candidates.length === 0) return null;

  const seed = deriveSeed({
    worldbookId: seedContext.worldbookId,
    branchId: seedContext.branchId,
    revision: seedContext.revision,
    key: `timed:${options.turn}:${timeOfDay ?? 'none'}`,
    salt: seedContext.salt,
  });

  const picked = pickWeighted(new DeterministicRng(seed), candidates, (entry) => entry.weight);
  if (!picked) return null;

  const definition = definitionOf.get(picked.eventKey);
  if (!definition) return null;

  return {
    eventKey: picked.eventKey,
    title: definition.title,
    category: definition.category,
    source: picked.onPhase !== null && options.phaseJustChanged ? 'PHASE' : 'TIMER',
    seed: seedToStorageString(seed),
  };
}

/**
 * 链式后继：给定刚触发的事件，返回它的后继中"延迟为 0"的（同回合立即触发）。
 * 延迟大于 0 的应由调用方排进待触发队列。
 */
export function immediateSuccessors(
  definition: EventDefinition,
  context: ConditionContext,
): readonly string[] {
  return definition.nextEvents
    .filter((next) => next.delayTurns === 0)
    .filter((next) => evaluateTrigger('ALL', next.conditions, context))
    .map((next) => next.eventKey);
}

/** 链式深度上限。防止 A→B→A 烧穿。 */
export const MAX_CHAIN_DEPTH = 3;

/** 来源的可读名，写日志用 */
export function describeSource(source: TriggerSource): string {
  const labels: Record<TriggerSource, string> = {
    TIMER: '定时',
    PHASE: '时段',
    LOCATION: '地区',
    CONDITION: '条件',
    CHAIN: '链式',
    THRESHOLD: '阈值',
  };
  return labels[source];
}
