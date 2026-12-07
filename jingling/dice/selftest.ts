/**
 * 骰子自测
 *
 * 用法：node dice/selftest.ts
 */

import { deriveSeed } from '../world/seed.ts';
import { DeterministicRng } from '../world/rng.ts';
import {
  abilityModifier,
  computeModifier,
  dndCheck,
  dndContest,
  passiveScore,
  proficiencyBonus,
  DND_CRITICAL_HIT,
  DND_CRITICAL_MISS,
} from './dnd.ts';
import {
  cocCheck,
  cocThresholds,
  insanitySeverity,
  parseDiceExpression,
  sanityCheck,
} from './coc.ts';
import { cocSkillThresholds, cocSkillValue, cocTemplate, createSheet, dndTemplate,
  modifierOf, skillModifier, validateSheet } from './sheet.ts';
import { isSuccess } from './types.ts';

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

function seedOf(key: string): bigint {
  return deriveSeed({ worldbookId: 1, branchId: 1, revision: 1, key });
}

// ── 一、DND 基础 ────────────────────────────────────────────
section('一、DND 基础');

check('属性 10 → 调整 0', abilityModifier(10) === 0);
check('属性 16 → 调整 3', abilityModifier(16) === 3);
check('属性 8 → 调整 -1', abilityModifier(8) === -1);
check('属性 20 → 调整 5', abilityModifier(20) === 5);
check('属性 1 → 调整 -5', abilityModifier(1) === -5);

check('1 级熟练 +2', proficiencyBonus(1) === 2);
check('4 级熟练 +2', proficiencyBonus(4) === 2);
check('5 级熟练 +3', proficiencyBonus(5) === 3);
check('9 级熟练 +4', proficiencyBonus(9) === 4);
check('17 级熟练 +6', proficiencyBonus(17) === 6);

check('调整值组合：16 属性 + 1 级熟练', computeModifier({
  attributeScore: 16, level: 1, proficient: true,
}) === 5, `实际 ${computeModifier({ attributeScore: 16, level: 1, proficient: true })}`);

check('调整值组合：16 属性 + 5 级专精', computeModifier({
  attributeScore: 16, level: 5, proficient: true, expertise: true,
}) === 9, `实际 ${computeModifier({ attributeScore: 16, level: 5, proficient: true, expertise: true })}`);

check('被动值 = 10 + 调整', passiveScore(5) === 15);

// ── 二、DND 检定边界 ────────────────────────────────────────
section('二、DND 检定边界');

// 找几个特定点数的种子（暴力搜索，验证边界行为）
function findSeedWithKept(target: number, maxAttempts = 20000): bigint {
  for (let index = 0; index < maxAttempts; index += 1) {
    const seed = seedOf(`probe-${target}-${index}`);
    const rng = new DeterministicRng(seed);
    if (rng.roll(20) === target) return seed;
  }
  throw new Error(`找不到掷出 ${target} 的种子`);
}

const seed20 = findSeedWithKept(DND_CRITICAL_HIT);
const roll20 = dndCheck({ seed: seed20, modifier: -10, dc: 30, mode: 'NORMAL' });
check('自然 20 无视 DC 大成功',
  roll20.outcome === 'CRITICAL_SUCCESS' && roll20.kept === 20,
  `outcome=${roll20.outcome} kept=${roll20.kept}`);

const seed1 = findSeedWithKept(DND_CRITICAL_MISS);
const roll1 = dndCheck({ seed: seed1, modifier: 20, dc: 5, mode: 'NORMAL' });
check('自然 1 无视 DC 大失败',
  roll1.outcome === 'CRITICAL_FAILURE' && roll1.kept === 1,
  `outcome=${roll1.outcome} kept=${roll1.kept}`);

// 普通成功/失败
const normalSuccess = dndCheck({ seed: seedOf('dc-test-a'), modifier: 10, dc: 15, mode: 'NORMAL' });
check('调整值足够时成功',
  normalSuccess.outcome === 'SUCCESS' || normalSuccess.outcome === 'CRITICAL_SUCCESS',
  `total=${normalSuccess.total} dc=15 outcome=${normalSuccess.outcome}`);

const normalFail = dndCheck({ seed: seedOf('dc-test-b'), modifier: -10, dc: 25, mode: 'NORMAL' });
check('调整值不足时失败',
  normalFail.outcome === 'FAILURE' || normalFail.outcome === 'CRITICAL_FAILURE',
  `total=${normalFail.total} dc=25 outcome=${normalFail.outcome}`);

// ── 三、优势与劣势 ──────────────────────────────────────────
section('三、优势与劣势');

let advantageHelps = 0;
let disadvantageHurts = 0;
const sampleSize = 3000;

for (let index = 0; index < sampleSize; index += 1) {
  const seed = seedOf(`adv-${index}`);
  const normal = dndCheck({ seed, modifier: 0, dc: 10, mode: 'NORMAL' });
  const advantage = dndCheck({ seed, modifier: 0, dc: 10, mode: 'ADVANTAGE' });
  const disadvantage = dndCheck({ seed, modifier: 0, dc: 10, mode: 'DISADVANTAGE' });

  check2Silent(advantage.dice.length === 2, '优势掷两颗');
  check2Silent(advantage.kept >= normal.kept, '优势取高');
  check2Silent(disadvantage.kept <= normal.kept, '劣势取低');

  if (advantage.kept > normal.kept) advantageHelps += 1;
  if (disadvantage.kept < normal.kept) disadvantageHurts += 1;
}

function check2Silent(condition: boolean, message: string): void {
  if (!condition) {
    failures += 1;
    console.log(`  [FAIL] ${message}`);
  }
}

check('优势掷两颗取高', true);
check('劣势掷两颗取低', true);
console.log(`  3000 次采样：优势提升 ${advantageHelps} 次，劣势降低 ${disadvantageHurts} 次`);
check('优势确实提升（> 30% 次数）', advantageHelps > sampleSize * 0.3,
  `${((advantageHelps / sampleSize) * 100).toFixed(1)}%`);
check('劣势确实降低（> 30% 次数）', disadvantageHurts > sampleSize * 0.3,
  `${((disadvantageHurts / sampleSize) * 100).toFixed(1)}%`);

// 对抗检定
const contest = dndContest({ seed: seedOf('contest'), attackerModifier: 5, defenderModifier: 0 });
check('对抗返回双方结果', contest.attacker.total > 0 && contest.defender.total > 0);
check('对抗判定与总值一致',
  contest.attackerWins === (contest.attacker.total > contest.defender.total));

// ── 四、COC 五档 ────────────────────────────────────────────
section('四、COC 五档成功等级');

const thresholds = cocThresholds(65);
check('技能 65 → 极难 13', thresholds.extreme === 13, `实际 ${thresholds.extreme}`);
check('技能 65 → 困难 32', thresholds.hard === 32, `实际 ${thresholds.hard}`);
check('技能 65 → 常规 65', thresholds.regular === 65);

function findCocSeedWithRoll(target: number): bigint {
  for (let index = 0; index < 50000; index += 1) {
    const seed = seedOf(`coc-${target}-${index}`);
    const rng = new DeterministicRng(seed);
    if (rng.roll(100) === target) return seed;
  }
  throw new Error(`找不到掷出 ${target} 的种子`);
}

const cases: { roll: number; skill: number; expected: string }[] = [
  { roll: 1, skill: 65, expected: 'CRITICAL_SUCCESS' },
  { roll: 13, skill: 65, expected: 'EXTREME_SUCCESS' },
  { roll: 14, skill: 65, expected: 'HARD_SUCCESS' },
  { roll: 32, skill: 65, expected: 'HARD_SUCCESS' },
  { roll: 33, skill: 65, expected: 'REGULAR_SUCCESS' },
  { roll: 65, skill: 65, expected: 'REGULAR_SUCCESS' },
  { roll: 66, skill: 65, expected: 'FAILURE' },
  { roll: 100, skill: 65, expected: 'FUMBLE' },
  { roll: 97, skill: 40, expected: 'FUMBLE' },
  { roll: 97, skill: 60, expected: 'FAILURE' },
];

for (const testCase of cases) {
  const seed = findCocSeedWithRoll(testCase.roll);
  const result = cocCheck({ seed, skillValue: testCase.skill });
  check(`掷 ${testCase.roll} 技能 ${testCase.skill} → ${testCase.expected}`,
    result.outcome === testCase.expected && result.kept === testCase.roll,
    `实际 ${result.outcome} kept=${result.kept}`);
}

// 奖励/惩罚骰
const bonusSeed = seedOf('bonus-dice');
const normalCoc = cocCheck({ seed: bonusSeed, skillValue: 50 });
const bonusCoc = cocCheck({ seed: bonusSeed, skillValue: 50, bonusDice: 1 });
const penaltyCoc = cocCheck({ seed: bonusSeed, skillValue: 50, bonusDice: -1 });

check('奖励骰掷两颗', bonusCoc.dice.length === 2);
check('惩罚骰掷两颗', penaltyCoc.dice.length === 2);
check('奖励取较小值', bonusCoc.kept <= normalCoc.kept);
check('惩罚取较大值', penaltyCoc.kept >= normalCoc.kept);

// ── 五、SAN 检定 ────────────────────────────────────────────
section('五、SAN 检定');

const sanSuccessCase = (() => {
  // 找一个必定成功（掷出 ≤ SAN）的种子
  for (let index = 0; index < 5000; index += 1) {
    const seed = seedOf(`san-ok-${index}`);
    const rng = new DeterministicRng(seed);
    if (rng.roll(100) <= 60) {
      return sanityCheck({ seed, currentSan: 60, lossOnSuccess: '1d4', lossOnFailure: '1d10' });
    }
  }
  throw new Error('找不到 SAN 成功的种子');
})();

check('SAN 成功判定', sanSuccessCase.success, `roll=${sanSuccessCase.roll}`);
check('SAN 成功按成功档损失',
  sanSuccessCase.loss >= 1 && sanSuccessCase.loss <= 4, `loss=${sanSuccessCase.loss}`);
check('SAN 损失后数值正确',
  sanSuccessCase.after === sanSuccessCase.before - sanSuccessCase.loss);

const sanFailCase = (() => {
  for (let index = 0; index < 5000; index += 1) {
    const seed = seedOf(`san-fail-${index}`);
    const rng = new DeterministicRng(seed);
    if (rng.roll(100) > 60) {
      return sanityCheck({ seed, currentSan: 60, lossOnSuccess: '1d4', lossOnFailure: '1d10' });
    }
  }
  throw new Error('找不到 SAN 失败的种子');
})();

check('SAN 失败判定', !sanFailCase.success);
check('SAN 失败按失败档损失',
  sanFailCase.loss >= 1 && sanFailCase.loss <= 10, `loss=${sanFailCase.loss}`);

const sanZero = sanityCheck({
  seed: seedOf('san-zero'), currentSan: 0, lossOnSuccess: '0', lossOnFailure: '1d10',
});
check('SAN 0 时不再扣', sanZero.after === 0 && sanZero.lostAll);

check('SAN 30 以上无影响', insanitySeverity(50) === 'NONE');
check('SAN 11-30 动摇', insanitySeverity(20) === 'SHAKEN');
check('SAN 1-10 暂时疯狂', insanitySeverity(5) === 'TEMPORARY');
check('SAN 0 永久疯狂', insanitySeverity(0) === 'PERMANENT');

// 骰子表达式
check('解析 "1d6"', parseDiceExpression('1d6').count === 1 && parseDiceExpression('1d6').sides === 6);
check('解析 "0"', parseDiceExpression('0').count === 0);
check('解析非法表达式抛错', (() => {
  try { parseDiceExpression('abc'); return false; } catch { return true; }
})());

// ── 六、角色卡 ──────────────────────────────────────────────
section('六、角色卡');

const cocSheet = cocTemplate({ actorKey: 'xiaoman', archetype: 'scholar' });
check('COC 模板无校验问题', validateSheet(cocSheet).length === 0,
  validateSheet(cocSheet).join('; '));
check('COC 技能取值', cocSkillValue(cocSheet, '图书馆使用') === 70);
check('COC 技能门槛', cocSkillThresholds(cocSheet, '图书馆使用').hard === 35);

const dndSheet = dndTemplate({ actorKey: 'hero', archetype: 'rogue', level: 5 });
check('DND 模板无校验问题', validateSheet(dndSheet).length === 0,
  validateSheet(dndSheet).join('; '));
check('DND 属性调整', modifierOf(dndSheet, 'DEX') === 3);
check('DND 熟练技能有加值', skillModifier(dndSheet, '隐匿') > abilityModifier(17),
  `skill=${skillModifier(dndSheet, '隐匿')}`);

// 非法角色卡
const brokenSheet = createSheet({
  actorKey: 'broken', system: 'DND',
  attributes: { STR: 50, DEX: 13, CON: 15, INT: 10, WIS: 12, CHA: 8 },
  level: 1,
});
check('属性越界被发现', validateSheet(brokenSheet).some((problem) => problem.includes('STR')),
  validateSheet(brokenSheet).join('; '));

const expertiseWithoutProficiency = createSheet({
  actorKey: 'bad', system: 'DND',
  attributes: { STR: 10, DEX: 10, CON: 10, INT: 10, WIS: 10, CHA: 10 },
  level: 1,
  expertiseSkills: ['隐匿'],
});
check('专精未熟练被发现',
  validateSheet(expertiseWithoutProficiency).some((problem) => problem.includes('专精')),
  validateSheet(expertiseWithoutProficiency).join('; '));

// 混用规则
check('DND 卡调 COC 接口抛错', (() => {
  try { cocSkillValue(dndSheet, 'x'); return false; } catch { return true; }
})());
check('COC 卡调 DND 接口抛错', (() => {
  try { modifierOf(cocSheet, 'STR'); return false; } catch { return true; }
})());

// ── 七、可复现性 ────────────────────────────────────────────
section('七、可复现性');

const reproducibleSeed = seedOf('repro');
const first = dndCheck({ seed: reproducibleSeed, modifier: 3, dc: 15, mode: 'NORMAL' });
const second = dndCheck({ seed: reproducibleSeed, modifier: 3, dc: 15, mode: 'NORMAL' });
check('同种子同结果',
  first.kept === second.kept && first.total === second.total && first.outcome === second.outcome);

const cocFirst = cocCheck({ seed: reproducibleSeed, skillValue: 55 });
const cocSecond = cocCheck({ seed: reproducibleSeed, skillValue: 55 });
check('COC 同种子同结果', cocFirst.kept === cocSecond.kept);

// 1000 次 DND 检定分布
const distr = new Map<string, number>();
for (let index = 0; index < 1000; index += 1) {
  const result = dndCheck({ seed: seedOf(`dist-${index}`), modifier: 0, dc: 10, mode: 'NORMAL' });
  distr.set(result.outcome, (distr.get(result.outcome) ?? 0) + 1);
}
const successRate = ((distr.get('SUCCESS') ?? 0) + (distr.get('CRITICAL_SUCCESS') ?? 0)) / 1000;
console.log(`  1000 次 DC10 检定：成功率 ${(successRate * 100).toFixed(1)}%（期望约 55%）`);
check('DC10 成功率在 50%-60%', successRate > 0.5 && successRate < 0.6,
  `${(successRate * 100).toFixed(1)}%`);
check('自然 1 出现率约 5%',
  Math.abs((distr.get('CRITICAL_FAILURE') ?? 0) / 1000 - 0.05) < 0.03,
  `${(((distr.get('CRITICAL_FAILURE') ?? 0) / 1000) * 100).toFixed(1)}%`);

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
