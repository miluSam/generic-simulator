/**
 * 章节与回合
 *
 * 对应规格：spec/03-章节与回合.md
 *
 * 本模块修的是审计里确认的一个真 bug：
 *   现状 play.rs:145 在遍历事件之前就调 advance(&state, &mut done)，
 *   导致"章节可能一开始就被判定为完成"，玩家卡在步骤零。
 *
 * 修法：
 *   1. 冻结 startState（章节开始时的状态）
 *   2. 步骤归属 = !start.holds(goal) && current.holds(goal)
 *   3. 一开始就满足的步骤标 autoPassed，提示但不阻塞
 */

import type { Condition } from '../worlddef/types.ts';

/** 一个步骤 */
export interface Step {
  readonly stepKey: string;
  readonly title: string;
  /** 完成条件 */
  readonly goal: Condition;
  /** 是否可选 */
  readonly optional: boolean;
}

/** 章节定义 */
export interface ChapterDef {
  readonly chapterSeq: number;
  readonly title: string;
  readonly opening: string;
  readonly steps: readonly Step[];
}

/** 章节运行状态 */
export interface ChapterState {
  readonly chapterSeq: number;
  /** 冻结的初始状态快照（序列化后的状态槽） */
  readonly startSlots: ReadonlyMap<string, string>;
  readonly startRevision: number;
  /** 已完成的步骤 */
  readonly doneSteps: ReadonlySet<string>;
  /** 一开始就满足的步骤 */
  readonly autoPassed: ReadonlySet<string>;
  readonly startedTurn: number;
}

/** 单次推进的结果 */
export interface StepAdvance {
  readonly newlyDone: readonly string[];
  readonly stillPending: readonly string[];
  readonly autoPassed: readonly string[];
  readonly finished: boolean;
}

/** 步骤上限 */
export const MAX_STEPS = 6;

/**
 * 判定条件是否成立。
 * 只支持章节步骤用得到的两种——章节不关心复杂的实体关系。
 */
export type HoldsFn = (condition: Condition) => boolean;

/**
 * 开始一个章节。
 *
 * 关键：立刻把当前状态冻结成 startSlots。
 * 之后判定"是否完成"都基于"相对开始时的变化"，而不是"当前是否满足"。
 */
export function startChapter(input: {
  readonly def: ChapterDef;
  readonly currentSlots: ReadonlyMap<string, string>;
  readonly currentRevision: number;
  readonly currentTurn: number;
  readonly holds: HoldsFn;
}): ChapterState {
  const autoPassed = new Set<string>();
  for (const step of input.def.steps) {
    if (input.holds(step.goal)) {
      autoPassed.add(step.stepKey);
    }
  }

  return {
    chapterSeq: input.def.chapterSeq,
    startSlots: new Map(input.currentSlots),
    startRevision: input.currentRevision,
    doneSteps: new Set<string>(),
    autoPassed,
    startedTurn: input.currentTurn,
  };
}

/**
 * 推进步骤。
 *
 * 步骤归属规则：`!startHolds(goal) && currentHolds(goal)`
 *   —— 开始时就已经成立的，不算"玩家做到的"
 */
export function advanceChapter(input: {
  readonly def: ChapterDef;
  readonly state: ChapterState;
  readonly currentSlots: ReadonlyMap<string, string>;
  readonly holds: HoldsFn;
  /** 在章节开始状态上求值的函数 */
  readonly holdsAtStart: HoldsFn;
}): { readonly state: ChapterState; readonly advance: StepAdvance } {
  const newlyDone: string[] = [];
  const stillPending: string[] = [];

  const done = new Set(input.state.doneSteps);

  for (const step of input.def.steps) {
    if (done.has(step.stepKey)) continue;

    const satisfiedNow = input.holds(step.goal);
    const satisfiedAtStart = input.holdsAtStart(step.goal);

    // 开始时就已经满足 → 这一步不是玩家做的，不标记完成
    if (satisfiedAtStart) {
      continue;
    }

    if (satisfiedNow) {
      done.add(step.stepKey);
      newlyDone.push(step.stepKey);
    } else {
      stillPending.push(step.stepKey);
    }
  }

  const nextState: ChapterState = { ...input.state, doneSteps: done };

  return {
    state: nextState,
    advance: {
      newlyDone,
      stillPending,
      autoPassed: [...input.state.autoPassed],
      finished: isFinished(input.def, nextState),
    },
  };
}

/**
 * 章节是否完成。
 *
 * 只有"必需步骤"全部完成才算完成；可选步骤不影响。
 * 注意：**必须**步骤如果一开始就满足，会被 autoPassed 记下，
 * 所以不会阻塞 —— 但也不会被算作"玩家完成"。
 */
export function isFinished(def: ChapterDef, state: ChapterState): boolean {
  return def.steps
    .filter((step) => !step.optional)
    .every((step) => state.doneSteps.has(step.stepKey) || state.autoPassed.has(step.stepKey));
}

/**
 * 当前还有哪些步骤需要玩家做。
 */
export function pendingSteps(def: ChapterDef, state: ChapterState): Step[] {
  return def.steps.filter((step) =>
    !state.doneSteps.has(step.stepKey) && !state.autoPassed.has(step.stepKey),
  );
}

/**
 * 进度描述，给 UI 用。
 */
export function progressOf(def: ChapterDef, state: ChapterState): {
  readonly done: number;
  readonly total: number;
  readonly percent: number;
} {
  const required = def.steps.filter((step) => !step.optional);
  const done = required.filter((step) =>
    state.doneSteps.has(step.stepKey) || state.autoPassed.has(step.stepKey)).length;

  return {
    done,
    total: required.length,
    percent: required.length === 0 ? 100 : Math.round((done / required.length) * 100),
  };
}

/**
 * 校验章节定义。
 */
export function validateChapter(def: ChapterDef): string[] {
  const problems: string[] = [];

  if (def.steps.length === 0) {
    problems.push('章节至少要有一个步骤');
  }
  if (def.steps.length > MAX_STEPS) {
    problems.push(`章节步骤最多 ${MAX_STEPS} 个，当前 ${def.steps.length}`);
  }

  const keys = new Set<string>();
  for (const step of def.steps) {
    if (keys.has(step.stepKey)) {
      problems.push(`步骤标识「${step.stepKey}」重复`);
    }
    keys.add(step.stepKey);

    if (step.title.trim().length === 0) {
      problems.push(`步骤「${step.stepKey}」缺少标题`);
    }
  }

  const required = def.steps.filter((step) => !step.optional);
  if (required.length === 0) {
    problems.push('至少要有一个必需步骤，否则章节一开始就算完成');
  }

  if (def.title.trim().length === 0) {
    problems.push('章节标题不能为空');
  }

  return problems;
}

/**
 * 检测"历史材料型步骤"：目标是 REVEALED 条件，但该材料在本章拿不到。
 * 这是审计里提到的"跨章材料"问题。
 */
export function detectCrossChapterMaterials(
  def: ChapterDef,
  producedMaterials: ReadonlySet<string>,
  availableMaterials: ReadonlySet<string>,
): string[] {
  const problems: string[] = [];

  for (const step of def.steps) {
    if (step.goal.type !== 'REVEALED') continue;

    const material = step.goal.material;
    if (producedMaterials.has(material)) continue;
    if (availableMaterials.has(material)) continue;

    problems.push(
      `步骤「${step.title}」需要材料「${material}」，但本章既不产出也不可得`,
    );
  }

  return problems;
}

/** 步骤状态的可读名 */
export function stepStatus(
  step: Step,
  state: ChapterState,
): 'DONE' | 'AUTO' | 'PENDING' {
  if (state.doneSteps.has(step.stepKey)) return 'DONE';
  if (state.autoPassed.has(step.stepKey)) return 'AUTO';
  return 'PENDING';
}
