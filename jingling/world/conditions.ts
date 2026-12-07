/**
 * 条件求值
 *
 * 事件池、任务池、压力池共用。
 * 所有函数都是纯函数：同样的输入永远得到同样的结果，方便测试与重放。
 */

import type { Condition, ConditionContext, TriggerKind } from './types.ts';

/** 求值单个条件 */
export function evaluateCondition(condition: Condition, context: ConditionContext): boolean {
  switch (condition.type) {
    case 'AT':
      return context.locationKey === condition.locationKey;

    case 'SLOT': {
      const slotId = slotKeyOf(condition.entityKey, condition.slotKey);
      return context.slots.get(slotId) === condition.value;
    }

    case 'RESOURCE':
      return (context.resources.get(condition.resourceKey) ?? 0) >= condition.atLeast;

    case 'EVENT_FIRED':
      return context.firedEvents.has(condition.eventKey);

    case 'QUEST_STATUS':
      return context.questStatus.get(condition.questKey) === condition.status;

    case 'TURN_AT_LEAST':
      return context.turn >= condition.turn;

    default: {
      // 穷尽检查：新增条件类型时这里会编译报错
      const exhaustive: never = condition;
      throw new Error(`未知的条件类型：${JSON.stringify(exhaustive)}`);
    }
  }
}

/**
 * 按组合方式求值。
 * 空条件列表在 ALL 下为 true（"没有前置"），在 ANY 下为 false。
 */
export function evaluateTrigger(
  kind: TriggerKind,
  conditions: readonly Condition[],
  context: ConditionContext,
): boolean {
  switch (kind) {
    case 'ALL':
      return conditions.every((condition) => evaluateCondition(condition, context));
    case 'ANY':
      return conditions.some((condition) => evaluateCondition(condition, context));
    case 'NONE':
      return conditions.every((condition) => !evaluateCondition(condition, context));
    default: {
      const exhaustive: never = kind;
      throw new Error(`未知的触发组合方式：${String(exhaustive)}`);
    }
  }
}

/** 构造 slot 的复合键，与数据库里的 "entityKey|slotKey" 保持一致 */
export function slotKeyOf(entityKey: string, slotKey: string): string {
  return `${entityKey}|${slotKey}`;
}
