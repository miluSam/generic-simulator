/**
 * 压力池
 *
 * 参考《为了吾王 2》的混沌计量，但改掉了 roguelike 成分：
 *   压力满不结束游戏（除非玩家显式开启沉浸模式）
 *
 * 三条硬约束（见 spec/20、spec/21）：
 *   1. 阈值只按"跨过"判定，不按"当前值 >= 阈值"
 *      —— 否则玩家压制后回升会重复触发同一段剧情
 *   2. 压力范围恒在 [0, maxValue]
 *   3. 预告只说现象，不说机制名
 */

import { DeterministicRng } from './rng.ts';
import { deriveSeed, seedToStorageString } from './seed.ts';
import type {
  ForecastEntry,
  PressureChange,
  PressureRelief,
  PressureThreshold,
  PressureTrackDefinition,
  PressureTrackState,
} from './types.ts';

/**
 * 推进一个回合的压力。
 *
 * @param phaseJustChanged 本回合是否跨过时段，跨过时额外叠加 ratePerPhase
 */
export function tickPressure(
  definitions: readonly PressureTrackDefinition[],
  states: readonly PressureTrackState[],
  options: { readonly phaseJustChanged: boolean },
): PressureChange[] {
  const stateOf = new Map(states.map((state) => [state.trackKey, state]));
  const changes: PressureChange[] = [];

  for (const definition of definitions) {
    const state = stateOf.get(definition.trackKey);
    if (!state) continue;

    let delta = definition.ratePerTurn;
    if (options.phaseJustChanged) delta += definition.ratePerPhase;
    if (delta === 0) continue;

    const nextValue = clamp(state.value + delta, 0, definition.maxValue);
    if (nextValue === state.value) continue;

    changes.push({
      trackKey: definition.trackKey,
      fromValue: state.value,
      toValue: nextValue,
      maxValue: definition.maxValue,
      reachedMax: nextValue >= definition.maxValue && state.value < definition.maxValue,
    });
  }

  return changes;
}

/**
 * 找出本次变化"跨过"的阈值。
 *
 * 判定：from < atValue <= to
 * 这是本模块最容易写错的地方 —— 用 "to >= atValue" 会导致压制后回升时重复触发。
 */
export function crossedThresholds(
  definition: PressureTrackDefinition,
  change: PressureChange,
): PressureThreshold[] {
  if (change.toValue <= change.fromValue) return [];

  return definition.thresholds
    .filter((threshold) => change.fromValue < threshold.atValue && change.toValue >= threshold.atValue)
    .sort((left, right) => left.atValue - right.atValue);
}

/**
 * 应用一次压制。
 * reliefs 里的 delta 必须是负数，表里已有 CHECK 约束保证。
 */
export function applyRelief(
  definition: PressureTrackDefinition,
  state: PressureTrackState,
  reliefTrigger: { readonly kind: PressureRelief['triggerKind']; readonly key: string },
): PressureChange | null {
  const matched = definition.reliefs.filter(
    (relief) => relief.triggerKind === reliefTrigger.kind && relief.triggerKey === reliefTrigger.key,
  );
  if (matched.length === 0) return null;

  const totalDelta = matched.reduce((sum, relief) => sum + relief.delta, 0);
  if (totalDelta >= 0) return null;

  const nextValue = clamp(state.value + totalDelta, 0, definition.maxValue);
  if (nextValue === state.value) return null;

  return {
    trackKey: definition.trackKey,
    fromValue: state.value,
    toValue: nextValue,
    maxValue: definition.maxValue,
    reachedMax: false,
  };
}

/**
 * 时间轴预告。
 *
 * 按当前增速推算"还有几回合到达下一个阈值"，落在 horizon 内就输出。
 * 只给现象，不给机制名。
 */
export function forecastThresholds(
  definition: PressureTrackDefinition,
  state: PressureTrackState,
  options: { readonly currentTurn: number; readonly horizon: number },
): ForecastEntry[] {
  const effectiveRate = definition.ratePerTurn;
  if (effectiveRate <= 0 || !definition.visible) return [];

  const entries: ForecastEntry[] = [];

  for (const threshold of definition.thresholds) {
    if (threshold.atValue <= state.value) continue;

    const turnsNeeded = Math.ceil((threshold.atValue - state.value) / effectiveRate);
    const dueTurn = options.currentTurn + turnsNeeded;
    if (dueTurn > options.currentTurn + options.horizon) continue;

    entries.push({
      dueTurn,
      kind: 'PRESSURE',
      refKey: definition.trackKey,
      title: threshold.message ?? `${definition.trackKey} 将发生变化`,
      hint: `${turnsNeeded} 回合后`,
    });
  }

  return entries.sort((left, right) => left.dueTurn - right.dueTurn);
}

/**
 * 判断压力是否已满。
 * 注意：满了不等于失败，后果由调用方按玩家模式决定。
 */
export function isFull(state: PressureTrackState): boolean {
  return state.value >= state.maxValue;
}

/**
 * 压力满时的处理策略。
 *
 * 返回 'END_GAME' 仅当玩家显式选了沉浸模式并开启结束开关。
 * 默认返回 'ESCALATE'（恶化但不结束）。
 */
export function overflowPolicy(settings: {
  readonly mode: 'IMMERSIVE' | 'BALANCED' | 'SANDBOX';
  readonly pressureCanEndGame: boolean;
  readonly pressureAffectsNarrative: boolean;
}): 'END_GAME' | 'ESCALATE' | 'HINT_ONLY' {
  if (!settings.pressureAffectsNarrative) return 'HINT_ONLY';

  if (settings.mode === 'IMMERSIVE' && settings.pressureCanEndGame) {
    return 'END_GAME';
  }

  if (settings.mode === 'SANDBOX') return 'HINT_ONLY';

  return 'ESCALATE';
}

/**
 * 风险溢价档位。
 *
 * 1 = 普通，2 = 较好，3 = 稀有，4 = 唯一
 * 用途：压力越高，事件掉落池越高级。
 */
export function rewardTier(value: number, maxValue: number): 1 | 2 | 3 | 4 {
  if (maxValue <= 0) return 1;
  const ratio = value / maxValue;

  if (ratio >= 1) return 4;
  if (ratio >= 0.7) return 3;
  if (ratio >= 0.4) return 2;
  return 1;
}

/**
 * 压力轨道的严重度，用于 UI 配色。
 */
export function severityOf(value: number, maxValue: number): 'INFO' | 'WARN' | 'DANGER' | 'CRITICAL' {
  if (maxValue <= 0) return 'INFO';
  const ratio = value / maxValue;

  if (ratio >= 1) return 'CRITICAL';
  if (ratio >= 0.7) return 'DANGER';
  if (ratio >= 0.4) return 'WARN';
  return 'INFO';
}

/**
 * 确定性地决定"是否触发召唤"。
 *
 * 只在阈值跨过时调用，用种子保证同一位置只召唤一次。
 */
export function shouldEmitCall(
  seedContext: {
    readonly worldbookId: number;
    readonly branchId: number;
    readonly revision: number;
    readonly salt?: string;
  },
  trackKey: string,
  atValue: number,
  probability: number = 1,
): { readonly emit: boolean; readonly seed: string } {
  const seed = deriveSeed({
    worldbookId: seedContext.worldbookId,
    branchId: seedContext.branchId,
    revision: seedContext.revision,
    key: `call:${trackKey}:${atValue}`,
    salt: seedContext.salt,
  });

  const rng = new DeterministicRng(seed);
  return { emit: rng.chance(probability), seed: seedToStorageString(seed) };
}

function clamp(value: number, min: number, max: number): number {
  if (value < min) return min;
  if (value > max) return max;
  return value;
}
