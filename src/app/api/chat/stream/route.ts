/**
 * 核心流式聊天 API
 *
 * POST /api/chat/stream
 *
 * 接收聊天消息和上下文，通过 SSE 流式返回 AI 生成的叙事文本。
 * 这是整个聊天系统的唯一流式端点，游戏内聊天和世界创建聊天都通过此路由。
 */

import { NextRequest } from "next/server";
import { callOpenAiCompatibleModelStreaming } from "@/lib/prompt/runtime";
import { resolveWorldRuntimePrompt, type WorldRuntimePromptResolution } from "@/lib/world-prompt/service";
import { loadMemoryContext } from "@/lib/memory/service";
import { renderPromptTemplate } from "@/lib/prompt/runtime";
import { parseSSEStream, encodeSSE, type SSEEvent } from "@/lib/stream/sse";
import { createFallbackStream } from "@/lib/stream/fallback";
import { safeDecrypt } from "@/lib/crypto";
import prisma from "@/lib/prisma";
import type { ModelConfig } from "@/generated/prisma";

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

    // 1. 解析世界运行时 Prompt
    let resolvedPrompt: WorldRuntimePromptResolution;
    try {
      resolvedPrompt = await resolveWorldRuntimePrompt(worldbookVersionId, "NARRATIVE_WRITER");
    } catch {
      return errorResponse(500, "无法解析世界运行时 Prompt，请先生成世界 Prompt 模块");
    }

    const selectedModel = resolvedPrompt.selectedModel;
    if (!selectedModel || !selectedModel.isActive || !selectedModel.apiUrl || !safeDecrypt(selectedModel.apiKey)) {
      // 模型不可用，返回 fallback 流
      return createFallbackStreamResponse(context, messages);
    }

    // 2. 加载记忆上下文（如果客户端未提供）
    const memoryContext = providedMemoryContext ?? await loadMemoryContext(projectId).catch(() => ({
      permanentMemories: [],
      summaryMemories: [],
      activeStoryState: null,
    }));

    // 3. 渲染 system prompt 模板
    const systemPrompt = renderPromptTemplate(resolvedPrompt.systemPrompt, {
      ...context,
      permanentMemories: memoryContext.permanentMemories,
      summaryMemories: memoryContext.summaryMemories,
      activeStoryState: memoryContext.activeStoryState,
      loopGuard: loopGuard || "避免重复最近两轮已经尝试过的动作、场景和任务结论。",
      styleGuide: styleGuide || "保持连续小说 prose，避免标题、列表和结构化字段。",
      previousProse: context.previousProse || "",
      mode: context.mode || "DIALOGUE",
      actionText: context.actionText || (messages[messages.length - 1]?.role === "user" ? messages[messages.length - 1].content : "继续推进"),
    });

    // 4. 构建完整消息数组
    const fullMessages: Array<{ role: "system" | "user" | "assistant"; content: string }> = [
      { role: "system", content: systemPrompt },
      ...messages.map((msg) => ({
        role: msg.role as "user" | "assistant",
        content: msg.content,
      })),
    ];

    // 5. 调用流式模型
    const modelStream = await callOpenAiCompatibleModelStreaming({
      model: selectedModel,
      messages: fullMessages,
      params: resolvedPrompt.params,
    });

    // 6. 解析 SSE 并编码为客户端格式
    const eventStream = parseSSEStream(modelStream);
    const outputStream = createClientSSEStream(eventStream);

    return new Response(outputStream, {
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

/**
 * 创建 fallback 流式响应
 */
async function createFallbackStreamResponse(
  context: ChatStreamContext,
  messages: ChatMessage[],
) {
  // 从 narrative engine 获取 fallback 文本
  const { buildAdvancedNarrative, buildOpeningNarrative } = await import("@/lib/narrative/engine");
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

  const fallbackStream = createFallbackStream(draft.prose);

  return new Response(fallbackStream, {
    headers: {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
    },
  });
}

/**
 * 将异步 SSE 事件流转换为客户端可消费的 ReadableStream
 */
function createClientSSEStream(
  events: AsyncGenerator<SSEEvent>,
): ReadableStream<Uint8Array> {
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
    cancel() {
      // 取消时无需额外清理
    },
  });
}

function errorResponse(status: number, message: string) {
  return new Response(JSON.stringify({ error: message }), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

// ----- 类型定义 -----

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