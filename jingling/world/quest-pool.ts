/**
 * 任务池
 *
 * 负责：依赖图合法性、解锁判定、目标推进、完成/失败/时限。
 *
 * 与章节步骤的分工（见 spec/17）：
 *   章内推进用章节步骤；跨章的长期目标用任务。
 *   两者可以互相引用，但不要互相替代。
 */

import { evaluateCondition } from './conditions.ts';
import type {
  ConditionContext,
  QuestDefinition,
  QuestObjective,
  QuestState,
  QuestStatus,
} from './types.ts';

/** 单分支同时可进行的任务上限。超过会让任务日志失去焦点。 */
export const MAX_ACTIVE_QUESTS = 8;

/**
 * 检测依赖图是否有环。
 * 有环返回环上的任务 key 序列，无环返回 null。
 */
export function detectCycle(quests: readonly QuestDefinition[]): string[] | null {
  const requiresOf = new Map(
    quests.map((quest) => [quest.questKey, quest.requires.map((requirement) => requirement.questKey)]),
  );

  const visiting = new Set<string>();
  const visited = new Set<string>();
  const stack: string[] = [];

  function walk(questKey: string): string[] | null {
    if (visiting.has(questKey)) {
      const start = stack.indexOf(questKey);
      return start >= 0 ? [...stack.slice(start), questKey] : [questKey];
    }
    if (visited.has(questKey)) return null;

    visiting.add(questKey);
    stack.push(questKey);

    for (const dependency of requiresOf.get(questKey) ?? []) {
      const found = walk(dependency);
      if (found) return found;
    }

    stack.pop();
    visiting.delete(questKey);
    visited.add(questKey);
    return null;
  }

  for (const quest of quests) {
    const found = walk(quest.questKey);
    if (found) return found;
  }

  return null;
}

/**
 * 找出"依赖了不存在的任务"的所有任务。
 */
export function findDanglingDependencies(quests: readonly QuestDefinition[]): {
  readonly questKey: string;
  readonly missingKey: string;
}[] {
  const known = new Set(quests.map((quest) => quest.questKey));
  const dangling: { questKey: string; missingKey: string }[] = [];

  for (const quest of quests) {
    for (const requirement of quest.requires) {
      if (!known.has(requirement.questKey)) {
        dangling.push({ questKey: quest.questKey, missingKey: requirement.questKey });
      }
    }
  }

  return dangling;
}

/**
 * 拓扑排序。有环时抛出，调用方应先跑 detectCycle。
 */
export function topologicalOrder(quests: readonly QuestDefinition[]): string[] {
  const cycle = detectCycle(quests);
  if (cycle) {
    throw new Error(`任务链有环：${cycle.join(' → ')}`);
  }

  const questOf = new Map(quests.map((quest) => [quest.questKey, quest]));
  const order: string[] = [];
  const emitted = new Set<string>();

  function emit(questKey: string): void {
    if (emitted.has(questKey)) return;
    const quest = questOf.get(questKey);
    if (!quest) return;

    for (const requirement of quest.requires) {
      emit(requirement.questKey);
    }

    emitted.add(questKey);
    order.push(questKey);
  }

  for (const quest of quests) {
    emit(quest.questKey);
  }

  return order;
}

/**
 * 判断某个依赖条件是否满足。
 */
function requirementSatisfied(
  requirement: { readonly questKey: string; readonly kind: string },
  states: ReadonlyMap<string, QuestState>,
): boolean {
  const state = states.get(requirement.questKey);
  const status: QuestStatus | null = state ? state.status : null;

  switch (requirement.kind) {
    case 'COMPLETED':
      return status === 'COMPLETED';
    case 'STARTED':
      return status === 'ACTIVE' || status === 'COMPLETED' || status === 'FAILED';
    case 'FAILED':
      return status === 'FAILED';
    case 'NOT_STARTED':
      return status === null || status === 'LOCKED';
    default:
      return false;
  }
}

/**
 * 判断一个 LOCKED 任务此刻是否可以激活（全部依赖满足）。
 */
export function isUnlockable(
  quest: QuestDefinition,
  states: ReadonlyMap<string, QuestState>,
  currentTurn: number,
): boolean {
  const state = states.get(quest.questKey);
  if (state && state.status !== 'LOCKED') return false;

  if (quest.deadlineTurn !== null && currentTurn > quest.deadlineTurn) {
    return false;
  }

  return quest.requires.every((requirement) => requirementSatisfied(requirement, states));
}

/**
 * 批量求出本回合新可以激活的任务，最多 limit 个。
 * 按优先级降序，保证确定性。
 */
export function activateAvailable(
  quests: readonly QuestDefinition[],
  states: ReadonlyMap<string, QuestState>,
  options: { readonly currentTurn: number; readonly activeCount: number; readonly limit?: number },
): string[] {
  const limit = options.limit ?? MAX_ACTIVE_QUESTS;
  const remaining = Math.max(0, limit - options.activeCount);
  if (remaining === 0) return [];

  const unlockable = quests
    .filter((quest) => isUnlockable(quest, states, options.currentTurn))
    .sort((left, right) => {
      if (right.priority !== left.priority) return right.priority - left.priority;
      return left.questKey.localeCompare(right.questKey);
    })
    .slice(0, remaining);

  return unlockable.map((quest) => quest.questKey);
}

/**
 * 找出本回合新完成的目标（条件刚成立且之前没标记完成）。
 */
export function evaluateObjectives(
  quest: QuestDefinition,
  state: QuestState,
  context: ConditionContext,
): QuestObjective[] {
  if (state.status !== 'ACTIVE') return [];

  return quest.objectives.filter((objective) => {
    if (state.completedObjectives.has(objective.objectiveKey)) return false;
    return evaluateCondition(objective.goal, context);
  });
}

/**
 * 任务是否可完成：全部 required 目标都已完成。
 * 可选目标不影响完成，但完成后可给额外提示。
 */
export function isCompletable(quest: QuestDefinition, state: QuestState): boolean {
  if (state.status !== 'ACTIVE') return false;

  return quest.objectives
    .filter((objective) => objective.required)
    .every((objective) => state.completedObjectives.has(objective.objectiveKey));
}

/**
 * 检查失败条件，返回第一个命中的原因；没命中返回 null。
 */
export function evaluateFailure(
  quest: QuestDefinition,
  state: QuestState,
  context: ConditionContext,
): string | null {
  if (state.status !== 'ACTIVE') return null;

  for (const condition of quest.failureConditions) {
    if (evaluateCondition(condition, context)) {
      return describeFailure(condition);
    }
  }

  return null;
}

/** 把失败条件翻译成给玩家看的一句话 */
function describeFailure(condition: QuestFailureCondition): string {
  switch (condition.type) {
    case 'AT':
      return '你离开了这里，来不及了。';
    case 'SLOT':
      return `${condition.entityKey} 的样子已经变了。`;
    case 'RESOURCE':
      return `${condition.resourceKey} 不够了。`;
    case 'EVENT_FIRED':
      return '该发生的已经发生了。';
    case 'QUEST_STATUS':
      return '另一件事的结果改变了局面。';
    case 'TURN_AT_LEAST':
      return '时间到了。';
    default:
      return '任务失败了。';
  }
}

type QuestFailureCondition = QuestDefinition['failureConditions'][number];

/**
 * 是否已过时限。
 */
export function isDeadlineReached(quest: QuestDefinition, currentTurn: number): boolean {
  if (quest.deadlineTurn === null) return false;
  return currentTurn > quest.deadlineTurn;
}

/**
 * 剩余回合数，无时限返回 null。
 */
export function remainingTurns(quest: QuestDefinition, currentTurn: number): number | null {
  if (quest.deadlineTurn === null) return null;
  return Math.max(0, quest.deadlineTurn - currentTurn);
}

/**
 * 生成任务的初始状态。
 */
export function initialState(questKey: string): QuestState {
  return {
    questKey,
    status: 'LOCKED',
    completedObjectives: new Set<string>(),
    startedTurn: null,
    finishedTurn: null,
    failedReason: null,
  };
}

/**
 * 汇总一个分支的任务进度，给 UI 用。
 */
export function summarize(
  quests: readonly QuestDefinition[],
  states: ReadonlyMap<string, QuestState>,
): {
  readonly total: number;
  readonly active: number;
  readonly completed: number;
  readonly failed: number;
} {
  let active = 0;
  let completed = 0;
  let failed = 0;

  for (const quest of quests) {
    const state = states.get(quest.questKey);
    if (!state) continue;

    if (state.status === 'ACTIVE') active += 1;
    else if (state.status === 'COMPLETED') completed += 1;
    else if (state.status === 'FAILED' || state.status === 'ABANDONED') failed += 1;
  }

  return { total: quests.length, active, completed, failed };
}
