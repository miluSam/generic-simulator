/**
 * 地点系统自测
 */

import {
  buildAmbient, buildLocationContext, canEnter, checkCapacity, dangerLevel,
  dangerWeightFactor, defaultDetail, defaultRegion, describeDanger, effectiveDanger,
  validateLocation,
} from './index.ts';
import type { LocationAccess, Region } from './index.ts';
import type { Condition } from '../worlddef/types.ts';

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

// ── 一、危险度 ──────────────────────────────────────────────
section('一、危险度');

const region: Region = { ...defaultRegion('valley', '河谷'), danger: 30 };

check('区域 30 + 地点 0 = 30', effectiveDanger(region, defaultDetail('l')) === 30);
check('区域 30 + 地点 20 = 50',
  effectiveDanger(region, { ...defaultDetail('l'), danger: 20 }) === 50);
check('安全区归零',
  effectiveDanger(region, { ...defaultDetail('l'), danger: 50, safeZone: true }) === 0);
check('上限封顶 100',
  effectiveDanger({ ...region, danger: 100 }, { ...defaultDetail('l'), danger: 50 }) === 100);
check('无区域时只用地点危险',
  effectiveDanger(null, { ...defaultDetail('l'), danger: 15 }) === 15);

check('0 → SAFE', dangerLevel(0) === 'SAFE');
check('1 → LOW', dangerLevel(1) === 'LOW');
check('20 → LOW', dangerLevel(20) === 'LOW');
check('21 → MODERATE', dangerLevel(21) === 'MODERATE');
check('41 → HIGH', dangerLevel(41) === 'HIGH');
check('61 → DEADLY', dangerLevel(61) === 'DEADLY');

check('危险度可读', describeDanger(0) === '绝对安全' && describeDanger(80) === '致命');

check('权重系数：0 → 0.5', dangerWeightFactor(0) === 0.5);
check('权重系数：50 → 1.0', dangerWeightFactor(50) === 1.0);
check('权重系数：100 → 1.5', dangerWeightFactor(100) === 1.5);
check('高危险比低危险更常触发（60 vs 10）',
  dangerWeightFactor(60) > dangerWeightFactor(10) * 1.5,
  `${dangerWeightFactor(60)} vs ${dangerWeightFactor(10)}`);

// ── 二、进入条件 ────────────────────────────────────────────
section('二、进入条件');

const needOil: LocationAccess = {
  locationKey: 'sluice',
  condition: { type: 'RESOURCE', resource: 'oil', atLeast: 1 },
  denyMessage: '闸口的水太急，得先找根灯油。',
  ordinal: 0,
};

check('条件满足可进入',
  canEnter([needOil], () => true).allowed === true);

const denied = canEnter([needOil], () => false);
check('条件不满足被拒', denied.allowed === false);
check('拒绝理由是具体的',
  denied.allowed === false && denied.reason === '闸口的水太急，得先找根灯油。',
  denied.allowed === false ? denied.reason : 'allowed');

const multiAccess: LocationAccess[] = [
  { ...needOil, ordinal: 0 },
  {
    locationKey: 'sluice',
    condition: { type: 'AT', location: 'gate-post' },
    denyMessage: '得先到闸口那边。',
    ordinal: 1,
  },
];

check('多个条件全满足才可进', canEnter(multiAccess, () => true).allowed === true);
check('多条件只满足一个被拒',
  canEnter(multiAccess, (condition) => condition.type === 'RESOURCE').allowed === false);
check('按 ordinal 顺序检查',
  (() => {
    const result = canEnter(multiAccess, () => false);
    return !result.allowed && result.reason.includes('灯油');
  })());

check('无条件可进入', canEnter([], () => false).allowed === true);

// ── 三、容量 ────────────────────────────────────────────────
section('三、容量');

const detail = { ...defaultDetail('millroom'), capacity: 4, itemCapacity: 10 };

check('空地点未满', checkCapacity(detail, 0, 0).actorsFull === false);
check('3/4 人未满', checkCapacity(detail, 3, 0).actorsFull === false);
check('4/4 人已满', checkCapacity(detail, 4, 0).actorsFull === true);
check('5/4 人已满', checkCapacity(detail, 5, 0).actorsFull === true);
check('10/10 物已满', checkCapacity(detail, 0, 10).itemsFull === true);
check('容量状态字段完整', (() => {
  const status = checkCapacity(detail, 2, 3);
  return status.actorCount === 2 && status.itemCount === 3
    && status.actorCapacity === 4 && status.itemCapacity === 10;
})());

// ── 四、感官素材 ────────────────────────────────────────────
section('四、感官素材');

const richRegion: Region = {
  ...defaultRegion('valley', '河谷'),
  ambientAudio: '水声、鸟叫',
  ambientSmell: '湿泥、青草',
};

const richDetail = {
  ...defaultDetail('millroom', 'valley'),
  indoor: true,
  ambientAudio: '水轮吱呀',
  ambientTemp: '凉',
};

const ambient = buildAmbient(richRegion, richDetail);
check('地点声音优先', ambient.audio === '水轮吱呀');
check('气味回退到区域', ambient.smell === '湿泥、青草');
check('温度来自地点', ambient.temperature === '凉');
check('光照来自地点', ambient.light === '自然光');
check('室内标记', ambient.indoor === true);

const noDetailAmbient = buildAmbient(richRegion, defaultDetail('l'));
check('地点无声音时回退区域', noDetailAmbient.audio === '水声、鸟叫');
check('两者都没有时为 null', buildAmbient(null, defaultDetail('l')).audio === null);

check('当前光照可覆盖', buildAmbient(richRegion, richDetail, '漆黑').light === '漆黑');

// ── 五、地点上下文 ──────────────────────────────────────────
section('五、地点上下文');

const context = buildLocationContext({
  locationKey: 'millroom',
  name: '磨房',
  description: '石磨占了大半间屋子。',
  region: richRegion,
  detail: richDetail,
  access: [],
  actorCount: 2,
  itemCount: 5,
});

check('上下文含名称', context.name === '磨房');
check('上下文含区域名', context.region === '河谷');
check('上下文含危险度', context.danger === 30);
check('上下文含容量', context.capacity.actorCount === 2);
check('无进入限制', context.hasAccessRestriction === false);

const restricted = buildLocationContext({
  locationKey: 'sluice', name: '闸口', description: '',
  region: richRegion, detail: defaultDetail('sluice'), access: [needOil],
  actorCount: 0, itemCount: 0,
});
check('有进入限制被标记', restricted.hasAccessRestriction === true);

// ── 六、配置校验 ────────────────────────────────────────────
section('六、配置校验');

check('默认地点无问题', validateLocation(defaultDetail('l'), null).length === 0,
  validateLocation(defaultDetail('l'), null).join('; '));

check('容量为 0 被发现',
  validateLocation({ ...defaultDetail('l'), capacity: 0 }, null).length > 0);
check('物品容量为 0 被发现',
  validateLocation({ ...defaultDetail('l'), itemCapacity: 0 }, null).length > 0);
check('危险度越界被发现',
  validateLocation({ ...defaultDetail('l'), danger: 150 }, null).length > 0);
check('区域危险度越界被发现',
  validateLocation(defaultDetail('l'), { ...region, danger: -5 }).length > 0);

check('抽象感官素材被提示',
  validateLocation({ ...defaultDetail('l'), ambientAudio: '安静' }, null)
    .some((problem) => problem.includes('抽象')),
  validateLocation({ ...defaultDetail('l'), ambientAudio: '安静' }, null).join('; '));

check('具体感官素材不被提示',
  validateLocation({ ...defaultDetail('l'), ambientAudio: '水轮吱呀' }, null).length === 0);

// ── 七、默认值 ──────────────────────────────────────────────
section('七、默认值');

const d = defaultDetail('x', 'y');
check('默认不在室内', d.indoor === false);
check('默认自然光', d.lit === '自然光');
check('默认中等大小', d.size === '中等');
check('默认容量 10', d.capacity === 10);
check('默认物品容量 20', d.itemCapacity === 20);
check('默认非安全区', d.safeZone === false);
check('默认带区域', d.regionKey === 'y');

const r = defaultRegion('k', '名字');
check('默认危险度 30', r.danger === 30);
check('默认富裕度 50', r.wealth === 50);
check('默认人口稀疏', r.population === '稀疏');

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
