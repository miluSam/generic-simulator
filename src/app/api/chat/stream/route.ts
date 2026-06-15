/**
 * 核心流式聊天 API
 *
 * POST /api/chat/stream
 *
 * 接收聊天消息和上下文，通过 SSE 流式返回 AI 生成的叙事文本。
 */

import { NextRequest } from "next/server";
import { loadMemoryContext } from "@/lib/memory/service";
import { buildAdvancedNarrative, buildOpeningNarrative } from "@/lib/narrative/engine";
import { safeDecrypt } from "@/lib/crypto";
import prisma from "@/lib/prisma";
import {
  callOpenAiCompatibleModelStreaming,
  renderSkillTemplate,
} from "@/lib/skill/runtime";
import {
  resolveWorldRuntimeSkill,
  type WorldRuntimeSkillResolution,
} from "@/lib/world-skill/service";
import { createFallbackStream } from "@/lib/stream/fallback";
import { encodeSSE, parseSSEStream, type SSEEvent } from "@/lib/stream/sse";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function POST(request: NextRequest) {
  try {
    const body = await request.json();

    const {
      projectId,
      worldbookVersionId,
      messages,
      context,
      memoryContext: providedMemoryContext,
      loopGuard,
      styleGuide,
    } = body as ChatStreamRequest;

    if (!worldbookVersionId || !messages || !Array.isArray(messages) || messages.length === 0) {
      return errorResponse(400, "缺少必要参数：worldbookVersionId 和 messages");
    }

    let resolvedSkill: WorldRuntimeSkillResolution;
    try {
      resolvedSkill = await resolveWorldRuntimeSkill(worldbookVersionId, "NARRATIVE_WRITER");
    } catch {
      return errorResponse(500, "无法解析世界运行技能，请先生成世界技能模块");
    }

    const selectedModel = resolvedSkill.selectedModel;
    if (
      !selectedModel ||
      !selectedModel.isActive ||
      !selectedModel.apiUrl ||
      !safeDecrypt(selectedModel.apiKey)
    ) {
      return createFallbackStreamResponse(context, messages);
    }

    const memoryContext =
      providedMemoryContext ??
      (await loadMemoryContext(projectId, null, {
        query: context.currentScene && context.currentTask
          ? `${context.currentScene} ${context.currentTask}`
          : undefined,
        includeRecent: true,
        includeTask: true,
        includeLocation: true,
      }).catch(() => ({
        permanentMemories: [],
        summaryMemories: [],
        activeStoryState: null,
        recentContext: [],
        activeTask: null,
        activeLocation: null,
      })));

    const systemPrompt = renderSkillTemplate(resolvedSkill.systemPrompt, {
      ...context,
      permanentMemories: memoryContext.permanentMemories,
      summaryMemories: memoryContext.summaryMemories,
      activeStoryState: memoryContext.activeStoryState,
      loopGuard: loopGuard || "避免重复最近两轮已经尝试过的动作、场景和任务结论。",
      styleGuide: styleGuide || "保持连续小说 prose，避免标题、列表和结构化字段。",
      previousProse: context.previousProse || "",
      mode: context.mode || "DIALOGUE",
      actionText:
        context.actionText ||
        (messages[messages.length - 1]?.role === "user"
          ? messages[messages.length - 1].content
          : "继续推进"),
    });

    const fullMessages: Array<{ role: "system" | "user" | "assistant"; content: string }> = [
      { role: "system", content: systemPrompt },
      ...messages.map((message) => ({
        role: message.role as "user" | "assistant",
        content: message.content,
      })),
    ];

    const modelStream = await callOpenAiCompatibleModelStreaming({
      model: selectedModel,
      messages: fullMessages,
      params: resolvedSkill.params,
    });

    return new Response(createClientSSEStream(parseSSEStream(modelStream)), {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
        "X-Accel-Buffering": "no",
      },
    });
  } catch (error) {
    console.error("Chat stream error:", error);
    const message = error instanceof Error ? error.message : String(error);
    return errorResponse(500, message);
  }
}

async function createFallbackStreamResponse(context: ChatStreamContext, messages: ChatMessage[]) {
  const lastUserMessage = messages[messages.length - 1]?.content || "继续推进";

  const narrativeContext = {
    projectName: context.projectName || "未知项目",
    genre: context.genre || "通用题材",
    worldName: context.worldName || "未知世界",
    worldSummary: context.worldSummary || "一个尚待展开的世界",
    worldTone: context.worldTone || null,
    worldBackground: context.worldBackground || null,
    currentScene: context.currentScene || "未知场景",
    currentTask: context.currentTask || "等待新的任务",
    currentTime: context.currentTime || null,
    playableActorName: context.playableActorName || "主控角色",
    playableActorRole: context.playableActorRole || null,
    playableActorBiography: context.playableActorBiography || null,
    actorTags: [],
    regions: [],
    factions: [],
  };

  const draft = context.previousProse
    ? buildAdvancedNarrative(narrativeContext, {
        mode: "DIALOGUE",
        customInput: lastUserMessage,
      })
    : buildOpeningNarrative(narrativeContext);

  return new Response(createFallbackStream(draft.prose), {
    headers: {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
    },
  });
}

function createClientSSEStream(events: AsyncGenerator<SSEEvent>): ReadableStream<Uint8Array> {
  return new ReadableStream({
    async pull(controller) {
      try {
        const { value, done } = await events.next();
        if (done) {
          controller.close();
          return;
        }
        controller.enqueue(encodeSSE(value));
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        controller.enqueue(encodeSSE({ type: "error", message }));
        controller.close();
      }
    },
    cancel() {},
  });
}

function errorResponse(status: number, message: string) {
  return new Response(JSON.stringify({ error: message }), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

type ChatMessage = {
  role: "user" | "assistant";
  content: string;
};

type ChatStreamContext = {
  projectName?: string;
  genre?: string;
  worldName?: string;
  worldSummary?: string;
  worldTone?: string | null;
  worldBackground?: string | null;
  currentScene?: string;
  currentTask?: string;
  currentTime?: string;
  playableActorName?: string;
  playableActorRole?: string | null;
  playableActorBiography?: string | null;
  previousProse?: string;
  mode?: string;
  actionText?: string;
};

type ChatStreamRequest = {
  projectId: number;
  worldbookVersionId: number;
  messages: ChatMessage[];
  context: ChatStreamContext;
  memoryContext?: {
    permanentMemories: unknown[];
    summaryMemories: unknown[];
    activeStoryState: unknown;
  };
  loopGuard?: string;
  styleGuide?: string;
};
