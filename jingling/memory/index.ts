/**
 * 记忆系统
 *
 * 合并 spec/06（检索）与 spec/18（写入策略）：
 *   06 讲"怎么存、怎么查"，18 讲"什么时候写、写什么、多重要"。
 *
 * 三条硬约束：
 *   1. 记忆必须有来源标记（作者写的 vs 模型编的）
 *   2. 重要度由规则算，不调模型
 *   3. 关键记忆（≥80）自动钉住，不被挤出
 */

/** 记忆来源 */
export type MemoryOrigin = 'AUTHORED' | 'GENERATED' | 'CORRECTED';

/** 记忆来源种类 */
export type SourceKind = 'DIALOGUE' | 'EVENT' | 'QUEST' | 'DISCOVERY' | 'RUMOR' | 'COMBAT';

/** 一条记忆 */
export interface MemoryEntry {
  readonly id: number;
  readonly actorKey: string;
  /** 玩家说了什么 */
  readonly playerSaid: string | null;
  /** 这个 NPC 说了什么 */
  readonly npcSaid: string | null;
  /** 一句话概括 */
  readonly summary: string;
  readonly origin: MemoryOrigin;
  /** 0-100 */
  readonly importance: number;
  readonly sourceKind: SourceKind;
  readonly sourceId: string | null;
  readonly stimulus: string | null;
  readonly turnId: number;
  readonly revision: number;
  readonly locationKey: string | null;
  readonly isPinned: boolean;
  readonly isCompressed: boolean;
  readonly createdAt: string;
}

/** 写入请求 */
export interface WriteRequest {
  readonly actorKey: string;
  readonly sourceKind: SourceKind;
  readonly sourceId: string | null;
  readonly playerSaid?: string;
  readonly npcSaid?: string;
  readonly content: string;
  readonly stimulus?: string;
  readonly category?: string;
  readonly turnId: number;
  readonly revision: number;
  readonly locationKey?: string;
  readonly origin: MemoryOrigin;
}

/** 装配预算 */
export interface MemoryBudget {
  readonly pinnedMax: number;
  readonly recent: number;
  readonly related: number;
  readonly digest: number;
  readonly maxChars: number;
}

/** 默认预算 */
export const DEFAULT_BUDGET: MemoryBudget = {
  pinnedMax: 20,
  recent: 2,
  related: 4,
  digest: 1,
  maxChars: 4000,
};

/** 单条记忆的字数上限 */
export const MEMORY_CHARS = 200;

/** 钉住阈值 */
export const PIN_THRESHOLD = 80;

/** 应该写入的重要度下限：低于这个值直接不写 */
export const DISCARD_THRESHOLD = 30;

/**
 * 判断一条记忆是否值得写。
 *
 * 关键：氛围事件不写。否则 8 条记忆槽会被"远处有鸟叫"占满。
 */
export function shouldWrite(request: WriteRequest): boolean {
  switch (request.sourceKind) {
    case 'DIALOGUE': {
      const hasPlayer = (request.playerSaid ?? '').trim().length > 0;
      const hasNpc = (request.npcSaid ?? '').trim().length > 0;
      return hasPlayer || hasNpc;
    }

    case 'EVENT': {
      // 纯氛围事件（AMBIENT）不写
      return request.category !== 'AMBIENT';
    }

    case 'QUEST':
      // 只有终态才写
      return ['COMPLETED', 'FAILED', 'ABANDONED'].includes(request.category ?? '');

    case 'DISCOVERY':
      return true;

    case 'RUMOR':
      return (request.content ?? '').trim().length > 0;

    case 'COMBAT':
      return true;

    default: {
      const exhaustive: never = request.sourceKind;
      throw new Error(`未知来源：${String(exhaustive)}`);
    }
  }
}

/**
 * 计算重要度。规则计算，不调模型。
 */
export function importanceOf(
  sourceKind: SourceKind,
  stimulus?: string,
  category?: string,
): number {
  switch (sourceKind) {
    case 'DISCOVERY':
      return 90;

    case 'QUEST':
      return 80;

    case 'EVENT': {
      const byCategory: Record<string, number> = {
        STORY: 75,
        HAZARD: 70,
        ENCOUNTER: 65,
        RUMOR: 50,
        WORLD: 85,
        AMBIENT: 35,
      };
      return byCategory[category ?? ''] ?? 55;
    }

    case 'DIALOGUE': {
      const byStimulus: Record<string, number> = {
        THREAT: 85,
        INSULT: 75,
        APOLOGY: 70,
        COMFORT: 60,
        PRAISE: 55,
        NEUTRAL: 40,
        UNKNOWN: 30,
      };
      return byStimulus[stimulus ?? ''] ?? 45;
    }

    case 'RUMOR':
      return 45;

    case 'COMBAT':
      return 65;

    default: {
      const exhaustive: never = sourceKind;
      throw new Error(`未知来源：${String(exhaustive)}`);
    }
  }
}

/**
 * 判断来源：模型原样复述作者陈述时，标为 AUTHORED。
 * 这条规则的价值：把"可信的自述"与"可能的幻觉"分开。
 */
export function originOf(npcSaid: string | undefined, authoredStatements: readonly string[]): MemoryOrigin {
  if (!npcSaid) return 'GENERATED';
  const normalized = npcSaid.trim();
  return authoredStatements.some((statement) => statement.trim() === normalized)
    ? 'AUTHORED'
    : 'GENERATED';
}

/**
 * 摘要：按来源截断。
 */
export function summarize(sourceKind: SourceKind, raw: string, limit = MEMORY_CHARS): string {
  const text = raw.trim();
  if (text.length === 0) return '';

  if (sourceKind === 'DISCOVERY') {
    // 发现保留标题 + 首句
    const firstSentence = text.split(/[。！？]/)[0] ?? text;
    return clip(`${firstSentence}。`, limit);
  }

  if (sourceKind === 'EVENT' || sourceKind === 'QUEST') {
    return clip(text, Math.min(limit, 100));
  }

  return clip(text, limit);
}

function clip(text: string, limit: number): string {
  const chars = [...text];
  if (chars.length <= limit) return text;
  return `${chars.slice(0, limit).join('')}…`;
}

/** 谁能记住 */
export type AudienceSpec =
  | { readonly kind: 'PLAYER_ONLY' }
  | { readonly kind: 'ALL_PRESENT' }
  | { readonly kind: 'SPECIFIC'; readonly targets: readonly string[] }
  | { readonly kind: 'NONE' };

/**
 * 解析"谁能记住"。
 *
 * 关键：遵守可见性。不在场的人不该知道。
 */
export function resolveAudience(
  spec: AudienceSpec,
  input: {
    readonly playerKey: string;
    readonly presentActors: readonly string[];
    readonly currentLocation: string;
    readonly eventLocation?: string;
  },
): string[] {
  switch (spec.kind) {
    case 'PLAYER_ONLY':
      return [input.playerKey];

    case 'ALL_PRESENT':
      return [input.playerKey, ...input.presentActors.filter((actor) => actor !== input.playerKey)];

    case 'SPECIFIC':
      return [...spec.targets];

    case 'NONE':
      return [];

    default: {
      const exhaustive: never = spec;
      throw new Error(`未知 audience：${JSON.stringify(exhaustive)}`);
    }
  }
}

/**
 * 三通道装配：钉住 + 最近 + 相关 + 摘要。
 */
export function selectMemories(input: {
  readonly memories: readonly MemoryEntry[];
  readonly topic: string;
  readonly budget?: MemoryBudget;
}): MemoryEntry[] {
  const budget = input.budget ?? DEFAULT_BUDGET;
  const pool = input.memories.filter((memory) => !memory.isCompressed);

  const picked: MemoryEntry[] = [];
  const used = new Set<number>();
  let chars = 0;

  const push = (memory: MemoryEntry): boolean => {
    if (used.has(memory.id)) return true;
    const size = memory.summary.length;
    if (chars + size > budget.maxChars) return false;
    used.add(memory.id);
    picked.push(memory);
    chars += size;
    return true;
  };

  // ① 钉住
  const pinned = pool
    .filter((memory) => memory.isPinned)
    .sort((left, right) => right.id - left.id)
    .slice(0, budget.pinnedMax);
  for (const memory of pinned) push(memory);

  // ② 最近
  const recent = pool
    .filter((memory) => !memory.isPinned)
    .sort((left, right) => right.id - left.id)
    .slice(0, budget.recent);
  for (const memory of recent) push(memory);

  // ③ 相关（词法：话题里的词出现在摘要里）
  const topicTerms = tokenize(input.topic);
  const related = pool
    .filter((memory) => !memory.isPinned)
    .filter((memory) => topicTerms.some((term) => memory.summary.includes(term)))
    .sort((left, right) => {
      if (right.importance !== left.importance) return right.importance - left.importance;
      return right.id - left.id;
    })
    .slice(0, budget.related);
  for (const memory of related) push(memory);

  return picked;
}

/**
 * 简单分词：中文取双字滑窗，英文数字按词。
 */
export function tokenize(text: string): string[] {
  const terms = new Set<string>();
  const normalized = text.trim();
  if (normalized.length === 0) return [];

  // 英文与数字
  for (const word of normalized.match(/[a-zA-Z0-9]{2,}/g) ?? []) {
    terms.add(word.toLowerCase());
  }

  // 中文双字
  const chinese = normalized.match(/[\u4e00-\u9fa5]+/g) ?? [];
  for (const run of chinese) {
    for (let index = 0; index + 1 < run.length; index += 1) {
      terms.add(run.slice(index, index + 2));
    }
  }

  // 去掉常见泛词
  const stopWords = new Set(['什么', '怎么', '这个', '那个', '我们', '你们', '他们', '可以', '就是']);
  return [...terms].filter((term) => !stopWords.has(term));
}

/**
 * 判断一条记忆是否该被钉住。
 */
export function shouldPin(importance: number): boolean {
  return importance >= PIN_THRESHOLD;
}

/**
 * 构建一条新记忆（不含 id，由存储层分配）。
 */
export function buildMemory(request: WriteRequest): Omit<MemoryEntry, 'id' | 'createdAt'> | null {
  if (!shouldWrite(request)) return null;

  const importance = importanceOf(request.sourceKind, request.stimulus, request.category);
  if (importance < DISCARD_THRESHOLD) return null;

  return {
    actorKey: request.actorKey,
    playerSaid: request.playerSaid?.slice(0, MEMORY_CHARS) ?? null,
    npcSaid: request.npcSaid?.slice(0, MEMORY_CHARS) ?? null,
    summary: summarize(request.sourceKind, request.content),
    origin: request.origin,
    importance,
    sourceKind: request.sourceKind,
    sourceId: request.sourceId,
    stimulus: request.stimulus ?? null,
    turnId: request.turnId,
    revision: request.revision,
    locationKey: request.locationKey ?? null,
    isPinned: shouldPin(importance),
    isCompressed: false,
  };
}

/**
 * 给记忆加来源标注，喂给模型用。
 */
export function annotateForPrompt(memory: MemoryEntry): {
  readonly playerSaid: string | null;
  readonly youSaid: string | null;
  readonly playerTone: string | null;
  readonly origin: MemoryOrigin;
  readonly importance: number;
} {
  return {
    playerSaid: memory.playerSaid,
    youSaid: memory.npcSaid,
    playerTone: memory.stimulus,
    origin: memory.origin,
    importance: memory.importance,
  };
}

/** 来源的可读名 */
export function describeOrigin(origin: MemoryOrigin): string {
  const labels: Record<MemoryOrigin, string> = {
    AUTHORED: '来自世界设定',
    GENERATED: '你以前说过的话',
    CORRECTED: '被纠正过的记录',
  };
  return labels[origin];
}

// 存储层（class，状态化）
export * from './store.ts';
