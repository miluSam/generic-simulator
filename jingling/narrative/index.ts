/**
 * 文本生成与表达
 *
 * 对应规格：spec/07-文本生成与表达.md
 *
 * 核心问题：旁白不能只写"事实"，否则干瘪；也不能自由发挥，否则编造。
 *
 * 解法是**三层修辞许可**：
 *   FACT        必须可溯源，每个名词都能在状态里找到
 *   PERCEPTION  允许主观（"看起来像"），但主体必须真实
 *   RHETORIC    允许比喻，但不许引入新实体
 *
 * 分类在句子级做，只有 FACT 句过泄漏检查。
 */

/** 句子类型 */
export type SentenceKind = 'FACT' | 'PERCEPTION' | 'RHETORIC';

/** 分类结果 */
export interface SentenceClassification {
  readonly text: string;
  readonly kind: SentenceKind;
  /** 判定依据，写日志用 */
  readonly reason: string;
}

/**
 * 感知词：出现这些词，句子降级为 PERCEPTION。
 * 含义："我以为/看起来/似乎"——作者不为绝对真实性负责。
 *
 * ★ 不含「仿佛」：它在文学叙述里更多是比喻（"仿佛有人把夜按了进来"），
 *   归到修辞层。单纯的"不确定"用「似乎」「好像」表达。
 */
const PERCEPTION_MARKERS: readonly string[] = [
  '似乎', '好像', '像是', '看起来', '听上去', '闻起来',
  '大概', '也许', '可能', '感觉', '隐约',
  '显得', '透着', '带着几分',
];

/**
 * 修辞词：出现任意一个即判为 RHETORIC。
 */
const RHETORIC_WORDS: readonly string[] = [
  '仿佛', '如同', '犹如', '宛如', '恍若', '宛若',
];

/**
 * 修辞结构：匹配这些**句式**，句子降级为 RHETORIC。
 *
 * ★ 不能用裸字「像」：它会把「好像」「像是」误判成修辞。
 *   必须配「一样 / 那样」这种完整结构。
 */
const RHETORIC_PATTERNS: readonly { readonly pattern: RegExp; readonly label: string }[] = [
  { pattern: /像[^。，；！？]{1,20}(?:一样|那样)/, label: '像…一样' },
  { pattern: /似的/, label: '似的' },
  { pattern: /一般(?:$|[。，；！？])/, label: '一般' },
];

/** 判断一个句子属于哪一层 */
export function classifySentence(sentence: string): SentenceClassification {
  const text = sentence.trim();

  if (text.length === 0) {
    return { text, kind: 'FACT', reason: '空句按 FACT 处理' };
  }

  // ① 修辞词（仿佛/如同/犹如…，最明确）
  const word = RHETORIC_WORDS.find((item) => text.includes(item));
  if (word) {
    return { text, kind: 'RHETORIC', reason: `含修辞词「${word}」` };
  }

  // ② 感知词（含「好像」「像是」，必须早于第 ④ 步的裸「像」）
  const perception = PERCEPTION_MARKERS.find((marker) => text.includes(marker));
  if (perception) {
    return { text, kind: 'PERCEPTION', reason: `含感知词「${perception}」` };
  }

  // ③ 修辞结构（像…一样 / 似的 / 一般）
  const structure = RHETORIC_PATTERNS.find((item) => item.pattern.test(text));
  if (structure) {
    return { text, kind: 'RHETORIC', reason: `含修辞结构「${structure.label}」` };
  }

  // ④ 裸「像」（此时已排除「好像」「像是」「不像」等感知用法）
  if (text.includes('像') && !/不像/.test(text)) {
    return { text, kind: 'RHETORIC', reason: '含裸「像」，按比喻处理' };
  }

  return { text, kind: 'FACT', reason: '无修辞或感知标记' };
}

/**
 * 把一段叙述切成句子并逐句分类。
 *
 * 按中文标点切分；保留标点，便于原样拼回。
 */
export function classifyNarration(narration: string): SentenceClassification[] {
  const sentences = splitSentences(narration);
  return sentences.map((sentence) => classifySentence(sentence));
}

/** 按句号/问号/感叹号/分号切句，保留标点 */
export function splitSentences(text: string): string[] {
  const results: string[] = [];
  let buffer = '';

  for (const char of text) {
    buffer += char;
    if ('。！？；\n'.includes(char)) {
      const trimmed = buffer.trim();
      if (trimmed.length > 0) results.push(trimmed);
      buffer = '';
    }
  }

  const tail = buffer.trim();
  if (tail.length > 0) results.push(tail);

  return results;
}

/**
 * 只有 FACT 句需要过泄漏检查。
 */
export function factsOnly(classifications: readonly SentenceClassification[]): string[] {
  return classifications
    .filter((item) => item.kind === 'FACT')
    .map((item) => item.text);
}

// ── 泄漏检查 ────────────────────────────────────────────────

/** 8 字块：用于检测"公开集合里的私有内容片段" */
export const LEAK_CHUNK_SIZE = 8;

/** 一次泄漏 */
export interface LeakHit {
  readonly chunk: string;
  readonly privateField: string;
  readonly sentence: string;
}

/**
 * 把私有内容切成 8 字块集合。
 *
 * 为什么用 8 字：太短会误报（"他不知道"），太长会漏（模型只改几个字）。
 */
export function buildPrivateChunks(
  privateContent: readonly { readonly field: string; readonly text: string }[],
): Map<string, string> {
  const chunks = new Map<string, string>();

  for (const item of privateContent) {
    const clean = item.text.replace(/\s+/g, '');
    for (let index = 0; index + LEAK_CHUNK_SIZE <= clean.length; index += 1) {
      const chunk = clean.slice(index, index + LEAK_CHUNK_SIZE);
      if (!chunks.has(chunk)) {
        chunks.set(chunk, item.field);
      }
    }
  }

  return chunks;
}

/**
 * 检查 FACT 句里是否出现了私有内容的片段。
 *
 * 关键约束：**只检查 FACT 句**。
 * PERCEPTION 和 RHETORIC 允许模糊，如果也检查会大量误报
 * （"他看起来像在隐瞒什么" 会被判成泄露）。
 */
export function detectLeaks(input: {
  readonly classifications: readonly SentenceClassification[];
  readonly privateChunks: ReadonlyMap<string, string>;
}): LeakHit[] {
  const hits: LeakHit[] = [];

  for (const item of input.classifications) {
    if (item.kind !== 'FACT') continue;

    const clean = item.text.replace(/\s+/g, '');
    for (let index = 0; index + LEAK_CHUNK_SIZE <= clean.length; index += 1) {
      const chunk = clean.slice(index, index + LEAK_CHUNK_SIZE);
      const field = input.privateChunks.get(chunk);
      if (field) {
        hits.push({ chunk, privateField: field, sentence: item.text });
      }
    }
  }

  return hits;
}

// ── 循环与风格守卫 ──────────────────────────────────────────

/** 循环检测结果 */
export interface LoopReport {
  readonly repeated: boolean;
  readonly maxOverlap: number;
  readonly matchedWith: string | null;
}

/**
 * 检测与最近叙述的重复。
 *
 * 问题：模型会反复用同一个句式（"你感到一阵寒意"出现十次）。
 * 做法：比较公共前缀占**较长一方**的比例。
 *
 * ★ 除以 max 而不是 min 是关键：
 *   如果新句是旧句的扩展（"…升起。" → "…升起然后又落下去。"），
 *   除以 min 会得到 1.0 判成重复，但这是正常的续写，不该拦。
 */
export function detectLoop(input: {
  readonly current: string;
  readonly recent: readonly string[];
  readonly threshold?: number;
}): LoopReport {
  const threshold = input.threshold ?? 0.75;
  const current = normalize(input.current);

  if (current.length < 6) {
    return { repeated: false, maxOverlap: 0, matchedWith: null };
  }

  let maxOverlap = 0;
  let matchedWith: string | null = null;

  for (const previous of input.recent) {
    const target = normalize(previous);
    if (target.length === 0) continue;

    const overlap = similarity(current, target);
    if (overlap > maxOverlap) {
      maxOverlap = overlap;
      matchedWith = previous;
    }
  }

  return {
    repeated: maxOverlap >= threshold,
    maxOverlap,
    matchedWith: maxOverlap >= threshold ? matchedWith : null,
  };
}

/** 相似度 = 公共前缀 / 较长长度 */
function similarity(left: string, right: string): number {
  const common = longestCommonPrefix(left, right);
  return common / Math.max(left.length, right.length);
}

/**
 * 风格守卫：统计口癖词频。
 *
 * 问题：模型偏爱某些词（"缓缓""微微""不由得"），用多了出戏。
 */
export interface StyleReport {
  readonly overused: readonly { readonly word: string; readonly count: number; readonly density: number }[];
}

/**
 * 常见口癖词。
 *
 * ★ 不含「仿佛」「似乎」——它们是合法的修辞/感知词，
 *   出现在修辞层是正常的，不该判成口癖。
 *   这里只收"没有表达功能、纯粹是模型偏好"的词。
 */
export const STYLE_WATCHLIST: readonly string[] = [
  '缓缓', '微微', '不禁', '不由得', '一丝', '一抹', '一阵', '一股',
  '默默地', '不由自主', '忍不住', '轻轻地', '深吸一口气', '嘴角勾起',
  '眼神一暗', '不易察觉',
];

/**
 * 检测口癖过密。
 *
 * 阈值：每千字出现 3 次算过密。
 */
export function detectStyleIssues(text: string, perThousandThreshold = 3): StyleReport {
  const length = Math.max(1, text.length);
  const overused: { word: string; count: number; density: number }[] = [];

  for (const word of STYLE_WATCHLIST) {
    let count = 0;
    let index = text.indexOf(word);
    while (index >= 0) {
      count += 1;
      index = text.indexOf(word, index + word.length);
    }

    if (count === 0) continue;
    const density = (count / length) * 1000;
    if (density >= perThousandThreshold) {
      overused.push({ word, count, density: Math.round(density * 10) / 10 });
    }
  }

  return { overused: overused.sort((left, right) => right.density - left.density) };
}

// ── 完整校验 ────────────────────────────────────────────────

/** 一次文本校验的完整结果 */
export interface NarrationAudit {
  readonly classifications: readonly SentenceClassification[];
  readonly factCount: number;
  readonly perceptionCount: number;
  readonly rhetoricCount: number;
  readonly leaks: readonly LeakHit[];
  readonly loop: LoopReport;
  readonly style: StyleReport;
  readonly passed: boolean;
  readonly problems: readonly string[];
}

/**
 * 校验一段叙述。
 */
export function auditNarration(input: {
  readonly narration: string;
  readonly privateContent?: readonly { readonly field: string; readonly text: string }[];
  readonly recentNarration?: readonly string[];
}): NarrationAudit {
  const classifications = classifyNarration(input.narration);
  const privateChunks = buildPrivateChunks(input.privateContent ?? []);

  const leaks = detectLeaks({ classifications, privateChunks });
  const loop = detectLoop({
    current: input.narration,
    recent: input.recentNarration ?? [],
  });
  const style = detectStyleIssues(input.narration);

  const problems: string[] = [];
  if (leaks.length > 0) {
    problems.push(`有 ${leaks.length} 处私有内容泄漏`);
  }
  if (loop.repeated) {
    problems.push(`与前文重复度 ${(loop.maxOverlap * 100).toFixed(0)}%`);
  }
  if (style.overused.length > 0) {
    problems.push(`口癖过密：${style.overused.map((item) => item.word).join('、')}`);
  }

  const counts = countByKind(classifications);

  return {
    classifications,
    factCount: counts.FACT,
    perceptionCount: counts.PERCEPTION,
    rhetoricCount: counts.RHETORIC,
    leaks,
    loop,
    style,
    passed: problems.length === 0,
    problems,
  };
}

function countByKind(
  classifications: readonly SentenceClassification[],
): Record<SentenceKind, number> {
  const counts: Record<SentenceKind, number> = { FACT: 0, PERCEPTION: 0, RHETORIC: 0 };
  for (const item of classifications) {
    counts[item.kind] += 1;
  }
  return counts;
}

function normalize(text: string): string {
  return text.replace(/\s+/g, '').replace(/[，。！？；、：""''（）]/g, '');
}

function longestCommonPrefix(left: string, right: string): number {
  const limit = Math.min(left.length, right.length);
  let index = 0;
  while (index < limit && left[index] === right[index]) {
    index += 1;
  }
  return index;
}

/** 句子类型的可读名 */
export function describeKind(kind: SentenceKind): string {
  const labels: Record<SentenceKind, string> = {
    FACT: '事实',
    PERCEPTION: '感知',
    RHETORIC: '修辞',
  };
  return labels[kind];
}
