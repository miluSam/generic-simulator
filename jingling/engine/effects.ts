/**
 * Effect 解释器
 *
 * 把 `EventDefinition.effects` 里的声明式效果翻译成 `state.Event` 并应用。
 *
 * 设计要点：
 *   **不重新实现状态变更逻辑**，而是把每种 Effect 翻译成一个 state 事件，
 *   交给 `state.apply()` 处理。这样"状态怎么变"只有一处实现。
 *
 * 修的是此前的空转：`world/tick.ts` 里 `effects` 字段出现了 0 次，
 * 事件能被选中但后果从不执行。
 */

import { apply as applyStateEvent } from '../state/index.ts';
import type { Event, Position, RelationMeasure, WorldState } from '../state/index.ts';
import type { Effect, WorldDef } from '../worlddef/types.ts';

/** 一次效果应用的上下文 */
export interface EffectContext {
  /** 世界定义，用于解析实体是否存在 */
  readonly world: WorldDef;
  /** 当前地点，供需要位置的场景使用 */
  readonly locationKey: string;
}

/** 默认关系值，与 npc 模块的 defaultMood 一致 */
const DEFAULT_RELATION = {
  trust: 50,
  affinity: 50,
  warmth: 50,
  anger: 0,
  fear: 0,
} as const;

/** 一次效果应用的结果 */
export interface EffectResult {
  readonly state: WorldState;
  readonly events: readonly Event[];
  readonly warnings: readonly string[];
}

/**
 * 把单个 Effect 翻译成 state 事件。
 *
 * 返回 `null` 表示这个效果不产生状态事件（例如推进时间由时钟处理）。
 */
export function effectToEvent(
  effect: Effect,
  state: WorldState,
  context: EffectContext,
): Event | null {
  switch (effect.type) {
    case 'SET_SLOT': {
      const key = `${effect.entity}|${effect.slot}`;
      const from = state.slots.get(key) ?? '';
      if (from === effect.value) return null;   // 值没变，不产生事件
      return {
        kind: 'SLOT_CHANGED',
        entityKey: effect.entity,
        slotKey: effect.slot,
        from,
        to: effect.value,
      };
    }

    case 'MOVE_ITEM': {
      const from = state.items.get(effect.item) ?? { type: 'GONE' };
      return {
        kind: 'ITEM_MOVED',
        itemKey: effect.item,
        from,
        to: toPosition(effect.to),
      };
    }

    case 'MOVE_ACTOR':
      // 玩家位置由 playTurn 单独处理；这里只表达"某人到了某地"
      return {
        kind: 'ARRIVED',
        actorKey: effect.actor,
        locationKey: effect.to,
      };

    case 'REVEAL':
      if (state.revealedMaterials.has(effect.material)) return null;
      return {
        kind: 'MATERIAL_REVEALED',
        materialId: effect.material,
        readerKey: state.playerKey,
      };

    case 'UNLOCK':
      if (state.unlocked.has(effect.location)) return null;
      return {
        kind: 'UNLOCKED',
        locationKey: effect.location,
      };

    case 'CONSUME_RESOURCE': {
      const from = state.resources.get(effect.resource) ?? 0;
      const to = Math.max(0, from - effect.amount);
      if (to === from) return null;
      return {
        kind: 'RESOURCE_CHANGED',
        resourceKey: effect.resource,
        from,
        to,
      };
    }

    case 'RESTORE_RESOURCE': {
      const from = state.resources.get(effect.resource) ?? 0;
      const to = from + effect.amount;
      return {
        kind: 'RESOURCE_CHANGED',
        resourceKey: effect.resource,
        from,
        to,
      };
    }

    case 'CONSUME_ITEM': {
      const from = state.items.get(effect.item) ?? { type: 'GONE' };
      if (from.type === 'GONE') return null;
      return {
        kind: 'ITEM_MOVED',
        itemKey: effect.item,
        from,
        to: { type: 'GONE' },
      };
    }

    case 'ADVANCE_TIME':
      // 时间由 WorldClock 推进，这里不产生状态事件
      return null;

    case 'ADJUST_RELATION': {
      // WorldState 是纯接口，没有方法；默认关系与 npc 模块的 defaultMood 对齐
      const relation = state.relations.get(effect.actor) ?? DEFAULT_RELATION;
      const from = relation[effect.measure];
      const to = clamp(from + effect.amount, 0, 100);
      if (to === from) return null;
      return {
        kind: 'NPC_MOOD_CHANGED',
        actorKey: effect.actor,
        measure: effect.measure as RelationMeasure,
        from,
        to,
      };
    }

    default: {
      const exhaustive: never = effect;
      throw new Error(`未知效果类型：${JSON.stringify(exhaustive)}`);
    }
  }
}

/**
 * 批量应用效果。
 *
 * 宽容策略：目标实体不存在时记 warning 并跳过，不中断整个回合。
 * 理由：事件效果可能引用尚未创建的实体，硬失败会让世界卡死。
 */
export function applyEffects(
  state: WorldState,
  effects: readonly Effect[],
  context: EffectContext,
): EffectResult {
  let current = state;
  const events: Event[] = [];
  const warnings: string[] = [];

  for (const effect of effects) {
    const missing = checkTargets(effect, context);
    if (missing) {
      warnings.push(missing);
      continue;
    }

    const event = effectToEvent(effect, current, context);
    if (event === null) continue;

    current = applyStateEvent(current, event);
    events.push(event);
  }

  return { state: current, events, warnings };
}

/** 检查效果引用的实体是否存在；缺失返回提示文本 */
function checkTargets(effect: Effect, context: EffectContext): string | null {
  const known = new Set(context.world.entities.map((entity) => entity.entityKey));

  switch (effect.type) {
    case 'SET_SLOT':
      // 槽位可以新建，但实体必须在
      return known.has(effect.entity) ? null : `SET_SLOT 目标实体「${effect.entity}」不存在`;

    case 'MOVE_ITEM':
      return known.has(effect.item) ? null : `MOVE_ITEM 物品「${effect.item}」不存在`;

    case 'MOVE_ACTOR':
      if (!known.has(effect.actor)) return `MOVE_ACTOR 人物「${effect.actor}」不存在`;
      return known.has(effect.to) ? null : `MOVE_ACTOR 目标地点「${effect.to}」不存在`;

    case 'REVEAL':
      return null;   // 材料表不在 WorldDef.entities 里

    case 'UNLOCK':
      return known.has(effect.location) ? null : `UNLOCK 地点「${effect.location}」不存在`;

    case 'ADJUST_RELATION':
      return known.has(effect.actor) ? null : `ADJUST_RELATION 人物「${effect.actor}」不存在`;

    default:
      return null;
  }
}

/** worlddef 的 Place 与 state 的 Position 结构一致，直接转换 */
function toPosition(place: { readonly type: string; readonly key?: string }): Position {
  switch (place.type) {
    case 'HELD_BY':
      return { type: 'HELD_BY', key: place.key ?? '' };
    case 'AT':
      return { type: 'AT', key: place.key ?? '' };
    case 'IN':
      return { type: 'IN', key: place.key ?? '' };
    case 'GONE':
      return { type: 'GONE' };
    default:
      return { type: 'GONE' };
  }
}

function clamp(value: number, min: number, max: number): number {
  if (value < min) return min;
  if (value > max) return max;
  return value;
}
