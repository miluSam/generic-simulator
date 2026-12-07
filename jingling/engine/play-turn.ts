/**
 * 回合编排
 *
 * 把此前各自独立的模块串成一次完整回合。按 `spec/20 §5.1` 的顺序：
 *
 * ```
 * 输入理解 → 动作执行 → 情绪衰减 → 时钟/压力/事件 → 事件后果
 *         → 记忆写入 → 章节推进 → 叙事校验
 * ```
 *
 * 职责划分：
 *   `WorldState`   实体状态（槽位/物品/资源/关系/已知）—— 唯一真相
 *   `WorldSnapshot` 世界状态（时钟/压力/任务/已触发）—— 与 state 不重叠
 *
 * 生图（visual）不在此处调用：它需要真实网络，属于表现层，不阻塞回合。
 */

import { parseInput, type ParseResult } from '../input/index.ts';
import {
  applyStimulus,
  defaultMood,
  defaultTraits,
  fadeMood,
  type Mood,
  type StimulusKind,
  type Traits,
} from '../npc/index.ts';
import { buildMemory, type MemoryEntry, type MemoryOrigin, type SourceKind } from '../memory/index.ts';
import {
  advanceChapter,
  isFinished,
  startChapter,
  type ChapterDef,
  type ChapterState,
} from '../chapter/index.ts';
import { auditNarration, type NarrationAudit } from '../narrative/index.ts';
import { apply as applyStateEvent, type Event, type WorldState } from '../state/index.ts';
import { evaluateTrigger } from '../world/conditions.ts';
import {
  tickWorld,
  type WorldContent,
  type WorldSnapshot,
  type TickOptions,
} from '../world/tick.ts';
import type { EventSelection, PlayerModeSettings } from '../world/types.ts';
import type { ActionDef, Condition, WorldDef } from '../worlddef/types.ts';
import { applyEffects, type EffectContext } from './effects.ts';

/** 回合输入 */
export interface TurnInput {
  readonly playerInput: string;

  readonly world: WorldContent;
  readonly def: WorldDef;

  readonly snapshot: WorldSnapshot;
  readonly state: WorldState;

  /** NPC 情绪，键为 actorKey */
  readonly moods: ReadonlyMap<string, Mood>;
  readonly memories: readonly MemoryEntry[];

  /** 章节（可为空表示不启用章节） */
  readonly chapter: { readonly def: ChapterDef; readonly state: ChapterState } | null;

  readonly worldbookId: number;
  readonly branchId: number;
  readonly revision: number;
  readonly turn: number;

  readonly playerMode?: PlayerModeSettings;

  /** 作者写过的陈述原文，用于判定记忆来源 */
  readonly authoredStatements?: readonly string[];

  /** 私有内容，用于叙事泄漏检查 */
  readonly privateContent?: readonly { readonly field: string; readonly text: string }[];

  /** 最近叙述，用于循环检查 */
  readonly recentNarration?: readonly string[];

  /** 若有模型生成的叙事，传入以做校验 */
  readonly narration?: string;
}

/** 回合结果 */
export interface TurnResult {
  readonly snapshot: WorldSnapshot;
  readonly state: WorldState;
  readonly moods: ReadonlyMap<string, Mood>;
  readonly memories: readonly MemoryEntry[];
  readonly chapterState: ChapterState | null;
  readonly chapterFinished: boolean;

  readonly reading: ParseResult;
  readonly action: ActionDef | null;
  readonly blocked: boolean;
  readonly hint: string | null;

  readonly triggeredEvents: readonly EventSelection[];
  readonly stateEvents: readonly Event[];
  readonly warnings: readonly string[];
  readonly narrationAudit: NarrationAudit | null;

  readonly log: readonly string[];
}

/**
 * 执行一个回合。
 *
 * 纯函数：不修改任何入参，返回全新的状态对象。
 */
export function playTurn(input: TurnInput): TurnResult {
  const log: string[] = [];
  const warnings: string[] = [];

  let state = input.state;
  const stateEvents: Event[] = [];

  // ── ① 输入理解 ────────────────────────────────────────────
  const reading = parseInput(input.playerInput);
  log.push(`[INPUT] ${reading.reading}${reading.verb ? ` verb=${reading.verb}` : ''}`);

  // 明确不可能 → 不推进回合
  if (reading.reading === 'BLOCKED') {
    log.push(`[BLOCKED] ${reading.message ?? ''}`);
    return earlyReturn(input, reading, null, true, reading.message, log, warnings);
  }

  // 指代不清或多动作 → 反问，不推进
  if (reading.reading === 'AMBIGUOUS') {
    log.push(`[ASK] ${reading.message ?? ''}`);
    return earlyReturn(input, reading, null, false, reading.message, log, warnings);
  }

  // 旁白/内心活动 → 不产生动作，但推进时间
  const isNarration = reading.reading === 'NARRATION';

  // ── ② 动作执行 ────────────────────────────────────────────
  let action: ActionDef | null = null;
  const context: EffectContext = { world: input.def, locationKey: state.locationKey };

  if (!isNarration && reading.verb) {
    action = findAction(input.def, reading);
    if (!action) {
      log.push(`[ACTION] 没有匹配的动作（verb=${reading.verb} target=${reading.targetText ?? 'null'}）`);
      warnings.push(`这里做不到「${input.playerInput.trim()}」`);
    }
  }

  if (action) {
    state = applyStateEvent(state, {
      kind: 'ACTION_PERFORMED',
      actionId: action.actionId,
      actorKey: state.playerKey,
    });
    log.push(`[ACTION] ${action.label}`);

    const permitted = action.preconditions.every((condition) =>
      holdsCondition(state, condition, context));
    if (!permitted) {
      warnings.push(`「${action.label}」的前置条件不满足`);
      log.push('[ACTION] 前置条件不满足，跳过效果');
    } else {
      for (const entry of action.effects) {
        const gate = entry.when.length === 0
          || entry.when.every((condition) => holdsCondition(state, condition, context));
        if (!gate) continue;

        const applied = applyEffects(state, [entry.effect], context);
        state = applied.state;
        stateEvents.push(...applied.events);
        warnings.push(...applied.warnings);
      }
    }
  }

  // ── ③ 情绪衰减 ────────────────────────────────────────────
  const moods = new Map(input.moods);
  for (const [actorKey, mood] of input.moods) {
    const traits = traitsOf(input.def, actorKey);
    const faded = fadeMood(mood, traits, 1);
    moods.set(actorKey, faded.after);
  }

  // 玩家说的话带刺激 → 调整在场 NPC 的情绪
  const stimulus = stimulusOf(reading, input.playerInput);
  if (stimulus) {
    for (const [actorKey, mood] of moods) {
      if (actorKey === state.playerKey) continue;
      const traits = traitsOf(input.def, actorKey);
      const transition = applyStimulus(mood, traits, stimulus);
      moods.set(actorKey, transition.after);
      log.push(`[MOOD] ${actorKey} ${stimulus} Δtrust=${transition.delta.trust.toFixed(1)}`);
    }
  }

  // ── ④ 世界推演（时钟/压力/事件选择/任务）──────────────────
  const tickOptions: TickOptions = {
    worldbookId: input.worldbookId,
    branchId: input.branchId,
    revision: input.revision,
    playerMode: input.playerMode,
  };
  const ticked = tickWorld(input.snapshot, input.world, tickOptions);
  let snapshot = ticked.snapshot;
  log.push(...ticked.log);

  // ── ⑤ 事件后果 ────────────────────────────────────────────
  for (const selection of ticked.triggeredEvents) {
    const definition = input.world.events.find((event) => event.eventKey === selection.eventKey);
    if (!definition) {
      warnings.push(`事件「${selection.eventKey}」没有定义`);
      continue;
    }

    log.push(`[RESOLVE] ${definition.eventKey} 有 ${definition.effects.length} 个效果`);
    const applied = applyEffects(state, definition.effects, context);
    state = applied.state;
    stateEvents.push(...applied.events);
    warnings.push(...applied.warnings);
  }

  // ── ⑥ 记忆写入 ────────────────────────────────────────────
  const memories = [...input.memories];
  const newMemories = writeMemories({
    state,
    triggeredEvents: ticked.triggeredEvents,
    world: input.world,
    revision: input.revision,
    turn: input.turn,
    authoredStatements: input.authoredStatements ?? [],
    moods,
  });
  memories.push(...newMemories);
  if (newMemories.length > 0) {
    log.push(`[MEMORY] 新增 ${newMemories.length} 条`);
  }

  // ── ⑦ 章节推进 ────────────────────────────────────────────
  let chapterState = input.chapter?.state ?? null;
  let chapterFinished = false;

  if (input.chapter && chapterState) {
    const startSlots = chapterState.startSlots;
    const advanced = advanceChapter({
      def: input.chapter.def,
      state: chapterState,
      currentSlots: state.slots,
      holds: (condition) => holdsCondition(state, condition, context),
      holdsAtStart: (condition) => holdsConditionIn(condition, startSlots, state),
    });
    chapterState = advanced.state;
    chapterFinished = advanced.advance.finished;

    if (advanced.advance.newlyDone.length > 0) {
      log.push(`[CHAPTER] 完成步骤 ${advanced.advance.newlyDone.join(',')}`);
    }
    if (chapterFinished) log.push('[CHAPTER] 章节完成');
  }

  // ── ⑧ 叙事校验 ────────────────────────────────────────────
  let narrationAudit: NarrationAudit | null = null;
  if (input.narration && input.narration.trim().length > 0) {
    narrationAudit = auditNarration({
      narration: input.narration,
      privateContent: input.privateContent ?? [],
      recentNarration: input.recentNarration ?? [],
    });
    if (!narrationAudit.passed) {
      warnings.push(...narrationAudit.problems);
      log.push(`[NARRATION] 未通过：${narrationAudit.problems.join('；')}`);
    }
  }

  return {
    snapshot,
    state,
    moods,
    memories,
    chapterState,
    chapterFinished,
    reading,
    action,
    blocked: false,
    hint: reading.message,
    triggeredEvents: ticked.triggeredEvents,
    stateEvents,
    warnings,
    narrationAudit,
    log,
  };
}

/** 创建初始情绪表 */
export function initialMoods(def: WorldDef): Map<string, Mood> {
  const moods = new Map<string, Mood>();
  for (const entity of def.entities) {
    if (entity.kind !== 'ACTOR') continue;
    if (entity.entityKey === def.playerKey) continue;
    moods.set(entity.entityKey, defaultMood());
  }
  return moods;
}

/** 创建初始章节状态 */
export function beginChapter(input: {
  readonly def: ChapterDef;
  readonly state: WorldState;
  readonly world: WorldDef;
  readonly revision: number;
  readonly turn: number;
}): ChapterState {
  const context: EffectContext = { world: input.world, locationKey: input.state.locationKey };
  return startChapter({
    def: input.def,
    currentSlots: input.state.slots,
    currentRevision: input.revision,
    currentTurn: input.turn,
    holds: (condition) => holdsCondition(input.state, condition, context),
  });
}

// ── 内部工具 ────────────────────────────────────────────────

function earlyReturn(
  input: TurnInput,
  reading: ParseResult,
  action: ActionDef | null,
  blocked: boolean,
  hint: string | null,
  log: string[],
  warnings: string[],
): TurnResult {
  return {
    snapshot: input.snapshot,
    state: input.state,
    moods: input.moods,
    memories: input.memories,
    chapterState: input.chapter?.state ?? null,
    chapterFinished: false,
    reading,
    action,
    blocked,
    hint,
    triggeredEvents: [],
    stateEvents: [],
    warnings,
    narrationAudit: null,
    log,
  };
}

/** 在动作列表里找匹配项：动词一致 + 目标文本包含在 label 或 targetKey 里 */
function findAction(def: WorldDef, reading: ParseResult): ActionDef | null {
  const target = reading.targetText;

  const candidates = def.actions.filter((action) => action.verb === reading.verb);
  if (candidates.length === 0) return null;

  if (!target) {
    // 无目标时只在唯一候选里取第一个
    return candidates.length === 1 ? (candidates[0] ?? null) : null;
  }

  const normalized = target.replace(/\s+/g, '');
  const matched = candidates.find((action) => {
    if (action.label.includes(target)) return true;
    if (action.targetKey && normalized.includes(shortName(def, action.targetKey))) return true;
    return false;
  });

  return matched ?? null;
}

/** 取实体名，找不到就返回 key */
function shortName(def: WorldDef, key: string): string {
  const entity = def.entities.find((item) => item.entityKey === key);
  return entity?.name ?? key;
}

/** 取 NPC 的性情，缺省用默认值 */
function traitsOf(def: WorldDef, actorKey: string): Traits {
  const entity = def.entities.find((item) => item.entityKey === actorKey);
  const traits = entity?.profile?.traits;
  if (!traits) return defaultTraits();
  return { reactivity: traits.reactivity, forgiveness: traits.forgiveness };
}

/**
 * 从输入推断话语刺激。
 *
 * ★ 必须看**原始输入**，不能看 `targetText`——
 *   `extractTarget` 会把动词词（如「骂」）去掉，只看目标会漏掉情绪线索。
 */
function stimulusOf(reading: ParseResult, rawText: string): StimulusKind | null {
  if (reading.reading !== 'ACTION') return null;
  if (reading.verb !== 'TALK') return null;

  const text = rawText;
  if (/骂|滚|蠢|废物/.test(text)) return 'INSULT';
  if (/杀|打你|威胁|弄死/.test(text)) return 'THREAT';
  if (/对不起|抱歉|我错了/.test(text)) return 'APOLOGY';
  if (/别怕|没事|放心/.test(text)) return 'COMFORT';
  if (/厉害|谢谢|了不起/.test(text)) return 'PRAISE';
  return 'NEUTRAL';
}

/** 在当前状态上求值条件 */
function holdsCondition(
  state: WorldState,
  condition: Condition,
  context: EffectContext,
): boolean {
  const conditionContext = {
    locationKey: state.locationKey,
    turn: 0,
    slots: state.slots,
    resources: state.resources,
    firedEvents: new Set<string>(),
    questStatus: new Map<string, never>(),
  };

  // 复用 world/conditions.ts 的求值器，它的 Condition 是 6 种子集
  const asSimulation = toSimulationCondition(condition);
  if (asSimulation === null) return false;
  return evaluateTrigger('ALL', [asSimulation], conditionContext as never);
}

/** 在章节开始状态上求值条件 */
function holdsConditionIn(
  condition: Condition,
  startSlots: ReadonlyMap<string, string>,
  current: WorldState,
): boolean {
  const conditionContext = {
    locationKey: current.locationKey,
    turn: 0,
    slots: startSlots,
    resources: current.resources,
    firedEvents: new Set<string>(),
    questStatus: new Map<string, never>(),
  };

  const asSimulation = toSimulationCondition(condition);
  if (asSimulation === null) return false;
  return evaluateTrigger('ALL', [asSimulation], conditionContext as never);
}

/**
 * worlddef 的 8 种条件 → world 的 6 种条件。
 *
 * `HOLDS` / `ITEM_AT` 在推演层没有对应，返回 null 表示"不满足"。
 */
function toSimulationCondition(condition: Condition): {
  readonly type: 'AT'; readonly locationKey: string;
} | {
  readonly type: 'SLOT'; readonly entityKey: string; readonly slotKey: string; readonly value: string;
} | {
  readonly type: 'RESOURCE'; readonly resourceKey: string; readonly atLeast: number;
} | {
  readonly type: 'TURN_AT_LEAST'; readonly turn: number;
} | null {
  switch (condition.type) {
    case 'AT':
      return { type: 'AT', locationKey: condition.location };
    case 'SLOT':
      return {
        type: 'SLOT',
        entityKey: condition.entity,
        slotKey: condition.slot,
        value: condition.value,
      };
    case 'RESOURCE':
      return { type: 'RESOURCE', resourceKey: condition.resource, atLeast: condition.atLeast };
    default:
      return null;
  }
}

/** 写记忆：每个触发事件按 memoryWrites 落库 */
function writeMemories(input: {
  readonly state: WorldState;
  readonly triggeredEvents: readonly EventSelection[];
  readonly world: WorldContent;
  readonly revision: number;
  readonly turn: number;
  readonly authoredStatements: readonly string[];
  readonly moods: ReadonlyMap<string, Mood>;
}): MemoryEntry[] {
  const results: MemoryEntry[] = [];

  for (const selection of input.triggeredEvents) {
    const definition = input.world.events.find((event) => event.eventKey === selection.eventKey);
    if (!definition) continue;

    const sourceKind = categoryToSourceKind(definition.category);
    if (!sourceKind) continue;

    const built = buildMemory({
      actorKey: input.state.playerKey,
      sourceKind,
      sourceId: definition.eventKey,
      content: definition.title,
      category: definition.category,
      turnId: input.turn,
      revision: input.revision,
      locationKey: input.state.locationKey,
      origin: 'AUTHORED' as MemoryOrigin,
    });

    if (!built) continue;

    results.push({
      ...built,
      id: nextMemoryId(results, input.turn),
      createdAt: new Date().toISOString(),
    });
  }

  return results;
}

/** 事件类别 → 记忆来源 */
function categoryToSourceKind(category: string): SourceKind | null {
  switch (category) {
    case 'STORY':
    case 'HAZARD':
    case 'ENCOUNTER':
    case 'WORLD':
      return 'EVENT';
    case 'AMBIENT':
      return null;   // 氛围事件不写记忆
    case 'RUMOR':
      return 'RUMOR';
    default:
      return null;
  }
}

/** 生成一个递增的记忆 id（真实项目里由数据库自增） */
function nextMemoryId(existing: readonly MemoryEntry[], turn: number): number {
  return turn * 1000 + existing.length + 1;
}

/** 判断章节是否已开始（供调用方检查） */
export function chapterReady(state: ChapterState | null): boolean {
  return state !== null && state.startedTurn >= 0;
}

export { isFinished };
