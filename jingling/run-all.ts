/**
 * 全量自测
 *
 * 用法：node run-all.ts
 * 任一模块失败时进程退出码非 0。
 */

import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));

const MODULES = [
  'world',
  'worlddef',
  'state',
  'dice',
  'knowledge',
  'npc',
  'memory',
  'engine',
  'situation',
  'location',
  'chapter',
  'input',
  'narrative',
  'audit',
  'visual',
] as const;

let failed = 0;
const summary: { module: string; ok: boolean; passed: number }[] = [];

for (const moduleName of MODULES) {
  const script = join(here, moduleName, 'selftest.ts');
  const result = spawnSync(process.execPath, [script], { encoding: 'utf8' });

  const output = `${result.stdout ?? ''}${result.stderr ?? ''}`;
  const passedCount = (output.match(/\[OK\]/g) ?? []).length;
  const failedCount = (output.match(/\[FAIL\]/g) ?? []).length;
  const ok = result.status === 0 && failedCount === 0;

  if (!ok) {
    failed += 1;
    console.log(`\n${'!'.repeat(64)}`);
    console.log(`模块 ${moduleName} 失败：`);
    console.log(output.split('\n').filter((line) => line.includes('[FAIL]')).join('\n'));
  }

  summary.push({ module: moduleName, ok, passed: passedCount });
}

console.log(`\n${'='.repeat(64)}`);
console.log('全量自测汇总');
console.log('='.repeat(64));

let total = 0;
for (const item of summary) {
  total += item.passed;
  const mark = item.ok ? '✓' : '✗';
  console.log(`  ${mark} ${item.module.padEnd(12)} ${String(item.passed).padStart(4)} 项`);
}

console.log('-'.repeat(64));
console.log(`  合计 ${total} 项，${failed === 0 ? '全部通过 ✓' : `${failed} 个模块失败 ✗`}`);

process.exitCode = failed === 0 ? 0 : 1;
