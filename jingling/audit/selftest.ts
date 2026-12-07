/**
 * 审计模块自测
 */

import {
  assemblePrompt, auditRedlines, classifyError, containsSecret, describeError,
  layerBreakdown, redact, splitLayers, summarizeCost, verifySplit,
} from './index.ts';
import type { LlmCallRecord } from './index.ts';

let failures = 0;
function check(name: string, passed: boolean, detail = ''): void {
  if (passed) console.log(`  [OK]   ${name}`);
  else { failures += 1; console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`); }
}
function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

function makeRecord(patch: Partial<LlmCallRecord> = {}): LlmCallRecord {
  return {
    callId: 'call-1', worldbookId: 1, branchId: 1, turnId: 1, revision: 1,
    skill: 'narrator', modelName: 'gpt-4',
    promptSystem: '你是旁白。',
    promptAuthor: '河湾磨坊。',
    promptWorldKnowledge: '',
    promptMemory: '',
    promptScene: '磨房，石磨。',
    promptNpc: '',
    promptHistory: '',
    promptInput: '拿起柴刀',
    responseText: '你拿起了柴刀。',
    temperature: 0.8, maxTokens: 2000,
    promptTokens: 120, completionTokens: 40, latencyMs: 800,
    status: 'OK', errorKind: null, errorMessage: null,
    createdAt: '2026-01-01T00:00:00Z',
    ...patch,
  };
}

// ── 一、拼装与拆列 ──────────────────────────────────────────
section('一、拼装与拆列');

const assembled = assemblePrompt({
  SYSTEM: '你是旁白。',
  AUTHOR: '河湾磨坊。',
  SCENE: '磨房。',
  INPUT: '拿起柴刀',
});

check('系统走 system 字段', assembled.system === '你是旁白。');
check('其余进 user', assembled.user.includes('河湾磨坊') && assembled.user.includes('拿起柴刀'));
check('总字数正确', assembled.totalChars === assembled.system.length + assembled.user.length);
check('各层字数统计', assembled.byLayer.AUTHOR === 5, `${assembled.byLayer.AUTHOR}`);
check('空层记 0', assembled.byLayer.MEMORY === 0);

const record = makeRecord();
const layers = splitLayers(record);
check('拆列含系统', layers.SYSTEM === '你是旁白。');
check('拆列含输入', layers.INPUT === '拿起柴刀');

// 关键：拆列必须能拼回原文
const original = '你是旁白。\n\n河湾磨坊。\n\n磨房，石磨。\n\n拿起柴刀';
const verification = verifySplit(makeRecord({
  promptSystem: '你是旁白。', promptAuthor: '河湾磨坊。',
  promptScene: '磨房，石磨。', promptInput: '拿起柴刀',
}), original);
check('拆列能拼回原文', verification.matches === true, verification.detail);

const lossy = verifySplit(makeRecord({ promptHistory: '' }), original + '\n\n被丢掉的历史');
check('丢内容能被发现', lossy.matches === false, lossy.detail);
check('报告缺字数', lossy.missingChars > 0, `${lossy.missingChars}`);

// ── 二、脱敏 ────────────────────────────────────────────────
section('二、脱敏');

const withKey = '请求头 Authorization: Bearer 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';
const redacted = redact(withKey);
check('密钥被脱敏', !redacted.text.includes('ghp_ExQZvYd6'));
check('脱敏后留标记', redacted.text.includes('[已脱敏:'));
check('报告命中项', redacted.hits.length > 0, redacted.hits.join(','));

check('openai key 也能脱敏',
  !redact('sk-abcdefghijklmnopqrstuvwxyz123456').text.includes('abcdefghij'));
check('password 脱敏',
  !redact('password=secret123').text.includes('secret123'));

check('检测含密钥', containsSecret('key: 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').length > 0);
check('干净文本不误报', containsSecret('这是一段普通的中文').length === 0);
check('多次调用不残留状态', (() => {
  const text = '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';
  const first = containsSecret(text).length;
  const second = containsSecret(text).length;
  return first === second;
})());

// ── 三、成本统计 ────────────────────────────────────────────
section('三、成本统计');

const records: LlmCallRecord[] = [
  makeRecord({ callId: 'a', skill: 'narrator', promptTokens: 100, completionTokens: 50, latencyMs: 800 }),
  makeRecord({ callId: 'b', skill: 'narrator', promptTokens: 200, completionTokens: 60, latencyMs: 1200 }),
  makeRecord({ callId: 'c', skill: 'speaker', promptTokens: 80, completionTokens: 30, latencyMs: 400 }),
  makeRecord({ callId: 'd', skill: 'speaker', status: 'FAILED', errorKind: 'TIMEOUT', promptTokens: 0, completionTokens: 0, latencyMs: 0 }),
];

const cost = summarizeCost(records);
check('调用数 4', cost.calls === 4);
check('失败数 1', cost.failed === 1);
check('输入 token 380', cost.promptTokens === 380, `${cost.promptTokens}`);
check('输出 token 140', cost.completionTokens === 140, `${cost.completionTokens}`);
check('总 token 520', cost.totalTokens === 520);
check('平均延迟 800', cost.avgLatencyMs === 800, `${cost.avgLatencyMs}`);
check('按 skill 分组', Object.keys(cost.bySkill).length === 2);
check('narrator 2 次', cost.bySkill.narrator?.calls === 2);

// ── 四、层级占比 ────────────────────────────────────────────
section('四、层级占比');

const breakdown = layerBreakdown([
  makeRecord({ callId: 'x', promptSystem: '系统', promptAuthor: '作者写了一长段设定内容', promptScene: '场景' }),
  makeRecord({ callId: 'y', promptSystem: '系统', promptAuthor: '作者又写了一段', promptScene: '场景' }),
]);

check('统计各层', breakdown.byLayer.SYSTEM === 4, `${breakdown.byLayer.SYSTEM}`);
check('找出占比最大层', breakdown.dominantLayer === 'AUTHOR', breakdown.dominantLayer ?? 'null');
check('总字数正确', breakdown.totalChars > 0);

// ── 五、错误分类 ────────────────────────────────────────────
section('五、错误分类');

check('超时', classifyError('request timeout after 60s') === 'TIMEOUT');
check('中文超时', classifyError('请求超时') === 'TIMEOUT');
check('限流', classifyError('HTTP 429 Too Many Requests') === 'RATE_LIMIT');
check('鉴权', classifyError('401 Unauthorized') === 'AUTH');
check('额度', classifyError('insufficient_quota') === 'QUOTA');
check('服务端', classifyError('502 Bad Gateway') === 'PROVIDER_ERROR');
check('解析', classifyError('JSON parse error') === 'PARSE_ERROR');
check('取消', classifyError('request cancelled') === 'CANCELLED');
check('未知', classifyError('something weird') === 'UNKNOWN');
check('空消息', classifyError(null) === 'UNKNOWN');

check('分类可读', describeError('TIMEOUT') === '超时');

// ── 六、红线检查 ────────────────────────────────────────────
section('六、红线检查');

const clean = auditRedlines([makeRecord()]);
check('干净记录无问题', clean.length === 0, clean.map((p) => p.detail).join('; '));

const secretLeak = auditRedlines([
  makeRecord({ promptInput: '我的 key 是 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' }),
]);
check('提示词含密钥被查出',
  secretLeak.some((problem) => problem.kind === 'SECRET_IN_PROMPT'),
  secretLeak.map((p) => p.kind).join(','));

const unclassified = auditRedlines([
  makeRecord({ status: 'FAILED', errorKind: null }),
]);
check('失败未分类被查出',
  unclassified.some((problem) => problem.kind === 'UNCLASSIFIED_FAILURE'));

const missingTokens = auditRedlines([
  makeRecord({ promptTokens: null }),
]);
check('缺 token 计数被查出',
  missingTokens.some((problem) => problem.kind === 'MISSING_TOKENS'));

const emptyPrompt = auditRedlines([
  makeRecord({
    promptSystem: '', promptAuthor: '', promptWorldKnowledge: '', promptMemory: '',
    promptScene: '', promptNpc: '', promptHistory: '', promptInput: '  ',
  }),
]);
check('空提示词被查出',
  emptyPrompt.some((problem) => problem.kind === 'EMPTY_PROMPT'));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) console.log('结论：全部通过 ✓');
else { console.log(`结论：${failures} 项失败 ✗`); process.exitCode = 1; }
