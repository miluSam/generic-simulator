/**
 * 世界观创建对话流式 API
 *
 * POST /api/world-chat/stream
 *
 * 支持两个阶段：
 * - questioning: AI 逐步提问并收集世界观信息
 * - generating: 使用世界观生成技能输出完整模板 JSON
 */

import { NextRequest } from "next/server";
import type { ModelConfig } from "@/generated/prisma";
import prisma from "@/lib/prisma";
import { safeDecrypt } from "@/lib/crypto";
import {
  callOpenAiCompatibleModelStreaming,
  renderSkillTemplate,
  resolvePlatformSkill,
} from "@/lib/skill/runtime";
import { createFallbackStream } from "@/lib/stream/fallback";
import { encodeSSE, parseSSEStream, type SSEEvent } from "@/lib/stream/sse";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

export async function POST(request: NextRequest) {
  try {
    const body = await request.json();
    const {
      projectId,
      messages,
      phase = "questioning",
    } = body as {
      projectId: number;
      messages: Array<{ role: "user" | "assistant"; content: string }>;
      phase: "questioning" | "generating";
    };

    if (!projectId || !messages || !Array.isArray(messages)) {
      return errorResponse(400, "缺少必要参数");
    }

    const project = await prisma.simulationProject.findUnique({
      where: { id: projectId },
      select: { id: true, name: true, genre: true },
    });

    if (!project) {
      return errorResponse(404, "项目不存在");
    }

    const modelConfig = await prisma.modelConfig.findFirst({
      where: { isActive: true },
      orderBy: { updatedAt: "desc" },
    });

    if (!modelConfig || !modelConfig.apiUrl || !safeDecrypt(modelConfig.apiKey)) {
      return createFallbackResponse(project.name, project.genre, phase);
    }

    if (phase === "questioning") {
      return handleQuestioningPhase(modelConfig, project.name, project.genre, messages);
    }

    return handleGeneratingPhase(modelConfig, project.name, project.genre, messages);
  } catch (error) {
    console.error("World chat stream error:", error);
    const message = error instanceof Error ? error.message : String(error);
    return errorResponse(500, message);
  }
}

async function handleQuestioningPhase(
  modelConfig: ModelConfig,
  projectName: string,
  genre: string,
  messages: Array<{ role: "user" | "assistant"; content: string }>,
) {
  const systemPrompt = `你是通用模拟器的世界观构建助手。你的任务是通过友好的对话，逐步了解用户想要创建的世界。
对话规则：
1. 每次只问一个关键问题。
2. 按“题材 -> 背景 -> 主控角色 -> 核心冲突 -> 基调 -> 规则”的顺序逐步补全。
3. 如果用户已经提供充分信息，可以跳过已回答的问题。
4. 当你判断信息足够时，在回复末尾追加 [PHASE:generate]。

当前已知信息：
- 项目名称：${projectName}
- 题材：${genre || "待确认"}

请始终使用中文。`;

  const fullMessages: Array<{ role: "system" | "user" | "assistant"; content: string }> = [
    { role: "system", content: systemPrompt },
    ...messages.map((message) => ({
      role: message.role as "user" | "assistant",
      content: message.content,
    })),
  ];

  if (messages.length === 0) {
    const welcome =
      "你好，我来帮你搭一个可以直接拿来跑剧情的世界观。\n\n先告诉我，你想做什么题材？比如现代都市、赛博朋克、宫廷权谋、悬疑调查、末日生存都可以。";
    const stream = createFallbackStream(welcome);
    return new Response(stream, {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
    });
  }

  try {
    const modelStream = await callOpenAiCompatibleModelStreaming({
      model: modelConfig,
      messages: fullMessages,
      params: null,
    });

    return new Response(createClientSSEStream(parseSSEStream(modelStream)), {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
        "X-Accel-Buffering": "no",
      },
    });
  } catch {
    return createFallbackResponse(projectName, genre, "questioning");
  }
}

async function handleGeneratingPhase(
  modelConfig: ModelConfig,
  projectName: string,
  genre: string,
  messages: Array<{ role: "user" | "assistant"; content: string }>,
) {
  const userInputs = messages
    .filter((message) => message.role === "user")
    .map((message) => message.content)
    .join("\n\n");

  const resolved = await resolvePlatformSkill("world_generation_dialogue");
  const systemPrompt = resolved.systemPrompt;
  const userPrompt = renderSkillTemplate(resolved.userPrompt, {
    projectName,
    genre,
    brief: userInputs,
  });

  const fullMessages: Array<{ role: "system" | "user" | "assistant"; content: string }> = [
    { role: "system", content: systemPrompt },
    { role: "user", content: userPrompt },
  ];

  try {
    const modelStream = await callOpenAiCompatibleModelStreaming({
      model: modelConfig,
      messages: fullMessages,
      params: resolved.params,
    });

    return new Response(createClientSSEStream(parseSSEStream(modelStream)), {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
    });
  } catch {
    return createFallbackResponse(projectName, genre, "generating");
  }
}

async function createFallbackResponse(
  projectName: string,
  genre: string,
  phase: "questioning" | "generating",
) {
  if (phase === "questioning") {
    const text =
      "好的，我们先从题材入手。你希望这是一个什么类型的世界？也可以直接把你已有的设定全文贴给我。";
    const stream = createFallbackStream(text);
    return new Response(stream, {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
    });
  }

  const { buildWorldbookDialogueFallback } = await import("@/lib/worldbook/dialogue");
  const template = buildWorldbookDialogueFallback({
    projectName,
    genre: genre || "通用题材",
    brief: "用户在对话中描述了一个待落地的世界观。",
  });

  return new Response(createFallbackStream(JSON.stringify(template, null, 2)), {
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
