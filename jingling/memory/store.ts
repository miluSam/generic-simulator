/**
 * 记忆存储
 *
 * `memory/index.ts` 只有纯函数（决定"写不该写、多重要"）。
 * 这里补上存储层：按 actor 索引、执行挤出策略、提供三通道查询。
 *
 * 对应 `spec/06 §3.4` 的压缩与 `spec/18 §4.3` 的挤出降级。
 */

import {
  DEFAULT_BUDGET,
  PIN_THRESHOLD,
  selectMemories,
  shouldPin,
  type MemoryBudget,
  type MemoryEntry,
} from './index.ts';

/** 单 NPC 的记忆上限 */
export const MEMORY_LIMIT = 200;

/** 挤出时，重要度达到这个值才降级为摘要（否则直接丢弃） */
export const DIGEST_THRESHOLD = 50;

/** 一条降级后的摘要 */
export interface MemoryDigest {
  readonly actorKey: string;
  readonly text: string;
  readonly fromCount: number;
  readonly revision: number;
}

/** 写入结果 */
export interface StoreWriteResult {
  readonly stored: MemoryEntry | null;
  readonly evicted: readonly MemoryEntry[];
  readonly digests: readonly MemoryDigest[];
}

/**
 * 记忆存储。
 *
 * 按 actor 分组，各自的条目按 id 升序，便于"最近 N 条"查询。
 */
export class MemoryStore {
  private readonly byActor = new Map<string, MemoryEntry[]>();
  private readonly digests = new Map<string, MemoryDigest[]>();
  private nextId = 1;

  /** 直接载入已有记忆（从数据库读出来的场景） */
  load(entries: readonly MemoryEntry[]): void {
    for (const entry of entries) {
      this.push(entry.actorKey, entry);
      if (entry.id >= this.nextId) {
        this.nextId = entry.id + 1;
      }
    }
  }

  /** 写入一条记忆，自动分配 id 并执行挤出 */
  write(entry: Omit<MemoryEntry, 'id' | 'createdAt'>): StoreWriteResult {
    const stored: MemoryEntry = {
      ...entry,
      id: this.nextId,
      createdAt: new Date().toISOString(),
    };
    this.nextId += 1;

    return this.insert(stored);
  }

  /** 写入一条已带 id 的记忆 */
  insert(entry: MemoryEntry): StoreWriteResult {
    const actorKey = entry.actorKey;
    const list = this.push(actorKey, entry);

    const evicted: MemoryEntry[] = [];
    const digests: MemoryDigest[] = [];

    // 超出上限时，从最旧的开始挤
    while (list.length > MEMORY_LIMIT) {
      const removed = list.shift();
      if (!removed) break;
      evicted.push(removed);

      // 重要记忆降级为摘要，而不是直接消失
      if (removed.importance >= DIGEST_THRESHOLD) {
        const digest: MemoryDigest = {
          actorKey,
          text: `忘记了大半：${removed.summary}`,
          fromCount: 1,
          revision: entry.revision,
        };
        this.pushDigest(actorKey, digest);
        digests.push(digest);
      }
    }

    return { stored: entry, evicted, digests };
  }

  /** 取某个 actor 的全部记忆（按 id 升序） */
  all(actorKey: string): readonly MemoryEntry[] {
    return [...(this.byActor.get(actorKey) ?? [])];
  }

  /** 取最近的 N 条 */
  recent(actorKey: string, count: number): readonly MemoryEntry[] {
    const list = this.byActor.get(actorKey) ?? [];
    if (count <= 0) return [];
    return list.slice(-count);
  }

  /** 取钉住的条目 */
  pinned(actorKey: string): readonly MemoryEntry[] {
    return (this.byActor.get(actorKey) ?? []).filter((entry) => entry.isPinned);
  }

  /** 某个 actor 的摘要 */
  digestOf(actorKey: string): readonly MemoryDigest[] {
    return [...(this.digests.get(actorKey) ?? [])];
  }

  /**
   * 三通道装配，供 prompt 使用。
   *
   * 委托给 `memory/index.ts` 的 `selectMemories`，保持选择逻辑单一实现。
   */
  select(actorKey: string, topic: string, budget: MemoryBudget = DEFAULT_BUDGET): MemoryEntry[] {
    return selectMemories({
      memories: this.byActor.get(actorKey) ?? [],
      topic,
      budget,
    });
  }

  /** 条目总数 */
  size(): number {
    let total = 0;
    for (const list of this.byActor.values()) total += list.length;
    return total;
  }

  /** 所有出现过的 actor */
  actors(): string[] {
    return [...this.byActor.keys()].sort();
  }

  /** 清空（测试用） */
  clear(): void {
    this.byActor.clear();
    this.digests.clear();
    this.nextId = 1;
  }

  private push(actorKey: string, entry: MemoryEntry): MemoryEntry[] {
    const list = this.byActor.get(actorKey) ?? [];
    list.push(entry);
    list.sort((left, right) => left.id - right.id);
    this.byActor.set(actorKey, list);
    return list;
  }

  private pushDigest(actorKey: string, digest: MemoryDigest): void {
    const list = this.digests.get(actorKey) ?? [];
    list.push(digest);
    this.digests.set(actorKey, list);
  }
}

/**
 * 校验一条记忆是否符合规范。
 *
 * 三条规则：
 *   1. 重要度 0-100
 *   2. 摘要不能为空
 *   3. 重要度 ≥ PIN_THRESHOLD 时必须钉住
 */
export function validateMemory(entry: MemoryEntry): string[] {
  const problems: string[] = [];

  if (entry.importance < 0 || entry.importance > 100) {
    problems.push(`重要度 ${entry.importance} 超出 0..100`);
  }
  if (entry.summary.trim().length === 0) {
    problems.push('摘要不能为空');
  }
  if (shouldPin(entry.importance) && !entry.isPinned) {
    problems.push(`重要度 ${entry.importance} ≥ ${PIN_THRESHOLD}，应该钉住`);
  }
  if (entry.summary.length > 200) {
    problems.push(`摘要 ${entry.summary.length} 字，超过 200 上限`);
  }

  return problems;
}
