/**
 * 审计与观测
 *
 * 对应规格：spec/09-审计与观测.md
 *
 * 修的是审计里确认的一个真 bug：
 *   现状 LlmCallLog 没有 prompt 列，save_calls() 把 14 个字段映射到 14 个参数，
 *   结果 ?6 = call.prompt 落进了 skill 列。
 *
 * 修法：把一个大 prompt 拆成结构化列，并把集中拼装的列拆成来源分列。
 *   这样"这段提示是作者写的、世界书召回的还是记忆"可以分开问责。
 */

/** 提示词的来源层 */
export type PromptLayer =
  | 'SYSTEM'      // 系统指令
  | 'AUTHOR'      // 作者写的世界设定
  | 'WORLD_KNOWLEDGE'  // 世界书召回
  | 'MEMORY'      // 记忆装配
  | 'SCENE'       // 场景描述
  | 'NPC'         // NPC 档案与情绪
  | 'HISTORY'     // 最近叙述
  | 'INPUT';      // 玩家本回合输入

/** 一次调用的完整记录 */
export interface LlmCallRecord {
  readonly callId: string;
  readonly worldbookId: number;
  readonly branchId: number;
  readonly turnId: number | null;
  readonly revision: number;

  /** 调用目的，与项目现有 skill 列对应 */
  readonly skill: string;
  readonly modelName: string;

  /** ★ 拆列后的提示词 */
  readonly promptSystem: string;
  readonly promptAuthor: string;
  readonly promptWorldKnowledge: string;
  readonly promptMemory: string;
  readonly promptScene: string;
  readonly promptNpc: string;
  readonly promptHistory: string;
  readonly promptInput: string;

  readonly responseText: string;
  readonly temperature: number;
  readonly maxTokens: number | null;

  readonly promptTokens: number | null;
  readonly completionTokens: number | null;
  readonly latencyMs: number;
  readonly status: 'OK' | 'FAILED' | 'CANCELLED';
  readonly errorKind: string | null;
  readonly errorMessage: string | null;

  readonly createdAt: string;
}

/** 拼装后的提示词（喂给模型用） */
export interface AssembledPrompt {
  readonly system: string;
  readonly user: string;
  readonly totalChars: number;
  readonly byLayer: Readonly<Record<PromptLayer, number>>;
}

/** 各层的顺序。系统在前，输入在后。 */
const LAYER_ORDER: readonly PromptLayer[] = [
  'SYSTEM', 'AUTHOR', 'WORLD_KNOWLEDGE', 'MEMORY', 'SCENE', 'NPC', 'HISTORY', 'INPUT',
];

/** 各层的分隔标记 */
const LAYER_SEPARATOR = '\n\n';

/**
 * 拼装提示词。
 *
 * 注意：SYSTEM 走 system 字段，其余进 user。
 */
export function assemblePrompt(parts: Readonly<Partial<Record<PromptLayer, string>>>): AssembledPrompt {
  const byLayer: Record<PromptLayer, number> = {
    SYSTEM: 0, AUTHOR: 0, WORLD_KNOWLEDGE: 0, MEMORY: 0,
    SCENE: 0, NPC: 0, HISTORY: 0, INPUT: 0,
  };

  const userBlocks: string[] = [];

  for (const layer of LAYER_ORDER) {
    const text = (parts[layer] ?? '').trim();
    byLayer[layer] = text.length;
    if (text.length === 0) continue;
    if (layer === 'SYSTEM') continue;
    userBlocks.push(text);
  }

  const system = (parts.SYSTEM ?? '').trim();
  const user = userBlocks.join(LAYER_SEPARATOR);

  return {
    system,
    user,
    totalChars: system.length + user.length,
    byLayer,
  };
}

/**
 * 拆列：把一个记录拆回各层，用于审计核对。
 */
export function splitLayers(record: LlmCallRecord): Record<PromptLayer, string> {
  return {
    SYSTEM: record.promptSystem,
    AUTHOR: record.promptAuthor,
    WORLD_KNOWLEDGE: record.promptWorldKnowledge,
    MEMORY: record.promptMemory,
    SCENE: record.promptScene,
    NPC: record.promptNpc,
    HISTORY: record.promptHistory,
    INPUT: record.promptInput,
  };
}

/**
 * 检查拆列是否完整：拼起来应该等于原始 prompt。
 * 用于迁移校验——如果搬移时丢了一段，这里会暴露。
 */
export function verifySplit(record: LlmCallRecord, originalPrompt: string): {
  readonly matches: boolean;
  readonly missingChars: number;
  readonly detail: string;
} {
  const layers = splitLayers(record);
  const joined = LAYER_ORDER
    .map((layer) => (layers[layer] ?? '').trim())
    .filter((text) => text.length > 0)
    .join(LAYER_SEPARATOR);

  const normalizedOriginal = originalPrompt.trim();
  const missing = normalizedOriginal.length - joined.length;

  return {
    matches: Math.abs(missing) <= 2,   // 容忍分隔符差异
    missingChars: missing,
    detail: missing === 0
      ? '拆列完整'
      : missing > 0
        ? `少了 ${missing} 字，可能有内容没搬过来`
        : `多了 ${-missing} 字，可能有重复`,
  };
}

// ── 脱敏 ────────────────────────────────────────────────────

/** 敏感字段模式 */
const SECRET_PATTERNS: readonly { readonly name: string; readonly pattern: RegExp }[] = [
  // OpenAI 用 sk-xxx，GitHub 用 ghp_xxx，两种分隔符都要覆盖
  { name: 'apiKey', pattern: /(?:sk|ghp|gho|ghs|ghu)[-_][A-Za-z0-9_-]{16,}/g },
  { name: 'bearer', pattern: /Bearer\s+[A-Za-z0-9\-._~+/]{16,}/g },
  { name: 'password', pattern: /(?:password|passwd|pwd)\s*[:=]\s*\S+/gi },
  { name: 'token', pattern: /(?:token|secret)\s*[:=]\s*\S+/gi },
];

/**
 * 脱敏。
 *
 * 三条硬约束（见 spec/09）：
 *   1. API key 绝不进日志
 *   2. privateNote / agenda 不进非作者视角
 *   3. 脱敏不可逆（不保留前后几位）
 */
export function redact(text: string): { readonly text: string; readonly hits: readonly string[] } {
  let result = text;
  const hits: string[] = [];

  for (const rule of SECRET_PATTERNS) {
    const matches = result.match(rule.pattern);
    if (!matches) continue;
    hits.push(`${rule.name}×${matches.length}`);
    result = result.replace(rule.pattern, `[已脱敏:${rule.name}]`);
  }

  return { text: result, hits };
}

/**
 * 检查一段文本是否含敏感内容。写进日志之前必须过这一关。
 */
export function containsSecret(text: string): string[] {
  const found: string[] = [];
  for (const rule of SECRET_PATTERNS) {
    if (rule.pattern.test(text)) found.push(rule.name);
    rule.pattern.lastIndex = 0;   // 重置，避免 test 状态残留
  }
  return found;
}

// ── 成本与统计 ──────────────────────────────────────────────

/** 成本汇总 */
export interface CostSummary {
  readonly calls: number;
  readonly failed: number;
  readonly promptTokens: number;
  readonly completionTokens: number;
  readonly totalTokens: number;
  readonly avgLatencyMs: number;
  readonly bySkill: Readonly<Record<string, { calls: number; tokens: number }>>;
}

/**
 * 汇总成本。
 */
export function summarizeCost(records: readonly LlmCallRecord[]): CostSummary {
  let failed = 0;
  let promptTokens = 0;
  let completionTokens = 0;
  let latencySum = 0;
  let latencyCount = 0;
  const bySkill: Record<string, { calls: number; tokens: number }> = {};

  for (const record of records) {
    if (record.status === 'FAILED') failed += 1;

    const prompt = record.promptTokens ?? 0;
    const completion = record.completionTokens ?? 0;
    promptTokens += prompt;
    completionTokens += completion;

    if (record.latencyMs > 0) {
      latencySum += record.latencyMs;
      latencyCount += 1;
    }

    const bucket = bySkill[record.skill] ?? { calls: 0, tokens: 0 };
    bucket.calls += 1;
    bucket.tokens += prompt + completion;
    bySkill[record.skill] = bucket;
  }

  return {
    calls: records.length,
    failed,
    promptTokens,
    completionTokens,
    totalTokens: promptTokens + completionTokens,
    avgLatencyMs: latencyCount === 0 ? 0 : Math.round(latencySum / latencyCount),
    bySkill,
  };
}

/**
 * 各层占比。用来看"提示词被谁占满了"。
 */
export function layerBreakdown(records: readonly LlmCallRecord[]): {
  readonly byLayer: Readonly<Record<PromptLayer, number>>;
  readonly totalChars: number;
  readonly dominantLayer: PromptLayer | null;
} {
  const byLayer: Record<PromptLayer, number> = {
    SYSTEM: 0, AUTHOR: 0, WORLD_KNOWLEDGE: 0, MEMORY: 0,
    SCENE: 0, NPC: 0, HISTORY: 0, INPUT: 0,
  };

  for (const record of records) {
    const layers = splitLayers(record);
    for (const layer of LAYER_ORDER) {
      byLayer[layer] += (layers[layer] ?? '').length;
    }
  }

  const totalChars = Object.values(byLayer).reduce((sum, value) => sum + value, 0);

  let dominantLayer: PromptLayer | null = null;
  let maxChars = 0;
  for (const layer of LAYER_ORDER) {
    if (byLayer[layer] > maxChars) {
      maxChars = byLayer[layer];
      dominantLayer = layer;
    }
  }

  return { byLayer, totalChars, dominantLayer };
}

// ── 失败归因 ────────────────────────────────────────────────

/** 错误分类 */
export type ErrorKind =
  | 'TIMEOUT'
  | 'RATE_LIMIT'
  | 'AUTH'
  | 'QUOTA'
  | 'PROVIDER_ERROR'
  | 'PARSE_ERROR'
  | 'CANCELLED'
  | 'UNKNOWN';

/**
 * 从错误信息推断分类。
 * 目的是让失败可归因，而不是只有一坨中文堆在 errorMessage 里。
 */
export function classifyError(message: string | null): ErrorKind {
  if (!message) return 'UNKNOWN';
  const text = message.toLowerCase();

  if (text.includes('timeout') || text.includes('超时') || text.includes('etimedout')) return 'TIMEOUT';
  if (text.includes('rate') || text.includes('429') || text.includes('限流')) return 'RATE_LIMIT';
  if (text.includes('401') || text.includes('403') || text.includes('key') || text.includes('auth')) return 'AUTH';
  if (text.includes('quota') || text.includes('余额') || text.includes('insufficient')) return 'QUOTA';
  if (text.includes('500') || text.includes('502') || text.includes('503')) return 'PROVIDER_ERROR';
  if (text.includes('parse') || text.includes('json') || text.includes('解析')) return 'PARSE_ERROR';
  if (text.includes('cancel') || text.includes('取消')) return 'CANCELLED';

  return 'UNKNOWN';
}

/** 错误分类的可读名 */
export function describeError(kind: ErrorKind): string {
  const labels: Record<ErrorKind, string> = {
    TIMEOUT: '超时',
    RATE_LIMIT: '被限流',
    AUTH: '密钥无效',
    QUOTA: '额度不足',
    PROVIDER_ERROR: '服务端错误',
    PARSE_ERROR: '返回解析失败',
    CANCELLED: '已取消',
    UNKNOWN: '未知错误',
  };
  return labels[kind];
}

/**
 * 审计红线检查。返回问题列表。
 */
export function auditRedlines(records: readonly LlmCallRecord[]): {
  readonly kind: string;
  readonly callId: string;
  readonly detail: string;
}[] {
  const problems: { kind: string; callId: string; detail: string }[] = [];

  for (const record of records) {
    // ① 提示词里有密钥
    const allText = [
      record.promptSystem, record.promptAuthor, record.promptWorldKnowledge,
      record.promptMemory, record.promptScene, record.promptNpc,
      record.promptHistory, record.promptInput,
    ].join('\n');

    const secrets = containsSecret(allText);
    if (secrets.length > 0) {
      problems.push({
        kind: 'SECRET_IN_PROMPT',
        callId: record.callId,
        detail: `提示词含 ${secrets.join('/')}，必须脱敏后才能落库`,
      });
    }

    // ② 失败但没有分类
    if (record.status === 'FAILED' && !record.errorKind) {
      problems.push({
        kind: 'UNCLASSIFIED_FAILURE',
        callId: record.callId,
        detail: '失败记录缺少 errorKind，无法归因',
      });
    }

    // ③ 缺 token 计数
    if (record.status === 'OK' && record.promptTokens === null) {
      problems.push({
        kind: 'MISSING_TOKENS',
        callId: record.callId,
        detail: '成功调用缺少 promptTokens，成本无法统计',
      });
    }

    // ④ 提示词全空
    if (allText.trim().length === 0) {
      problems.push({
        kind: 'EMPTY_PROMPT',
        callId: record.callId,
        detail: '提示词为空，记录无意义',
      });
    }
  }

  return problems;
}
