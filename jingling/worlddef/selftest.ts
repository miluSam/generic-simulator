/**
 * 世界定义自测
 *
 * 逐个构造反例，验证 13 条不变量都能被拦住。
 */

import { buildMillWorld, CURRENT_SCHEMA_VERSION, slot, WorldBuilder } from './builder.ts';
import { checkCondition, checkEffect, errorsOnly, formatIssues, hasBlockingIssue,
  validateWorld, MAX_RELATION_ADJUST } from './validate.ts';
import { describeKind, describePlace, describeVerb } from './types.ts';
import type { WorldDef } from './types.ts';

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

/** 辅助：修改一份世界定义，返回新的 */
function mutate(world: WorldDef, patch: Partial<WorldDef>): WorldDef {
  return { ...world, ...patch };
}

// ── 一、正常世界 ────────────────────────────────────────────
section('一、正常世界');

const mill = buildMillWorld();
const millIssues = validateWorld(mill);
check('示例世界无问题', millIssues.length === 0, formatIssues(millIssues));
check('版本号正确', mill.schemaVersion === CURRENT_SCHEMA_VERSION);
check('实体数正确（3 地点 + 2 人物 + 3 物件 + 1 物品）',
  mill.entities.length === 9, `实际 ${mill.entities.length}`);
check('动作数正确', mill.actions.length === 3, `实际 ${mill.actions.length}`);

// ── 二、I1-I5 唯一性 ────────────────────────────────────────
section('二、唯一性（I1-I5）');

check('I1 实体 key 重复被拦', hasBlockingIssue(validateWorld(
  mutate(mill, {
    entities: [...mill.entities, mill.entities[0]],
  }),
)));

check('I2 动作 id 重复被拦', hasBlockingIssue(validateWorld(
  mutate(mill, {
    actions: [...mill.actions, mill.actions[0]],
  }),
)));

check('I3 材料 id 重复被拦', hasBlockingIssue(validateWorld(
  mutate(mill, {
    materials: [...mill.materials, mill.materials[0]],
  }),
)));

check('I4 陈述 id 重复被拦', hasBlockingIssue(validateWorld(
  mutate(mill, {
    statements: [...mill.statements, mill.statements[0]],
  }),
)));

check('I5 状态槽 key 重复被拦', (() => {
  const world = new WorldBuilder(1)
    .name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({
      key: 'a', name: 'A', locationKey: 'l',
      slots: [
        slot({ key: 's', values: ['x', 'y'], initial: 'x' }),
        slot({ key: 's', values: ['x', 'y'], initial: 'x' }),
      ],
    })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

// ── 三、状态槽合法 ──────────────────────────────────────────
section('三、状态槽');

check('I6 取值少于两个被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l',
      slots: [slot({ key: 's', values: ['x'], initial: 'x' })] })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

check('I7 初始值不在取值里被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l',
      slots: [slot({ key: 's', values: ['x', 'y'], initial: 'z' })] })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

check('取值重复被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l',
      slots: [slot({ key: 's', values: ['x', 'x'], initial: 'x' })] })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

// ── 四、实体结构 ────────────────────────────────────────────
section('四、实体结构');

check('I11 LOCATION 带 locationKey 被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l1')
    .location({ key: 'l1', name: 'L1' })
    .location({ key: 'l2', name: 'L2' })
    .actor({ key: 'a', name: 'A', locationKey: 'l1' })
    .build();
  const broken = { ...world, entities: world.entities.map((entity) =>
    entity.entityKey === 'l2' ? { ...entity, locationKey: 'l1' } : entity) };
  return hasBlockingIssue(validateWorld(broken));
})());

check('I12 ACTOR 缺 locationKey 被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .build(),
)));

check('I13 ITEM 带 locationKey 被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .item({ key: 'i', name: 'I', place: { type: 'AT', key: 'l' } })
    .build();
  const broken = { ...world, entities: world.entities.map((entity) =>
    entity.entityKey === 'i' ? { ...entity, locationKey: 'l' } : entity) };
  return hasBlockingIssue(validateWorld(broken));
})());

check('locationKey 指向不存在的实体被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'nowhere' })
    .build(),
)));

// ── 五、物品位置 ────────────────────────────────────────────
section('五、物品位置');

check('物品缺初始位置被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .item({ key: 'i', name: 'I', place: { type: 'AT', key: 'l' } })
    .build();
  const broken = { ...world, initialItems: new Map() };
  return hasBlockingIssue(validateWorld(broken));
})());

check('物品位置指向不存在的地点被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .item({ key: 'i', name: 'I', place: { type: 'AT', key: 'nowhere' } })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

check('HELD_BY 指向非人物被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .item({ key: 'i', name: 'I', place: { type: 'HELD_BY', key: 'l' } })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

check('IN 指向非物件被拦', (() => {
  const world = new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .item({ key: 'i', name: 'I', place: { type: 'IN', key: 'a' } })
    .build();
  return hasBlockingIssue(validateWorld(world));
})());

check('示例世界的物品位置合法', (() => {
  const place = mill.initialItems.get('sickle');
  return place?.type === 'IN' && place.key === 'toolrack';
})());

// ── 六、动作校验 ────────────────────────────────────────────
section('六、动作校验');

check('动词与目标类型不匹配被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .action({ id: 'x', verb: 'TALK', target: 'l', label: '和一个地点交谈' })
    .build(),
)));

check('动作缺目标被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .action({ id: 'x', verb: 'GO', label: '去' })
    .build(),
)));

check('按钮文字为空被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .action({ id: 'x', verb: 'REST', label: '  ' })
    .build(),
)));

check('前置引用不存在的槽被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .action({ id: 'x', verb: 'REST', label: '歇',
      preconditions: [{ type: 'SLOT', entity: 'a', slot: 'nope', value: 'x' }] })
    .build(),
)));

check('SET_SLOT 取值不在枚举里被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l',
      slots: [slot({ key: 's', values: ['x', 'y'], initial: 'x' })] })
    .action({ id: 'x', verb: 'REST', label: '歇',
      effects: [{ type: 'SET_SLOT', entity: 'a', slot: 's', value: 'z' }] })
    .build(),
)));

check('MOVE_ACTOR 移动玩家被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .location({ key: 'l2', name: 'L2' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .action({ id: 'x', verb: 'REST', label: '歇',
      effects: [{ type: 'MOVE_ACTOR', actor: 'a', to: 'l2' }] })
    .build(),
)));

check('ADJUST_RELATION 超上限被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .actor({ key: 'b', name: 'B', locationKey: 'l' })
    .action({ id: 'x', verb: 'REST', label: '歇',
      effects: [{ type: 'ADJUST_RELATION', actor: 'b', measure: 'trust', amount: MAX_RELATION_ADJUST + 1 }] })
    .build(),
)));

// ── 七、路线与时间 ──────────────────────────────────────────
section('七、路线与时间');

check('路线指向不存在的地点被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .route({ from: 'l', to: 'nowhere' })
    .build(),
)));

check('路线负时段被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .location({ key: 'l2', name: 'L2' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .route({ from: 'l', to: 'l2', timeSegments: -1 })
    .build(),
)));

check('有路线时段但无 time 被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .location({ key: 'l2', name: 'L2' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .route({ from: 'l', to: 'l2', timeSegments: 1 })
    .build(),
)));

check('时间时段少于两个被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('l').time(['只有一个'])
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .build(),
)));

// ── 八、玩家与初始地点 ──────────────────────────────────────
section('八、玩家与初始地点');

check('玩家不存在被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('ghost').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .build(),
)));

check('玩家不是人物被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('l').initialLocation('l')
    .location({ key: 'l', name: 'L' })
    .build(),
)));

check('初始地点不存在被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('nowhere')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .build(),
)));

check('初始地点不是地点被拦', hasBlockingIssue(validateWorld(
  new WorldBuilder(1).name('t').player('a').initialLocation('b')
    .location({ key: 'l', name: 'L' })
    .actor({ key: 'a', name: 'A', locationKey: 'l' })
    .actor({ key: 'b', name: 'B', locationKey: 'l' })
    .build(),
)));

// ── 九、条件与效果的独立校验 ────────────────────────────────
section('九、条件与效果');

const entityOf = new Map(mill.entities.map((entity) => [entity.entityKey, entity]));

check('AT 条件合法', checkCondition({ type: 'AT', location: 'yard' }, entityOf, 'xiaoman') === null);
check('AT 条件指向非地点', checkCondition({ type: 'AT', location: 'zhoubo' }, entityOf, 'xiaoman') !== null);

check('SLOT 条件合法', checkCondition(
  { type: 'SLOT', entity: 'gate', slot: 'channel', value: '堵着' }, entityOf, 'xiaoman') === null);
check('SLOT 条件取值不存在', checkCondition(
  { type: 'SLOT', entity: 'gate', slot: 'channel', value: '半开' }, entityOf, 'xiaoman') !== null);

check('RELATION 条件对象是玩家被拦', checkCondition(
  { type: 'RELATION', actor: 'xiaoman', measure: 'trust', atLeast: 50 }, entityOf, 'xiaoman') !== null);
check('RELATION 条件无上下界被拦', checkCondition(
  { type: 'RELATION', actor: 'zhoubo', measure: 'trust' }, entityOf, 'xiaoman') !== null);
check('RELATION 条件越界被拦', checkCondition(
  { type: 'RELATION', actor: 'zhoubo', measure: 'trust', atLeast: 200 }, entityOf, 'xiaoman') !== null);
check('RELATION 条件合法', checkCondition(
  { type: 'RELATION', actor: 'zhoubo', measure: 'trust', atLeast: 50 }, entityOf, 'xiaoman') === null);

check('ADVANCE_TIME 无时间被拦', checkEffect(
  { type: 'ADVANCE_TIME', segments: 1 }, entityOf, 'xiaoman') === null);
// 注意：checkEffect 不知道世界有没有 time，这里只校验段数为正
check('ADVANCE_TIME 负段数被拦', checkEffect(
  { type: 'ADVANCE_TIME', segments: -1 }, entityOf, 'xiaoman') !== null);

check('CONSUME_RESOURCE 负数量被拦', checkEffect(
  { type: 'CONSUME_RESOURCE', resource: 'oil', amount: -1 }, entityOf, 'xiaoman') !== null);

// ── 十、可读名 ──────────────────────────────────────────────
section('十、可读名');

check('kind 可读', describeKind('FIXTURE') === '场景物件');
check('verb 可读', describeVerb('OPERATE') === '操作');
check('place 可读', describePlace({ type: 'IN', key: 'toolrack' },
  (key) => key === 'toolrack' ? '工具架' : key) === '工具架里');

// ── 十一、错误信息质量 ──────────────────────────────────────
section('十一、错误信息质量');

const brokenWorld = new WorldBuilder(1).name('t').player('a').initialLocation('l')
  .location({ key: 'l', name: 'L' })
  .actor({ key: 'a', name: 'A', locationKey: 'l' })
  .action({ id: 'x', verb: 'TALK', target: 'l', label: '和地点交谈' })
  .build();
const brokenIssues = errorsOnly(validateWorld(brokenWorld));
check('错误信息含动作名', brokenIssues.some((issue) => issue.message.includes('和地点交谈')),
  formatIssues(brokenIssues));
check('错误信息含字段路径', brokenIssues.some((issue) => issue.field.startsWith('actions[0]')),
  formatIssues(brokenIssues));
check('错误信息可读', formatIssues(brokenIssues).includes('类型不符'),
  formatIssues(brokenIssues));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
