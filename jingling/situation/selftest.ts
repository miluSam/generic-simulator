/**
 * 世界局势自测
 */

import {
  becomesRumor, canHearRumor, describeReputation, describeStance, DISTORTION_CHANCE,
  effectiveReputation, reputationTier, shiftStance, situationBool, situationInt,
  situationText, spreadRumor, stanceModifier, validateFaction, validateReputation,
  validateRumor, validateSituation, validateVariants, MAX_DISTORTION, REPUTATION_WEIGHTS,
} from './index.ts';
import type { Faction, Rumor, RumorVariant, Situation } from './index.ts';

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

// ── 一、世界变量 ────────────────────────────────────────────
section('一、世界变量');

const situations: Situation[] = [
  { situationKey: 'season', valueType: 'TEXT', valueText: '秋', intValue: null },
  { situationKey: 'rumorIntensity', valueType: 'INT', valueText: '', intValue: 3 },
  { situationKey: 'warStatus', valueType: 'BOOL', valueText: '', intValue: 0 },
];

check('取文本值', situationText(situations, 'season') === '秋');
check('取整数值', situationInt(situations, 'rumorIntensity') === 3);
check('取布尔值', situationBool(situations, 'warStatus') === false);
check('不存在的返回 null', situationText(situations, 'nope') === null);
check('类型不符返回 null', situationText(situations, 'rumorIntensity') === null);

check('TEXT 无 intValue 合法', validateSituation(situations[0]).length === 0);
check('INT 缺 intValue 被发现', validateSituation({
  situationKey: 'x', valueType: 'INT', valueText: '', intValue: null,
}).length > 0);
check('BOOL 非 0/1 被发现', validateSituation({
  situationKey: 'x', valueType: 'BOOL', valueText: '', intValue: 5,
}).length > 0);
check('空变量名被发现', validateSituation({
  situationKey: '  ', valueType: 'TEXT', valueText: 'a', intValue: null,
}).length > 0);

// ── 二、势力立场 ────────────────────────────────────────────
section('二、势力立场');

check('中立 +1 → 友好', shiftStance('NEUTRAL', 1) === 'FRIENDLY');
check('中立 -1 → 冷淡', shiftStance('NEUTRAL', -1) === 'UNFRIENDLY');
check('敌对 -1 保持敌对', shiftStance('HOSTILE', -1) === 'HOSTILE');
check('同盟 +1 保持同盟', shiftStance('ALLIED', 1) === 'ALLIED');

// 关键：不能跨档跳变
check('敌对 +5 只到冷淡（不跨档）', shiftStance('HOSTILE', 5) === 'UNFRIENDLY',
  shiftStance('HOSTILE', 5));
check('同盟 -9 只到友好（不跨档）', shiftStance('ALLIED', -9) === 'FRIENDLY',
  shiftStance('ALLIED', -9));
check('delta 为 0 不变', shiftStance('NEUTRAL', 0) === 'NEUTRAL');

check('敌对 -20', stanceModifier('HOSTILE') === -20);
check('中立 0', stanceModifier('NEUTRAL') === 0);
check('同盟 +20', stanceModifier('ALLIED') === 20);
check('立场可读', describeStance('UNFRIENDLY') === '冷淡');

const faction: Faction = {
  factionKey: 'guard', name: '镇上的守卫', description: '',
  stance: 'NEUTRAL', influence: 60, wealth: 40,
};
check('正常势力无问题', validateFaction(faction).length === 0);
check('影响力越界被发现', validateFaction({ ...faction, influence: 150 }).length > 0);
check('财富越界被发现', validateFaction({ ...faction, wealth: -1 }).length > 0);

// ── 三、声望 ────────────────────────────────────────────────
section('三、声望');

check('权重和为 1',
  Math.abs(REPUTATION_WEIGHTS.global + REPUTATION_WEIGHTS.faction + REPUTATION_WEIGHTS.location - 1) < 1e-9);

check('只有全局', effectiveReputation({ global: 100 }) === 50);
check('三层全满', effectiveReputation({ global: 100, faction: 100, location: 100 }) === 100);
check('三层全负', effectiveReputation({ global: -100, faction: -100, location: -100 }) === -100);
check('混合计算', (() => {
  // 50*0.5 + 20*0.3 + (-10)*0.2 = 25 + 6 - 2 = 29
  const result = effectiveReputation({ global: 50, faction: 20, location: -10 });
  return result === 29;
})(), `${effectiveReputation({ global: 50, faction: 20, location: -10 })}`);

check('极好',
  reputationTier(80) === 'REVERED');
check('偏好', reputationTier(30) === 'LIKED');
check('中性', reputationTier(0) === 'NEUTRAL');
check('偏差', reputationTier(-30) === 'DISLIKED');
check('极差', reputationTier(-80) === 'HATED');
check('声望可读', describeReputation('REVERED') === '被当成自己人');

check('正常声望无问题',
  validateReputation({ scopeType: 'GLOBAL', scope: 'GLOBAL', value: 0 }).length === 0);
check('越界被发现',
  validateReputation({ scopeType: 'GLOBAL', scope: 'GLOBAL', value: 200 }).length > 0);
check('GLOBAL 用错 scope 被发现',
  validateReputation({ scopeType: 'GLOBAL', scope: 'village', value: 0 }).length > 0);
check('FACTION 空 scope 被发现',
  validateReputation({ scopeType: 'FACTION', scope: '', value: 0 }).length > 0);

// ── 四、传闻 ────────────────────────────────────────────────
section('四、传闻');

const baseRumor: Rumor = {
  rumorKey: 'mill-ghost', content: '磨房里闹鬼',
  sourceFactKey: null, distortion: 0, isTrue: false,
  createdRevision: 1, spreadCount: 0,
};

const variants: RumorVariant[] = [
  { rumorKey: 'mill-ghost', distortion: 1, content: '磨房那边有动静' },
  { rumorKey: 'mill-ghost', distortion: 2, content: '听说磨房不太平' },
  { rumorKey: 'mill-ghost', distortion: 3, content: '磨房出过事' },
  { rumorKey: 'mill-ghost', distortion: 4, content: '磨房害过人' },
  { rumorKey: 'mill-ghost', distortion: 5, content: '磨房烧了' },
];

// 不失真
const notDistorted = spreadRumor({ rumor: baseRumor, variants, roll: 0.9 });
check('高 roll 不失真', notDistorted.distortion === 0);
check('传播次数 +1', notDistorted.spreadCount === 1);
check('内容不变', notDistorted.content === '磨房里闹鬼');

// 失真
const distorted = spreadRumor({ rumor: baseRumor, variants, roll: 0.1 });
check('低 roll 失真', distorted.distortion === 1, `${distorted.distortion}`);
check('用变体内容', distorted.content === '磨房那边有动静', distorted.content);
check('传播次数 +1', distorted.spreadCount === 1);

// 连续失真到上限
let current = baseRumor;
for (let index = 0; index < 10; index += 1) {
  current = spreadRumor({ rumor: current, variants, roll: 0.1 });
}
check('失真到上限就停', current.distortion === MAX_DISTORTION, `${current.distortion}`);
check('最终内容是最重变体', current.content === '磨房烧了', current.content);
check('传播次数累加', current.spreadCount === 10);

// 关键：失真不改 sourceFactKey
check('失真不改事实来源', current.sourceFactKey === baseRumor.sourceFactKey);
check('失真不改真假标记', current.isTrue === baseRumor.isTrue);

check('失真概率为 0.3', DISTORTION_CHANCE === 0.3);

check('正常传闻无问题', validateRumor(baseRumor).length === 0);
check('空内容被发现', validateRumor({ ...baseRumor, content: ' ' }).length > 0);
check('失真度越界被发现', validateRumor({ ...baseRumor, distortion: 9 }).length > 0);

check('变体从 1 连续合法', validateVariants(variants).length === 0,
  validateVariants(variants).join('; '));
check('变体跳号被发现', validateVariants([
  { rumorKey: 'x', distortion: 1, content: 'a' },
  { rumorKey: 'x', distortion: 3, content: 'c' },
]).length > 0, validateVariants([
  { rumorKey: 'x', distortion: 1, content: 'a' },
  { rumorKey: 'x', distortion: 3, content: 'c' },
]).join('; '));
check('变体从 2 开始被发现', validateVariants([
  { rumorKey: 'x', distortion: 2, content: 'b' },
]).length > 0);

// ── 五、传闻的产生与传播 ────────────────────────────────────
section('五、传闻的产生与传播');

check('显眼且有目击者 → 成传闻', becomesRumor({ notable: true, witnessCount: 2 }));
check('显眼但无人看到 → 不成传闻', !becomesRumor({ notable: true, witnessCount: 0 }));
check('不显眼 → 不成传闻', !becomesRumor({ notable: false, witnessCount: 3 }));

check('同地点可听闻', canHearRumor({ rumorLocation: 'village', listenerLocation: 'village' }));
check('不同地点不可闻', !canHearRumor({ rumorLocation: 'village', listenerLocation: 'forest' }));

// ── 六、快照隔离 ────────────────────────────────────────────
section('六、不可变性');

const original: Rumor = { ...baseRumor };
spreadRumor({ rumor: original, variants, roll: 0.1 });
check('传播不修改原对象', original.distortion === 0 && original.spreadCount === 0);

const originalFaction = { ...faction };
shiftStance(originalFaction.stance, 1);
check('移动立场不修改原对象', originalFaction.stance === 'NEUTRAL');

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
