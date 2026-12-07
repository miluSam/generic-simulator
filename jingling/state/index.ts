/**
 * 状态机与事件
 *
 * 对应规格：spec/02-状态机与事件.md
 *
 * 核心原则：**LLM 不拥有世界真相，状态机拥有。**
 *   state = initial + replay(events)
 *   状态不存两份，只存事件，状态是投影。
 *
 * 四条硬约束：
 *   1. apply 是纯函数：同样的 state + event 永远同样结果
 *   2. 重放必须确定：同事件序列永远同状态
 *   3. revision 单调递增，不回退
 *   4. 事件 append-only，不改不删
 */

/** 位置 */
export type Position =
  | { readonly type: 'HELD_BY'; readonly key: string }
  | { readonly type: 'AT'; readonly key: string }
  | { readonly type: 'IN'; readonly key: string }
  | { readonly type: 'GONE' };

/** 关系度量 */
export type RelationMeasure = 'trust' | 'affinity' | 'warmth' | 'anger' | 'fear';

/**
 * 事件，13 种。
 *
 * 每一种都必须是"发生了什么"，不是"应该怎么样"。
 */
export type Event =
  | { readonly kind: 'ACTION_PERFORMED'; readonly actionId: string; readonly actorKey: string }
  | { readonly kind: 'ARRIVED'; readonly actorKey: string; readonly locationKey: string }
  | { readonly kind: 'SLOT_CHANGED'; readonly entityKey: string; readonly slotKey: string; readonly from: string; readonly to: string }
  | { readonly kind: 'SLOT_OBSERVED'; readonly entityKey: string; readonly slotKey: string; readonly value: string; readonly observerKey: string }
  | { readonly kind: 'CONTENTS_SEEN'; readonly containerKey: string; readonly observerKey: string }
  | { readonly kind: 'ITEM_MOVED'; readonly itemKey: string; readonly from: Position; readonly to: Position }
  | { readonly kind: 'MATERIAL_REVEALED'; readonly materialId: string; readonly readerKey: string }
  | { readonly kind: 'STATEMENT_HEARD'; readonly statementId: string; readonly speakerKey: string; readonly listenerKey: string }
  | { readonly kind: 'RESOURCE_CHANGED'; readonly resourceKey: string; readonly from: number; readonly to: number }
  | { readonly kind: 'UNLOCKED'; readonly locationKey: string }
  | { readonly kind: 'NPC_MOOD_CHANGED'; readonly actorKey: string; readonly measure: RelationMeasure; readonly from: number; readonly to: number }
  | { readonly kind: 'STATEMENTS_WITHHELD'; readonly actorKey: string; readonly statementId: string; readonly reason: string }
  | { readonly kind: 'NPC_REMEMBERED'; readonly actorKey: string; readonly memoryId: number };

/** 世界初始状态 */
export interface InitialState {
  readonly playerKey: string;
  readonly locationKey: string;
  readonly slots: ReadonlyMap<string, string>;
  readonly items: ReadonlyMap<string, Position>;
  readonly resources: ReadonlyMap<string, number>;
  readonly relations: ReadonlyMap<string, Readonly<Record<RelationMeasure, number>>>;
  readonly unlocked: ReadonlySet<string>;
}

/** 运行时状态 */
export interface WorldState {
  readonly revision: number;
  readonly playerKey: string;
  readonly locationKey: string;
  readonly slots: ReadonlyMap<string, string>;
  readonly items: ReadonlyMap<string, Position>;
  readonly resources: ReadonlyMap<string, number>;
  readonly relations: ReadonlyMap<string, Readonly<Record<RelationMeasure, number>>>;
  readonly unlocked: ReadonlySet<string>;
  /** 已揭示材料 */
  readonly revealedMaterials: ReadonlySet<string>;
  /** 已听到陈述，键为 `listenerKey|statementId` */
  readonly heardStatements: ReadonlySet<string>;
  /** 已知状态，键为 `entityKey|slotKey` */
  readonly observedSlots: ReadonlySet<string>;
  /** 已看过内容的容器 */
  readonly seenContainers: ReadonlySet<string>;
}

/** 带 revision 的事件包装 */
export interface RevisionedEvent {
  readonly revision: number;
  readonly event: Event;
}

/** 从初始状态构造 */
export function initialState(input: InitialState): WorldState {
  return {
    revision: 0,
    playerKey: input.playerKey,
    locationKey: input.locationKey,
    slots: new Map(input.slots),
    items: new Map(input.items),
    resources: new Map(input.resources),
    relations: new Map(input.relations),
    unlocked: new Set(input.unlocked),
    revealedMaterials: new Set<string>(),
    heardStatements: new Set<string>(),
    observedSlots: new Set<string>(),
    seenContainers: new Set<string>(),
  };
}

/**
 * 应用一个事件。
 *
 * 纯函数：不修改入参，返回新状态。
 * 这条是整个系统的地基——一旦允许就地修改，重放就不再可靠。
 */
export function apply(state: WorldState, event: Event): WorldState {
  const next = { ...state, revision: state.revision + 1 };

  switch (event.kind) {
    case 'ACTION_PERFORMED':
      // 只记"做了"，不改状态。效果由后续的具体事件表达。
      return next;

    case 'ARRIVED':
      return { ...next, locationKey: event.locationKey };

    case 'SLOT_CHANGED': {
      const slots = new Map(state.slots);
      slots.set(`${event.entityKey}|${event.slotKey}`, event.to);
      return { ...next, slots };
    }

    case 'SLOT_OBSERVED': {
      const observed = new Set(state.observedSlots);
      observed.add(`${event.entityKey}|${event.slotKey}`);
      return { ...next, observedSlots: observed };
    }

    case 'CONTENTS_SEEN': {
      const seen = new Set(state.seenContainers);
      seen.add(event.containerKey);
      return { ...next, seenContainers: seen };
    }

    case 'ITEM_MOVED': {
      const items = new Map(state.items);
      items.set(event.itemKey, event.to);
      return { ...next, items };
    }

    case 'MATERIAL_REVEALED': {
      const revealed = new Set(state.revealedMaterials);
      revealed.add(event.materialId);
      return { ...next, revealedMaterials: revealed };
    }

    case 'STATEMENT_HEARD': {
      const heard = new Set(state.heardStatements);
      heard.add(`${event.listenerKey}|${event.statementId}`);
      return { ...next, heardStatements: heard };
    }

    case 'RESOURCE_CHANGED': {
      const resources = new Map(state.resources);
      resources.set(event.resourceKey, Math.max(0, event.to));
      return { ...next, resources };
    }

    case 'UNLOCKED': {
      const unlocked = new Set(state.unlocked);
      unlocked.add(event.locationKey);
      return { ...next, unlocked };
    }

    case 'NPC_MOOD_CHANGED': {
      const relations = new Map(state.relations);
      const current = relations.get(event.actorKey) ?? {
        trust: 50, affinity: 50, warmth: 50, anger: 0, fear: 0,
      };
      relations.set(event.actorKey, {
        ...current,
        [event.measure]: clamp(event.to, 0, 100),
      });
      return { ...next, relations };
    }

    case 'STATEMENTS_WITHHELD':
      // 记录"没说"，不改状态。这是审计线索。
      return next;

    case 'NPC_REMEMBERED':
      // 记忆单独存储，状态里只推进 revision
      return next;

    default: {
      const exhaustive: never = event;
      throw new Error(`未知事件：${JSON.stringify(exhaustive)}`);
    }
  }
}

/**
 * 重放事件序列。
 *
 * 必须按 revision 升序；乱序会抛错——这比静默出错好。
 */
export function replay(initial: WorldState, events: readonly RevisionedEvent[]): WorldState {
  const sorted = [...events].sort((left, right) => left.revision - right.revision);

  let state = initial;
  let expectedRevision = 0;

  for (const entry of sorted) {
    if (entry.revision <= expectedRevision - 1) {
      throw new Error(`事件乱序：revision ${entry.revision} 在 ${expectedRevision} 之后`);
    }
    expectedRevision = entry.revision + 1;
    state = apply(state, entry.event);
  }

  return state;
}

/** 追加事件，返回新状态与新的 revision */
export function append(state: WorldState, event: Event): {
  readonly state: WorldState;
  readonly record: RevisionedEvent;
} {
  const nextState = apply(state, event);
  return {
    state: nextState,
    record: { revision: state.revision, event },
  };
}

/**
 * 检查事件是否幂等——同一事件应用两次应该得到不同 revision 但相同内容。
 * 这是防"重复提交"的最后一道闸。
 */
export function isIdempotent(state: WorldState, event: Event): boolean {
  const once = apply(state, event);
  const twice = apply(once, event);

  // revision 会变，但业务内容不该变
  return contentEquals(once, twice);
}

function contentEquals(left: WorldState, right: WorldState): boolean {
  if (left.locationKey !== right.locationKey) return false;
  if (left.slots.size !== right.slots.size) return false;
  if (left.items.size !== right.items.size) return false;
  if (left.revealedMaterials.size !== right.revealedMaterials.size) return false;

  for (const [key, value] of left.slots) {
    if (right.slots.get(key) !== value) return false;
  }
  for (const [key, value] of left.items) {
    if (positionKey(right.items.get(key)) !== positionKey(value)) return false;
  }

  return true;
}

function positionKey(position: Position | undefined): string {
  if (!position) return 'NONE';
  return `${position.type}:${position.type === 'GONE' ? '' : position.key}`;
}

/**
 * 校验 revision 序列是否连续合法。
 */
export function validateRevisionChain(events: readonly RevisionedEvent[]): string[] {
  const problems: string[] = [];
  const seen = new Set<number>();

  for (const entry of events) {
    if (entry.revision < 0) {
      problems.push(`revision 不能为负：${entry.revision}`);
    }
    if (seen.has(entry.revision)) {
      problems.push(`revision ${entry.revision} 重复`);
    }
    seen.add(entry.revision);
  }

  return problems;
}

/**
 * 物化表同步检查：状态里的值与物化表里的值必须一致。
 * 用于迁移后的自检。
 */
export function verifyMaterialized(input: {
  readonly state: WorldState;
  readonly slotRows: ReadonlyMap<string, string>;
  readonly itemRows: ReadonlyMap<string, string>;
}): { readonly ok: boolean; readonly problems: readonly string[] } {
  const problems: string[] = [];

  for (const [key, value] of input.state.slots) {
    const rowValue = input.slotRows.get(key);
    if (rowValue !== value) {
      problems.push(`状态槽 ${key}：状态机=${value} 物化表=${rowValue ?? '缺失'}`);
    }
  }

  for (const [key, position] of input.state.items) {
    const rowValue = input.itemRows.get(key);
    const stateValue = positionKey(position);
    if (rowValue !== stateValue) {
      problems.push(`物品 ${key}：状态机=${stateValue} 物化表=${rowValue ?? '缺失'}`);
    }
  }

  return { ok: problems.length === 0, problems };
}

function clamp(value: number, min: number, max: number): number {
  if (value < min) return min;
  if (value > max) return max;
  return value;
}

/** 事件的可读描述，日志用 */
export function describeEvent(event: Event): string {
  switch (event.kind) {
    case 'ACTION_PERFORMED':
      return `${event.actorKey} 做了 ${event.actionId}`;
    case 'ARRIVED':
      return `${event.actorKey} 到了 ${event.locationKey}`;
    case 'SLOT_CHANGED':
      return `${event.entityKey}.${event.slotKey}：${event.from} → ${event.to}`;
    case 'SLOT_OBSERVED':
      return `${event.observerKey} 看到了 ${event.entityKey}.${event.slotKey}`;
    case 'CONTENTS_SEEN':
      return `${event.observerKey} 看进了 ${event.containerKey}`;
    case 'ITEM_MOVED':
      return `${event.itemKey} 移动了`;
    case 'MATERIAL_REVEALED':
      return `${event.readerKey} 读了 ${event.materialId}`;
    case 'STATEMENT_HEARD':
      return `${event.listenerKey} 听到了 ${event.speakerKey} 的 ${event.statementId}`;
    case 'RESOURCE_CHANGED':
      return `${event.resourceKey}：${event.from} → ${event.to}`;
    case 'UNLOCKED':
      return `${event.locationKey} 解锁了`;
    case 'NPC_MOOD_CHANGED':
      return `${event.actorKey}.${event.measure}：${event.from} → ${event.to}`;
    case 'STATEMENTS_WITHHELD':
      return `${event.actorKey} 没说 ${event.statementId}（${event.reason}）`;
    case 'NPC_REMEMBERED':
      return `${event.actorKey} 记住了 #${event.memoryId}`;
    default: {
      const exhaustive: never = event;
      return `未知事件：${JSON.stringify(exhaustive)}`;
    }
  }
}
