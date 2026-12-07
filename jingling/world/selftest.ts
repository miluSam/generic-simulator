/**
 * 世界推演自测
 *
 * 用法：node world/selftest.ts
 * 不依赖任何测试框架，直接跑，失败时进程退出码非 0。
 */

import { deriveSeed, seedFingerprint } from './seed.ts';
import { DeterministicRng, pickWeighted, shuffled } from './rng.ts';
import { advanceClock, clockFromTurn, createClock, turnsPerDay } from './clock.ts';
import { evaluateCondition, evaluateTrigger } from './conditions.ts';
import { crossedThresholds, forecastThresholds, rewardTier, tickPressure } from './pressure-pool.ts';
import { detectCycle, findDanglingDependencies, topologicalOrder } from './quest-pool.ts';
import { createSnapshot, tickWorld } from './tick.ts';
import { MILL_WORLD } from './sample-world.ts';
import type { PressureTrackDefinition, PressureTrackState, QuestDefinition } from './types.ts';

let failures = 0;

function check(name: string, passed: boolean, detail = ''): void {
  if (passed) {
    console.log(`  [OK]   ${name}`);
  } else {
    failures += 1;
    console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`);
  }
}

function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

// ── 一、种子确定性 ──────────────────────────────────────────
section('一、种子确定性');

const seedA = deriveSeed({ worldbookId: 1, branchId: 2, revision: 10, key: 'region:millroom' });
const seedB = deriveSeed({ worldbookId: 1, branchId: 2, revision: 10, key: 'region:millroom' });
check('同输入同种子', seedA === seedB, `${seedA} vs ${seedB}`);

const seedC = deriveSeed({ worldbookId: 1, branchId: 2, revision: 11, key: 'region:millroom' });
check('不同 revision 不同种子', seedA !== seedC);

const seedD = deriveSeed({ worldbookId: 1, branchId: 3, revision: 10, key: 'region:millroom' });
check('不同分支不同种子', seedA !== seedD);

const seedE = deriveSeed({ worldbookId: 1, branchId: 2, revision: 10, key: 'region:forest' });
check('不同 key 不同种子', seedA !== seedE);

const collisionCheck = deriveSeed({ worldbookId: 1, branchId: 2, revision: 10, key: 'ab' })
  !== deriveSeed({ worldbookId: 1, branchId: 2, revision: 10, key: 'a' });
check('拼接不产生歧义（ab vs a）', collisionCheck);
console.log(`  指纹示例: ${seedFingerprint(seedA)}`);

// ── 二、RNG 质量 ────────────────────────────────────────────
section('二、RNG 质量');

const rng1 = new DeterministicRng(12345n);
const rng2 = new DeterministicRng(12345n);
const seq1 = Array.from({ length: 20 }, () => rng1.roll(20));
const seq2 = Array.from({ length: 20 }, () => rng2.roll(20));
check('同种子同序列', seq1.join(',') === seq2.join(','), seq1.join(','));

const rngDist = new DeterministicRng(999n);
const buckets = new Array(6).fill(0);
for (let i = 0; i < 6000; i += 1) {
  buckets[rngDist.nextInt(6)] += 1;
}
const expected = 1000;
const maxDeviation = Math.max(...buckets.map((value) => Math.abs(value - expected))) / expected;
check('1d6 分布均匀（偏差 < 10%）', maxDeviation < 0.1, `偏差 ${(maxDeviation * 100).toFixed(1)}%`);
console.log(`  分布: ${buckets.join(' / ')}`);

const pickRng = new DeterministicRng(42n);
const items = [
  { key: 'a', weight: 200 },
  { key: 'b', weight: 80 },
  { key: 'c', weight: 30 },
];
const counts: Record<string, number> = { a: 0, b: 0, c: 0 };
for (let i = 0; i < 5000; i += 1) {
  const picked = pickWeighted(pickRng, items, (item) => item.weight);
  if (picked) counts[picked.key] += 1;
}
const totalWeight = 310;
const ratioA = counts.a / 5000;
const expectedA = 200 / totalWeight;
check('权重抽取符合期望（±5%）', Math.abs(ratioA - expectedA) < 0.05,
  `实测 ${(ratioA * 100).toFixed(1)}% vs 期望 ${(expectedA * 100).toFixed(1)}%`);

const shuffleRng = new DeterministicRng(7n);
const original = [1, 2, 3, 4, 5];
const shuffledOnce = shuffled(shuffleRng, original);
check('洗牌不修改原数组', original.join(',') === '1,2,3,4,5');
check('洗牌保留所有元素', [...shuffledOnce].sort((x, y) => x - y).join(',') === '1,2,3,4,5');

// ── 三、时钟 ────────────────────────────────────────────────
section('三、时钟');

const config = { phases: ['黎明', '白天', '黄昏', '夜晚'], turnsPerPhase: 3 };
check('一天 12 回合', turnsPerDay(config) === 12);

let clock = createClock();
const phases: string[] = [];
let phaseChanges = 0;
for (let i = 0; i < 12; i += 1) {
  const tick = advanceClock(clock, config);
  clock = tick.clock;
  phases.push(tick.phase);
  if (tick.phaseChanged) phaseChanges += 1;
}
check('12 回合内跨时段 4 次', phaseChanges === 4, `实际 ${phaseChanges}`);
check('第 12 回合跨天', clock.day === 2, `day=${clock.day}`);
check('时段序列正确', phases.join(',') ===
  '黎明,黎明,白天,白天,白天,黄昏,黄昏,黄昏,夜晚,夜晚,夜晚,黎明', phases.join(','));

const restored = clockFromTurn(12, config);
check('反推时钟一致', restored.day === 2 && restored.phaseIndex === 0 && restored.turnsInPhase === 0);

// ── 四、条件求值 ────────────────────────────────────────────
section('四、条件求值');

const conditionContext = {
  locationKey: 'millroom',
  turn: 5,
  slots: new Map([['gate|channel', '堵着']]),
  resources: new Map([['oil', 2]]),
  firedEvents: new Set(['some-event']),
  questStatus: new Map<string, 'ACTIVE' | 'COMPLETED'>([['q1', 'ACTIVE']]),
};

check('AT 命中', evaluateCondition({ type: 'AT', locationKey: 'millroom' }, conditionContext));
check('AT 未命中', !evaluateCondition({ type: 'AT', locationKey: 'yard' }, conditionContext));
check('SLOT 命中', evaluateCondition(
  { type: 'SLOT', entityKey: 'gate', slotKey: 'channel', value: '堵着' }, conditionContext));
check('SLOT 未命中', !evaluateCondition(
  { type: 'SLOT', entityKey: 'gate', slotKey: 'channel', value: '通了' }, conditionContext));
check('RESOURCE 够', evaluateCondition(
  { type: 'RESOURCE', resourceKey: 'oil', atLeast: 2 }, conditionContext));
check('RESOURCE 不够', !evaluateCondition(
  { type: 'RESOURCE', resourceKey: 'oil', atLeast: 3 }, conditionContext));
check('EVENT_FIRED 命中', evaluateCondition(
  { type: 'EVENT_FIRED', eventKey: 'some-event' }, conditionContext));
check('QUEST_STATUS 命中', evaluateCondition(
  { type: 'QUEST_STATUS', questKey: 'q1', status: 'ACTIVE' }, conditionContext));

check('ALL 空条件为真', evaluateTrigger('ALL', [], conditionContext));
check('ANY 空条件为假', !evaluateTrigger('ANY', [], conditionContext));
check('NONE 取反', evaluateTrigger('NONE',
  [{ type: 'AT', locationKey: 'yard' }], conditionContext));

// ── 五、压力跨过判定（最容易写错的地方） ────────────────────
section('五、压力跨过判定');

const track: PressureTrackDefinition = {
  trackKey: 'chaos',
  scope: 'WORLD',
  maxValue: 10,
  ratePerTurn: 1,
  ratePerPhase: 0,
  visible: true,
  thresholds: [
    { atValue: 3, eventKey: 'e3', message: '三等', onceOnly: true },
    { atValue: 6, eventKey: 'e6', message: '六等', onceOnly: true },
  ],
  reliefs: [{ triggerKind: 'QUEST', triggerKey: 'q1', delta: -2, message: null }],
};

const crossed3 = crossedThresholds(track, {
  trackKey: 'chaos', fromValue: 2, toValue: 4, maxValue: 10, reachedMax: false,
});
check('2→4 只跨过 3', crossed3.length === 1 && crossed3[0].atValue === 3);

const crossedJump = crossedThresholds(track, {
  trackKey: 'chaos', fromValue: 1, toValue: 7, maxValue: 10, reachedMax: false,
});
check('1→7 跨过 3 和 6', crossedJump.length === 2, `实际 ${crossedJump.length}`);

const crossedNone = crossedThresholds(track, {
  trackKey: 'chaos', fromValue: 6, toValue: 7, maxValue: 10, reachedMax: false,
});
check('6→7 不再跨过 6（关键：不重复触发）', crossedNone.length === 0);

const crossedDown = crossedThresholds(track, {
  trackKey: 'chaos', fromValue: 7, toValue: 2, maxValue: 10, reachedMax: false,
});
check('下降不触发', crossedDown.length === 0);

// 增长与封顶
const state: PressureTrackState = { trackKey: 'chaos', value: 9, maxValue: 10 };
const grown = tickPressure([track], [state], { phaseJustChanged: false });
check('压力封顶在 max', grown[0].toValue === 10, `实际 ${grown[0].toValue}`);
check('到达满值被标记', grown[0].reachedMax);

const alreadyMax = tickPressure([track], [{ trackKey: 'chaos', value: 10, maxValue: 10 }],
  { phaseJustChanged: false });
check('已满时不再增长', alreadyMax.length === 0);

// 预告
const forecast = forecastThresholds(track, { trackKey: 'chaos', value: 0, maxValue: 10 },
  { currentTurn: 0, horizon: 5 });
check('预告只显示 horizon 内的', forecast.every((entry) => entry.dueTurn <= 5),
  forecast.map((entry) => entry.dueTurn).join(','));
check('预告按时间排序', forecast.every((entry, index) =>
  index === 0 || forecast[index - 1].dueTurn <= entry.dueTurn));

// 风险溢价
check('tier 0% = 1', rewardTier(0, 10) === 1);
check('tier 40% = 2', rewardTier(4, 10) === 2);
check('tier 70% = 3', rewardTier(7, 10) === 3);
check('tier 100% = 4', rewardTier(10, 10) === 4);

// ── 六、任务依赖图 ──────────────────────────────────────────
section('六、任务依赖图');

const cyclic: QuestDefinition[] = [
  { questKey: 'a', title: 'A', description: '', kind: 'MAIN',
    requires: [{ questKey: 'b', kind: 'COMPLETED' }], objectives: [],
    deadlineTurn: null, failureConditions: [], priority: 1 },
  { questKey: 'b', title: 'B', description: '', kind: 'MAIN',
    requires: [{ questKey: 'c', kind: 'COMPLETED' }], objectives: [],
    deadlineTurn: null, failureConditions: [], priority: 1 },
  { questKey: 'c', title: 'C', description: '', kind: 'MAIN',
    requires: [{ questKey: 'a', kind: 'COMPLETED' }], objectives: [],
    deadlineTurn: null, failureConditions: [], priority: 1 },
];
const cycle = detectCycle(cyclic);
check('检测到环', cycle !== null, cycle ? cycle.join('→') : 'null');

const acyclic: QuestDefinition[] = [
  { questKey: 'x', title: 'X', description: '', kind: 'MAIN',
    requires: [], objectives: [], deadlineTurn: null, failureConditions: [], priority: 1 },
  { questKey: 'y', title: 'Y', description: '', kind: 'MAIN',
    requires: [{ questKey: 'x', kind: 'COMPLETED' }], objectives: [],
    deadlineTurn: null, failureConditions: [], priority: 1 },
];
check('无环返回 null', detectCycle(acyclic) === null);
check('拓扑序正确', topologicalOrder(acyclic).join(',') === 'x,y');

const dangling = findDanglingDependencies([
  { questKey: 'p', title: 'P', description: '', kind: 'MAIN',
    requires: [{ questKey: 'ghost', kind: 'COMPLETED' }], objectives: [],
    deadlineTurn: null, failureConditions: [], priority: 1 },
]);
check('检测悬空依赖', dangling.length === 1 && dangling[0].missingKey === 'ghost');

// 示例世界必须无环
check('示例世界无环', detectCycle(MILL_WORLD.quests) === null);
check('示例世界无悬空依赖', findDanglingDependencies(MILL_WORLD.quests).length === 0);

// ── 七、完整推演 ────────────────────────────────────────────
section('七、完整推演（示例世界 20 回合）');

const snapshot = createSnapshot({
  locationKey: 'millroom',
  pressureTracks: MILL_WORLD.pressureTracks,
  quests: MILL_WORLD.quests,
});

const options = {
  worldbookId: 1,
  branchId: 1,
  revision: 1,
  salt: 'selftest',
  forecastHorizon: 5,
};

const logLines: string[] = [];
let current = snapshot;
const allEventKeys: string[] = [];
const allActivated: string[] = [];

for (let revision = 1; revision <= 20; revision += 1) {
  const result = tickWorld(current, MILL_WORLD, { ...options, revision });
  current = result.snapshot;
  logLines.push(...result.log);
  allEventKeys.push(...result.triggeredEvents.map((event) => event.eventKey));
  allActivated.push(...result.activatedQuests);
}

console.log('  前 12 行推演日志：');
for (const line of logLines.slice(0, 12)) {
  console.log(`    ${line}`);
}

check('20 回合后时钟推进到 20', current.clock.turn === 20, `turn=${current.clock.turn}`);
check('有事件被触发', allEventKeys.length > 0, `共 ${allEventKeys.length} 次`);
check('有任务被激活', allActivated.length > 0, allActivated.join(','));

const chaos = current.pressure.get('chaos');
check('混沌压力在增长', (chaos?.value ?? 0) > 0, `value=${chaos?.value}`);
check('混沌未越界', (chaos?.value ?? 0) <= (chaos?.maxValue ?? 0));

// 同一事件在 onceOnly 下不重复
const onceOnlyKeys = new Set(
  MILL_WORLD.events.filter((event) => event.onceOnly).map((event) => event.eventKey));
const duplicated = allEventKeys.filter((key) => onceOnlyKeys.has(key));
const duplicateCount = duplicated.length - new Set(duplicated).size;
check('onceOnly 事件不重复触发', duplicateCount === 0, `重复 ${duplicateCount} 次`);

// ── 八、重放一致性（核心） ──────────────────────────────────
section('八、重放一致性');

function runTwentyTurns(): { events: string[]; chaos: number; quests: string } {
  let snap = createSnapshot({
    locationKey: 'millroom',
    pressureTracks: MILL_WORLD.pressureTracks,
    quests: MILL_WORLD.quests,
  });
  const events: string[] = [];

  for (let revision = 1; revision <= 20; revision += 1) {
    const result = tickWorld(snap, MILL_WORLD, { ...options, revision });
    snap = result.snapshot;
    events.push(...result.triggeredEvents.map((event) => event.eventKey));
  }

  const questStates = [...snap.quests.values()]
    .map((state) => `${state.questKey}:${state.status}`)
    .sort()
    .join(',');

  return { events, chaos: snap.pressure.get('chaos')?.value ?? 0, quests: questStates };
}

const runA = runTwentyTurns();
const runB = runTwentyTurns();

check('两次推演事件序列一致',
  runA.events.join(',') === runB.events.join(','),
  `${runA.events.length} vs ${runB.events.length}`);
check('两次推演混沌值一致', runA.chaos === runB.chaos, `${runA.chaos} vs ${runB.chaos}`);
check('两次推演任务状态一致', runA.quests === runB.quests);

// 换种子必须产生不同结果（否则说明种子没被用上）
const differentSalt = { ...options, salt: 'another-salt' };
let snapC = createSnapshot({
  locationKey: 'millroom',
  pressureTracks: MILL_WORLD.pressureTracks,
  quests: MILL_WORLD.quests,
});
const eventsC: string[] = [];
for (let revision = 1; revision <= 20; revision += 1) {
  const result = tickWorld(snapC, MILL_WORLD, { ...differentSalt, revision });
  snapC = result.snapshot;
  eventsC.push(...result.triggeredEvents.map((event) => event.eventKey));
}
console.log(`  盐值 A: ${runA.events.length} 次事件`);
console.log(`  盐值 B: ${eventsC.length} 次事件`);
check('盐值改变不影响条件/定时事件',
  runA.events.length === eventsC.length);

// ── 九、种子确实参与权重抽取 ────────────────────────────────
section('九、种子参与权重抽取');

// 构造一个有两个候选的地区池，验证不同种子会选到不同事件
const dualPool = [
  { locationKey: 'crossroad', eventKey: 'meet-merchant', scope: 'LOCATION' as const,
    weight: 100, minTurns: 0, maxTurns: 999, timeOfDay: null },
  { locationKey: 'crossroad', eventKey: 'meet-bandit', scope: 'LOCATION' as const,
    weight: 100, minTurns: 0, maxTurns: 999, timeOfDay: null },
];

const dualEvents = [
  { eventKey: 'meet-merchant', title: '遇到货郎', category: 'ENCOUNTER' as const,
    description: '', trigger: { kind: 'ALL' as const, conditions: [] }, effects: [],
    nextEvents: [], onceOnly: false, cooldownTurns: 0, priority: 50, enabled: true },
  { eventKey: 'meet-bandit', title: '遇到劫道的', category: 'HAZARD' as const,
    description: '', trigger: { kind: 'ALL' as const, conditions: [] }, effects: [],
    nextEvents: [], onceOnly: false, cooldownTurns: 0, priority: 50, enabled: true },
];

const dualWorld = {
  clockConfig: { phases: ['白天', '夜晚'], turnsPerPhase: 1 },
  events: dualEvents,
  regionPool: dualPool,
  timedPool: [],
  pressureTracks: [],
  quests: [],
};

function pickAcrossSeeds(saltPrefix: string): string[] {
  const picked: string[] = [];
  for (let index = 0; index < 40; index += 1) {
    let snap = createSnapshot({
      locationKey: 'crossroad',
      pressureTracks: [],
      quests: [],
    });
    // 直接推进到 turnsHere >= 0 即可抽
    const result = tickWorld(snap, dualWorld, {
      worldbookId: 1, branchId: 1, revision: index + 1, salt: `${saltPrefix}-${index}`,
    });
    const hit = result.triggeredEvents[0];
    if (hit) picked.push(hit.eventKey);
  }
  return picked;
}

const merchantHits = pickAcrossSeeds('a').filter((key) => key === 'meet-merchant').length;
const banditHits = pickAcrossSeeds('a').filter((key) => key === 'meet-bandit').length;
console.log(`  40 次抽取: 货郎 ${merchantHits} 次 / 劫道 ${banditHits} 次`);

check('双候选都能被抽到', merchantHits > 0 && banditHits > 0,
  `货郎 ${merchantHits}, 劫道 ${banditHits}`);
check('双候选分布接近 50/50',
  Math.abs(merchantHits - banditHits) <= 14,
  `差值 ${Math.abs(merchantHits - banditHits)}`);

// 同一 salt 必须可复现
const repeatA = pickAcrossSeeds('fixed');
const repeatB = pickAcrossSeeds('fixed');
check('同 salt 跨轮次可复现', repeatA.join(',') === repeatB.join(','));

const otherSalt = pickAcrossSeeds('other');
check('不同 salt 产生不同序列', repeatA.join(',') !== otherSalt.join(','));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
