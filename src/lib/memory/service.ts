import { z } from "zod";
import type { Prisma } from "@/generated/prisma";
import prisma from "@/lib/prisma";
import { executeWorldRuntimeStructuredSkill } from "@/lib/world-skill/service";

const memoryCompressionResultSchema = z.object({
  summary: z.string().min(1),
  keyFacts: z.array(z.string()).default([]),
});

export async function compressMemoryIfNeeded(
  projectId: number,
  worldbookVersionId: number,
  actorId: number | null,
  projectName: string,
  playableActorName: string,
) {
  const recentEntries = await prisma.memoryEntry.findMany({
    where: {
      projectId,
      actorId: actorId ?? undefined,
      type: "RECENT_CONTEXT",
      isCompressed: false,
      isPermanent: false,
    },
    orderBy: [{ createdAt: "desc" }],
  });

  if (recentEntries.length <= 4) {
    return null;
  }

  const entriesToCompress = recentEntries.slice(3);
  const runtimeResult = await executeWorldRuntimeStructuredSkill({
    worldbookVersionId,
    moduleKey: "MEMORY_COMPRESSOR",
    variables: {
      projectName,
      playableActorName,
      recentMemories: entriesToCompress.map((entry) => entry.content),
    },
    schema: memoryCompressionResultSchema,
    fallback: () => buildCompressedMemoryFallback(entriesToCompress.map((entry) => entry.content)),
  });

  const summaryEntry = await prisma.memoryEntry.create({
    data: {
      projectId,
      actorId,
      nodeId: entriesToCompress[0]?.nodeId ?? null,
      type: "SUMMARY_MEMORY",
      memoryKey: `summary-${Date.now()}`,
      content: {
        summary: runtimeResult.data.summary,
        keyFacts: runtimeResult.data.keyFacts,
        sourceMemoryIds: entriesToCompress.map((entry) => entry.id),
      } satisfies Prisma.InputJsonValue,
      importance: 84,
      isCompressed: false,
      isPermanent: false,
    },
  });

  await prisma.memoryEntry.updateMany({
    where: {
      id: {
        in: entriesToCompress.map((entry) => entry.id),
      },
    },
    data: {
      isCompressed: true,
    },
  });

  await prisma.llmCallLog.create({
    data: {
      projectId,
      worldbookVersionId,
      worldSkillPackId: runtimeResult.worldSkillPackId,
      worldSkillModuleKey: runtimeResult.worldSkillModuleKey,
      worldSkillModuleVersionId: runtimeResult.worldSkillModuleVersionId,
      skillKey: runtimeResult.skillKey,
      skillVersion: runtimeResult.skillVersion,
      modelName: runtimeResult.modelName,
      providerName: runtimeResult.providerName,
      skill: `${runtimeResult.renderedSystemPrompt}\n\n${runtimeResult.renderedUserPrompt}`,
      response: runtimeResult.rawContent,
      inputTokens: runtimeResult.inputTokens,
      outputTokens: runtimeResult.outputTokens,
      latencyMs: runtimeResult.latencyMs,
      errorType: runtimeResult.errorType,
      errorMessage: runtimeResult.errorMessage,
      generatedFromMetaSkillKey: runtimeResult.generatedFromMetaSkillKey,
      generatedFromMetaSkillVersion: runtimeResult.generatedFromMetaSkillVersion,
    },
  });

  // Fire-and-forget: embed the summary memory
  const { embedMemoryEntryAsync } = await import("@/lib/vector/memory-service");
  embedMemoryEntryAsync(summaryEntry);

  return summaryEntry;
}

export async function createPermanentMemory(params: {
  projectId: number;
  actorId?: number | null;
  memoryKey: string;
  title: string;
  content: string;
  nodeId?: number | null;
}) {
  const created = await prisma.memoryEntry.create({
    data: {
      projectId: params.projectId,
      actorId: params.actorId ?? null,
      nodeId: params.nodeId ?? null,
      type: "PERMANENT_MEMORY",
      memoryKey: params.memoryKey,
      content: {
        title: params.title,
        content: params.content,
      } satisfies Prisma.InputJsonValue,
      importance: 100,
      isPermanent: true,
      isCompressed: false,
    },
  });

  // Fire-and-forget: embed the permanent memory
  const { embedMemoryEntryAsync } = await import("@/lib/vector/memory-service");
  embedMemoryEntryAsync(created);

  return created;
}

export async function loadMemoryContext(
  projectId: number,
  actorId?: number | null,
  options?: {
    query?: string;
    includeRecent?: boolean;
    includeTask?: boolean;
    includeLocation?: boolean;
  },
) {
  const memories = await prisma.memoryEntry.findMany({
    where: {
      projectId,
      ...(actorId ? { OR: [{ actorId }, { actorId: null }] } : {}),
    },
    orderBy: [{ importance: "desc" }, { updatedAt: "desc" }],
    take: 20,
  });

  // 语义搜索增强
  let semanticMemories: Awaited<ReturnType<typeof prisma.memoryEntry.findMany>> = [];
  if (options?.query) {
    try {
      const { searchSimilarMemories } = await import("@/lib/vector/memory-service");
      const results = await searchSimilarMemories(projectId, options.query, {
        actorId: actorId ?? undefined,
        limit: 10,
      });
      const semanticIds = results.map((r) => r.memoryId);
      if (semanticIds.length > 0) {
        semanticMemories = await prisma.memoryEntry.findMany({
          where: { id: { in: semanticIds } },
        });
      }
    } catch {
      // 向量搜索不可用，静默使用传统结果
    }
  }

  // 合并去重
  const traditionalIds = new Set(memories.map((m) => m.id));
  const merged = [
    ...memories,
    ...semanticMemories.filter((m) => !traditionalIds.has(m.id)),
  ];

  return {
    permanentMemories: merged
      .filter((entry) => entry.isPermanent || entry.type === "PERMANENT_MEMORY")
      .map((entry) => entry.content),
    summaryMemories: merged
      .filter((entry) => entry.type === "SUMMARY_MEMORY")
      .map((entry) => entry.content),
    activeStoryState:
      merged.find((entry) => entry.type === "STORY_STATE" && entry.memoryKey === "active-story-state")
        ?.content ?? null,
    recentContext: options?.includeRecent
      ? merged
          .filter((entry) => entry.type === "RECENT_CONTEXT" && !entry.isCompressed)
          .map((entry) => entry.content)
      : [],
    activeTask: options?.includeTask
      ? merged.find((entry) => entry.type === "TASK" && entry.memoryKey === "active-task")?.content ?? null
      : null,
    activeLocation: options?.includeLocation
      ? merged.find((entry) => entry.type === "LOCATION" && entry.memoryKey === "active-location")?.content ?? null
      : null,
  };
}

export function buildCompressedMemoryFallback(contents: unknown[]) {
  const normalized = contents
    .map((item) => {
      if (typeof item === "string") {
        return item;
      }
      return JSON.stringify(item);
    })
    .filter(Boolean);

  return {
    summary: normalized.slice(0, 4).join("；").slice(0, 600) || "近期剧情已压缩为一条摘要记忆。",
    keyFacts: normalized.slice(0, 4),
  };
}
