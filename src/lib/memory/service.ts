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
  return prisma.memoryEntry.create({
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
}

export async function loadMemoryContext(projectId: number, actorId?: number | null) {
  const memories = await prisma.memoryEntry.findMany({
    where: {
      projectId,
      ...(actorId ? { OR: [{ actorId }, { actorId: null }] } : {}),
    },
    orderBy: [{ importance: "desc" }, { updatedAt: "desc" }],
    take: 20,
  });

  return {
    permanentMemories: memories
      .filter((entry) => entry.isPermanent || entry.type === "PERMANENT_MEMORY")
      .map((entry) => entry.content),
    summaryMemories: memories
      .filter((entry) => entry.type === "SUMMARY_MEMORY")
      .map((entry) => entry.content),
    activeStoryState:
      memories.find((entry) => entry.type === "STORY_STATE" && entry.memoryKey === "active-story-state")
        ?.content ?? null,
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
