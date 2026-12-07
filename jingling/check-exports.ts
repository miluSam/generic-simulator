/**
 * 导出完整性检查
 *
 * 背景：Node 的 type-stripping 只剥离类型标注，不做类型检查。
 * 本环境没有 tsc，所以无法验证类型正确性。
 * 但可以验证一件更基础的事：**每个模块的导出是否真实存在、可加载、可调用**。
 *
 * 能抓住的问题：
 *   · 循环依赖导致的 undefined 导出
 *   · 拼写错误的导出名
 *   · 模块顶层抛错（如引用了不存在的常量）
 *   · 函数签名与调用不一致（抽查）
 *
 * 抓不住的问题：
 *   · 类型不匹配（这是 tsc 的事）
 *   · 泛型约束错误
 *
 * 用法：node check-exports.ts
 */

import { readdirSync, statSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));

/** 需要检查的模块（目录名 → 入口文件） */
const MODULES: { name: string; entry: string }[] = [
  { name: 'world', entry: 'world/index.ts' },
  { name: 'worlddef', entry: 'worlddef/index.ts' },
  { name: 'state', entry: 'state/index.ts' },
  { name: 'dice', entry: 'dice/index.ts' },
  { name: 'knowledge', entry: 'knowledge/index.ts' },
  { name: 'npc', entry: 'npc/index.ts' },
  { name: 'memory', entry: 'memory/index.ts' },
  { name: 'engine', entry: 'engine/index.ts' },
  { name: 'situation', entry: 'situation/index.ts' },
  { name: 'location', entry: 'location/index.ts' },
  { name: 'chapter', entry: 'chapter/index.ts' },
  { name: 'input', entry: 'input/index.ts' },
  { name: 'narrative', entry: 'narrative/index.ts' },
  { name: 'audit', entry: 'audit/index.ts' },
  { name: 'visual', entry: 'visual/index.ts' },
];

/**
 * 不是 TS 模块的目录，检查时跳过。
 * core-rs 是 Rust crate，用 cargo test 验证；
 * node_modules 是依赖，不参与本项目的模块检查。
 */
const NON_TS_DIRS = new Set(['core-rs', 'node_modules']);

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

section('一、模块可加载性');

const loaded: Record<string, Record<string, unknown>> = {};

for (const module of MODULES) {
  const path = join(here, module.entry);
  try {
    const namespace = await import(pathToFileURL(path).href);
    loaded[module.name] = namespace as Record<string, unknown>;

    const exportNames = Object.keys(namespace);
    const undefinedExports = exportNames.filter((key) => namespace[key] === undefined);

    check(
      `${module.name} 可加载（${exportNames.length} 个导出）`,
      exportNames.length > 0 && undefinedExports.length === 0,
      undefinedExports.length > 0 ? `undefined: ${undefinedExports.join(',')}` : '无导出',
    );
  } catch (error) {
    failures += 1;
    const message = error instanceof Error ? error.message : String(error);
    console.log(`  [FAIL] ${module.name} 加载失败 —— ${message.slice(0, 120)}`);
  }
}

section('二、导出分类统计');

for (const module of MODULES) {
  const namespace = loaded[module.name];
  if (!namespace) continue;

  let functions = 0;
  let classes = 0;
  let constants = 0;
  for (const value of Object.values(namespace)) {
    if (typeof value === 'function') {
      // 用 toString 区分 class 与普通函数
      const source = String(value);
      if (source.startsWith('class ')) classes += 1;
      else functions += 1;
    } else {
      constants += 1;
    }
  }
  console.log(
    `  ${module.name.padEnd(12)} 函数 ${String(functions).padStart(3)} / 类 ${classes} / 常量 ${constants}`,
  );
}

section('三、关键函数可调用性抽查');

/** 抽查：调用后应返回预期类型的函数 */
const probes: { module: string; name: string; args: unknown[]; expect: string }[] = [
  { module: 'world', name: 'deriveSeed', args: [{ worldbookId: 1, branchId: 1, revision: 1, key: 'k' }], expect: 'bigint' },
  { module: 'world', name: 'advanceClock', args: [{ turn: 0, day: 1, phaseIndex: 0, turnsInPhase: 0 }, { phases: ['a', 'b'], turnsPerPhase: 2 }], expect: 'object' },
  { module: 'dice', name: 'abilityModifier', args: [16], expect: 'number' },
  { module: 'dice', name: 'proficiencyBonus', args: [5], expect: 'number' },
  { module: 'dice', name: 'cocThresholds', args: [65], expect: 'object' },
  { module: 'worlddef', name: 'buildMillWorld', args: [], expect: 'object' },
  { module: 'location', name: 'dangerLevel', args: [50], expect: 'string' },
  { module: 'npc', name: 'defaultMood', args: [], expect: 'object' },
  { module: 'npc', name: 'moodWord', args: [{ anger: 0, fear: 0, warmth: 50, trust: 50, affinity: 50, apologyCount: 0, repairBudget: 0 }], expect: 'string' },
  { module: 'memory', name: 'tokenize', args: ['闸口怎么转'], expect: 'object' },
  { module: 'situation', name: 'shiftStance', args: ['NEUTRAL', 1], expect: 'string' },
  { module: 'situation', name: 'effectiveReputation', args: [{ global: 50 }], expect: 'number' },
  { module: 'chapter', name: 'startChapter', args: [{ def: { chapterSeq: 1, title: 't', opening: '', steps: [{ stepKey: 's', title: 'S', goal: { type: 'AT', location: 'l' }, optional: false }] }, currentSlots: new Map([['a|b', 'c']]), currentRevision: 1, currentTurn: 1, holds: () => true }], expect: 'object' },
  { module: 'input', name: 'parseInput', args: ['拿起柴刀'], expect: 'object' },
  { module: 'audit', name: 'classifyError', args: ['timeout'], expect: 'string' },
  { module: 'visual', name: 'supportsNegative', args: ['OPENAI'], expect: 'boolean' },
  { module: 'state', name: 'initialState', args: [{ playerKey: 'p', locationKey: 'l', slots: new Map(), items: new Map(), resources: new Map(), relations: new Map(), unlocked: new Set() }], expect: 'object' },
  { module: 'knowledge', name: 'slotFactKey', args: ['a', 'b'], expect: 'string' },
];

for (const probe of probes) {
  const namespace = loaded[probe.module];
  if (!namespace) {
    check(`${probe.module}.${probe.name}`, false, '模块未加载');
    continue;
  }

  const fn = namespace[probe.name];
  if (typeof fn !== 'function') {
    check(`${probe.module}.${probe.name}`, false, `不是函数（${typeof fn}）`);
    continue;
  }

  try {
    const result = (fn as (...args: unknown[]) => unknown)(...probe.args);
    const actualType = result === null ? 'null' : typeof result;
    check(
      `${probe.module}.${probe.name} 返回 ${probe.expect}`,
      actualType === probe.expect,
      `实际 ${actualType}`,
    );
  } catch (error) {
    failures += 1;
    const message = error instanceof Error ? error.message : String(error);
    console.log(`  [FAIL] ${probe.module}.${probe.name} 抛错 —— ${message.slice(0, 100)}`);
  }
}

section('四、跨模块依赖一致性');

// ★ 检查方向：验证"提供方模块是否给出了被依赖的导出"，
//   而不是"依赖方自己的导出里有没有"——后者是逻辑错误（本脚本第一版写反了）。
const crossChecks: { provider: string; consumer: string; needs: string[] }[] = [
  {
    provider: 'world',
    consumer: 'dice',
    needs: ['deriveSeed', 'seedToStorageString', 'DeterministicRng', 'pickWeighted'],
  },
  {
    provider: 'world',
    consumer: 'npc/memory/situation',
    needs: ['deriveSeed', 'DeterministicRng'],
  },
  {
    provider: 'worlddef',
    consumer: 'knowledge/npc/memory/chapter',
    needs: ['checkCondition', 'checkEffect', 'buildMillWorld'],
  },
  {
    provider: 'npc',
    consumer: 'chapter/input',
    needs: ['defaultMood', 'applyStimulus'],
  },
  {
    provider: 'memory',
    consumer: 'audit',
    needs: ['importanceOf', 'summarize'],
  },
];

for (const item of crossChecks) {
  const namespace = loaded[item.provider];
  if (!namespace) {
    check(`${item.provider} 为 ${item.consumer} 提供导出`, false, '提供方未加载');
    continue;
  }

  const missing = item.needs.filter((name) => !(name in namespace));
  check(
    `${item.provider} 为 ${item.consumer} 提供 ${item.needs.length} 个导出`,
    missing.length === 0,
    missing.length > 0 ? `缺 ${missing.join(',')}` : '',
  );
}

section('五、文件清单一致性');

const dirs = readdirSync(here).filter((name) => {
  const path = join(here, name);
  return statSync(path).isDirectory() && !name.startsWith('.');
});

for (const dir of LOADED_DIRS_NOT_IN_MODULES(dirs)) {
  check(`目录 ${dir}/ 已登记到 MODULES`, false, '有目录但没有对应的检查项');
}

function LOADED_DIRS_NOT_IN_MODULES(allDirs: string[]): string[] {
  const known = new Set(MODULES.map((module) => module.name));
  for (const dir of NON_TS_DIRS) known.add(dir);
  return allDirs.filter((dir) => !known.has(dir));
}

const missingEntry = MODULES.filter((module) => {
  try {
    statSync(join(here, module.entry));
    return false;
  } catch {
    return true;
  }
});
check('所有登记的入口文件都存在', missingEntry.length === 0,
  missingEntry.map((module) => module.entry).join(', '));

section('六、汇总');

const totalExports = Object.values(loaded).reduce(
  (sum, namespace) => sum + Object.keys(namespace).length, 0);

console.log(`  模块 ${Object.keys(loaded).length} / 导出 ${totalExports}`);
console.log('  注意：本检查不替代 tsc。类型正确性需要 `tsc --noEmit`。');

console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
