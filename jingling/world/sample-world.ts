/**
 * 示例世界：河湾磨坊
 *
 * 用途有两个：
 *   1. 让人看懂"内容"长什么样（事件定义、压力轨道、任务怎么写）
 *   2. 测试与演示
 *
 * 这个世界的设计刻意保持克制：
 *   · 混沌每 2 回合 +1，不会逼疯玩家
 *   · 压力轨道只有一条世界级的
 *   · 任务三条，含一条依赖
 */

import type {
  EventDefinition,
  PressureTrackDefinition,
  QuestDefinition,
  RegionalPoolEntry,
  TimedPoolEntry,
} from './types.ts';
import type { WorldContent } from './tick.ts';

// ── 事件 ────────────────────────────────────────────────────

export const MILL_EVENTS: EventDefinition[] = [
  {
    eventKey: 'lamp-oil-runs-out',
    title: '灯油见底',
    category: 'AMBIENT',
    description: '灯芯开始发暗。',
    trigger: { kind: 'ALL', conditions: [] },
    effects: [{ type: 'SET_SLOT', entity: 'millroom', slot: 'light', value: '昏暗' }],
    nextEvents: [
      { eventKey: 'lamp-goes-out', delayTurns: 2, conditions: [] },
    ],
    onceOnly: true,
    cooldownTurns: 0,
    priority: 60,
    enabled: true,
  },
  {
    eventKey: 'lamp-goes-out',
    title: '灯灭了',
    category: 'STORY',
    description: '屋里一下子暗下来。',
    trigger: { kind: 'ALL', conditions: [] },
    effects: [{ type: 'SET_SLOT', entity: 'millroom', slot: 'light', value: '漆黑' }],
    nextEvents: [],
    onceOnly: true,
    cooldownTurns: 0,
    priority: 80,
    enabled: true,
  },
  {
    eventKey: 'roads-become-dangerous',
    title: '路上开始有流民',
    category: 'WORLD',
    description: '村口多了些生面孔。',
    trigger: { kind: 'ALL', conditions: [] },
    effects: [{ type: 'SET_SLOT', entity: 'sluice', slot: 'danger', value: '高' }],
    nextEvents: [],
    onceOnly: true,
    cooldownTurns: 0,
    priority: 70,
    enabled: true,
  },
  {
    eventKey: 'village-guards-double',
    title: '镇上加了岗哨',
    category: 'WORLD',
    description: '路口站着两个拿棍子的人。',
    trigger: { kind: 'ALL', conditions: [] },
    effects: [{ type: 'SET_SLOT', entity: 'yard', slot: 'alert', value: '高' }],
    nextEvents: [],
    onceOnly: true,
    cooldownTurns: 0,
    priority: 75,
    enabled: true,
  },
  {
    eventKey: 'find-old-coin',
    title: '捡到一枚旧铜钱',
    category: 'AMBIENT',
    description: '地上有什么东西闪了一下。',
    trigger: { kind: 'ALL', conditions: [{ type: 'AT', locationKey: 'millroom' }] },
    effects: [{ type: 'RESTORE_RESOURCE', resource: 'coin', amount: 1 }],
    nextEvents: [],
    onceOnly: false,
    cooldownTurns: 8,
    priority: 40,
    enabled: true,
  },
  {
    eventKey: 'beasts-appear',
    title: '夜里有东西在动',
    category: 'HAZARD',
    description: '墙外传来窸窣声。',
    trigger: { kind: 'ALL', conditions: [{ type: 'AT', locationKey: 'forest-edge' }] },
    effects: [{ type: 'SET_SLOT', entity: 'gate', slot: 'danger', value: '高' }],
    nextEvents: [],
    onceOnly: false,
    cooldownTurns: 10,
    priority: 65,
    enabled: true,
  },
  {
    eventKey: 'zhoubo-silent',
    title: '周伯没说话',
    category: 'STORY',
    description: '他看了你一眼，什么也没说。',
    trigger: {
      kind: 'ALL',
      conditions: [{ type: 'SLOT', entityKey: 'wheel', slotKey: 'status', value: '停着' }],
    },
    effects: [],
    nextEvents: [],
    onceOnly: true,
    cooldownTurns: 0,
    priority: 55,
    enabled: true,
  },
];

// ── 事件池 ──────────────────────────────────────────────────

export const MILL_REGION_POOL: RegionalPoolEntry[] = [
  {
    locationKey: 'millroom',
    eventKey: 'find-old-coin',
    scope: 'LOCATION',
    weight: 120,
    minTurns: 2,
    maxTurns: 999,
    timeOfDay: null,
  },
  {
    locationKey: 'forest-edge',
    eventKey: 'beasts-appear',
    scope: 'LOCATION',
    weight: 200,
    minTurns: 1,
    maxTurns: 999,
    timeOfDay: '夜晚',
  },
];

export const MILL_TIMED_POOL: TimedPoolEntry[] = [
  {
    eventKey: 'lamp-oil-runs-out',
    everyTurns: 6,
    onPhase: null,
    weight: 100,
    requiresLocation: 'millroom',
  },
  {
    eventKey: 'beasts-appear',
    everyTurns: null,
    onPhase: '夜晚',
    weight: 150,
    requiresLocation: 'forest-edge',
  },
];

// ── 压力 ────────────────────────────────────────────────────

export const MILL_PRESSURE_TRACKS: PressureTrackDefinition[] = [
  {
    trackKey: 'chaos',
    scope: 'WORLD',
    maxValue: 10,
    // 每 2 回合 +1：写作游戏不该压得太紧
    ratePerTurn: 0,
    ratePerPhase: 1,
    visible: true,
    thresholds: [
      {
        atValue: 3,
        eventKey: 'roads-become-dangerous',
        message: '路上开始有流民了',
        onceOnly: true,
      },
      {
        atValue: 6,
        eventKey: 'village-guards-double',
        message: '镇上加了岗哨',
        onceOnly: true,
      },
      {
        atValue: 9,
        eventKey: null,
        message: '夜里能听见不对劲的声音',
        onceOnly: true,
      },
    ],
    reliefs: [
      {
        triggerKind: 'QUEST',
        triggerKey: 'repair-wheel',
        delta: -2,
        message: '水轮修好了，镇上的人松了口气',
      },
      {
        triggerKind: 'EVENT',
        triggerKey: 'drive-off-beasts',
        delta: -1,
        message: '野东西被赶走了',
      },
    ],
  },
  {
    trackKey: 'zhoubo-patience',
    scope: 'NPC',
    maxValue: 5,
    ratePerTurn: 0,
    ratePerPhase: 0,
    visible: false,
    thresholds: [
      {
        atValue: 5,
        eventKey: 'zhoubo-silent',
        message: '周伯不再主动跟你说话',
        onceOnly: true,
      },
    ],
    reliefs: [
      {
        triggerKind: 'QUEST',
        triggerKey: 'repair-wheel',
        delta: -3,
        message: '他看你把水轮修好了',
      },
    ],
  },
];

// ── 任务 ────────────────────────────────────────────────────

export const MILL_QUESTS: QuestDefinition[] = [
  {
    questKey: 'repair-wheel',
    title: '让水轮转起来',
    description: '磨坊的水轮停了，今天的麦子还没磨。',
    kind: 'MAIN',
    requires: [],
    objectives: [
      {
        objectiveKey: 'ask-zhoubo',
        description: '问问周伯水轮为什么停了',
        goal: { type: 'EVENT_FIRED', eventKey: 'zhoubo-told-sluice' },
        required: true,
      },
      {
        objectiveKey: 'clear-sluice',
        description: '到上游闸口砍开堵住的树枝',
        goal: { type: 'SLOT', entityKey: 'gate', slotKey: 'channel', value: '通了' },
        required: true,
      },
      {
        objectiveKey: 'raise-gate',
        description: '拉起闸门',
        goal: { type: 'SLOT', entityKey: 'gate', slotKey: 'position', value: '拉起' },
        required: true,
      },
    ],
    deadlineTurn: null,
    failureConditions: [],
    priority: 80,
  },
  {
    questKey: 'find-coin',
    title: '那枚铜钱是谁的',
    description: '你在磨房里捡到一枚旧铜钱。',
    kind: 'SIDE',
    requires: [{ questKey: 'repair-wheel', kind: 'COMPLETED' }],
    objectives: [
      {
        objectiveKey: 'ask-villager',
        description: '拿给镇上的人看看',
        goal: { type: 'EVENT_FIRED', eventKey: 'villager-recognizes-coin' },
        required: true,
      },
    ],
    deadlineTurn: null,
    failureConditions: [],
    priority: 40,
  },
  {
    questKey: 'night-watch',
    title: '守一夜',
    description: '周伯说夜里墙外有动静。',
    kind: 'SIDE',
    requires: [{ questKey: 'repair-wheel', kind: 'STARTED' }],
    objectives: [
      {
        objectiveKey: 'stay-until-night',
        description: '在磨房待到入夜',
        goal: { type: 'TURN_AT_LEAST', turn: 10 },
        required: true,
      },
    ],
    deadlineTurn: 20,
    failureConditions: [
      { type: 'SLOT', entityKey: 'wheel', slotKey: 'status', value: '毁坏' },
    ],
    priority: 30,
  },
];

// ── 打包 ────────────────────────────────────────────────────

export const MILL_WORLD: WorldContent = {
  clockConfig: { phases: ['黎明', '白天', '黄昏', '夜晚'], turnsPerPhase: 3 },
  events: MILL_EVENTS,
  regionPool: MILL_REGION_POOL,
  timedPool: MILL_TIMED_POOL,
  pressureTracks: MILL_PRESSURE_TRACKS,
  quests: MILL_QUESTS,
};
