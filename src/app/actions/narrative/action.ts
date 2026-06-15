"use server";

import { createHash } from "node:crypto";
import { revalidatePath } from "next/cache";
import { z } from "zod";
import type { Prisma, WorldPromptModuleKey } from "@/generated/prisma";
import prisma from "@/lib/prisma";
import { buildAdvancedNarrative, buildOpeningNarrative } from "@/lib/narrative/engine";
import { compressMemoryIfNeeded, loadMemoryContext } from "@/lib/memory/service";
import { ensurePlatformPromptDefaults } from "@/lib/prompt/runtime";
import { toInteger, toOptionalString } from "@/lib/utils";
import { executeWorldRuntimeStructuredPrompt } from "@/lib/world-prompt/service";

const narrativeChoiceSchema = z.object({
  id: z.string(),
  label: z.string(),
  intent: z.string(),
  difficulty: z.string(),
});

const narrativeDraftSchema = z.object({
  prose: z.string().min(1),
  summary: z.string().min(1),
  currentScene: z.string().min(1),
  currentTask: z.string().min(1),
  currentTime: z.string().min(1),
  choiceSet: z.array(narrativeChoiceSchema).min(1),
  stateDelta: z.object({
    sceneChanged: z.boolean(),
    taskChanged: z.boolean(),
    roundAdvanced: z.boolean(),
  }),
});

const loopGuardSchema = z.object({
  loopGuard: z.string().default("避免重复最近两轮已经尝试过的动作、场景和任务结论。"),
  blockedPatterns: z.array(z.string()).default([]),
  mustAvoid: z.array(z.string()).default([]),
});

const styleGuideSchema = z.object({
  styleGuide: z.string().default("保持连续小说 prose，避免标题、列表和结构化字段。"),
  forbiddenPatterns: z.array(z.string()).default([]),
  languageNotes: z.array(z.string()).default([]),
});

export async function startNarrativeAction(formData: FormData) {
  const projectId = toInteger(formData.get("projectId"));

  if (!projectId) {
    throw new Error("项目 ID 无效");
  }

  const project = await prisma.simulationProject.findUnique({
    where: { id: projectId },
    include: {
      worldbooks: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      actors: {
        where: { isPlayable: true },
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      states: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      narrativeNodes: {
        orderBy: { createdAt: "desc" },
        take: 1,
      },
    },
  });

  if (!project) {
    throw new Error("项目不存在");
  }

  if (project.narrativeNodes.length > 0) {
    revalidatePath(`/projects/${project.slug}`);
    return;
  }

  const worldbook = project.worldbooks[0];
  const actor = project.actors[0];
  const state = project.states[0];

  if (!worldbook || !actor || !state) {
    throw new Error("请先创建世界观、主控角色和初始状态，再开始剧情");
  }

  await ensurePlatformPromptDefaults();
  const context = buildNarrativeContext(project, worldbook, actor, state);
  const memoryContext = await loadMemoryContext(project.id, actor.id);
  const worldbookVersionId = state.worldbookVersionId ?? worldbook.publishedVersionId;
  if (!worldbookVersionId) {
    throw new Error("当前世界缺少已发布版本，无法开始剧情");
  }

  const styleGuideResult = await executeWorldRuntimeStructuredPrompt({
    worldbookVersionId,
    moduleKey: "STYLE_GUARD",
    variables: {
      candidateOutput: null,
    },
    schema: styleGuideSchema,
    fallback: () => ({
      styleGuide: "保持连续小说 prose，避免标题、列表和结构化字段。",
      forbiddenPatterns: [],
      languageNotes: [],
    }),
  });

  const runtimeResult = await executeWorldRuntimeStructuredPrompt({
    worldbookVersionId,
    moduleKey: "NARRATIVE_WRITER",
    variables: {
      ...context,
      previousProse: "",
      mode: "system_start",
      actionText: "开场生成",
      permanentMemories: memoryContext.permanentMemories,
      summaryMemories: memoryContext.summaryMemories,
      activeStoryState: memoryContext.activeStoryState,
      loopGuard: "开场阶段直接建立主线冲突，不要原地背景介绍循环。",
      styleGuide: styleGuideResult.data.styleGuide,
    },
    schema: narrativeDraftSchema,
    fallback: () => buildOpeningNarrative(context),
  });
  const draft = runtimeResult.data;
  const openingMemory = {
    latestChoice: null,
    latestInput: null,
    currentScene: draft.currentScene,
    currentTask: draft.currentTask,
  };

  const node = await prisma.narrativeNode.create({
    data: {
      projectId: project.id,
      worldbookVersionId,
      actorId: actor.id,
      nodeType: "START",
      mode: project.defaultMode,
      status: "COMPLETED",
      inputText: "开场生成",
      choiceSet: draft.choiceSet,
      planningData: {
        summary: draft.summary,
      },
      stateDelta: draft.stateDelta,
      idempotencyKey: `project:${project.id}:start`,
    },
  });

  await persistNarrativeArtifacts({
    projectId: project.id,
    worldbookVersionId,
    actorId: actor.id,
    nodeId: node.id,
    prose: draft.prose,
    summary: draft.summary,
    state: {
      worldbookId: state.worldbookId,
      currentScene: draft.currentScene,
      currentTask: draft.currentTask,
      currentTime: draft.currentTime,
      globalState: toJsonObject(state.globalState),
      resourceState: toJsonArray(state.resourceState),
    },
    latestChoice: openingMemory.latestChoice,
    latestInput: openingMemory.latestInput,
    currentScene: openingMemory.currentScene,
    currentTask: openingMemory.currentTask,
    memorySummary: `${actor.name}正式进入剧情，目标是${draft.currentTask}`,
    prompt: `${runtimeResult.renderedSystemPrompt}\n\n${runtimeResult.renderedUserPrompt}`,
    response: runtimeResult.rawContent,
    llmLog: runtimeResult,
    worldPromptRefs: buildWorldPromptRefs(runtimeResult),
    projectName: project.name,
    playableActorName: actor.name,
  });

  await prisma.simulationProject.update({
    where: { id: project.id },
    data: {
      status: "ACTIVE",
    },
  });

  revalidatePath(`/projects/${project.slug}`);
}

export async function advanceNarrativeAction(formData: FormData) {
  const projectId = toInteger(formData.get("projectId"));
  const parentNodeId = toInteger(formData.get("parentNodeId"));
  const mode = String(formData.get("mode") ?? "CHOICE") as "CHOICE" | "DIALOGUE";
  const selectedChoice = toOptionalString(formData.get("selectedChoice"));
  const customInput = toOptionalString(formData.get("customInput"));

  if (!projectId || !parentNodeId) {
    throw new Error("叙事推进参数无效");
  }

  if (!selectedChoice && !customInput) {
    throw new Error("至少提供一个选项或一段输入");
  }

  const project = await prisma.simulationProject.findUnique({
    where: { id: projectId },
    include: {
      worldbooks: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      actors: {
        where: { isPlayable: true },
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
      states: {
        orderBy: { updatedAt: "desc" },
        take: 1,
      },
    },
  });

  if (!project) {
    throw new Error("项目不存在");
  }

  const parentNode = await prisma.narrativeNode.findUnique({
    where: { id: parentNodeId },
    include: {
      segment: true,
    },
  });

  if (!parentNode || parentNode.projectId !== project.id) {
    throw new Error("当前剧情节点不存在");
  }

  const worldbook = project.worldbooks[0];
  const actor = project.actors[0];
  const latestState = project.states[0];

  if (!worldbook || !actor || !latestState) {
    throw new Error("缺少世界观、主控角色或状态，无法继续推进");
  }

  await ensurePlatformPromptDefaults();
  const actionText = selectedChoice || customInput || "继续推进";
  const context = buildNarrativeContext(project, worldbook, actor, latestState);
  const memoryContext = await loadMemoryContext(project.id, actor.id);
  const worldbookVersionId = latestState.worldbookVersionId ?? worldbook.publishedVersionId;
  if (!worldbookVersionId) {
    throw new Error("当前世界缺少已发布版本，无法推进剧情");
  }

  const recentNodes = await prisma.narrativeNode.findMany({
    where: {
      projectId: project.id,
    },
    orderBy: [{ createdAt: "desc" }],
    take: 5,
  });

  const loopGuardResult = await executeWorldRuntimeStructuredPrompt({
    worldbookVersionId,
    moduleKey: "LOOP_GUARD",
    variables: {
      recentActions: recentNodes.map((node) => node.selectedChoice || node.inputText || "开场生成"),
      recentScenes: [latestState.currentScene || "未知场景"],
      recentTasks: [latestState.currentTask || "未知任务"],
      failedAttempts: [],
    },
    schema: loopGuardSchema,
    fallback: () => ({
      loopGuard: "避免重复最近两轮已经尝试过的动作、场景和任务结论。",
      blockedPatterns: [],
      mustAvoid: [],
    }),
  });

  const styleGuideResult = await executeWorldRuntimeStructuredPrompt({
    worldbookVersionId,
    moduleKey: "STYLE_GUARD",
    variables: {
      candidateOutput: null,
    },
    schema: styleGuideSchema,
    fallback: () => ({
      styleGuide: "保持连续小说 prose，避免标题、列表和结构化字段。",
      forbiddenPatterns: [],
      languageNotes: [],
    }),
  });

  const fallbackDraft = buildAdvancedNarrative(context, {
    mode,
    selectedChoice,
    customInput,
  });
  const runtimeResult = await executeWorldRuntimeStructuredPrompt({
    worldbookVersionId,
    moduleKey: "NARRATIVE_WRITER",
    variables: {
      ...context,
      previousProse: parentNode.segment?.prose || "",
      mode,
      actionText,
      permanentMemories: memoryContext.permanentMemories,
      summaryMemories: memoryContext.summaryMemories,
      activeStoryState: memoryContext.activeStoryState,
      loopGuard: loopGuardResult.data.loopGuard,
      styleGuide: styleGuideResult.data.styleGuide,
    },
    schema: narrativeDraftSchema,
    fallback: () => fallbackDraft,
  });
  const draft = runtimeResult.data;
  const advancedMemory = {
    latestChoice: selectedChoice?.trim() || null,
    latestInput: customInput?.trim() || null,
    currentScene: draft.currentScene,
    currentTask: draft.currentTask,
  };

  const key = buildNodeIdempotencyKey(project.id, parentNode.id, mode, actionText);
  const existingNode = await prisma.narrativeNode.findUnique({
    where: { idempotencyKey: key },
  });

  const node =
    existingNode ??
    (await prisma.narrativeNode.create({
      data: {
        projectId: project.id,
        worldbookVersionId,
        parentId: parentNode.id,
        actorId: actor.id,
        nodeType: mode === "CHOICE" ? "CHOICE" : "DIALOGUE",
        mode,
        status: "COMPLETED",
        inputText: customInput,
        selectedChoice,
        choiceSet: draft.choiceSet,
        planningData: {
          summary: draft.summary,
          previousNodeId: parentNode.id,
          previousSummary: parentNode.segment?.prose || parentNode.inputText || null,
        },
        stateDelta: draft.stateDelta,
        idempotencyKey: key,
      },
    }));

  if (!existingNode) {
    await persistNarrativeArtifacts({
      projectId: project.id,
      worldbookVersionId,
      actorId: actor.id,
      nodeId: node.id,
      prose: draft.prose,
      summary: draft.summary,
      state: {
        worldbookId: latestState.worldbookId,
        currentScene: draft.currentScene,
        currentTask: draft.currentTask,
        currentTime: draft.currentTime,
        globalState: toJsonObject({
          ...(isRecord(latestState.globalState) ? latestState.globalState : {}),
          lastAction: actionText,
        }),
        resourceState: toJsonArray(latestState.resourceState),
      },
      latestChoice: advancedMemory.latestChoice,
      latestInput: advancedMemory.latestInput,
      currentScene: advancedMemory.currentScene,
      currentTask: advancedMemory.currentTask,
      memorySummary: `${actor.name}推进到${draft.currentScene}，当前要处理：${draft.currentTask}`,
      prompt: `${runtimeResult.renderedSystemPrompt}\n\n${runtimeResult.renderedUserPrompt}`,
      response: runtimeResult.rawContent,
      llmLog: runtimeResult,
      worldPromptRefs: buildWorldPromptRefs(runtimeResult),
      projectName: project.name,
      playableActorName: actor.name,
    });
  }

  revalidatePath(`/projects/${project.slug}`);
}

function buildNarrativeContext(
  project: {
    id: number;
    name: string;
    genre: string;
  },
  worldbook: {
    name: string;
    summary: string | null;
    rawDefinition: unknown;
    regions: unknown;
    factions: unknown;
  },
  actor: {
    id: number;
    name: string;
    role: string | null;
    biography: string | null;
    profile: unknown;
  },
  state: {
    currentScene: string | null;
    currentTask: string | null;
    currentTime: string | null;
    globalState: unknown;
  },
) {
  const rawDefinition = isRecord(worldbook.rawDefinition) ? worldbook.rawDefinition : {};
  const globalState = isRecord(state.globalState) ? state.globalState : {};
  const actorProfile = isRecord(actor.profile) ? actor.profile : {};

  return {
    projectName: project.name,
    genre: project.genre,
    worldName: worldbook.name,
    worldSummary: worldbook.summary || "一个尚待展开的世界",
    worldTone: stringValue(globalState.worldTone),
    worldBackground: stringValue(globalState.worldBackground) || stringValue(rawDefinition.worldBackground),
    currentScene: state.currentScene || "未知场景",
    currentTask: state.currentTask || "等待新的任务",
    currentTime: state.currentTime || "第一幕",
    playableActorName: actor.name,
    playableActorRole: actor.role,
    playableActorBiography: actor.biography,
    actorTags: toStringArray(actorProfile.tags),
    regions: toStringArray(worldbook.regions),
    factions: toStringArray(worldbook.factions),
  };
}

async function persistNarrativeArtifacts(input: {
  projectId: number;
  worldbookVersionId: number;
  actorId: number;
  nodeId: number;
  prose: string;
  summary: string;
  state: {
    worldbookId: number | null;
    currentScene: string;
    currentTask: string;
    currentTime: string;
    globalState: Prisma.InputJsonValue;
    resourceState: Prisma.InputJsonValue;
  };
  latestChoice: string | null;
  latestInput: string | null;
  currentScene: string;
  currentTask: string;
  memorySummary: string;
  prompt: string;
  response: string;
  llmLog: {
    promptKey: string;
    promptVersion: number;
    modelName: string;
    providerName: string;
    inputTokens: number | null;
    outputTokens: number | null;
    latencyMs: number;
    errorType: string | null;
    errorMessage: string | null;
  };
  worldPromptRefs: {
    worldPromptPackId: number | null;
    worldPromptModuleKey: WorldPromptModuleKey | null;
    worldPromptModuleVersionId: number | null;
    generatedFromMetaPromptKey: string | null;
    generatedFromMetaPromptVersion: number | null;
  };
  projectName: string;
  playableActorName: string;
}) {
  await prisma.$transaction(async (tx) => {
    await tx.narrativeSegment.create({
      data: {
        nodeId: input.nodeId,
        prose: input.prose,
        structured: toJsonObject({
          summary: input.summary,
          currentScene: input.currentScene,
          currentTask: input.currentTask,
        }),
      },
    });

    await tx.simulationState.create({
      data: {
        projectId: input.projectId,
        worldbookId: input.state.worldbookId,
        worldbookVersionId: input.worldbookVersionId,
        currentScene: input.state.currentScene,
        currentTask: input.state.currentTask,
        currentTime: input.state.currentTime,
        globalState: input.state.globalState,
        resourceState: input.state.resourceState,
      },
    });

    await upsertMemory(tx, {
      projectId: input.projectId,
      actorId: input.actorId,
      nodeId: input.nodeId,
      type: "STORY_STATE",
      memoryKey: "active-story-state",
      importance: 95,
      content: {
        latestChoice: input.latestChoice,
        latestInput: input.latestInput,
        currentScene: input.currentScene,
        currentTask: input.currentTask,
        sourceNodeId: input.nodeId,
      },
    });

    await upsertMemory(tx, {
      projectId: input.projectId,
      actorId: input.actorId,
      nodeId: input.nodeId,
      type: "TASK",
      memoryKey: "active-task",
      importance: 90,
      content: {
        currentTask: input.currentTask,
        sourceNodeId: input.nodeId,
        latestChoice: input.latestChoice,
      },
    });

    await upsertMemory(tx, {
      projectId: input.projectId,
      actorId: input.actorId,
      nodeId: input.nodeId,
      type: "LOCATION",
      memoryKey: "active-location",
      importance: 88,
      content: {
        currentScene: input.currentScene,
        sourceNodeId: input.nodeId,
      },
    });

    await upsertMemory(tx, {
      projectId: input.projectId,
      actorId: input.actorId,
      nodeId: input.nodeId,
      type: "RECENT_CONTEXT",
      memoryKey: `node-${input.nodeId}`,
      importance: 72,
      content: {
        summary: input.memorySummary,
        currentScene: input.currentScene,
        currentTask: input.currentTask,
      },
    });

    await tx.llmCallLog.create({
      data: {
        projectId: input.projectId,
        worldbookVersionId: input.worldbookVersionId,
        worldPromptPackId: input.worldPromptRefs.worldPromptPackId,
        worldPromptModuleKey: input.worldPromptRefs.worldPromptModuleKey,
        worldPromptModuleVersionId: input.worldPromptRefs.worldPromptModuleVersionId,
        promptKey: input.llmLog.promptKey,
        promptVersion: input.llmLog.promptVersion,
        modelName: input.llmLog.modelName,
        providerName: input.llmLog.providerName,
        prompt: input.prompt,
        response: input.response,
        inputTokens: input.llmLog.inputTokens,
        outputTokens: input.llmLog.outputTokens,
        latencyMs: input.llmLog.latencyMs,
        errorType: input.llmLog.errorType,
        errorMessage: input.llmLog.errorMessage,
        generatedFromMetaPromptKey: input.worldPromptRefs.generatedFromMetaPromptKey,
        generatedFromMetaPromptVersion: input.worldPromptRefs.generatedFromMetaPromptVersion,
      },
    });
  });

  await compressMemoryIfNeeded(
    input.projectId,
    input.worldbookVersionId,
    input.actorId,
    input.projectName,
    input.playableActorName,
  );
}

async function upsertMemory(
  tx: Prisma.TransactionClient,
  input: {
    projectId: number;
    actorId: number;
    nodeId: number;
    type: "RECENT_CONTEXT" | "STORY_STATE" | "TASK" | "LOCATION";
    memoryKey: string;
    importance: number;
    content: Prisma.InputJsonValue;
  },
) {
  await tx.memoryEntry.upsert({
    where: {
      projectId_type_memoryKey: {
        projectId: input.projectId,
        type: input.type,
        memoryKey: input.memoryKey,
      },
    },
    update: {
      actorId: input.actorId,
      nodeId: input.nodeId,
      content: input.content,
      importance: input.importance,
      isPermanent: false,
      isCompressed: false,
    },
    create: {
      projectId: input.projectId,
      actorId: input.actorId,
      nodeId: input.nodeId,
      type: input.type,
      memoryKey: input.memoryKey,
      content: input.content,
      importance: input.importance,
      isPermanent: false,
      isCompressed: false,
    },
  });
}

function buildNodeIdempotencyKey(projectId: number, parentNodeId: number, mode: string, actionText: string) {
  const normalized = actionText.trim().replace(/\s+/g, " ");
  const digest = createHash("sha1").update(`${projectId}:${parentNodeId}:${mode}:${normalized}`).digest("hex");
  return `node:${projectId}:${parentNodeId}:${mode}:${digest}`;
}

function toStringArray(value: unknown) {
  if (!Array.isArray(value)) {
    return [];
  }

  return value.filter((item): item is string => typeof item === "string" && item.trim().length > 0);
}

function stringValue(value: unknown) {
  return typeof value === "string" && value.trim().length > 0 ? value : null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function buildWorldPromptRefs(
  runtimeResult: Awaited<ReturnType<typeof executeWorldRuntimeStructuredPrompt>>,
) {
  return {
    worldPromptPackId: runtimeResult.worldPromptPackId ?? null,
    worldPromptModuleKey: runtimeResult.worldPromptModuleKey ?? null,
    worldPromptModuleVersionId: runtimeResult.worldPromptModuleVersionId ?? null,
    generatedFromMetaPromptKey: runtimeResult.generatedFromMetaPromptKey ?? null,
    generatedFromMetaPromptVersion: runtimeResult.generatedFromMetaPromptVersion ?? null,
  };
}

function toJsonObject(value: unknown): Prisma.InputJsonValue {
  if (isRecord(value)) {
    return value as Prisma.InputJsonObject;
  }

  return {} as Prisma.InputJsonObject;
}

function toJsonArray(value: unknown): Prisma.InputJsonValue {
  if (Array.isArray(value)) {
    return value as Prisma.InputJsonArray;
  }

  return [] as Prisma.InputJsonArray;
}
