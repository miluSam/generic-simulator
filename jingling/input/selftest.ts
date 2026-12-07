/**
 * 输入理解自测
 */

import {
  describeReading, extractTarget, isLeakFixed, matchVerb, parseInput, splitCompound,
} from './index.ts';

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

// ── 一、复合句拆分 ──────────────────────────────────────────
section('一、复合句拆分');

check('逗号拆分',
  splitCompound('我拿起柴刀，走向闸口').length === 2,
  splitCompound('我拿起柴刀，走向闸口').join(' | '));

check('然后拆分',
  splitCompound('我拿起柴刀然后走向闸口').length === 2,
  splitCompound('我拿起柴刀然后走向闸口').join(' | '));

check('句号拆分',
  splitCompound('我拿起柴刀。走向闸口。').length === 2,
  splitCompound('我拿起柴刀。走向闸口。').join(' | '));

check('顿号不拆（并列名词）',
  splitCompound('工具架上有柴刀、绳子和灯').length === 1,
  splitCompound('工具架上有柴刀、绳子和灯').join(' | '));

check('单句返回一个', splitCompound('拿起柴刀').length === 1);
check('空串返回空', splitCompound('   ').length === 0);

check('三句拆分',
  splitCompound('拿起柴刀，走向闸口，砍开树枝').length === 3,
  splitCompound('拿起柴刀，走向闸口，砍开树枝').join(' | '));

// ── 二、动词匹配 ────────────────────────────────────────────
section('二、动词匹配');

check('"前往" → GO', matchVerb('前往闸口')?.verb === 'GO');
check('"走向" → GO', matchVerb('走向闸口')?.verb === 'GO');
check('"看看" → LOOK', matchVerb('看看闸门')?.verb === 'LOOK');
check('"拿起" → TAKE', matchVerb('拿起柴刀')?.verb === 'TAKE');
check('"问" → TALK', matchVerb('问问周伯')?.verb === 'TALK');
check('"转动" → OPERATE', matchVerb('转动绞盘')?.verb === 'OPERATE');
check('"休息" → REST', matchVerb('休息一下')?.verb === 'REST');
check('"等待" → WAIT', matchVerb('等待天黑')?.verb === 'WAIT');

check('最长匹配：拿起优先于拿',
  matchVerb('拿起柴刀')?.word === '拿起', matchVerb('拿起柴刀')?.word ?? 'null');
check('最长匹配：看看优先于看',
  matchVerb('看看闸门')?.word === '看看', matchVerb('看看闸门')?.word ?? 'null');
check('无动词返回 null', matchVerb('柴刀') === null);

// ── 三、目标抽取 ────────────────────────────────────────────
section('三、目标抽取');

check('抽出"闸口"', extractTarget('走向闸口', '走向') === '闸口',
  extractTarget('走向闸口', '走向') ?? 'null');
check('抽出"柴刀"', extractTarget('拿起柴刀', '拿起') === '柴刀',
  extractTarget('拿起柴刀', '拿起') ?? 'null');
check('去掉"我"', extractTarget('我走向闸口', '走向') === '闸口',
  extractTarget('我走向闸口', '走向') ?? 'null');
check('无剩余返回 null', extractTarget('休息', '休息') === null,
  extractTarget('休息', '休息') ?? 'null');

// ── 四、单动作 ──────────────────────────────────────────────
section('四、单动作');

const action = parseInput('拿起柴刀');
check('读数为 ACTION', action.reading === 'ACTION');
check('动词为 TAKE', action.verb === 'TAKE');
check('目标为柴刀', action.targetText === '柴刀');
check('无提示消息', action.message === null);

const goAction = parseInput('我走向闸口');
check('GO 动作识别', goAction.reading === 'ACTION' && goAction.verb === 'GO');

// ── 五、复合 → AMBIGUOUS（泄漏修复①） ──────────────────────
section('五、复合输入 → 反问');

const compound = parseInput('我拿起柴刀，走向闸口');
check('读数为 AMBIGUOUS', compound.reading === 'AMBIGUOUS', compound.reading);
check('拆分出两个候选', compound.candidates.length === 2,
  `${compound.candidates.length}`);
check('候选各自带动词',
  compound.candidates[0].verb === 'TAKE' && compound.candidates[1].verb === 'GO',
  compound.candidates.map((c) => `${c.text}:${c.verb}`).join(' | '));
check('有反问消息', compound.message !== null);
check('消息含两个选项',
  compound.message?.includes('拿起柴刀') === true && compound.message?.includes('走向闸口') === true,
  compound.message ?? 'null');

const threeParts = parseInput('拿起柴刀，走向闸口，砍开树枝');
check('三动作也反问', threeParts.reading === 'AMBIGUOUS');
check('三候选', threeParts.candidates.length === 3);

// ── 六、无动词 → 反问（泄漏修复②） ────────────────────────
section('六、无动词输入 → 反问');

const noVerb = parseInput('柴刀');
check('读数为 AMBIGUOUS', noVerb.reading === 'AMBIGUOUS');
check('动词为 null（不猜默认动作）', noVerb.verb === null);
check('有反问消息', noVerb.message?.includes('具体一点') === true, noVerb.message ?? 'null');

const vague = parseInput('那个东西');
check('指代不清也反问', vague.reading === 'AMBIGUOUS' && vague.verb === null);

// ── 七、不可能 → BLOCKED（泄漏修复③） ─────────────────────
section('七、不可能的动作');

const fly = parseInput('我飞起来');
check('飞行被拒', fly.reading === 'BLOCKED', fly.reading);
check('拒绝消息具体', fly.message === '你飞不起来。', fly.message ?? 'null');

const throughWall = parseInput('我穿墙过去');
check('穿墙被拒', throughWall.reading === 'BLOCKED');
check('穿墙消息具体', throughWall.message?.includes('穿不过去') === true);

const timeTravel = parseInput('让时间倒流');
check('时间倒流被拒', timeTravel.reading === 'BLOCKED');

const conjure = parseInput('凭空变出一把刀');
check('凭空变出被拒', conjure.reading === 'BLOCKED');

// ── 八、旁白 ────────────────────────────────────────────────
section('八、旁白');

const think = parseInput('我想他大概是在生气');
check('"我想"识别为旁白', think.reading === 'NARRATION', think.reading);
check('旁白不产生动作', think.verb === null);

const feel = parseInput('我觉得有点冷');
check('"我觉得"是旁白', feel.reading === 'NARRATION');

const wonder = parseInput('心里盘算着要不要问');
check('"心里"是旁白', wonder.reading === 'NARRATION');

// ── 九、空输入 ──────────────────────────────────────────────
section('九、空输入');

const empty = parseInput('   ');
check('空输入反问', empty.reading === 'AMBIGUOUS');
check('空输入消息', empty.message === '你想做什么？');

// ── 十、泄漏修复验收 ────────────────────────────────────────
section('十、泄漏修复验收');

const compoundFix = isLeakFixed('拿起柴刀，走向闸口');
check('复合句泄漏已修', compoundFix.compound === true);

const noVerbFix = isLeakFixed('柴刀');
check('无动词泄漏已修', noVerbFix.noDefaultGuess === true);

const blockedFix = isLeakFixed('我飞过去');
check('不可能动作泄漏已修', blockedFix.impossibleRejected === true);

const normalFix = isLeakFixed('拿起柴刀');
check('正常输入三项都通过',
  normalFix.compound && normalFix.noDefaultGuess && normalFix.impossibleRejected);

// ── 十一、可读描述 ──────────────────────────────────────────
section('十一、可读描述');

check('ACTION 无额外描述', describeReading(parseInput('拿起柴刀')) === null);
check('NARRATION 无额外描述', describeReading(parseInput('我想他生气了')) === null);
check('BLOCKED 用消息', describeReading(parseInput('我飞起来')) === '你飞不起来。');
check('AMBIGUOUS 用消息', describeReading(parseInput('柴刀')) !== null);

// ── 十二、规则可追溯 ────────────────────────────────────────
section('十二、规则可追溯');

check('ACTION 记录动词规则',
  parseInput('拿起柴刀').rules.some((rule) => rule.startsWith('VERB_')),
  parseInput('拿起柴刀').rules.join(','));
check('复合记录拆分规则',
  parseInput('拿起柴刀，走向闸口').rules.some((rule) => rule.startsWith('SPLIT_')),
  parseInput('拿起柴刀，走向闸口').rules.join(','));
check('空输入记录 EMPTY_INPUT',
  parseInput('').rules.includes('EMPTY_INPUT'));

// ── 汇总 ────────────────────────────────────────────────────
console.log(`\n${'='.repeat(64)}`);
if (failures === 0) {
  console.log('结论：全部通过 ✓');
} else {
  console.log(`结论：${failures} 项失败 ✗`);
  process.exitCode = 1;
}
