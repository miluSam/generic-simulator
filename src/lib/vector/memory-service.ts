/**
 * 向量记忆服务
 *
 * 桥接 SQLite MemoryEntry 和 LanceDB 向量表，提供：
 * - 记忆文本提取（按 MemoryType 分别处理）
 * - 记忆向量化写入（upsert 模式）
 * - 语义相似搜索
 * - 叙事段落索引
 *
 * 所有操作失败时静默降级，返回空值或 false。
 */

import type { MemoryEntry } from "@/generated/prisma";
import { ensureTable, insertVectors, searchSimilar, deleteFromTable } from "@/lib/vector/db";
import { generateEmbedding, getEmbeddingDimension } from "@/lib/vector/embedding";

// ── 表命名 ──

function getMemoryTableName(projectId: number): string {
  return `memories_${projectId}`;
}

function getNarrativeTableName(projectId: number): string {
  return `narrative_${projectId}`;
}

// ── 文本提取 ──

export function extractMemoryText(entry: MemoryEntry): string {
  const content = entry.content as Record<string, unknown>;
  if (!content || typeof content !== "object") return "";

  switch (entry.type) {
    case "PERMANENT_MEMORY":
      return [content.title, content.content].filter(Boolean).join("：");
    case "SUMMARY_MEMORY":
      return String(content.summary ?? JSON.stringify(content));
    case "RECENT_CONTEXT":
      return String(content.summary ?? JSON.stringify(content));
    case "STORY_STATE":
      return [content.currentScene, content.currentTask].filter(Boolean).join(" ");
    case "TASK":
      return String(content.currentTask ?? "");
    case "LOCATION":
      return String(content.currentScene ?? "");
    default:
      return JSON.stringify(content);
  }
}

// ── 单条记忆向量化 ──

export async function embedMemoryEntry(entry: MemoryEntry): Promise<boolean> {
  try {
    const dimension = await getEmbeddingDimension();
    const text = extractMemoryText(entry);
    if (!text.trim()) return false;

    const embedding = await generateEmbedding(text);
    if (!embedding) return false;

    const table = await ensureTable(
      getMemoryTableName(entry.projectId),
      new Array(dimension).fill(0),
    );

    // Upsert：先删除再插入
    await deleteFromTable(table, `id = "${entry.id}"`).catch(() => {});
    await insertVectors(table, [
      {
        vector: embedding,
        id: String(entry.id),
        text: text.slice(0, 1000),
        memoryId: entry.id,
        projectId: entry.projectId,
        type: entry.type,
        actorId: entry.actorId ?? null,
        importance: entry.importance,
      },
    ]);

    return true;
  } catch (error) {
    console.warn(`[vector] Failed to embed memory ${entry.id}:`, error);
    return false;
  }
}

// ── 语义搜索 ──

export async function searchSimilarMemories(
  projectId: number,
  query: string,
  options?: {
    actorId?: number | null;
    limit?: number;
    type?: string;
    importanceMin?: number;
  },
): Promise<Array<{ memoryId: number; text: string; score: number; type: string }>> {
  try {
    const embedding = await generateEmbedding(query);
    if (!embedding) return [];

    const table = await ensureTable(
      getMemoryTableName(projectId),
      new Array(embedding.length).fill(0),
    );

    const results = await searchSimilar(table, embedding, options?.limit ?? 10);

    return results
      .filter((r) => {
        if (options?.type && r.type !== options.type) return false;
        if (
          options?.actorId != null &&
          r.actorId != null &&
          r.actorId !== options.actorId
        )
          return false;
        if (
          options?.importanceMin != null &&
          (r.importance as number) < options.importanceMin
        )
          return false;
        return true;
      })
      .map((r) => ({
        memoryId: r.memoryId as number,
        text: r.text as string,
        score: r._distance as number,
        type: r.type as string,
      }));
  } catch (error) {
    console.warn("[vector] searchSimilarMemories failed:", error);
    return [];
  }
}

// ── 删除向量 ──

export async function deleteMemoryVector(projectId: number, memoryId: number): Promise<void> {
  try {
    const dimension = await getEmbeddingDimension();
    const table = await ensureTable(
      getMemoryTableName(projectId),
      new Array(dimension).fill(0),
    );
    await deleteFromTable(table, `id = "${memoryId}"`);
  } catch {
    // 表可能不存在，忽略
  }
}

// ── 叙事段落索引 ──

export async function indexNarrativeSegment(
  projectId: number,
  nodeId: number,
  prose: string,
): Promise<boolean> {
  try {
    const embedding = await generateEmbedding(prose);
    if (!embedding) return false;

    const table = await ensureTable(
      getNarrativeTableName(projectId),
      new Array(embedding.length).fill(0),
    );

    await deleteFromTable(table, `id = "node-${nodeId}"`).catch(() => {});
    await insertVectors(table, [
      {
        vector: embedding,
        id: `node-${nodeId}`,
        text: prose.slice(0, 500),
        nodeId,
        projectId,
      },
    ]);

    return true;
  } catch (error) {
    console.warn(`[vector] Failed to index narrative node ${nodeId}:`, error);
    return false;
  }
}

// ── Fire-and-forget 异步包装 ──

export function embedMemoryEntryAsync(entry: MemoryEntry): void {
  setImmediate(async () => {
    try {
      await embedMemoryEntry(entry);
    } catch (error) {
      console.warn(`[vector] Async embed memory ${entry.id} failed:`, error);
    }
  });
}

export function indexNarrativeSegmentAsync(projectId: number, nodeId: number, prose: string): void {
  setImmediate(async () => {
    try {
      await indexNarrativeSegment(projectId, nodeId, prose);
    } catch (error) {
      console.warn(`[vector] Async index narrative node ${nodeId} failed:`, error);
    }
  });
}