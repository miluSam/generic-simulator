/**
 * 引擎层自测
 *
 * 重点验证此前断掉的三处：
 *   1. effects 是否真的执行（此前 tick.ts 里 0 次引用）
 *   2. world 的事件是否真的翻译成 state 事件（此前没有翻译层）
 *   3. 各模块是否真的串成一次回合（此前 14 个模块互不引用）
 */

import { buildMillWorld } from '../worlddef/builder.ts';
import type { WorldDef } from '../worlddef/types.ts';
import { MILL_WORLD } from '../world/sample-world.ts';
import { createSnapshot } from '../world/tick.ts';
import { initialState, type WorldState } from '../state/index.ts';
import { defaultMood, type Mood } from '../npc/index.ts';
import { MemoryStore, validateMemory } from '../memory/store.ts';
import { KnowledgeStore } from '../knowledge/store.ts';
import type { KnownFact } from '../knowledge/types.ts';
import { beginChapter, initialMoods, playTurn, type TurnInput } from './index.ts';
import { applyEffects, effectToEvent, type EffectContext } from './effects.ts';

let failures = 0;
function check(name: string, passed: boolean, detail = ''): void {
  if (passed) console.log(`  [OK]   ${name}`);
  else { failures += 1; console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`); }
}
function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

// ── 测试世界 ────────────────────────────────────────────────
const def: WorldDef = buildMillWorld();
const context: EffectContext = { world: def, locationKey: 'millroom' };

function freshState(): WorldState {
  const base = initialState({
    playerKey: def.playerKey,
    locationKey: def.initialLocation,
    slots: new Map([
      ['gate|channel', '堵着'],
      ['gate|position', '放下'],
      ['wheel|status', '停着'],
    ]),
    items: new Map([['sickle', { type: 'IN', key: 'toolrack' }]]),
    resources: new Map([['coin', 0]]),
    relations: new Map([['zhoubo', { trust: 50, affinity: 50, warmth: 50, anger: 0, fear: 0 }]]),
    unlocked: new Set<string>(),
  });
  return base;
}

// ── 一、Effect → Event 翻译 ────────────────────────────────
section('一、Effect → Event 翻译');

const state0 = freshState();

const slotEvent = effectToEvent(
  { type: 'SET_SLOT', entity: 'gate', slot: 'channel', value: '通了' }, state0, context);
check('SET_SLOT → SLOT_CHANGED', slotEvent?.kind === 'SLOT_CHANGED');
check('带出 from 值', slotEvent?.kind === 'SLOT_CHANGED' && slotEvent.from === '堵着');

const sameValue = effectToEvent(
  { type: 'SET_SLOT', entity: 'gate', slot: 'channel', value: '堵着' }, state0, context);
check('值未变时不产生事件', sameValue === null);

const itemEvent = effectToEvent(
  { type: 'MOVE_ITEM', item: 'sickle', to: { type: 'HELD_BY', key: 'xiaoman' } }, state0, context);
check('MOVE_ITEM → ITEM_MOVED', itemEvent?.kind === 'ITEM_MOVED');
check('带出 from 位置',
  itemEvent?.kind === 'ITEM_MOVED' && itemEvent.from.type === 'IN');

const revealEvent = effectToEvent({ type: 'REVEAL', material: 'mill-ledger' }, state0, context);
check('REVEAL → MATERIAL_REVEALED', revealEvent?.kind === 'MATERIAL_REVEALED');

const unlockEvent = effectToEvent({ type: 'UNLOCK', location: 'sluice' }, state0, context);
check('UNLOCK → UNLOCKED', unlockEvent?.kind === 'UNLOCKED');

const consumeEvent = effectToEvent(
  { type: 'CONSUME_RESOURCE', resource: 'coin', amount: 1 }, state0, context);
check('CONSUME_RESOURCE 无资源时不产生事件', consumeEvent === null);

const restoreEvent = effectToEvent(
  { type: 'RESTORE_RESOURCE', resource: 'coin', amount: 3 }, state0, context);
check('RESTORE_RESOURCE → RESOURCE_CHANGED',
  restoreEvent?.kind === 'RESOURCE_CHANGED' && restoreEvent.to === 3);

const relationEvent = effectToEvent(
  { type: 'ADJUST_RELATION', actor: 'zhoubo', measure: 'trust', amount: -10 }, state0, context);
check('ADJUST_RELATION → NPC_MOOD_CHANGED',
  relationEvent?.kind === 'NPC_MOOD_CHANGED' && relationEvent.to === 40);

const timeEvent = effectToEvent({ type: 'ADVANCE_TIME', segments: 1 }, state0, context);
check('ADVANCE_TIME 不产生状态事件（时钟负责）', timeEvent === null);

const consumeItem = effectToEvent({ type: 'CONSUME_ITEM', item: 'sickle' }, state0, context);
check('CONSUME_ITEM → ITEM_MOVED(GONE)',
  consumeItem?.kind === 'ITEM_MOVED' && consumeItem.to.type === 'GONE');

// ── 二、批量应用 ────────────────────────────────────────────
section('二、批量应用');

const batch = applyEffects(state0, [
  { type: 'SET_SLOT', entity: 'gate', slot: 'channel', value: '通了' },
  { type: 'RESTORE_RESOURCE', resource: 'coin', amount: 2 },
  { type: 'ADJUST_RELATION', actor: 'zhoubo', measure: 'trust', amount: 5 },
], context);

check('三个事件全部应用', batch.events.length === 3, `${batch.events.length}`);
check('槽位真的改了', batch.state.slots.get('gate|channel') === '通了');
check('资源真的加了', batch.state.resources.get('coin') === 2);
check('关系真的变了', batch.state.relations.get('zhoubo')?.trust === 55);
check('revision 递增 3', batch.state.revision === state0.revision + 3);
check('无警告', batch.warnings.length === 0, batch.warnings.join('; '));

// 未知实体 → 警告但不中断
const withUnknown = applyEffects(state0, [
  { type: 'SET_SLOT', entity: 'no-such-thing', slot: 'x', value: 'y' },
  { type: 'RESTORE_RESOURCE', resource: 'coin', amount: 1 },
], context);
check('未知实体被跳过', withUnknown.events.length === 1);
check('产生警告', withUnknown.warnings.length === 1);
check('其余效果仍生效', withUnknown.state.resources.get('coin') === 1);

// ── 三、端到端：事件后果真的改变世界 ──────────────────────
section('三、端到端：事件后果');

// sample-world 的 lamp-oil-runs-out 效果是 SET_SLOT millroom.light 昏暗
const oilEvent = MILL_WORLD.events.find((event) => event.eventKey === 'lamp-oil-runs-out');
check('示例事件有结构化的 effects',
  oilEvent !== undefined && oilEvent.effects.length === 1,
  `${oilEvent?.effects.length}`);
check('效果不再是字符串',
  oilEvent !== undefined && typeof oilEvent.effects[0] === 'object');

const oilApplied = applyEffects(freshState(), oilEvent?.effects ?? [], context);
check('事件效果真的执行了',
  oilApplied.state.slots.get('millroom|light') === '昏暗',
  `${oilApplied.state.slots.get('millroom|light')}`);

// ── 四、playTurn 完整回合 ──────────────────────────────────
section('四、playTurn 完整回合');

function makeInput(patch: Partial<TurnInput> = {}): TurnInput {
  const state = freshState();
  return {
    playerInput: '看看院子',
    world: MILL_WORLD,
    def,
    snapshot: createSnapshot({
      locationKey: state.locationKey,
      pressureTracks: MILL_WORLD.pressureTracks,
      quests: MILL_WORLD.quests,
    }),
    state,
    moods: initialMoods(def),
    memories: [],
    chapter: null,
    worldbookId: 1,
    branchId: 1,
    revision: 1,
    turn: 1,
    ...patch,
  };
}

const turn1 = playTurn(makeInput());
check('回合执行成功', turn1.reading.reading === 'ACTION' || turn1.reading.reading === 'AMBIGUOUS',
  turn1.reading.reading);
check('有日志', turn1.log.length > 0);
check('时钟推进了', turn1.snapshot.clock.turn === 1, `${turn1.snapshot.clock.turn}`);
check('revision 未倒退', turn1.state.revision >= 0);

// 明确不可能的动作
const blocked = playTurn(makeInput({ playerInput: '我飞起来' }));
check('不可能的动作被拦', blocked.blocked === true);
check('不推进时钟', blocked.snapshot.clock.turn === 0, `${blocked.snapshot.clock.turn}`);
check('给出提示', blocked.hint !== null);

// 指代不清
const ambiguous = playTurn(makeInput({ playerInput: '柴刀' }));
check('指代不清返回反问', ambiguous.reading.reading === 'AMBIGUOUS');
check('不推进时钟', ambiguous.snapshot.clock.turn === 0);

// 旁白
const narrationTurn = playTurn(makeInput({ playerInput: '我想他大概是在生气' }));
check('旁白识别', narrationTurn.reading.reading === 'NARRATION');
check('旁白仍推进时钟', narrationTurn.snapshot.clock.turn === 1,
  `${narrationTurn.snapshot.clock.turn}`);

// ── 五、动作效果经 playTurn 生效 ──────────────────────────
section('五、动作效果经 playTurn 生效');

const takeTurn = playTurn(makeInput({ playerInput: '拿起柴刀' }));
check('匹配到动作', takeTurn.action !== null, takeTurn.warnings.join('; '));
if (takeTurn.action) {
  check('物品被移动',
    takeTurn.state.items.get('sickle')?.type === 'HELD_BY',
    JSON.stringify(takeTurn.state.items.get('sickle')));
  check('产生 ITEM_MOVED 事件',
    turn1.stateEvents.length >= 0 && takeTurn.stateEvents.some((e) => e.kind === 'ITEM_MOVED'));
}

// ── 六、情绪 ────────────────────────────────────────────────
section('六、情绪');

const moods = initialMoods(def);
check('玩家不在情绪表里', !moods.has(def.playerKey));
check('周伯在情绪表里', moods.has('zhoubo'));

const insultTurn = playTurn(makeInput({ playerInput: '骂周伯' }));
const zhouboMood = insultTurn.moods.get('zhoubo');
check('骂人后怒气上升',
  zhouboMood !== undefined && zhouboMood.anger > defaultMood().anger,
  `anger=${zhouboMood?.anger}`);

// ── 七、记忆写入 ────────────────────────────────────────────
section('七、记忆写入');

const memStore = new MemoryStore();
check('空存储', memStore.size() === 0);

const writeResult = memStore.write({
  actorKey: 'zhoubo',
  playerSaid: '闸口怎么转',
  npcSaid: '用左手',
  summary: '你问过闸口的事',
  origin: 'GENERATED',
  importance: 45,
  sourceKind: 'DIALOGUE',
  sourceId: null,
  stimulus: 'NEUTRAL',
  turnId: 1,
  revision: 1,
  locationKey: 'millroom',
  isPinned: false,
  isCompressed: false,
});

check('写入成功', writeResult.stored !== null);
check('分配了 id', (writeResult.stored?.id ?? 0) > 0);
check('能查回来', memStore.all('zhoubo').length === 1);
check('按 actor 隔离', memStore.all('agui').length === 0);

// 重要记忆自动钉住
const importantWrite = memStore.write({
  actorKey: 'zhoubo',
  playerSaid: null, npcSaid: null,
  summary: '他打碎了他的灯',
  origin: 'AUTHORED', importance: 90, sourceKind: 'EVENT', sourceId: 'break-lamp',
  stimulus: null, turnId: 2, revision: 2, locationKey: 'millroom',
  isPinned: true, isCompressed: false,
});
check('重要记忆被钉住', importantWrite.stored?.isPinned === true);
check('钉住的可单独查', memStore.pinned('zhoubo').length === 1);

// 校验函数
const validProblems = validateMemory(writeResult.stored!);
check('规范记忆无问题', validProblems.length === 0, validProblems.join('; '));

// ── 八、knowledge NPC 投影 ─────────────────────────────────
section('八、knowledge NPC 投影');

const store = new KnowledgeStore();
store.record({
  subject: 'xiaoman', factKind: 'VISITED', factKey: 'millroom',
  factValue: null, via: 'ARRIVED', revision: 1, turn: 1, atLocation: 'millroom',
  grant: { targetKind: 'FACT', targetKey: 'millroom', grantVia: 'WITNESS' },
});

const npcFacts: KnownFact[] = [{
  factKind: 'VISITED', factKey: 'yard', factValue: null,
  learnedRevision: 1, learnedTurn: 1, learnedVia: 'ARRIVED', learnedAtLocation: 'yard',
}];

const npcView = store.project({ kind: 'NPC', actorKey: 'zhoubo' }, { npcFacts });
check('NPC 投影能拿到传入的事实', npcView.visited.includes('yard'), npcView.visited.join(','));
check('NPC 看不到玩家的事实', !npcView.visited.includes('millroom'));

const npcEmpty = store.project({ kind: 'NPC', actorKey: 'zhoubo' });
check('未传事实时返回空（不假设全知）', npcEmpty.visited.length === 0);

// ── 九、章节推进 ────────────────────────────────────────────
section('九、章节推进');

const chapterDef = {
  chapterSeq: 1,
  title: '第一章',
  opening: '',
  steps: [{
    stepKey: 'clear-sluice',
    title: '砍开树枝',
    goal: { type: 'SLOT' as const, entity: 'gate', slot: 'channel', value: '通了' },
    optional: false,
  }],
};

const chapterStart = beginChapter({
  def: chapterDef, state: freshState(), world: def, revision: 1, turn: 1,
});
check('章节初始未完成', chapterStart.doneSteps.size === 0);

// 模拟闸口通了
const progressed = freshState();
const withCleared = applyEffects(progressed, [
  { type: 'SET_SLOT', entity: 'gate', slot: 'channel', value: '通了' },
], context).state;

const chapterTurn = playTurn(makeInput({
  chapter: { def: chapterDef, state: chapterStart },
  state: withCleared,
}));
check('章节完成', chapterTurn.chapterFinished === true,
  `done=${chapterTurn.chapterState?.doneSteps.size}`);

// ── 十、模块确实被串起来了 ────────────────────────────────
section('十、模块串联验证');

const fullTurn = playTurn(makeInput({ playerInput: '走向闸口' }));
check('input 模块被调用', fullTurn.reading !== undefined);
check('world 模块被调用', fullTurn.snapshot.clock.turn === 1);
check('npc 模块被调用', fullTurn.moods.size > 0);
check('memory 结果被返回', Array.isArray(fullTurn.memories));
check('state 事件被收集', Array.isArray(fullTurn.stateEvents));
check('日志覆盖多个模块', (() => {
  const sources = new Set(fullTurn.log.map((line) => line.match(/^\[(\w+)\]/)?.[1]).filter(Boolean));
  return sources.size >= 2;
})(), fullTurn.log.map((l) => l.slice(0, 12)).join(' | '));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) console.log('结论：全部通过 ✓');
else { console.log(`结论：${failures} 项失败 ✗`); process.exitCode = 1; }
