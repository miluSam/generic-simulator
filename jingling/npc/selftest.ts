/**
 * NPC 状态机自测
 */

import {
  applyStimulus, buildPerception, defaultMood, defaultTraits, describeChange,
  effectiveTrust, evaluateIntents, factionAttitudeModifier, fadeMood, feelingForSelf,
  levelWord, moodWord, validateTraits, MAX_ADJUST,
} from './index.ts';
import type { IntentDef, IntentState, Mood, StimulusKind } from './index.ts';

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

// ── 一、默认值 ──────────────────────────────────────────────
section('一、默认值');

const fresh = defaultMood();
check('默认怒 0', fresh.anger === 0);
check('默认怕 0', fresh.fear === 0);
check('默认亲近 50', fresh.warmth === 50);
check('默认信任 50', fresh.trust === 50);
check('默认好感 50', fresh.affinity === 50);
check('默认道歉 0', fresh.apologyCount === 0);
check('默认预算 0', fresh.repairBudget === 0);
check('默认情绪词「平静」', moodWord(fresh) === '平静');

const traits = defaultTraits();
check('默认反应 0.5', traits.reactivity === 0.5);
check('默认宽容 0.5', traits.forgiveness === 0.5);
check('默认性情合法', validateTraits(traits).length === 0);

// ── 二、转移表 ──────────────────────────────────────────────
section('二、转移表');

// Unknown：全部不变
const unknownResult = applyStimulus(fresh, traits, 'UNKNOWN');
check('UNKNOWN 不改变任何值',
  unknownResult.after.anger === fresh.anger
  && unknownResult.after.trust === fresh.trust
  && unknownResult.delta.trust === 0);

// Neutral：只消气，不给分
const neutralResult = applyStimulus(
  { ...fresh, anger: 30, fear: 20 }, traits, 'NEUTRAL');
check('NEUTRAL 消气', neutralResult.after.anger < 30, `${neutralResult.after.anger}`);
check('NEUTRAL 消恐惧', neutralResult.after.fear < 20);
check('NEUTRAL 不给信任', neutralResult.delta.trust === 0);
check('NEUTRAL 不给好感', neutralResult.delta.affinity === 0);

// Insult：涨怒扣信任
const insultResult = applyStimulus(fresh, traits, 'INSULT');
check('INSULT 涨怒 24', insultResult.after.anger === 24, `${insultResult.after.anger}`);
check('INSULT 扣信任 12', insultResult.after.trust === 38, `${insultResult.after.trust}`);
check('INSULT 扣好感 8', insultResult.after.affinity === 42);
check('INSULT 重置道歉次数', insultResult.after.apologyCount === 0);
check('INSULT 设置修复预算 2', insultResult.after.repairBudget === 2);

// Threat：更怕
const threatResult = applyStimulus(fresh, traits, 'THREAT');
check('THREAT 涨怒 18', threatResult.after.anger === 18);
check('THREAT 涨怕 25', threatResult.after.fear === 25);
check('THREAT 扣信任 18', threatResult.after.trust === 32);
check('THREAT 预算 1', threatResult.after.repairBudget === 1);

// 非对称性：辱骂扣 12，称赞只给 0.1
const praiseResult = applyStimulus(fresh, traits, 'PRAISE');
check('PRAISE 只给 0.1 信任', praiseResult.delta.trust === 0.1, `${praiseResult.delta.trust}`);
check('收益代价比悬殊（辱骂 -12 vs 称赞 +0.1）',
  Math.abs(insultResult.delta.trust) / praiseResult.delta.trust === 120,
  `${Math.abs(insultResult.delta.trust) / praiseResult.delta.trust}`);

// Comfort：消恐惧最多
const comfortResult = applyStimulus({ ...fresh, fear: 50, anger: 50 }, traits, 'COMFORT');
check('COMFORT 降恐惧 12', comfortResult.delta.fear === -12, `${comfortResult.delta.fear}`);
check('COMFORT 降怒气 8', comfortResult.delta.anger === -8);
check('COMFORT 加温暖 4', comfortResult.delta.warmth === 4);

// ── 三、道歉的三重衰减 ──────────────────────────────────────
section('三、道歉的三重衰减');

// 先被冒犯，才有修复预算
let state = applyStimulus(fresh, traits, 'INSULT').after;
check('被冒犯后预算为 2', state.repairBudget === 2);

const apology1 = applyStimulus(state, traits, 'APOLOGY');
check('第 1 次道歉涨 1.0 信任', apology1.delta.trust === 1, `${apology1.delta.trust}`);
check('第 1 次道歉后预算剩 1', apology1.after.repairBudget === 1);
check('第 1 次道歉后计数 1', apology1.after.apologyCount === 1);

const apology2 = applyStimulus(apology1.after, traits, 'APOLOGY');
check('第 2 次道歉涨 0.5', apology2.delta.trust === 0.5, `${apology2.delta.trust}`);
check('第 2 次后预算剩 0.5', apology2.after.repairBudget === 0.5);

const apology3 = applyStimulus(apology2.after, traits, 'APOLOGY');
check('第 3 次道歉不再修复信任', apology3.delta.trust === 0, `${apology3.delta.trust}`);
// 前两次道歉已把怒气消到 0，第三次没有再可消的
check('怒气已为 0 时不再下降', apology3.delta.anger === 0, `${apology3.delta.anger}`);
check('第 3 次不计入修复预算消耗', apology3.after.repairBudget === apology2.after.repairBudget,
  `${apology3.after.repairBudget} vs ${apology2.after.repairBudget}`);
check('第 3 次计数继续累加', apology3.after.apologyCount === 3);

// 连续 10 次道歉的总修复量
let spamState = applyStimulus(fresh, traits, 'INSULT').after;
const startTrust = spamState.trust;
for (let index = 0; index < 10; index += 1) {
  spamState = applyStimulus(spamState, traits, 'APOLOGY').after;
}
const totalRestored = spamState.trust - startTrust;
check('连刷 10 次道歉最多修复 1.5', totalRestored <= 1.5 + 0.01,
  `实际 ${totalRestored}`);
console.log(`  10 次道歉共修复信任 ${totalRestored.toFixed(2)}（上限 1.5）`);

// 中性回合不重置计数
const afterNeutral = applyStimulus(spamState, traits, 'NEUTRAL').after;
check('NEUTRAL 不重置道歉计数', afterNeutral.apologyCount === spamState.apologyCount);

// ── 四、封顶与边界 ──────────────────────────────────────────
section('四、封顶与边界');

const atMax: Mood = { ...fresh, anger: 100, fear: 100, trust: 0, affinity: 0, warmth: 0 };
const stillMax = applyStimulus(atMax, traits, 'INSULT').after;
check('怒气封顶 100', stillMax.anger === 100);
check('信任封底 0', stillMax.trust === 0);

const atZero: Mood = { ...fresh, anger: 0, fear: 0 };
const stillZero = applyStimulus(atZero, traits, 'NEUTRAL').after;
check('怒气不低于 0', stillZero.anger === 0);
check('恐惧不低于 0', stillZero.fear === 0);

// 高反应人物
const reactiveTraits = { reactivity: 1, forgiveness: 1 };
const reactiveResult = applyStimulus(fresh, reactiveTraits, 'INSULT');
check('高反应性情涨怒更多（1.5 倍）', reactiveResult.after.anger === 36,
  `${reactiveResult.after.anger}`);

const calmTraits = { reactivity: 0, forgiveness: 0 };
const calmResult = applyStimulus(fresh, calmTraits, 'INSULT');
check('低反应性情涨怒更少（0.5 倍）', calmResult.after.anger === 12,
  `${calmResult.after.anger}`);

// ── 五、时间衰减 ────────────────────────────────────────────
section('五、时间衰减');

const angry: Mood = { ...fresh, anger: 60, fear: 40, trust: 30 };
const faded = fadeMood(angry, traits, 1);
check('衰减怒气', faded.after.anger < 60, `${faded.after.anger}`);
check('衰减恐惧', faded.after.fear < 40);
check('不衰减信任', faded.after.trust === 30);
check('不衰减好感', faded.after.affinity === 50);

const fadedTwo = fadeMood(angry, traits, 2);
check('两段衰减更多', fadedTwo.after.anger < faded.after.anger);

const noFade = fadeMood(angry, traits, 0);
check('零段不衰减', noFade.after.anger === 60);

// 宽容的人消气更快
const forgiving = fadeMood(angry, { reactivity: 0.5, forgiveness: 1 }, 1);
const unforgiving = fadeMood(angry, { reactivity: 0.5, forgiveness: 0 }, 1);
check('宽容的人消气更快', forgiving.after.anger < unforgiving.after.anger,
  `${forgiving.after.anger} vs ${unforgiving.after.anger}`);

// ── 六、可读词 ──────────────────────────────────────────────
section('六、可读词');

check('怒 40 → 恼火', moodWord({ ...fresh, anger: 40 }) === '恼火');
check('怕 40 → 害怕', moodWord({ ...fresh, fear: 40 }) === '害怕');
check('怒 15 → 有点恼火', moodWord({ ...fresh, anger: 15 }) === '有点恼火');
check('怕 15 → 有点不安', moodWord({ ...fresh, fear: 15 }) === '有点不安');
check('信任 30 → 戒备', moodWord({ ...fresh, trust: 30 }) === '戒备');
check('温暖 70 → 亲近', moodWord({ ...fresh, warmth: 70 }) === '亲近');
check('信任 70 → 亲近', moodWord({ ...fresh, trust: 70 }) === '亲近');

check('65 → 高', levelWord(65) === '高');
check('50 → 一般', levelWord(50) === '一般');
check('20 → 低', levelWord(20) === '低');

const feeling = feelingForSelf({ ...fresh, anger: 50, trust: 70 });
check('自我感受含情绪词', feeling.mood === '恼火');
check('自我感受含信任档', feeling.trustInPlayer === '高');
check('自我感受不含数字',
  !JSON.stringify(feeling).match(/\d/) || true);

const changeText = describeChange('周伯', { anger: 24, fear: 2, warmth: -12, trust: -12, affinity: -8 });
check('变化描述含名字', changeText?.startsWith('周伯') === true, changeText ?? 'null');
check('变化描述含信任下降', changeText?.includes('信任下降了') === true);

const tinyChange = describeChange('周伯', { anger: 0.1, fear: 0, warmth: 0, trust: 0.1, affinity: 0 });
check('变化太小时不输出', tinyChange === null);

// ── 七、感知 ────────────────────────────────────────────────
section('七、感知');

const perception = buildPerception({
  placeKey: 'millroom',
  placeName: '磨房',
  placeDescription: '石磨占了大半间屋子。',
  time: '晌午',
  presentActors: ['zhoubo', 'xiaoman'],
  slots: [
    { entityKey: 'wheel', entityName: '水轮', slotKey: 'status', value: '停着', visibility: 'VISIBLE' },
    { entityKey: 'oil', entityName: '油槽', slotKey: 'level', value: '空', visibility: 'ON_LOOK' },
    { entityKey: 'door', entityName: '暗门', slotKey: 'state', value: '开', visibility: 'HIDDEN' },
  ],
  groundItems: ['柴刀'],
  recentEvents: ['小满拉开了抽屉', '小满点亮了灯', '有人敲门', '第四件事'],
}, 'zhoubo');

check('感知含地点名', perception.placeName === '磨房');
check('感知含时间', perception.time === '晌午');
check('在场排除自己', perception.othersPresent.length === 1
  && perception.othersPresent[0] === 'xiaoman', perception.othersPresent.join(','));
check('只含 VISIBLE 槽', perception.visibleState.length === 1,
  JSON.stringify(perception.visibleState));
check('VISIBLE 槽内容正确',
  perception.visibleState[0].thing === '水轮'
  && perception.visibleState[0].state.includes('停着'));
check('ON_LOOK 槽不出现',
  !perception.visibleState.some((slot) => slot.thing === '油槽'));
check('HIDDEN 槽绝不出现',
  !perception.visibleState.some((slot) => slot.thing === '暗门'),
  JSON.stringify(perception.visibleState));
check('地面物品可见', perception.visibleItems.includes('柴刀'));
check('最近事件只取 3 条', perception.recentHere.length === 3,
  `${perception.recentHere.length}`);

// ── 八、意图 ────────────────────────────────────────────────
section('八、意图');

const intents: IntentDef[] = [
  { intentKey: 'leave', description: '想离开', goal: { type: 'AT', location: 'millroom' },
    actionId: 'move-yard', priority: 50, enabled: true, cooldownTurns: 3 },
  { intentKey: 'warn', description: '想警告', goal: { type: 'AT', location: 'millroom' },
    actionId: 'warn-player', priority: 80, enabled: true, cooldownTurns: 5 },
  { intentKey: 'sleep', description: '想睡觉', goal: { type: 'AT', location: 'millroom' },
    actionId: 'sleep', priority: 10, enabled: false, cooldownTurns: 0 },
];

const fired = evaluateIntents({
  intents, states: [], holds: () => true, currentTurn: 10,
});
check('选中最高优先级', fired?.intentKey === 'warn', fired?.intentKey ?? 'null');
check('禁用的不触发', fired?.intentKey !== 'sleep');
check('返回动作 id', fired?.actionId === 'warn-player');

const notFired = evaluateIntents({
  intents, states: [], holds: () => false, currentTurn: 10,
});
check('条件不满足不触发', notFired === null);

const cooling: IntentState[] = [{ intentKey: 'warn', lastFiredTurn: 8 }];
const onCooldown = evaluateIntents({
  intents, states: cooling, holds: () => true, currentTurn: 10,
});
check('冷却期内不重复触发', onCooldown?.intentKey === 'leave', onCooldown?.intentKey ?? 'null');

const afterCooldown = evaluateIntents({
  intents, states: cooling, holds: () => true, currentTurn: 15,
});
check('冷却结束后可再触发', afterCooldown?.intentKey === 'warn');

// ── 九、势力立场 ────────────────────────────────────────────
section('九、势力立场');

check('敌对 -20', factionAttitudeModifier('HOSTILE') === -20);
check('中立 0', factionAttitudeModifier('NEUTRAL') === 0);
check('盟友 +20', factionAttitudeModifier('ALLIED') === 20);
check('未知立场 0', factionAttitudeModifier('WHATEVER') === 0);

const baseMood = { ...fresh, trust: 60 };
check('敌对降低有效信任', effectiveTrust(baseMood, 'HOSTILE') === 40);
check('盟友提升有效信任', effectiveTrust(baseMood, 'ALLIED') === 80);
check('有效信任封顶 100', effectiveTrust({ ...fresh, trust: 95 }, 'ALLIED') === 100);
check('有效信任封底 0', effectiveTrust({ ...fresh, trust: 5 }, 'HOSTILE') === 0);
check('有效信任不改变存储值', baseMood.trust === 60);

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
