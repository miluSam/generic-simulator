/**
 * 世界推演内核
 *
 * 一个回合的完整顺序（见 spec/20 §5.1）：
 *   ① 时钟推进
 *   ② 压力增长
 *   ③ 阈值触发
 *   ④ 事件选择（条件 / 地区 / 时间）
 *   ⑤ 任务：目标推进 → 完成 → 失败/时限 → 解锁
 *   ⑥ 刷新时间轴预告
 *
 * 全部是纯函数：同样的输入 + 同样的种子，永远得到同样的结果。
 * 这是"存档读回来不会变"的基础。
 */

import { advanceClock, currentPhase, DEFAULT_CLOCK_CONFIG, type ClockConfig, type ClockState, type ClockTick } from './clock.ts';
import { evaluateCondition } from './conditions.ts';
import {
  immediateSuccessors,
  MAX_CHAIN_DEPTH,
  selectByCondition,
  selectRegional,
  selectTimed,
  type EventPoolQuery,
} from './event-pool.ts';
import {
  applyRelief,
  crossedThresholds,
  forecastThresholds,
  isFull,
  overflowPolicy,
  rewardTier,
  tickPressure,
} from './pressure-pool.ts';
import {
  activateAvailable,
  evaluateFailure,
  evaluateObjectives,
  isCompletable,
  isDeadlineReached,
  MAX_ACTIVE_QUESTS,
} from './quest-pool.ts';
import type {
  ConditionContext,
  EventDefinition,
  EventFireRecord,
  EventSelection,
  ForecastEntry,
  PlayerModeSettings,
  PressureChange,
  PressureTrackDefinition,
  PressureTrackState,
  QuestDefinition,
  QuestState,
  QuestStatus,
  RegionalPoolEntry,
  TimedPoolEntry,
} from './types.ts';

/** 世界内容：作者写的定义，推演期间只读 */
export interface WorldContent {
  readonly clockConfig: ClockConfig;
  readonly events: readonly EventDefinition[];
  readonly regionPool: readonly RegionalPoolEntry[];
  readonly timedPool: readonly TimedPoolEntry[];
  readonly pressureTracks: readonly PressureTrackDefinition[];
  readonly quests: readonly QuestDefinition[];
}

/** 世界快照：运行时状态，不可变 */
export interface WorldSnapshot {
  readonly clock: ClockState;
  readonly locationKey: string;
  readonly turnsHere: number;
  readonly pressure: ReadonlyMap<string, PressureTrackState>;
  readonly quests: ReadonlyMap<string, QuestState>;
  readonly firedEvents: readonly EventFireRecord[];
  readonly slots: ReadonlyMap<string, string>;
  readonly resources: ReadonlyMap<string, number>;
}

/** 推演参数 */
export interface TickOptions {
  readonly worldbookId: number;
  readonly branchId: number;
  readonly revision: number;
  readonly salt?: string;
  readonly playerMode?: PlayerModeSettings;
  /** 时间轴预告的可见回合数 */
  readonly forecastHorizon?: number;
}

/** 任务目标推进记录 */
export interface ObjectiveProgress {
  readonly questKey: string;
  readonly objectiveKey: string;
  readonly description: string;
}

/** 单回合推演结果 */
export interface TickResult {
  readonly snapshot: WorldSnapshot;
  readonly clockTick: ClockTick;
  readonly pressureChanges: readonly PressureChange[];
  readonly pressureOverflow: readonly PressureOverflow[];
  readonly triggeredEvents: readonly EventSelection[];
  readonly activatedQuests: readonly string[];
  readonly objectiveProgress: readonly ObjectiveProgress[];
  readonly completedQuests: readonly string[];
  readonly failedQuests: readonly QuestFailure[];
  readonly forecast: readonly ForecastEntry[];
  readonly log: readonly string[];
}

export interface PressureOverflow {
  readonly trackKey: string;
  readonly policy: 'END_GAME' | 'ESCALATE' | 'HINT_ONLY';
  /** 当前风险溢价档位，1..4 */
  readonly rewardTier: 1 | 2 | 3 | 4;
}

export interface QuestFailure {
  readonly questKey: string;
  readonly reason: string;
}

const DEFAULT_PLAYER_MODE: PlayerModeSettings = {
  mode: 'BALANCED',
  pressureAffectsNarrative: true,
  pressureCanEndGame: false,
  showMechanics: false,
};

const DEFAULT_FORECAST_HORIZON = 5;

/** 创建初始快照 */
export function createSnapshot(input: {
  readonly locationKey: string;
  readonly pressureTracks: readonly PressureTrackDefinition[];
  readonly quests: readonly QuestDefinition[];
}): WorldSnapshot {
  const pressure = new Map<string, PressureTrackState>();
  for (const track of input.pressureTracks) {
    pressure.set(track.trackKey, {
      trackKey: track.trackKey,
      value: 0,
      maxValue: track.maxValue,
    });
  }

  const quests = new Map<string, QuestState>();
  for (const quest of input.quests) {
    quests.set(quest.questKey, {
      questKey: quest.questKey,
      status: 'LOCKED',
      completedObjectives: new Set<string>(),
      startedTurn: null,
      finishedTurn: null,
      failedReason: null,
    });
  }

  return {
    clock: { turn: 0, day: 1, phaseIndex: 0, turnsInPhase: 0 },
    locationKey: input.locationKey,
    turnsHere: 0,
    pressure,
    quests,
    firedEvents: [],
    slots: new Map<string, string>(),
    resources: new Map<string, number>(),
  };
}

/**
 * 推演一个回合。
 *
 * 注意：本函数不修改入参。返回的 snapshot 是新对象。
 */
export function tickWorld(
  snapshot: WorldSnapshot,
  content: WorldContent,
  options: TickOptions,
): TickResult {
  const log: string[] = [];
  const config = content.clockConfig ?? DEFAULT_CLOCK_CONFIG;
  const playerMode = options.playerMode ?? DEFAULT_PLAYER_MODE;
  const horizon = options.forecastHorizon ?? DEFAULT_FORECAST_HORIZON;

  // ── ① 时钟推进 ────────────────────────────────────────────
  const clockTick = advanceClock(snapshot.clock, config);
  const phase = currentPhase(clockTick.clock, config);

  log.push(
    `[CLOCK] turn=${clockTick.clock.turn} day=${clockTick.clock.day} phase=${phase}` +
      (clockTick.phaseChanged ? ' (跨时段)' : '') +
      (clockTick.dayChanged ? ' (跨天)' : ''),
  );

  // ── ② 压力增长 ────────────────────────────────────────────
  const pressureChanges = tickPressureTracks(
    content.pressureTracks,
    snapshot.pressure,
    clockTick.phaseChanged,
  );

  const nextPressure = new Map(snapshot.pressure);
  for (const change of pressureChanges) {
    nextPressure.set(change.trackKey, {
      trackKey: change.trackKey,
      value: change.toValue,
      maxValue: change.maxValue,
    });
    log.push(
      `[PRESSURE] ${change.trackKey} ${change.fromValue}→${change.toValue}/${change.maxValue}`,
    );
  }

  // ── ③ 阈值触发 ────────────────────────────────────────────
  const overflow: PressureOverflow[] = [];
  const thresholdEvents: EventSelection[] = [];

  for (const change of pressureChanges) {
    const definition = content.pressureTracks.find((track) => track.trackKey === change.trackKey);
    if (!definition) continue;

    for (const threshold of crossedThresholds(definition, change)) {
      log.push(`[THRESHOLD] ${change.trackKey}@${threshold.atValue} 跨过`);

      if (threshold.eventKey) {
        thresholdEvents.push({
          eventKey: threshold.eventKey,
          title: threshold.message ?? threshold.eventKey,
          category: 'WORLD',
          source: 'THRESHOLD',
          seed: '',
        });
      }
    }

    const state = nextPressure.get(change.trackKey);
    if (state && isFull(state)) {
      const policy = overflowPolicy(playerMode);
      const tier = rewardTier(state.value, state.maxValue);
      overflow.push({ trackKey: change.trackKey, policy, rewardTier: tier });
      log.push(`[OVERFLOW] ${change.trackKey} 已满 policy=${policy} tier=${tier}`);
    }
  }

  // ── ④ 事件选择 ────────────────────────────────────────────
  const firedEvents: EventFireRecord[] = [...snapshot.firedEvents];
  const conditionContext = buildConditionContext(
    snapshot.locationKey,
    clockTick.clock.turn,
    snapshot.slots,
    snapshot.resources,
    firedEvents,
    snapshot.quests,
  );

  const poolQuery: EventPoolQuery = {
    definitions: content.events,
    firedRecords: firedEvents,
    conditionContext,
    revision: options.revision,
    regionPool: content.regionPool,
    timedPool: content.timedPool,
    turnsHere: snapshot.turnsHere + 1,
    timeOfDay: phase,
  };

  const seedContext = {
    worldbookId: options.worldbookId,
    branchId: options.branchId,
    revision: options.revision,
    salt: options.salt,
  };

  const selected: EventSelection[] = [...thresholdEvents];

  const byCondition = selectByCondition(poolQuery, seedContext);
  selected.push(...byCondition);

  const regional = selectRegional(poolQuery, seedContext, snapshot.locationKey);
  if (regional) selected.push(regional);

  const timed = selectTimed(poolQuery, seedContext, {
    turn: clockTick.clock.turn,
    phaseJustChanged: clockTick.phaseChanged,
  });
  if (timed) selected.push(timed);

  // 按优先级去重并截断到 2 个
  const triggeredEvents = dedupeAndLimit(selected, content.events, 2);

  for (const event of triggeredEvents) {
    firedEvents.push({
      eventKey: event.eventKey,
      revision: options.revision,
      turn: clockTick.clock.turn,
    });
    log.push(`[EVENT] ${event.eventKey}（${event.title}）来源=${event.source}`);

    // 链式后继（同回合立即触发的）
    const definition = content.events.find((item) => item.eventKey === event.eventKey);
    if (definition) {
      const successors = immediateSuccessors(definition, conditionContext);
      if (successors.length > 0 && MAX_CHAIN_DEPTH > 0) {
        log.push(`[CHAIN] depth=1 后继=${successors.join(',')}`);
      }
    }
  }

  // ── ⑤ 任务推进 ────────────────────────────────────────────
  const nextQuests = new Map(snapshot.quests);
  const activatedQuests: string[] = [];
  const objectiveProgress: ObjectiveProgress[] = [];
  const completedQuests: string[] = [];
  const failedQuests: QuestFailure[] = [];

  const activeCount = countActive(nextQuests);

  // 5.1 解锁
  const unlockable = activateAvailable(content.quests, nextQuests, {
    currentTurn: clockTick.clock.turn,
    activeCount,
    limit: MAX_ACTIVE_QUESTS,
  });
  for (const questKey of unlockable) {
    const state = nextQuests.get(questKey);
    if (!state) continue;
    nextQuests.set(questKey, {
      ...state,
      status: 'ACTIVE',
      startedTurn: clockTick.clock.turn,
    });
    activatedQuests.push(questKey);
    log.push(`[QUEST] ${questKey} 激活`);
  }

  // 5.2 目标推进 / 完成 / 失败
  for (const quest of content.quests) {
    const state = nextQuests.get(quest.questKey);
    if (!state || state.status !== 'ACTIVE') continue;

    const objectiveContext = buildConditionContext(
      snapshot.locationKey,
      clockTick.clock.turn,
      snapshot.slots,
      snapshot.resources,
      firedEvents,
      nextQuests,
    );

    // 失败优先：失败条件命中就不再推进目标
    const failureReason = evaluateFailure(quest, state, objectiveContext);
    if (failureReason) {
      nextQuests.set(quest.questKey, {
        ...state,
        status: 'FAILED',
        finishedTurn: clockTick.clock.turn,
        failedReason: failureReason,
      });
      failedQuests.push({ questKey: quest.questKey, reason: failureReason });
      log.push(`[QUEST] ${quest.questKey} 失败：${failureReason}`);
      continue;
    }

    // 时限
    if (isDeadlineReached(quest, clockTick.clock.turn)) {
      const reason = '时间到了。';
      nextQuests.set(quest.questKey, {
        ...state,
        status: 'FAILED',
        finishedTurn: clockTick.clock.turn,
        failedReason: reason,
      });
      failedQuests.push({ questKey: quest.questKey, reason });
      log.push(`[QUEST] ${quest.questKey} 超时`);
      continue;
    }

    // 目标
    const newlyDone = evaluateObjectives(quest, state, objectiveContext);
    if (newlyDone.length > 0) {
      const completed = new Set(state.completedObjectives);
      for (const objective of newlyDone) {
        completed.add(objective.objectiveKey);
        objectiveProgress.push({
          questKey: quest.questKey,
          objectiveKey: objective.objectiveKey,
          description: objective.description,
        });
        log.push(`[OBJECTIVE] ${quest.questKey}.${objective.objectiveKey} 完成`);
      }

      const advanced: QuestState = { ...state, completedObjectives: completed };
      nextQuests.set(quest.questKey, advanced);

      if (isCompletable(quest, advanced)) {
        nextQuests.set(quest.questKey, {
          ...advanced,
          status: 'COMPLETED',
          finishedTurn: clockTick.clock.turn,
        });
        completedQuests.push(quest.questKey);
        log.push(`[QUEST] ${quest.questKey} 完成`);
      }
    }
  }

  // ── ⑥ 时间轴预告 ──────────────────────────────────────────
  const forecast: ForecastEntry[] = [];
  for (const definition of content.pressureTracks) {
    const state = nextPressure.get(definition.trackKey);
    if (!state) continue;
    forecast.push(
      ...forecastThresholds(definition, state, {
        currentTurn: clockTick.clock.turn,
        horizon,
      }),
    );
  }
  forecast.sort((left, right) => left.dueTurn - right.dueTurn);
  for (const entry of forecast) {
    log.push(`[FORECAST] turn=${entry.dueTurn} ${entry.title}`);
  }

  // ── 组装新快照 ────────────────────────────────────────────
  const nextSnapshot: WorldSnapshot = {
    clock: clockTick.clock,
    locationKey: snapshot.locationKey,
    turnsHere: snapshot.turnsHere + 1,
    pressure: nextPressure,
    quests: nextQuests,
    firedEvents,
    slots: snapshot.slots,
    resources: snapshot.resources,
  };

  return {
    snapshot: nextSnapshot,
    clockTick,
    pressureChanges,
    pressureOverflow: overflow,
    triggeredEvents,
    activatedQuests,
    objectiveProgress,
    completedQuests,
    failedQuests,
    forecast,
    log,
  };
}

/** 移动后调用：重置 turnsHere */
export function onLocationChanged(snapshot: WorldSnapshot, locationKey: string): WorldSnapshot {
  return { ...snapshot, locationKey, turnsHere: 0 };
}

/** 应用一次压制（任务完成 / 事件结束等） */
export function applyReliefToSnapshot(
  snapshot: WorldSnapshot,
  content: WorldContent,
  trigger: { readonly kind: 'QUEST' | 'EVENT' | 'ACTION' | 'DISCOVERY'; readonly key: string },
): { readonly snapshot: WorldSnapshot; readonly changes: readonly PressureChange[] } {
  const pressure = new Map(snapshot.pressure);
  const changes: PressureChange[] = [];

  for (const definition of content.pressureTracks) {
    const state = snapshot.pressure.get(definition.trackKey);
    if (!state) continue;

    const change = applyRelief(definition, state, trigger);
    if (!change) continue;

    pressure.set(definition.trackKey, {
      trackKey: change.trackKey,
      value: change.toValue,
      maxValue: change.maxValue,
    });
    changes.push(change);
  }

  return { snapshot: { ...snapshot, pressure }, changes };
}

// ── 内部工具 ────────────────────────────────────────────────

function tickPressureTracks(
  definitions: readonly PressureTrackDefinition[],
  states: ReadonlyMap<string, PressureTrackState>,
  phaseChanged: boolean,
): PressureChange[] {
  return tickPressure(definitions, [...states.values()], { phaseJustChanged: phaseChanged });
}

function buildConditionContext(
  locationKey: string,
  turn: number,
  slots: ReadonlyMap<string, string>,
  resources: ReadonlyMap<string, number>,
  firedEvents: readonly EventFireRecord[],
  quests: ReadonlyMap<string, QuestState>,
): ConditionContext {
  return {
    locationKey,
    turn,
    slots,
    resources,
    firedEvents: new Set(firedEvents.map((record) => record.eventKey)),
    questStatus: new Map<string, QuestStatus>(
      [...quests.entries()].map(([key, state]) => [key, state.status]),
    ),
  };
}

function countActive(quests: ReadonlyMap<string, QuestState>): number {
  let count = 0;
  for (const state of quests.values()) {
    if (state.status === 'ACTIVE') count += 1;
  }
  return count;
}

function dedupeAndLimit(
  selections: readonly EventSelection[],
  definitions: readonly EventDefinition[],
  limit: number,
): EventSelection[] {
  const seen = new Set<string>();
  const unique: EventSelection[] = [];

  for (const selection of selections) {
    if (seen.has(selection.eventKey)) continue;
    seen.add(selection.eventKey);
    unique.push(selection);
  }

  const priorityOf = new Map(definitions.map((item) => [item.eventKey, item.priority]));
  unique.sort((left, right) => {
    const leftPriority = priorityOf.get(left.eventKey) ?? 0;
    const rightPriority = priorityOf.get(right.eventKey) ?? 0;
    if (rightPriority !== leftPriority) return rightPriority - leftPriority;
    return left.eventKey.localeCompare(right.eventKey);
  });

  return unique.slice(0, limit);
}
