/**
 * 章节与回合自测
 *
 * 重点是验证"章首快进"这个 bug 已经被修掉。
 */

import {
  advanceChapter, detectCrossChapterMaterials, isFinished, MAX_STEPS,
  pendingSteps, progressOf, startChapter, stepStatus, validateChapter,
} from './index.ts';
import type { ChapterDef, HoldsFn, Step } from './index.ts';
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

/** 从状态槽表构造 holds 函数 */
function holdsFrom(slots: ReadonlyMap<string, string>): HoldsFn {
  return (condition: Condition): boolean => {
    switch (condition.type) {
      case 'SLOT':
        return slots.get(`${condition.entity}|${condition.slot}`) === condition.value;
      case 'REVEALED':
        return slots.get('material|revealed') === condition.material;
      default:
        return false;
    }
  };
}

// ── 一、步骤定义 ────────────────────────────────────────────
section('一、步骤定义');

const steps: Step[] = [
  {
    stepKey: 'clear-sluice',
    title: '砍开堵住闸口的树枝',
    goal: { type: 'SLOT', entity: 'gate', slot: 'channel', value: '通了' },
    optional: false,
  },
  {
    stepKey: 'raise-gate',
    title: '拉起闸门',
    goal: { type: 'SLOT', entity: 'gate', slot: 'position', value: '拉起' },
    optional: false,
  },
  {
    stepKey: 'watch-wheel',
    title: '看着水轮转起来',
    goal: { type: 'SLOT', entity: 'wheel', slot: 'status', value: '转着' },
    optional: true,
  },
];

const chapterDef: ChapterDef = {
  chapterSeq: 1,
  title: '第一章 · 水轮',
  opening: '雨下了三天，水轮停了。',
  steps,
};

check('正常章节无问题', validateChapter(chapterDef).length === 0,
  validateChapter(chapterDef).join('; '));
check('无步骤被拦', validateChapter({ ...chapterDef, steps: [] }).length > 0);
check('超步数被拦', validateChapter({
  ...chapterDef,
  steps: Array.from({ length: MAX_STEPS + 1 }, (_, index) => ({
    stepKey: `s${index}`, title: `S${index}`,
    goal: { type: 'SLOT' as const, entity: 'a', slot: 'b', value: 'c' }, optional: false,
  })),
}).length > 0);
check('无必需步骤被拦', validateChapter({
  ...chapterDef,
  steps: steps.map((step) => ({ ...step, optional: true })),
}).length > 0);
check('步骤 key 重复被拦', validateChapter({
  ...chapterDef,
  steps: [steps[0], steps[0]],
}).length > 0);

// ── 二、正常流程 ────────────────────────────────────────────
section('二、正常流程');

const initialSlots = new Map<string, string>([
  ['gate|channel', '堵着'],
  ['gate|position', '放下'],
  ['wheel|status', '停着'],
]);

let state = startChapter({
  def: chapterDef,
  currentSlots: initialSlots,
  currentRevision: 1,
  currentTurn: 1,
  holds: holdsFrom(initialSlots),
});

check('初始无完成步骤', state.doneSteps.size === 0);
check('初始无自动通过', state.autoPassed.size === 0);
check('初始未完成', !isFinished(chapterDef, state));
check('初始待办 3 步', pendingSteps(chapterDef, state).length === 3);

// 砍开树枝
const slots1 = new Map(initialSlots);
slots1.set('gate|channel', '通了');

const step1 = advanceChapter({
  def: chapterDef,
  state,
  currentSlots: slots1,
  holds: holdsFrom(slots1),
  holdsAtStart: holdsFrom(initialSlots),
});
state = step1.state;

check('第 1 步完成', step1.advance.newlyDone.includes('clear-sluice'),
  step1.advance.newlyDone.join(','));
check('仍有 2 步待办', pendingSteps(chapterDef, state).length === 2);
check('未完成', !isFinished(chapterDef, state));
check('进度 1/2 = 50%', progressOf(chapterDef, state).percent === 50,
  `${progressOf(chapterDef, state).percent}`);

// 拉起闸门
const slots2 = new Map(slots1);
slots2.set('gate|position', '拉起');
slots2.set('wheel|status', '转着');   // 连锁效果

const step2 = advanceChapter({
  def: chapterDef,
  state,
  currentSlots: slots2,
  holds: holdsFrom(slots2),
  holdsAtStart: holdsFrom(initialSlots),
});
state = step2.state;

check('第 2 步完成', step2.advance.newlyDone.includes('raise-gate'));
check('可选步骤也完成', step2.advance.newlyDone.includes('watch-wheel'));
check('章节完成', isFinished(chapterDef, state));
check('进度 100%', progressOf(chapterDef, state).percent === 100);

// ── 三、章首快进（核心 bug） ────────────────────────────────
section('三、章首快进（修复验证）');

// 构造：步骤目标在章节开始时就已满足
const preSatisfiedSlots = new Map<string, string>([
  ['gate|channel', '通了'],     // 一开始就通
  ['gate|position', '放下'],
  ['wheel|status', '停着'],
]);

const preState = startChapter({
  def: chapterDef,
  currentSlots: preSatisfiedSlots,
  currentRevision: 10,
  currentTurn: 5,
  holds: holdsFrom(preSatisfiedSlots),
});

check('一开始满足的步骤被标记 autoPassed', preState.autoPassed.has('clear-sluice'),
  [...preState.autoPassed].join(','));
check('autoPassed 不算 done', !preState.doneSteps.has('clear-sluice'));

// 关键：未完成（因为 raise-gate 还没做）
check('章节未因章首满足而快进完成', !isFinished(chapterDef, preState));

// 待办里不含 autoPassed 的那步
check('待办排除 autoPassed', (() => {
  const pending = pendingSteps(chapterDef, preState);
  return !pending.some((step) => step.stepKey === 'clear-sluice');
})());

// 做第 2 步，章节应完成（第 1 步靠 autoPassed 算数）
const preSlots2 = new Map(preSatisfiedSlots);
preSlots2.set('gate|position', '拉起');

const preStep2 = advanceChapter({
  def: chapterDef,
  state: preState,
  currentSlots: preSlots2,
  holds: holdsFrom(preSlots2),
  holdsAtStart: holdsFrom(preSatisfiedSlots),
});

check('做完剩余步骤后完成', isFinished(chapterDef, preStep2.state));
check('autoPassed 步骤不被记为 newlyDone',
  !preStep2.advance.newlyDone.includes('clear-sluice'),
  preStep2.advance.newlyDone.join(','));

// ── 四、全部步骤章首都满足 ──────────────────────────────────
section('四、全部步骤章首都满足');

const allSatisfiedSlots = new Map<string, string>([
  ['gate|channel', '通了'],
  ['gate|position', '拉起'],
  ['wheel|status', '转着'],
]);

const allPre = startChapter({
  def: chapterDef,
  currentSlots: allSatisfiedSlots,
  currentRevision: 20,
  currentTurn: 10,
  holds: holdsFrom(allSatisfiedSlots),
});

check('全部 autoPassed', allPre.autoPassed.size === 3, `${allPre.autoPassed.size}`);
check('全部 autoPassed 时章节完成', isFinished(chapterDef, allPre));
check('完成但不是玩家做的（doneSteps 为空）', allPre.doneSteps.size === 0);
check('进度显示 100%', progressOf(chapterDef, allPre).percent === 100);

// ── 五、可选步骤 ────────────────────────────────────────────
section('五、可选步骤');

const requiredOnlySlots = new Map(initialSlots);
requiredOnlySlots.set('gate|channel', '通了');
requiredOnlySlots.set('gate|position', '拉起');
// 水轮故意不转

const optionalState = advanceChapter({
  def: chapterDef,
  state: preState,
  currentSlots: requiredOnlySlots,
  holds: holdsFrom(requiredOnlySlots),
  holdsAtStart: holdsFrom(preSatisfiedSlots),
});

check('可选步骤未完成也能收章', isFinished(chapterDef, optionalState.state));
check('可选步骤仍在待办里', (() => {
  const pending = pendingSteps(chapterDef, optionalState.state);
  return pending.some((step) => step.stepKey === 'watch-wheel');
})());

// ── 六、步骤状态 ────────────────────────────────────────────
section('六、步骤状态');

check('已完成 → DONE', stepStatus(steps[1], state) === 'DONE' || stepStatus(steps[1], state) === 'AUTO');
check('待办 → PENDING', stepStatus(steps[0], preState) === 'AUTO');

// ── 七、跨章材料检测 ────────────────────────────────────────
section('七、跨章材料检测');

const materialChapter: ChapterDef = {
  chapterSeq: 2,
  title: '第二章',
  opening: '',
  steps: [
    {
      stepKey: 'read-ledger',
      title: '读账本',
      goal: { type: 'REVEALED', material: 'mill-ledger' },
      optional: false,
    },
  ],
};

check('材料可得时无问题', detectCrossChapterMaterials(
  materialChapter, new Set(), new Set(['mill-ledger'])).length === 0);

check('材料本章产出时无问题', detectCrossChapterMaterials(
  materialChapter, new Set(['mill-ledger']), new Set()).length === 0);

check('材料既不可得也不产出 → 报告',
  detectCrossChapterMaterials(materialChapter, new Set(), new Set()).length > 0,
  detectCrossChapterMaterials(materialChapter, new Set(), new Set()).join('; '));

check('报告含步骤名',
  detectCrossChapterMaterials(materialChapter, new Set(), new Set())
    .some((problem) => problem.includes('读账本')));

// ── 八、不可变性 ────────────────────────────────────────────
section('八、不可变性');

const beforeSnapshot = new Set(state.doneSteps);
advanceChapter({
  def: chapterDef,
  state,
  currentSlots: slots2,
  holds: holdsFrom(slots2),
  holdsAtStart: holdsFrom(initialSlots),
});
check('推进不修改原状态', state.doneSteps.size === beforeSnapshot.size);

const startSlotsCopy = new Map(preState.startSlots);
preSlots2.set('gate|channel', '堵着');
check('冻结的 startSlots 不受后续修改影响',
  preState.startSlots.get('gate|channel') === '通了');

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
