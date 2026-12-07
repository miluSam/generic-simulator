/**
 * 记忆系统自测
 */

import {
  annotateForPrompt, buildMemory, DEFAULT_BUDGET, importanceOf, originOf,
  resolveAudience, selectMemories, shouldPin, shouldWrite, summarize, tokenize,
  PIN_THRESHOLD, MEMORY_CHARS,
} from './index.ts';
import type { MemoryEntry, WriteRequest } from './index.ts';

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

function request(patch: Partial<WriteRequest>): WriteRequest {
  return {
    actorKey: 'zhoubo',
    sourceKind: 'DIALOGUE',
    sourceId: null,
    playerSaid: '你好',
    npcSaid: '嗯。',
    content: '你跟他打了招呼，他应了一声。',
    turnId: 1,
    revision: 1,
    origin: 'GENERATED',
    ...patch,
  };
}

let nextId = 1;
function entry(patch: Partial<MemoryEntry>): MemoryEntry {
  return {
    id: nextId++,
    actorKey: 'zhoubo',
    playerSaid: null,
    npcSaid: null,
    summary: '某事',
    origin: 'AUTHORED',
    importance: 50,
    sourceKind: 'DIALOGUE',
    sourceId: null,
    stimulus: null,
    turnId: 1,
    revision: 1,
    locationKey: null,
    isPinned: false,
    isCompressed: false,
    createdAt: '2026-01-01T00:00:00Z',
    ...patch,
  };
}

// ── 一、是否写入 ────────────────────────────────────────────
section('一、是否写入');

check('空对话不写', !shouldWrite(request({ playerSaid: '', npcSaid: '  ' })));
check('只有玩家说不写也行（有内容就写）', shouldWrite(request({ npcSaid: '' })));
check('只有 NPC 答也写', shouldWrite(request({ playerSaid: '' })));

check('氛围事件不写', !shouldWrite(request({ sourceKind: 'EVENT', category: 'AMBIENT' })));
check('剧情事件写', shouldWrite(request({ sourceKind: 'EVENT', category: 'STORY' })));
check('危险事件写', shouldWrite(request({ sourceKind: 'EVENT', category: 'HAZARD' })));

check('任务进行中不写', !shouldWrite(request({ sourceKind: 'QUEST', category: 'ACTIVE' })));
check('任务完成写', shouldWrite(request({ sourceKind: 'QUEST', category: 'COMPLETED' })));
check('任务失败写', shouldWrite(request({ sourceKind: 'QUEST', category: 'FAILED' })));

check('发现总是写', shouldWrite(request({ sourceKind: 'DISCOVERY' })));
check('空传闻不写', !shouldWrite(request({ sourceKind: 'RUMOR', content: '  ' })));

// ── 二、重要度 ──────────────────────────────────────────────
section('二、重要度');

check('发现 90', importanceOf('DISCOVERY') === 90);
check('任务 80', importanceOf('QUEST') === 80);
check('世界事件 85', importanceOf('EVENT', undefined, 'WORLD') === 85);
check('剧情事件 75', importanceOf('EVENT', undefined, 'STORY') === 75);
check('氛围事件 35', importanceOf('EVENT', undefined, 'AMBIENT') === 35);
check('威胁 85', importanceOf('DIALOGUE', 'THREAT') === 85);
check('辱骂 75', importanceOf('DIALOGUE', 'INSULT') === 75);
check('中性 40', importanceOf('DIALOGUE', 'NEUTRAL') === 40);
check('未知 30', importanceOf('DIALOGUE', 'UNKNOWN') === 30);
check('传闻 45', importanceOf('RUMOR') === 45);

check('发现有资格钉住', shouldPin(importanceOf('DISCOVERY')));
check('任务有资格钉住', shouldPin(importanceOf('QUEST')));
check('中性没资格钉住', !shouldPin(importanceOf('DIALOGUE', 'NEUTRAL')));
check('阈值边界：80 钉住', shouldPin(PIN_THRESHOLD));
check('阈值边界：79 不钉住', !shouldPin(PIN_THRESHOLD - 1));

// ── 三、来源判定 ────────────────────────────────────────────
section('三、来源判定');

const authored = ['雨后上游闸口常被树枝堵住。', '工具架上有柴刀。'];

check('原样复述作者陈述 → AUTHORED',
  originOf('雨后上游闸口常被树枝堵住。', authored) === 'AUTHORED');
check('改写过的 → GENERATED',
  originOf('我记得闸口老是被树枝堵。', authored) === 'GENERATED');
check('空台词 → GENERATED', originOf(undefined, authored) === 'GENERATED');
check('前后空格不影响判定',
  originOf('  工具架上有柴刀。  ', authored) === 'AUTHORED');

// ── 四、摘要 ────────────────────────────────────────────────
section('四、摘要');

const longText = '甲'.repeat(300);
const shortSummary = summarize('DIALOGUE', longText);
check('超长被截断', shortSummary.length <= MEMORY_CHARS + 1, `${shortSummary.length}`);
check('截断后带省略号', shortSummary.endsWith('…'));

check('短文本不变', summarize('DIALOGUE', '短句') === '短句');

const discoverySummary = summarize('DISCOVERY', '灯塔日志：第一页写着「今夜无风」。后面还有很多内容。');
check('发现保留首句', discoverySummary === '灯塔日志：第一页写着「今夜无风」。', discoverySummary);

const eventSummary = summarize('EVENT', '甲'.repeat(200));
check('事件摘要不超过 100 字', eventSummary.length <= 101, `${eventSummary.length}`);

// ── 五、受众 ────────────────────────────────────────────────
section('五、受众');

const audienceInput = {
  playerKey: 'xiaoman',
  presentActors: ['zhoubo', 'agui'],
  currentLocation: 'millroom',
};

check('PLAYER_ONLY 只有玩家',
  resolveAudience({ kind: 'PLAYER_ONLY' }, audienceInput).join(',') === 'xiaoman');
check('ALL_PRESENT 含玩家和在场者',
  resolveAudience({ kind: 'ALL_PRESENT' }, audienceInput).length === 3);
check('SPECIFIC 只含指定',
  resolveAudience({ kind: 'SPECIFIC', targets: ['zhoubo'] }, audienceInput).join(',') === 'zhoubo');
check('NONE 返回空',
  resolveAudience({ kind: 'NONE' }, audienceInput).length === 0);
check('ALL_PRESENT 不重复玩家', (() => {
  const list = resolveAudience({ kind: 'ALL_PRESENT' },
    { ...audienceInput, presentActors: ['xiaoman', 'zhoubo'] });
  return list.filter((key) => key === 'xiaoman').length === 1;
})());

// ── 六、构建记忆 ────────────────────────────────────────────
section('六、构建记忆');

const dialogueMemory = buildMemory(request({ stimulus: 'NEUTRAL' }));
check('对话记忆生成成功', dialogueMemory !== null);
check('中性对话重要度 40', dialogueMemory?.importance === 40, `${dialogueMemory?.importance}`);
check('不钉住', dialogueMemory?.isPinned === false);

const unspecifiedStimulus = buildMemory(request({}));
check('未给刺激时用默认 45', unspecifiedStimulus?.importance === 45,
  `${unspecifiedStimulus?.importance}`);

const discoveryMemory = buildMemory(request({
  sourceKind: 'DISCOVERY',
  content: '灯塔日志',
  origin: 'AUTHORED',
}));
check('发现重要度 90', discoveryMemory?.importance === 90);
check('发现自动钉住', discoveryMemory?.isPinned === true);

const ambientMemory = buildMemory(request({
  sourceKind: 'EVENT', category: 'AMBIENT', content: '远处有鸟叫',
}));
check('氛围事件不生成记忆', ambientMemory === null);

const lowImportance = buildMemory(request({
  sourceKind: 'DIALOGUE', stimulus: 'UNKNOWN', content: '嗯',
}));
// UNKNOWN 是 30 分，刚好等于丢弃阈值，所以保留（30 分算"日常"档）
check('重要度等于阈值时保留', lowImportance !== null,
  `importance=${lowImportance?.importance}`);
check('UNKNOWN 重要度为 30', lowImportance?.importance === 30);

// ── 七、三通道装配 ──────────────────────────────────────────
section('七、三通道装配');

const memories: MemoryEntry[] = [
  entry({ id: 1, summary: '很久以前的事', importance: 40, isPinned: true }),
  entry({ id: 2, summary: '你问过他天气', importance: 32 }),
  entry({ id: 3, summary: '你骂了他', importance: 75 }),
  entry({ id: 4, summary: '他说闸口被树枝堵了', importance: 80 }),
  entry({ id: 5, summary: '关于绞盘的事', importance: 50 }),
  entry({ id: 6, summary: '他提过绞盘要用左手转', importance: 55 }),
];

const selected = selectMemories({ memories, topic: '绞盘怎么转' });
const selectedIds = selected.map((memory) => memory.id);

check('含钉住的', selectedIds.includes(1));
check('含最近的', selectedIds.includes(6));
check('话题相关的被选入',
  selectedIds.includes(5) || selectedIds.includes(6),
  selectedIds.join(','));
check('不超过预算条数',
  selected.length <= DEFAULT_BUDGET.pinnedMax + DEFAULT_BUDGET.recent + DEFAULT_BUDGET.related);

const budgetLimited = selectMemories({
  memories, topic: '绞盘',
  budget: { pinnedMax: 1, recent: 1, related: 1, digest: 0, maxChars: 4000 },
});
check('预算小时选得更少', budgetLimited.length <= 3, `${budgetLimited.length}`);

const charLimited = selectMemories({
  memories: memories.map((memory) => ({ ...memory, summary: '很长的内容'.repeat(50) })),
  topic: '绞盘',
  budget: { pinnedMax: 5, recent: 5, related: 5, digest: 0, maxChars: 100 },
});
check('字数预算生效', charLimited.length === 0, `${charLimited.length}`);

check('已压缩的不参与', (() => {
  const withCompressed = [...memories, entry({ id: 99, summary: '压缩过的', isCompressed: true })];
  const result = selectMemories({ memories: withCompressed, topic: '压缩' });
  return !result.some((memory) => memory.id === 99);
})());

// ── 八、分词 ────────────────────────────────────────────────
section('八、分词');

const terms = tokenize('闸口怎么转，绞盘要用左手');
check('含中文双字', terms.includes('闸口'), terms.join(','));
check('含"绞盘"', terms.includes('绞盘'));
check('过滤泛词"怎么"', !terms.includes('怎么'), terms.join(','));
check('英文数字可分词', tokenize('turn 42').includes('turn'));
check('空串返回空', tokenize('').length === 0);

// ── 九、喂给模型 ────────────────────────────────────────────
section('九、喂给模型');

const annotated = annotateForPrompt({
  ...entry({ id: 1 }),
  playerSaid: '闸口怎么转',
  npcSaid: '用左手',
  origin: 'GENERATED',
  stimulus: 'NEUTRAL',
  importance: 45,
});
check('标注含玩家说的话', annotated.playerSaid === '闸口怎么转');
check('标注含 NPC 说的话', annotated.youSaid === '用左手');
check('标注含来源', annotated.origin === 'GENERATED');
check('标注含重要度', annotated.importance === 45);

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
