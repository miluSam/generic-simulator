"use server";

import { revalidatePath } from "next/cache";
import prisma from "@/lib/prisma";
import { compressMemoryIfNeeded } from "@/lib/memory/service";
import { embedMemoryEntryAsync, indexNarrativeSegmentAsync } from "@/lib/vector/memory-service";
import type { Prisma } from "@/generated/prisma";

export type ChatPersistParams = {
  projectId: number;
  worldbookVersionId: number;
  actorId: number;
  parentNodeId: number | null;
  userMessage: string;
  assistantResponse: string;
  narrativeState: {
    currentScene: string;
    currentTask: string;
    currentTime: string;
  };
  choiceSet: Array<{
    id: string;
    label: string;
    intent: string;
    difficulty: string;
  }>;
  projectName: string;
  playableActorName: string;
  /** 是否为开场（新建叙事节点） */
  isStart?: boolean;
};

export type ChatPersistResult = {
  nodeId: number;
  narrativeState: {
    currentScene: string;
    currentTask: string;
    currentTime: string;
  };
};

export async function persistChatTurnAction(
  params: ChatPersistParams,
): Promise<ChatPersistResult> {
  const {
    projectId,
    worldbookVersionId,
    actorId,
    parentNodeId,
    userMessage,
    assistantResponse,
    narrativeState,
    choiceSet,
    projectName,
    playableActorName,
    isStart,
  } = params;

  const nodeType = isStart ? "START" : "DIALOGUE";
  const mode = "DIALOGUE";

  // 获取当前状态（用于构建 state delta）
  const latestState = await prisma.simulationState.findFirst({
    where: { projectId },
    orderBy: { createdAt: "desc" },
  });

  const sceneChanged = latestState?.currentScene !== narrativeState.currentScene;
  const taskChanged = latestState?.currentTask !== narrativeState.currentTask;

  const node = await prisma.narrativeNode.create({
    data: {
      projectId,
      worldbookVersionId,
      parentId: parentNodeId,
      actorId,
      nodeType,
      mode,
      status: "COMPLETED",
      inputText: userMessage,
      selectedChoice: null,
      choiceSet: choiceSet,
      planningData: {
        summary: assistantResponse.slice(0, 200),
      },
      stateDelta: {
        sceneChanged,
        taskChanged,
        roundAdvanced: true,
      },
      idempotencyKey: `${projectId}:${parentNodeId || "start"}:${mode}:${Date.now()}`,
    },
  });

  // 创建叙事段落
  await prisma.narrativeSegment.create({
    data: {
      nodeId: node.id,
      prose: assistantResponse,
      structured: {
        summary: assistantResponse.slice(0, 200),
        currentScene: narrativeState.currentScene,
        currentTask: narrativeState.currentTask,
      },
    },
  });

  // 创建新的模拟状态
  const newState = await prisma.simulationState.create({
    data: {
      projectId,
      worldbookId: latestState?.worldbookId ?? null,
      worldbookVersionId,
      currentScene: narrativeState.currentScene,
      currentTask: narrativeState.currentTask,
      currentTime: narrativeState.currentTime,
      globalState: (latestState?.globalState as Prisma.InputJsonValue) ?? {},
      resourceState: (latestState?.resourceState as Prisma.InputJsonValue) ?? [],
    },
  });

  // 更新记忆
  await upsertMemory(projectId, actorId, node.id, "STORY_STATE", "active-story-state", 95, {
    latestChoice: null,
    latestInput: userMessage,
    currentScene: narrativeState.currentScene,
    currentTask: narrativeState.currentTask,
    sourceNodeId: node.id,
  });

  await upsertMemory(projectId, actorId, node.id, "TASK", "active-task", 90, {
    currentTask: narrativeState.currentTask,
    sourceNodeId: node.id,
    latestChoice: null,
  });

  await upsertMemory(projectId, actorId, node.id, "LOCATION", "active-location", 88, {
    currentScene: narrativeState.currentScene,
    sourceNodeId: node.id,
  });

  await upsertMemory(projectId, actorId, node.id, "RECENT_CONTEXT", `node-${node.id}`, 72, {
    summary: `${playableActorName}推进到${narrativeState.currentScene}，当前要处理：${narrativeState.currentTask}`,
    currentScene: narrativeState.currentScene,
    currentTask: narrativeState.currentTask,
  });

  // 创建 LLM 调用日志
  await prisma.llmCallLog.create({
    data: {
      projectId,
      worldbookVersionId,
      skillKey: "chat.narrative",
      skillVersion: 1,
      modelName: "chat-stream",
      providerName: "generic-simulator",
      skill: userMessage,
      response: assistantResponse.slice(0, 500),
      inputTokens: null,
      outputTokens: null,
      latencyMs: 0,
      errorType: null,
      errorMessage: null,
    },
  });

  // 记忆压缩
  await compressMemoryIfNeeded(
    projectId,
    worldbookVersionId,
    actorId,
    projectName,
    playableActorName,
  );

  // Fire-and-forget: embed the created memories and narrative segment
  const createdMemories = await prisma.memoryEntry.findMany({
    where: { projectId, nodeId: node.id },
  });
  for (const mem of createdMemories) {
    embedMemoryEntryAsync(mem);
  }
  indexNarrativeSegmentAsync(projectId, node.id, assistantResponse);

  // 首次创建叙事节点时，更新项目状态
  if (isStart) {
    await prisma.simulationProject.update({
      where: { id: projectId },
      data: { status: "ACTIVE" },
    });
  }

  revalidatePath(`/projects/${projectId}`);

  return {
    nodeId: node.id,
    narrativeState: {
      currentScene: newState.currentScene || narrativeState.currentScene,
      currentTask: newState.currentTask || narrativeState.currentTask,
      currentTime: newState.currentTime || narrativeState.currentTime,
    },
  };
}

async function upsertMemory(
  projectId: number,
  actorId: number,
  nodeId: number,
  type: "RECENT_CONTEXT" | "STORY_STATE" | "TASK" | "LOCATION",
  memoryKey: string,
  importance: number,
  content: Prisma.InputJsonValue,
) {
  await prisma.memoryEntry.upsert({
    where: {
      projectId_type_memoryKey: {
        projectId,
        type,
        memoryKey,
      },
    },
    update: {
      actorId,
      nodeId,
      content,
      importance,
      isPermanent: false,
      isCompressed: false,
    },
    create: {
      projectId,
      actorId,
      nodeId,
      type,
      memoryKey,
      content,
      importance,
      isPermanent: false,
      isCompressed: false,
    },
  });
}
