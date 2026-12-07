/**
 * 世界推演的共享类型
 *
 * 这里的类型是"内容"（作者写的定义）与"状态"（运行时）之间的契约。
 * 命名与 spec/ 下的规格保持一致，便于后续与项目现有代码合并。
 */

import type { Effect } from '../worlddef/types.ts';

/** 事件类别，决定事件在推演里的优先级与文本口径 */
export type EventCategory =
  | 'STORY'      // 剧情事件，通常只发生一次
  | 'AMBIENT'    // 氛围事件，无实际后果
  | 'HAZARD'     // 危险事件
  | 'ENCOUNTER'  // 遭遇
  | 'RUMOR'      // 传闻
  | 'WORLD';     // 世界级变化

/** 压力轨道的归属范围 */
export type PressureScope = 'WORLD' | 'REGION' | 'NPC' | 'QUEST';

/** 任务类别 */
export type QuestKind = 'MAIN' | 'SIDE' | 'HIDDEN';

/** 任务状态。终态不可逆。 */
export type QuestStatus = 'LOCKED' | 'ACTIVE' | 'COMPLETED' | 'FAILED' | 'ABANDONED';

/** 召唤者的类型，决定"谁来叫你" */
export type CallerKind = 'NPC' | 'CROWD' | 'LETTER' | 'RUMOR' | 'OMEN' | 'SELF';

/** 玩家权限档位 */
export type PlayerMode = 'IMMERSIVE' | 'BALANCED' | 'SANDBOX';

/** 触发器组合方式 */
export type TriggerKind = 'ALL' | 'ANY' | 'NONE';

/** 事件触发来源，写进审计日志用 */
export type TriggerSource =
  | 'TIMER'          // 每 N 回合
  | 'PHASE'          // 进入某时段
  | 'LOCATION'       // 地区事件池
  | 'CONDITION'      // 条件满足
  | 'CHAIN'          // 由另一个事件引发
  | 'THRESHOLD';     // 压力阈值

/**
 * 条件表达式。
 * 只保留推演真正需要的几种；实际项目里可扩展成完整的 Condition 枚举。
 */
export type Condition =
  | { readonly type: 'AT'; readonly locationKey: string }
  | { readonly type: 'SLOT'; readonly entityKey: string; readonly slotKey: string; readonly value: string }
  | { readonly type: 'RESOURCE'; readonly resourceKey: string; readonly atLeast: number }
  | { readonly type: 'EVENT_FIRED'; readonly eventKey: string }
  | { readonly type: 'QUEST_STATUS'; readonly questKey: string; readonly status: QuestStatus }
  | { readonly type: 'TURN_AT_LEAST'; readonly turn: number };

/** 条件求值所需的只读视图 */
export interface ConditionContext {
  readonly locationKey: string;
  readonly turn: number;
  readonly slots: ReadonlyMap<string, string>;
  readonly resources: ReadonlyMap<string, number>;
  readonly firedEvents: ReadonlySet<string>;
  readonly questStatus: ReadonlyMap<string, QuestStatus>;
}

/** 单条事件的历史触发记录，用于冷却与 onceOnly 判定 */
export interface EventFireRecord {
  readonly eventKey: string;
  readonly revision: number;
  readonly turn: number;
}

/** 事件定义（作者写的） */
export interface EventDefinition {
  readonly eventKey: string;
  readonly title: string;
  readonly category: EventCategory;
  readonly description: string;

  /** 触发条件；为空表示只靠外部触发（地区池/时间池/链式） */
  readonly trigger: {
    readonly kind: TriggerKind;
    readonly conditions: readonly Condition[];
    /** 条件满足后再按概率决定，0..1 */
    readonly chance?: number;
  };

  /**
   * 后果。
   *
   * 与 `worlddef/types.ts` 的 `Effect` 同一套类型——事件触发后由
   * `engine/effects.ts` 解释成实际的状态变化。
   */
  readonly effects: readonly Effect[];

  /** 链式后继 */
  readonly nextEvents: readonly {
    readonly eventKey: string;
    /** 延迟回合数，0 表示同回合立即触发 */
    readonly delayTurns: number;
    readonly conditions: readonly Condition[];
  }[];

  /** 只触发一次 */
  readonly onceOnly: boolean;

  /** 冷却回合数 */
  readonly cooldownTurns: number;

  /** 优先级，越高越先被选中 */
  readonly priority: number;

  readonly enabled: boolean;
}

/** 事件被选中的结果 */
export interface EventSelection {
  readonly eventKey: string;
  readonly title: string;
  readonly category: EventCategory;
  readonly source: TriggerSource;
  /** 本次抽取用的种子，写进审计 */
  readonly seed: string;
  /** 同批被选中但被优先级截断的，便于排查 */
  readonly suppressedBy?: string;
}

/** 压力阈值 */
export interface PressureThreshold {
  readonly atValue: number;
  /** 触发的事件 key，可为空（只显示提示） */
  readonly eventKey: string | null;
  /** 给玩家看的话，注意不要暴露机制名 */
  readonly message: string | null;
  /** 是否只触发一次 */
  readonly onceOnly: boolean;
}

/** 压制方式 */
export interface PressureRelief {
  readonly triggerKind: 'QUEST' | 'EVENT' | 'ACTION' | 'DISCOVERY';
  readonly triggerKey: string;
  /** 必须是负数 */
  readonly delta: number;
  readonly message: string | null;
}

/** 压力轨道定义 */
export interface PressureTrackDefinition {
  readonly trackKey: string;
  readonly scope: PressureScope;
  readonly maxValue: number;
  readonly ratePerTurn: number;
  readonly ratePerPhase: number;
  readonly visible: boolean;
  readonly thresholds: readonly PressureThreshold[];
  readonly reliefs: readonly PressureRelief[];
}

/** 压力轨道运行时状态 */
export interface PressureTrackState {
  readonly trackKey: string;
  readonly value: number;
  readonly maxValue: number;
}

/** 一次压力变化的记录 */
export interface PressureChange {
  readonly trackKey: string;
  readonly fromValue: number;
  readonly toValue: number;
  readonly maxValue: number;
  readonly reachedMax: boolean;
}

/** 时间轴预告条目 */
export interface ForecastEntry {
  readonly dueTurn: number;
  readonly kind: 'PRESSURE' | 'EVENT' | 'CALAMITY' | 'DEADLINE';
  readonly refKey: string;
  readonly title: string;
  readonly hint: string | null;
}

/** 任务目标 */
export interface QuestObjective {
  readonly objectiveKey: string;
  readonly description: string;
  /** 完成条件 */
  readonly goal: Condition;
  /** false 表示可选目标，不影响任务完成 */
  readonly required: boolean;
}

/** 任务依赖 */
export interface QuestRequirement {
  readonly questKey: string;
  readonly kind: 'COMPLETED' | 'STARTED' | 'FAILED' | 'NOT_STARTED';
}

/** 任务定义 */
export interface QuestDefinition {
  readonly questKey: string;
  readonly title: string;
  readonly description: string;
  readonly kind: QuestKind;
  readonly requires: readonly QuestRequirement[];
  readonly objectives: readonly QuestObjective[];
  /** 时限回合，null 表示无时限 */
  readonly deadlineTurn: number | null;
  /** 失败条件 */
  readonly failureConditions: readonly Condition[];
  readonly priority: number;
}

/** 任务运行时状态 */
export interface QuestState {
  readonly questKey: string;
  readonly status: QuestStatus;
  readonly completedObjectives: ReadonlySet<string>;
  readonly startedTurn: number | null;
  readonly finishedTurn: number | null;
  readonly failedReason: string | null;
}

/** 玩家权限设置 */
export interface PlayerModeSettings {
  readonly mode: PlayerMode;
  /** 压力是否产生叙事后果 */
  readonly pressureAffectsNarrative: boolean;
  /** 压力满是否结束游戏（只有 IMMERSIVE 允许） */
  readonly pressureCanEndGame: boolean;
  /** 是否显示数值 */
  readonly showMechanics: boolean;
}

/** 地区事件池条目 */
export interface RegionalPoolEntry {
  readonly locationKey: string;
  readonly eventKey: string;
  readonly scope: 'LOCATION' | 'REGION';
  readonly weight: number;
  /** 在本地点至少待几回合才可抽到 */
  readonly minTurns: number;
  /** 超过多少回合后不再抽 */
  readonly maxTurns: number;
  /** 限定时段，null 表示不限 */
  readonly timeOfDay: string | null;
}

/** 时间事件池条目 */
export interface TimedPoolEntry {
  readonly eventKey: string;
  /** 每 N 回合触发（与 onPhase 二选一） */
  readonly everyTurns: number | null;
  /** 进入某时段触发（与 everyTurns 二选一） */
  readonly onPhase: string | null;
  readonly weight: number;
  /** 限定地点，null 表示任何地方 */
  readonly requiresLocation: string | null;
}
