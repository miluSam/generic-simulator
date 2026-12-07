/**
 * 状态机自测
 */

import {
  append, apply, describeEvent, initialState, isIdempotent, replay,
  validateRevisionChain, verifyMaterialized,
} from './index.ts';
import type { Event, InitialState, Position, RevisionedEvent, WorldState } from './index.ts';

let failures = 0;
function check(name: string, passed: boolean, detail = ''): void {
  if (passed) console.log(`  [OK]   ${name}`);
  else { failures += 1; console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`); }
}
function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

const init: InitialState = {
  playerKey: 'xiaoman',
  locationKey: 'yard',
  slots: new Map([
    ['gate|channel', '堵着'],
    ['gate|position', '放下'],
    ['wheel|status', '停着'],
  ]),
  items: new Map<string, Position>([
    ['sickle', { type: 'IN', key: 'toolrack' }],
  ]),
  resources: new Map([['oil', 2]]),
  relations: new Map([['zhoubo', { trust: 50, affinity: 50, warmth: 50, anger: 0, fear: 0 }]]),
  unlocked: new Set<string>(),
};

// ── 一、初始状态 ────────────────────────────────────────────
section('一、初始状态');

const start = initialState(init);
check('revision 从 0 开始', start.revision === 0);
check('地点正确', start.locationKey === 'yard');
check('状态槽已载入', start.slots.get('gate|channel') === '堵着');
check('材料未揭示', start.revealedMaterials.size === 0);
check('陈述未听到', start.heardStatements.size === 0);

// ── 二、13 种事件 ───────────────────────────────────────────
section('二、13 种事件');

const events: Event[] = [
  { kind: 'ACTION_PERFORMED', actionId: 'take-sickle', actorKey: 'xiaoman' },
  { kind: 'ITEM_MOVED', itemKey: 'sickle', from: { type: 'IN', key: 'toolrack' }, to: { type: 'HELD_BY', key: 'xiaoman' } },
  { kind: 'ARRIVED', actorKey: 'xiaoman', locationKey: 'sluice' },
  { kind: 'SLOT_CHANGED', entityKey: 'gate', slotKey: 'channel', from: '堵着', to: '通了' },
  { kind: 'SLOT_OBSERVED', entityKey: 'gate', slotKey: 'channel', value: '通了', observerKey: 'xiaoman' },
  { kind: 'CONTENTS_SEEN', containerKey: 'toolrack', observerKey: 'xiaoman' },
  { kind: 'MATERIAL_REVEALED', materialId: 'mill-ledger', readerKey: 'xiaoman' },
  { kind: 'STATEMENT_HEARD', statementId: 'zhoubo-sluice', speakerKey: 'zhoubo', listenerKey: 'xiaoman' },
  { kind: 'RESOURCE_CHANGED', resourceKey: 'oil', from: 2, to: 1 },
  { kind: 'UNLOCKED', locationKey: 'cellar' },
  { kind: 'NPC_MOOD_CHANGED', actorKey: 'zhoubo', measure: 'trust', from: 50, to: 58 },
  { kind: 'STATEMENTS_WITHHELD', actorKey: 'zhoubo', statementId: 'secret', reason: '信任不足' },
  { kind: 'NPC_REMEMBERED', actorKey: 'zhoubo', memoryId: 1 },
];

let state = start;
for (const event of events) {
  state = apply(state, event);
}

check('13 个事件全部应用', state.revision === 13, `${state.revision}`);
check('物品已移动', state.items.get('sickle')?.type === 'HELD_BY');
check('地点已变', state.locationKey === 'sluice');
check('状态槽已变', state.slots.get('gate|channel') === '通了');
check('观测已记录', state.observedSlots.has('gate|channel'));
check('容器已看', state.seenContainers.has('toolrack'));
check('材料已揭示', state.revealedMaterials.has('mill-ledger'));
check('陈述已听到', state.heardStatements.has('xiaoman|zhoubo-sluice'));
check('资源已减', state.resources.get('oil') === 1);
check('已解锁', state.unlocked.has('cellar'));
check('关系已变', state.relations.get('zhoubo')?.trust === 58);

// ── 三、纯函数 ──────────────────────────────────────────────
section('三、纯函数');

const beforeRevision = state.revision;
const beforeSlots = new Map(state.slots);
apply(state, { kind: 'SLOT_CHANGED', entityKey: 'gate', slotKey: 'channel', from: '通了', to: '又堵了' });

check('apply 不改原状态 revision', state.revision === beforeRevision);
check('apply 不改原状态内容', state.slots.get('gate|channel') === beforeSlots.get('gate|channel'));

const once = apply(start, events[2]);
const twice = apply(start, events[2]);
check('同输入同输出', once.locationKey === twice.locationKey && once.revision === twice.revision);

// ── 四、重放 ────────────────────────────────────────────────
section('四、重放');

const revisioned: RevisionedEvent[] = events.map((event, index) => ({ revision: index, event }));
const replayed = replay(initialState(init), revisioned);

check('重放结果 revision 一致', replayed.revision === state.revision);
check('重放结果地点一致', replayed.locationKey === state.locationKey);
check('重放结果状态槽一致',
  replayed.slots.get('gate|channel') === state.slots.get('gate|channel'));
check('重放结果材料一致', replayed.revealedMaterials.has('mill-ledger'));
check('重放结果关系一致', replayed.relations.get('zhoubo')?.trust === 58);

// 乱序输入应被排序后正确处理
const shuffledInput: RevisionedEvent[] = [
  { revision: 2, event: events[2] },
  { revision: 0, event: events[0] },
  { revision: 1, event: events[1] },
];
const shuffledReplay = replay(initialState(init), shuffledInput);
check('乱序输入自动排序', shuffledReplay.revision === 3);
check('排序后结果正确', shuffledReplay.locationKey === 'sluice');

// ── 五、幂等性 ──────────────────────────────────────────────
section('五、幂等性');

check('SLOT_CHANGED 幂等', isIdempotent(start, {
  kind: 'SLOT_CHANGED', entityKey: 'gate', slotKey: 'channel', from: '堵着', to: '通了',
}));
check('MATERIAL_REVEALED 幂等', isIdempotent(start, {
  kind: 'MATERIAL_REVEALED', materialId: 'm1', readerKey: 'xiaoman',
}));
check('UNLOCKED 幂等', isIdempotent(start, { kind: 'UNLOCKED', locationKey: 'cellar' }));

// ── 六、revision 校验 ──────────────────────────────────────
section('六、revision 校验');

check('正常序列无问题', validateRevisionChain(revisioned).length === 0);
check('负 revision 被发现', validateRevisionChain([
  { revision: -1, event: events[0] },
]).length > 0);
check('重复 revision 被发现', validateRevisionChain([
  { revision: 1, event: events[0] },
  { revision: 1, event: events[1] },
]).length > 0);

// ── 七、物化表核对 ──────────────────────────────────────────
section('七、物化表核对');

const matchingSlots = new Map([
  ['gate|channel', '通了'],
  ['gate|position', '放下'],
  ['wheel|status', '停着'],
]);
const matchingItems = new Map([['sickle', 'HELD_BY:xiaoman']]);

const good = verifyMaterialized({
  state, slotRows: matchingSlots, itemRows: matchingItems,
});
check('一致时通过', good.ok === true, good.problems.join('; '));

const mismatchedSlots = new Map(matchingSlots);
mismatchedSlots.set('gate|channel', '堵着');
const bad = verifyMaterialized({
  state, slotRows: mismatchedSlots, itemRows: matchingItems,
});
check('不一致时报告', bad.ok === false);
check('报告含具体字段', bad.problems[0]?.includes('gate|channel') === true,
  bad.problems.join('; '));

// ── 八、append ──────────────────────────────────────────────
section('八、append');

const appended = append(start, events[3]);
check('返回新状态', appended.state.revision === 1);
check('返回事件记录', appended.record.revision === 0);
check('记录含事件', appended.record.event.kind === 'SLOT_CHANGED');

const appendedTwice = append(appended.state, events[3]);
check('连续 append revision 递增',
  appendedTwice.state.revision === 2 && appendedTwice.record.revision === 1);

// ── 九、可读描述 ────────────────────────────────────────────
section('九、可读描述');

check('描述含字段', describeEvent(events[3]).includes('gate.channel'));
check('描述含变化', describeEvent(events[3]).includes('堵着 → 通了'));
check('13 种都有描述', events.every((event) => describeEvent(event).length > 0));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) console.log('结论：全部通过 ✓');
else { console.log(`结论：${failures} 项失败 ✗`); process.exitCode = 1; }
