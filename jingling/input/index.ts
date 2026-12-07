/**
 * 输入理解
 *
 * 对应规格：spec/08-输入理解与防万能.md
 *
 * 目标不是"理解一切"，而是"不确定时不要装懂"。
 *
 * 五种读数：
 *   STEP       按按钮 —— 直接执行，不过模型
 *   ACTION     单动作 —— 能匹配到某个 Verb
 *   AMBIGUOUS  多动作 —— 指代不清，反问
 *   BLOCKED    不可能 —— 明确拒绝并说明
 *   NARRATION  旁白/内心活动 —— 不产生动作
 */

import type { Verb } from '../worlddef/types.ts';

/** 读数 */
export type Reading = 'STEP' | 'ACTION' | 'AMBIGUOUS' | 'BLOCKED' | 'NARRATION';

/** 解析结果 */
export interface ParseResult {
  readonly reading: Reading;
  readonly verb: Verb | null;
  readonly targetText: string | null;
  /** 拆分出的多个动作（AMBIGUOUS 时填充） */
  readonly candidates: readonly SubAction[];
  /** 给玩家看的话（AMBIGUOUS / BLOCKED 时） */
  readonly message: string | null;
  /** 命中的规则，写日志用 */
  readonly rules: readonly string[];
}

/** 拆分出的子动作 */
export interface SubAction {
  readonly text: string;
  readonly verb: Verb | null;
}

/** 动词关键词表。用最长匹配，避免"看看"匹配到"看"。 */
const VERB_KEYWORDS: readonly { readonly verb: Verb; readonly words: readonly string[] }[] = [
  { verb: 'GO', words: ['前往', '走向', '走到', '去', '回', '进入', '走进', '离开'] },
  { verb: 'LOOK', words: ['看看', '看一眼', '观察', '端详', '瞧瞧', '打量'] },
  { verb: 'SEARCH', words: ['翻找', '搜', '搜寻', '翻动', '找找', '找'] },
  { verb: 'READ', words: ['读', '阅读', '看信', '查阅'] },
  {
    verb: 'TALK',
    words: [
      '说', '问', '喊', '告诉', '交谈', '叫住', '搭话',
      // 社交行为也归到 TALK：具体是夸奖还是辱骂由 npc 模块的刺激判定
      '骂', '道歉', '夸', '安慰', '谢', '劝',
    ],
  },
  { verb: 'USE', words: ['用', '使用', '拿它', '挥舞'] },
  { verb: 'OPERATE', words: ['操作', '转动', '拉动', '按下', '摇动'] },
  { verb: 'TAKE', words: ['拿起', '取', '拿走', '抓住', '捡', '拾'] },
  { verb: 'PUT', words: ['放下', '放在', '搁下', '置'] },
  { verb: 'GIVE', words: ['交给', '递给', '送给', '交给'] },
  { verb: 'REST', words: ['休息', '歇', '坐一会'] },
  { verb: 'WAIT', words: ['等', '等待', '待一会'] },
];

/** 明确不可能的句式 */
const BLOCKED_PATTERNS: readonly { readonly pattern: RegExp; readonly message: string }[] = [
  { pattern: /飞(起来|走)|飞行|腾空/, message: '你飞不起来。' },
  { pattern: /穿墙|穿过去|直接穿过/, message: '墙就在那儿，穿不过去。' },
  { pattern: /时间(倒流|停止)|回到过去/, message: '时间不会为你停下。' },
  { pattern: /凭空|变出|召唤出/, message: '你手里没有凭空来的东西。' },
];

/** 旁白/内心活动的句式 */
const NARRATION_PATTERNS: readonly RegExp[] = [
  /^我(想|觉得|认为|希望|猜|怀疑|感到)/,
  /^(心想|心里|暗想|默默)/,
  /^(于是|然后|所以|就这样)/,
  /(的样子|似的)$/,
];

/** 连接词，用于拆分复合句 */
const CONJUNCTIONS: readonly string[] = ['然后', '接着', '之后', '再', '并且', '同时'];

/**
 * 拆分复合输入。
 *
 * "我拿起柴刀，然后走向闸口" → ["我拿起柴刀", "走向闸口"]
 */
export function splitCompound(text: string): string[] {
  let working = text.trim();
  if (working.length === 0) return [];

  // 按连接词拆
  for (const conjunction of CONJUNCTIONS) {
    working = working.split(conjunction).join('\u0000');
  }

  // 按标点拆（顿号不拆，那是并列名词）
  const parts = working
    .split(/[\u0000，,。；;！!？?]/)
    .map((part) => part.trim())
    .filter((part) => part.length > 0);

  return parts.length === 0 ? [text.trim()] : parts;
}

/**
 * 匹配动词。最长匹配优先。
 */
export function matchVerb(text: string): { verb: Verb; word: string } | null {
  let best: { verb: Verb; word: string } | null = null;

  for (const entry of VERB_KEYWORDS) {
    for (const word of entry.words) {
      if (!text.includes(word)) continue;
      if (best === null || word.length > best.word.length) {
        best = { verb: entry.verb, word };
      }
    }
  }

  return best;
}

/**
 * 从文本中抽目标。规则：去掉动词词与代词后的剩余名词片段。
 */
export function extractTarget(text: string, verbWord: string | null): string | null {
  let working = text;

  if (verbWord) {
    working = working.split(verbWord).join(' ');
  }

  // 去掉常见主语与助词
  working = working
    .replace(/^(我|你|他|她|它|我们|你们)/, '')
    .replace(/(一下|一遍|了|着|过|吧|呢|啊|的)/g, ' ')
    .trim();

  const cleaned = working.split(/\s+/).filter((part) => part.length > 0).join(' ').trim();
  return cleaned.length === 0 ? null : cleaned;
}

/**
 * 解析一条玩家输入。
 */
export function parseInput(raw: string): ParseResult {
  const text = raw.trim();
  const rules: string[] = [];

  // ⓪ 空输入
  if (text.length === 0) {
    return {
      reading: 'AMBIGUOUS',
      verb: null,
      targetText: null,
      candidates: [],
      message: '你想做什么？',
      rules: ['EMPTY_INPUT'],
    };
  }

  // ① 明确不可能
  for (const blocked of BLOCKED_PATTERNS) {
    if (blocked.pattern.test(text)) {
      return {
        reading: 'BLOCKED',
        verb: null,
        targetText: null,
        candidates: [],
        message: blocked.message,
        rules: ['BLOCKED_PATTERN'],
      };
    }
  }

  // ② 旁白
  for (const pattern of NARRATION_PATTERNS) {
    if (pattern.test(text)) {
      return {
        reading: 'NARRATION',
        verb: null,
        targetText: null,
        candidates: [],
        message: null,
        rules: ['NARRATION_PATTERN'],
      };
    }
  }

  // ③ 拆分
  const parts = splitCompound(text);
  if (parts.length > 1) {
    rules.push(`SPLIT_${parts.length}`);

    const candidates: SubAction[] = [];
    for (const part of parts) {
      const matched = matchVerb(part);
      // 无动词的片段继承前一个动作的动词
      const previous = candidates[candidates.length - 1];
      const inheritedVerb = matched?.verb ?? previous?.verb ?? null;
      candidates.push({ text: part, verb: inheritedVerb });
    }

    const verbs = new Set(candidates.map((candidate) => candidate.verb).filter(Boolean));

    // 多个子动作：一次只能做一件
    return {
      reading: 'AMBIGUOUS',
      verb: verbs.size === 1 ? [...verbs][0] as Verb : null,
      targetText: null,
      candidates,
      message: `你想先做哪一件？（${candidates.map((candidate) => candidate.text).join(' / ')}）`,
      rules,
    };
  }

  // ④ 单动作
  const matched = matchVerb(text);
  if (!matched) {
    // 有内容但匹配不到动词 → 不确定，反问
    return {
      reading: 'AMBIGUOUS',
      verb: null,
      targetText: null,
      candidates: [{ text, verb: null }],
      message: '我没听懂你想做什么。可以说得具体一点吗？',
      rules: ['NO_VERB'],
    };
  }

  rules.push(`VERB_${matched.verb}`);

  return {
    reading: 'ACTION',
    verb: matched.verb,
    targetText: extractTarget(text, matched.word),
    candidates: [{ text, verb: matched.verb }],
    message: null,
    rules,
  };
}

/**
 * 把读数翻译成给玩家的一句话。NARRATION / ACTION 不需要。
 */
export function describeReading(result: ParseResult): string | null {
  if (result.message) return result.message;

  const labels: Record<Reading, string | null> = {
    STEP: null,
    ACTION: null,
    AMBIGUOUS: '不太确定你想做什么。',
    BLOCKED: null,
    NARRATION: null,
  };
  return labels[result.reading];
}

/**
 * 三处泄漏修复（见 spec/08 §3.3）：
 *   ① 复合句被当成单动作 → splitCompound + AMBIGUOUS
 *   ② 无动词输入被猜成默认动作 → 反问，不猜
 *   ③ 不可能的动作被模型圆过去 → BLOCKED 直接拒
 */
export function isLeakFixed(input: string): {
  readonly compound: boolean;
  readonly noDefaultGuess: boolean;
  readonly impossibleRejected: boolean;
} {
  const result = parseInput(input);

  const parts = splitCompound(input);
  const blockedHit = BLOCKED_PATTERNS.some((blocked) => blocked.pattern.test(input));

  return {
    compound: parts.length > 1 ? result.reading === 'AMBIGUOUS' : true,
    noDefaultGuess: result.verb === null ? result.reading === 'AMBIGUOUS' : true,
    impossibleRejected: blockedHit ? result.reading === 'BLOCKED' : true,
  };
}
