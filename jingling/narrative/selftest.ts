/**
 * 文本生成与表达自测
 */

import {
  auditNarration, buildPrivateChunks, classifyNarration, classifySentence,
  describeKind, detectLeaks, detectLoop, detectStyleIssues, factsOnly,
  splitSentences, LEAK_CHUNK_SIZE, STYLE_WATCHLIST,
} from './index.ts';

let failures = 0;
function check(name: string, passed: boolean, detail = ''): void {
  if (passed) console.log(`  [OK]   ${name}`);
  else { failures += 1; console.log(`  [FAIL] ${name}${detail ? ` —— ${detail}` : ''}`); }
}
function section(title: string): void {
  console.log(`\n${'='.repeat(64)}\n${title}`);
}

// ── 一、句子切分 ────────────────────────────────────────────
section('一、句子切分');

check('按句号切', splitSentences('灯灭了。屋里暗下来。').length === 2);
check('按问号切', splitSentences('你听见了吗？').length === 1);
check('按感叹号切', splitSentences('快走！').length === 1);
check('混合标点', splitSentences('灯灭了！你听见了吗？').length === 2);
check('无标点单句', splitSentences('灯灭了').length === 1);
check('空串返回空', splitSentences('   ').length === 0);
check('保留标点', splitSentences('灯灭了。')[0].endsWith('。'));

// ── 二、三层分类 ────────────────────────────────────────────
section('二、三层分类');

check('纯陈述 → FACT',
  classifySentence('石磨占了大半间屋子。').kind === 'FACT');
check('含"似乎" → PERCEPTION',
  classifySentence('他似乎不太高兴。').kind === 'PERCEPTION',
  classifySentence('他似乎不太高兴。').kind);
check('含"好像" → PERCEPTION',
  classifySentence('门外好像有人。').kind === 'PERCEPTION');
check('含"看起来" → PERCEPTION',
  classifySentence('他看起来很累。').kind === 'PERCEPTION');
check('含"像" → RHETORIC',
  classifySentence('风像刀子一样刮过来。').kind === 'RHETORIC',
  classifySentence('风像刀子一样刮过来。').kind);
check('含"如同" → RHETORIC',
  classifySentence('光如同水一样漫进来。').kind === 'RHETORIC');
check('含"似的" → RHETORIC',
  classifySentence('他木头似的站着。').kind === 'RHETORIC');

// 关键：修辞优先级高于感知
const mixed = classifySentence('他站得像一座雕像。');
check('修辞优先于感知', mixed.kind === 'RHETORIC', `${mixed.kind} / ${mixed.reason}`);

check('空句 → FACT', classifySentence('  ').kind === 'FACT');
check('类型可读', describeKind('RHETORIC') === '修辞');

// 整段分类
const narration = '灯灭了。屋里一下子暗下来，仿佛有人把夜按了进来。他好像听见了什么。';
const classified = classifyNarration(narration);
check('整段切成 3 句', classified.length === 3, `${classified.length}`);
check('第 1 句 FACT', classified[0].kind === 'FACT');
check('第 2 句 RHETORIC', classified[1].kind === 'RHETORIC', classified[1].kind);
check('第 3 句 PERCEPTION', classified[2].kind === 'PERCEPTION', classified[2].kind);

check('factsOnly 只留事实句',
  factsOnly(classified).length === 1 && factsOnly(classified)[0].includes('灯灭了'));

// ── 三、私有内容切块 ────────────────────────────────────────
section('三、私有内容切块');

check('8 字块', LEAK_CHUNK_SIZE === 8);

const chunks = buildPrivateChunks([
  { field: 'ActorProfile.agenda', text: '他打算让学徒自己去上游看清楚闸口' },
]);
check('生成多个块', chunks.size > 5, `${chunks.size}`);
check('块长度都是 8', [...chunks.keys()].every((chunk) => chunk.length === 8));
check('能查到来源字段',
  [...chunks.values()].every((field) => field === 'ActorProfile.agenda'));

// ── 四、泄漏检测 ────────────────────────────────────────────
section('四、泄漏检测');

const privateContent = [
  { field: 'ActorProfile.agenda', text: '他打算让学徒自己去上游看清楚闸口' },
];
const privateChunks = buildPrivateChunks(privateContent);

// 事实句里出现原文片段 → 泄漏
const leaked = detectLeaks({
  classifications: classifyNarration('他打算让学徒自己去上游看清楚闸口。'),
  privateChunks,
});
check('事实句泄漏被抓', leaked.length > 0,
  `命中 ${leaked.length} 处`);
check('报告来源字段', leaked[0]?.privateField === 'ActorProfile.agenda');
check('报告原文片段', leaked[0]?.chunk.length === 8);

// 关键：感知句不检查
const perceptionLeak = detectLeaks({
  classifications: classifyNarration('他似乎打算让学徒自己去上游看看。'),
  privateChunks,
});
check('感知句不报泄漏', perceptionLeak.length === 0,
  `误报 ${perceptionLeak.length} 处`);

// 关键：修辞句不检查
const rhetoricLeak = detectLeaks({
  classifications: classifyNarration('他的话像一把钥匙，把闸口打开的念头塞进你心里。'),
  privateChunks,
});
check('修辞句不报泄漏', rhetoricLeak.length === 0,
  `误报 ${rhetoricLeak.length} 处`);

// 干净的事实句
const clean = detectLeaks({
  classifications: classifyNarration('石磨占了大半间屋子。'),
  privateChunks,
});
check('无关事实句不误报', clean.length === 0);

// ── 五、循环检测 ────────────────────────────────────────────
section('五、循环检测');

const recent = [
  '你感到一阵寒意从背后升起。',
  '屋里静得能听见水轮的声音。',
];

check('完全不同不报',
  !detectLoop({ current: '他抬起头看着你。', recent }).repeated);
check('完全相同报重复',
  detectLoop({ current: '你感到一阵寒意从背后升起。', recent }).repeated);
check('高度相似报重复', (() => {
  const report = detectLoop({ current: '你感到一阵寒意从背后升起。', recent });
  return report.repeated && report.maxOverlap > 0.9;
})());
check('报告匹配到的原文', (() => {
  const report = detectLoop({ current: '你感到一阵寒意从背后升起。', recent });
  return report.matchedWith?.includes('寒意') === true;
})());
check('短句不报', !detectLoop({ current: '好。', recent }).repeated);
check('空历史不报', !detectLoop({ current: '很长的一段叙述内容在这里。', recent: [] }).repeated);

// 前缀相似但不同
check('前半相似后半不同不报重', (() => {
  const report = detectLoop({
    current: '你感到一阵寒意从背后升起然后又落下去了。',
    recent: ['你感到一阵寒意从背后升起。'],
  });
  return !report.repeated || report.maxOverlap < 0.75;
})());

// ── 六、风格守卫 ────────────────────────────────────────────
section('六、风格守卫');

check('口癖表非空', STYLE_WATCHLIST.length > 8);
check('口癖过密被检出', (() => {
  const text = '他缓缓地站起身，缓缓地走过去，缓缓地伸出手，缓缓地说了一句话。';
  const report = detectStyleIssues(text);
  return report.overused.some((item) => item.word === '缓缓');
})());
check('报告密度', (() => {
  const text = '他缓缓地站起身，缓缓地走过去，缓缓地伸出手，缓缓地说了一句话。';
  const report = detectStyleIssues(text);
  const hit = report.overused.find((item) => item.word === '缓缓');
  return hit !== undefined && hit.count === 4 && hit.density > 0;
})());
check('偶发一次不报', (() => {
  const longText = '他缓缓地站起身。' + '石磨占了大半间屋子，墙外就是水轮，水声很响。'.repeat(20);
  const report = detectStyleIssues(longText);
  return !report.overused.some((item) => item.word === '缓缓');
})());
check('按密度排序', (() => {
  const text = '缓缓缓缓缓缓地走，微微微微地笑。';
  const report = detectStyleIssues(text);
  if (report.overused.length < 2) return false;
  return report.overused[0].density >= report.overused[1].density;
})());

// ── 七、完整校验 ────────────────────────────────────────────
section('七、完整校验');

const cleanAudit = auditNarration({
  narration: '石磨占了大半间屋子。水轮在外墙吱呀作响。',
  privateContent,
  recentNarration: [],
});
check('干净的叙述通过', cleanAudit.passed, cleanAudit.problems.join('; '));
check('统计事实句', cleanAudit.factCount === 2);
check('无泄漏', cleanAudit.leaks.length === 0);

const leakyAudit = auditNarration({
  narration: '他打算让学徒自己去上游看清楚闸口。',
  privateContent,
});
check('泄漏的叙述不通过', !leakyAudit.passed);
check('问题描述含泄漏', leakyAudit.problems.some((p) => p.includes('泄漏')));

const loopAudit = auditNarration({
  narration: '你感到一阵寒意从背后升起。',
  recentNarration: ['你感到一阵寒意从背后升起。'],
});
check('循环的叙述不通过', !loopAudit.passed);
check('问题描述含重复', loopAudit.problems.some((p) => p.includes('重复')));

// 三类齐全的叙述应通过（感知和修辞不受限）
const richAudit = auditNarration({
  narration: '灯灭了。屋里暗下来，仿佛有人把夜按了进来。他似乎听见了什么。',
  privateContent,
  recentNarration: [],
});
check('感知与修辞不阻塞', richAudit.passed, richAudit.problems.join('; '));
check('三类都有', richAudit.factCount >= 1 && richAudit.perceptionCount >= 1
  && richAudit.rhetoricCount >= 1,
  `F${richAudit.factCount} P${richAudit.perceptionCount} R${richAudit.rhetoricCount}`);

// ── 八、边界 ────────────────────────────────────────────────
section('八、边界');

check('空叙述不崩', auditNarration({ narration: '' }).classifications.length === 0);
check('空私有内容不误报',
  auditNarration({ narration: '石磨占了大半间屋子。', privateContent: [] }).passed);
check('私有内容短于 8 字不切块',
  buildPrivateChunks([{ field: 'x', text: '很短' }]).size === 0);
check('只有标点的叙述', (() => {
  const result = auditNarration({ narration: '。。。' });
  return result.classifications.length === 0 || result.factCount >= 0;
})());

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) console.log('结论：全部通过 ✓');
else { console.log(`结论：${failures} 项失败 ✗`); process.exitCode = 1; }
