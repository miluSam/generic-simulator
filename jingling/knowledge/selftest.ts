/**
 * 知识可见性自测
 *
 * 用法：node knowledge/selftest.ts
 */

import { KnowledgeStore, isFieldVisible, requireGrantValid } from './store.ts';
import { parseSlotFactKey, slotFactKey } from './types.ts';
import type { Audience, KnowledgeClaim } from './types.ts';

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

function expectThrow(action: () => void, expectedFragment: string): boolean {
  try {
    action();
    return false;
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return message.includes(expectedFragment);
  }
}

const PLAYER: Audience = { kind: 'PLAYER' };
const NARRATOR: Audience = { kind: 'NARRATOR' };
const AUTHOR: Audience = { kind: 'AUTHOR' };

// ── 一、复合键 ──────────────────────────────────────────────
section('一、复合键');

check('构造 slot 键', slotFactKey('gate', 'channel') === 'gate|channel');
const parsed = parseSlotFactKey('gate|channel');
check('拆解正确', parsed?.entityKey === 'gate' && parsed?.slotKey === 'channel');
check('无分隔符返回 null', parseSlotFactKey('gatechannel') === null);
check('空实体返回 null', parseSlotFactKey('|channel') === null);
check('空槽返回 null', parseSlotFactKey('gate|') === null);

// ── 二、记录与查询 ──────────────────────────────────────────
section('二、记录与查询');

const store = new KnowledgeStore();

store.record({
  subject: 'PLAYER', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});

check('已记录', store.has('VISITED', 'millroom'));
check('未记录的不存在', !store.has('VISITED', 'forest'));
check('get 返回事实', store.get('VISITED', 'millroom')?.learnedRevision === 1);
check('按种类列出', store.listByKind('VISITED').length === 1);

// 重复记录同一事实（应只保留第一条）
store.record({
  subject: 'PLAYER', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 5, turn: 5, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});
check('重复记录不覆盖', store.get('VISITED', 'millroom')?.learnedRevision === 1);

// ── 三、凭据强制 ────────────────────────────────────────────
section('三、凭据强制');

check('TELL 无凭据被拒', expectThrow(() => {
  requireGrantValid({
    targetKind: 'STATEMENT', targetKey: 'zhoubo-sluice',
    grantVia: 'TELL', sourceActorKey: 'zhoubo',
  });
}, '原文凭据'));

check('TELL 有凭据但无说话人被拒', expectThrow(() => {
  requireGrantValid({
    targetKind: 'STATEMENT', targetKey: 'zhoubo-sluice',
    grantVia: 'TELL', evidenceText: '上游那边不干净',
  });
}, '说话人'));

check('TELL 完整通过', (() => {
  try {
    requireGrantValid({
      targetKind: 'STATEMENT', targetKey: 'zhoubo-sluice',
      grantVia: 'TELL', sourceActorKey: 'zhoubo',
      evidenceText: '上游那边不干净',
    });
    return true;
  } catch { return false; }
})());

check('ACTION 无动作 id 被拒', expectThrow(() => {
  requireGrantValid({
    targetKind: 'MATERIAL', targetKey: 'logbook-page', grantVia: 'ACTION',
  });
}, '动作 id'));

check('空 targetKey 被拒', expectThrow(() => {
  requireGrantValid({
    targetKind: 'MATERIAL', targetKey: '  ', grantVia: 'WITNESS',
  });
}, '不能为空'));

// record 层面也要拦
check('record 遇到非法授权不写入', (() => {
  const before = store.size();
  try {
    store.record({
      subject: 'PLAYER', factKind: 'STATEMENT', factKey: 'bad-statement',
      factValue: null, via: 'HEARD', revision: 2, turn: 2, atLocation: null,
      grant: { targetKind: 'STATEMENT', targetKey: 'bad-statement', grantVia: 'TELL' },
    });
  } catch { /* 预期抛错 */ }
  return store.size() === before && !store.has('STATEMENT', 'bad-statement');
})());

// ── 四、投影 ────────────────────────────────────────────────
section('四、投影');

const projectStore = new KnowledgeStore();

// 到过磨房
projectStore.record({
  subject: 'PLAYER', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});
// 看过闸口状态
projectStore.record({
  subject: 'PLAYER', factKind: 'SLOT', factKey: 'gate|channel', factValue: '堵着',
  via: 'OBSERVED', revision: 2, turn: 2, atLocation: 'sluice',
  grant: { targetKind: 'SLOT', targetKey: 'gate|channel', grantVia: 'WITNESS' },
});
// 取得材料
projectStore.record({
  subject: 'PLAYER', factKind: 'MATERIAL', factKey: 'logbook-page',
  factValue: null, via: 'REVEALED', revision: 3, turn: 3, atLocation: 'millroom',
  grant: { targetKind: 'MATERIAL', targetKey: 'logbook-page', grantVia: 'ACTION', sourceActionId: 'read-log' },
});
// 听到陈述
projectStore.record({
  subject: 'PLAYER', factKind: 'STATEMENT', factKey: 'zhoubo-sluice',
  factValue: null, via: 'HEARD', revision: 4, turn: 4, atLocation: 'millroom',
  grant: {
    targetKind: 'STATEMENT', targetKey: 'zhoubo-sluice',
    grantVia: 'TELL', sourceActorKey: 'zhoubo', evidenceText: '上游那边不干净',
  },
});

const playerView = projectStore.project(PLAYER);
check('玩家投影含访问地', playerView.visited.includes('millroom'));
check('玩家投影含状态', playerView.slots.get('gate|channel') === '堵着');
check('玩家投影含材料', playerView.materials.has('logbook-page'));
check('玩家投影含陈述', playerView.statements.has('zhoubo-sluice'));

const narratorView = projectStore.project(NARRATOR);
check('旁白投影与玩家一致（本实现简化）',
  narratorView.materials.has('logbook-page'));

const npcView = projectStore.project({ kind: 'NPC', actorKey: 'agui' });
check('NPC 投影为空（用独立 store）',
  npcView.materials.size === 0 && npcView.statements.size === 0,
  `materials=${npcView.materials.size}`);

const authorView = projectStore.project(AUTHOR);
check('作者投影含全部',
  authorView.materials.has('logbook-page') && authorView.visited.includes('millroom'));

// 本轮之前的过滤
const beforeRevision3 = projectStore.learnedBefore(3);
check('learnedBefore 只返回更早的',
  beforeRevision3.every((fact) => fact.learnedRevision < 3));
check('learnedBefore 数量正确', beforeRevision3.length === 2,
  `实际 ${beforeRevision3.length}`);

// ── 五、泄露检测 ────────────────────────────────────────────
section('五、泄露检测');

const cleanStore = new KnowledgeStore();
cleanStore.record({
  subject: 'PLAYER', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});
const cleanReports = cleanStore.audit();
check('干净的知识库无泄露', cleanReports.length === 0,
  cleanReports.map((report) => report.detail).join('; '));

// 构造：未到过某地却知状态
const leakyStore = new KnowledgeStore();
leakyStore.record({
  subject: 'PLAYER', factKind: 'SLOT', factKey: 'beacon|lamp', factValue: '亮',
  via: 'OBSERVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'SLOT', targetKey: 'beacon|lamp', grantVia: 'WITNESS' },
});
const leakyReports = leakyStore.audit();
check('检测到未访问地点却知状态',
  leakyReports.some((report) => report.kind === 'UNVISITED_STATE'),
  leakyReports.map((report) => report.kind).join(','));

// 构造：无授权
const noGrantStore = new KnowledgeStore();
noGrantStore.record({
  subject: 'PLAYER', factKind: 'MATERIAL', factKey: 'secret-doc',
  factValue: null, via: 'REVEALED', revision: 1, turn: 1, atLocation: null,
  grant: null,
});
const noGrantReports = noGrantStore.audit();
check('检测到无授权',
  noGrantReports.some((report) => report.kind === 'NO_GRANT'),
  noGrantReports.map((report) => report.kind).join(','));

// 构造：HIDDEN 槽泄露
const hiddenReports = cleanStore.audit({
  hiddenSlots: new Set(['millroom|secret']),
});
check('HIDDEN 槽检测（无该槽时不误报）', hiddenReports.length === 0);

const hiddenStore = new KnowledgeStore();
hiddenStore.record({
  subject: 'PLAYER', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});
hiddenStore.record({
  subject: 'PLAYER', factKind: 'SLOT', factKey: 'millroom|secret', factValue: '有暗道',
  via: 'OBSERVED', revision: 2, turn: 2, atLocation: 'millroom',
  grant: { targetKind: 'SLOT', targetKey: 'millroom|secret', grantVia: 'WITNESS' },
});
const hiddenLeakReports = hiddenStore.audit({
  hiddenSlots: new Set(['millroom|secret']),
});
check('检测到 HIDDEN 槽泄露',
  hiddenLeakReports.some((report) => report.kind === 'HIDDEN_SLOT_LEAK'),
  hiddenLeakReports.map((report) => report.kind).join(','));

// ── 六、字段可见性 ──────────────────────────────────────────
section('六、字段可见性');

check('name 对玩家可见', isFieldVisible('WorldEntityDef', 'name', PLAYER));
check('description 对旁白可见', isFieldVisible('WorldEntityDef', 'description', NARRATOR));
check('privateNote 对玩家不可见', !isFieldVisible('WorldEntityDef', 'privateNote', PLAYER));
check('privateNote 对旁白不可见', !isFieldVisible('WorldEntityDef', 'privateNote', NARRATOR));
check('privateNote 对作者可见', isFieldVisible('WorldEntityDef', 'privateNote', AUTHOR));
check('agenda 对玩家不可见', !isFieldVisible('ActorProfile', 'agenda', PLAYER));
check('agenda 对作者可见', isFieldVisible('ActorProfile', 'agenda', AUTHOR));
check('motivation 对玩家可见', isFieldVisible('ActorProfile', 'motivation', PLAYER));
check('trust 对玩家不可见', !isFieldVisible('NpcMoodCurrent', 'trust', PLAYER));
check('moodWord 对玩家可见', isFieldVisible('NpcMoodCurrent', 'moodWord', PLAYER));
check('未登记字段默认不可见',
  !isFieldVisible('UnknownTable', 'unknownColumn', AUTHOR));

// ── 七、边界 ────────────────────────────────────────────────
section('七、边界');

const emptyStore = new KnowledgeStore();
check('空库投影不报错', emptyStore.project(PLAYER).visited.length === 0);
check('空库审计无问题', emptyStore.audit().length === 0);

// 大数量
const bulkStore = new KnowledgeStore();
for (let index = 0; index < 500; index += 1) {
  bulkStore.record({
    subject: 'PLAYER', factKind: 'MATERIAL', factKey: `material-${index}`,
    factValue: null, via: 'REVEALED', revision: index, turn: index, atLocation: null,
    grant: {
      targetKind: 'MATERIAL', targetKey: `material-${index}`,
      grantVia: 'ACTION', sourceActionId: 'read',
    },
  });
}
check('500 条材料全部记录', bulkStore.size() === 500);
check('500 条无泄露', bulkStore.audit().length === 0,
  bulkStore.audit().slice(0, 3).map((report) => report.detail).join('; '));
check('投影材料数正确', bulkStore.project(PLAYER).materials.size === 500);

// 排序稳定性
const sorted = bulkStore.listByKind('MATERIAL');
check('按 revision 升序',
  sorted.every((fact, index) => index === 0 || sorted[index - 1].learnedRevision <= fact.learnedRevision));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
