/**
 * 世界时钟
 *
 * 三层：回合 → 时段 → 天
 * 参考《为了吾王 2》的"每回合 = 1/14 天"，但放慢到 12 回合一天：
 * 伊甸是阅读型游戏，时间压力过强会破坏阅读体验。
 */

export interface ClockConfig {
  /** 时段名称，按顺序循环，例如 ['黎明','白天','黄昏','夜晚'] */
  readonly phases: readonly string[];
  /** 每个时段持续几回合 */
  readonly turnsPerPhase: number;
}

export interface ClockState {
  /** 总回合数，永不重置 */
  readonly turn: number;
  /** 第几天，从 1 开始 */
  readonly day: number;
  /** 当前时段下标 */
  readonly phaseIndex: number;
  /** 本时段已过的回合数 */
  readonly turnsInPhase: number;
}

export interface ClockTick {
  readonly clock: ClockState;
  readonly phase: string;
  readonly phaseChanged: boolean;
  readonly dayChanged: boolean;
}

/** 默认配置：4 时段 × 3 回合 = 12 回合一天 */
export const DEFAULT_CLOCK_CONFIG: ClockConfig = {
  phases: ['黎明', '白天', '黄昏', '夜晚'],
  turnsPerPhase: 3,
};

/** 校验配置，返回问题描述；无问题返回空数组 */
export function validateClockConfig(config: ClockConfig): string[] {
  const problems: string[] = [];

  if (config.phases.length < 2) {
    problems.push('时段至少要有两个');
  }
  if (config.turnsPerPhase < 1) {
    problems.push('每个时段至少一回合');
  }
  if (new Set(config.phases).size !== config.phases.length) {
    problems.push('时段名称不能重复');
  }

  return problems;
}

/** 创建初始时钟 */
export function createClock(): ClockState {
  return { turn: 0, day: 1, phaseIndex: 0, turnsInPhase: 0 };
}

/**
 * 推进一个回合。
 * 这是纯函数：不修改入参，返回新的时钟状态。
 */
export function advanceClock(state: ClockState, config: ClockConfig): ClockTick {
  const nextTurn = state.turn + 1;
  let nextTurnsInPhase = state.turnsInPhase + 1;
  let nextPhaseIndex = state.phaseIndex;
  let nextDay = state.day;
  let phaseChanged = false;
  let dayChanged = false;

  if (nextTurnsInPhase >= config.turnsPerPhase) {
    nextTurnsInPhase = 0;
    nextPhaseIndex += 1;
    phaseChanged = true;

    if (nextPhaseIndex >= config.phases.length) {
      nextPhaseIndex = 0;
      nextDay += 1;
      dayChanged = true;
    }
  }

  const clock: ClockState = {
    turn: nextTurn,
    day: nextDay,
    phaseIndex: nextPhaseIndex,
    turnsInPhase: nextTurnsInPhase,
  };

  return {
    clock,
    phase: config.phases[nextPhaseIndex] ?? config.phases[0] ?? '',
    phaseChanged,
    dayChanged,
  };
}

/** 当前时段名 */
export function currentPhase(state: ClockState, config: ClockConfig): string {
  return config.phases[state.phaseIndex] ?? config.phases[0] ?? '';
}

/**
 * 还有几回合进入下一个时段。
 * 用于时间轴提示："3 回合后进入夜晚"。
 */
export function nextPhaseIn(state: ClockState, config: ClockConfig): number {
  return config.turnsPerPhase - state.turnsInPhase;
}

/** 一天的回合数 */
export function turnsPerDay(config: ClockConfig): number {
  return config.phases.length * config.turnsPerPhase;
}

/**
 * 人类可读的时钟描述，给 UI 用。
 * 例："第 2 天 · 黄昏"
 */
export function describeClock(state: ClockState, config: ClockConfig): string {
  return `第 ${state.day} 天 · ${currentPhase(state, config)}`;
}

/**
 * 从回合数反推时钟状态。
 * 用途：重放时如果只存了回合数，可以还原出天与时段。
 */
export function clockFromTurn(turn: number, config: ClockConfig): ClockState {
  const perDay = turnsPerDay(config);
  const day = Math.floor(turn / perDay) + 1;
  const turnInDay = turn % perDay;
  const phaseIndex = Math.floor(turnInDay / config.turnsPerPhase);
  const turnsInPhase = turnInDay % config.turnsPerPhase;

  return { turn, day, phaseIndex, turnsInPhase };
}
