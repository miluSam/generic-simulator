/**
 * 世界创建对话流式 API
 *
 * POST /api/world-chat/stream
 *
 * 支持两个阶段：
 * - questioning: AI 逐步提问收集世界观信息
 * - generating: 使用 world_generation_dialogue prompt 生成完整模板 JSON
 */

import { NextRequest } from "next/server";
import { callOpenAiCompatibleModelStreaming } from "@/lib/prompt/runtime";
import { resolvePlatformPrompt, renderPromptTemplate } from "@/lib/prompt/runtime";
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

    // 加载项目信息
    const project = await prisma.simulationProject.findUnique({
      where: { id: projectId },
      select: { id: true, name: true, genre: true },
    });

    if (!project) {
      return errorResponse(404, "项目不存在");
    }

    // 查找可用的模型
    const modelConfig = await prisma.modelConfig.findFirst({
      where: { isActive: true },
      orderBy: { updatedAt: "desc" },
    });

    if (!modelConfig || !modelConfig.apiUrl || !safeDecrypt(modelConfig.apiKey)) {
      // 无可用模型，返回 fallback
      return createFallbackResponse(project.name, project.genre, phase);
    }

    if (phase === "questioning") {
      return handleQuestioningPhase(modelConfig, project.name, project.genre, messages);
    } else {
      return handleGeneratingPhase(modelConfig, project.name, project.genre, messages);
    }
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
  // 构建系统提示
  const systemPrompt = `你是通用模拟器的世界观构建助手。你的任务是通过友好的对话，逐步了解用户想要创建的世界。

对话规则：
1. 每次只问一个问题，不要一次问太多。
2. 按以下顺序提问：题材类型 → 世界观规模与背景 → 主控角色（名字、身份、背景） → 核心冲突 → 叙事基调 → 关键规则 → 补充细节。
3. 如果用户提供了大量信息，灵活跳过已回答的问题。
4. 用户也可以随时上传文件或粘贴完整的设定文本——收到后直接确认并进入生成阶段。
5. 当你认为信息足够（通常 5-8 轮对话后），在回复末尾加上标记 [PHASE:generate]，系统会自动切换到生成模式。

当前已知信息：
- 项目名称：${projectName}
- 题材类型：${genre || "待确认"}

风格：友好、专业、引导性强。用中文交流。`;

  const fullMessages: Array<{ role: "system" | "user" | "assistant"; content: string }> = [
    { role: "system", content: systemPrompt },
    ...messages.map((msg) => ({
      role: msg.role as "user" | "assistant",
      content: msg.content,
    })),
  ];

  // 如果是第一轮对话，添加初始提问
  if (messages.length === 0) {
    fullMessages.push({
      role: "assistant",
      content: `你好！我来帮你构建一个独特的世界观。\n\n首先，你想创建一个什么题材的世界？比如：赛博朋克、古代宫廷、末日废土、现代悬疑、奇幻冒险...`,
    });
    // 第一轮直接返回问候语，不需要调用 LLM
    const stream = createFallbackStream(
      `你好！我来帮你构建一个独特的世界观。\n\n首先，你想创建一个什么题材的世界？比如：赛博朋克、古代宫廷、末日废土、现代悬疑、奇幻冒险...`,
    );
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
  // 从对话历史中提取所有用户输入作为 brief
  const userInputs = messages
    .filter((msg) => msg.role === "user")
    .map((msg) => msg.content)
    .join("\n\n");

  // 使用 world_generation_dialogue prompt
  const resolved = await resolvePlatformPrompt("world_generation_dialogue");
  const systemPrompt = resolved.systemPrompt;
  const userPrompt = renderPromptTemplate(resolved.userPrompt, {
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

    const eventStream = parseSSEStream(modelStream);
    const outputStream = createClientSSEStream(eventStream);

    return new Response(outputStream, {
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

/**
 * Fallback 响应
 */
async function createFallbackResponse(
  projectName: string,
  genre: string,
  phase: "questioning" | "generating",
) {
  if (phase === "questioning") {
    const text = `好的，让我来帮你构建这个世界。\n\n首先，请告诉我你想创建什么题材的世界？比如赛博朋克、古代宫廷、末日废土...`;
    const stream = createFallbackStream(text);
    return new Response(stream, {
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
    });
  }

  // generating phase fallback
  const { buildWorldbookDialogueFallback } = await import("@/lib/worldbook/dialogue");
  const template = buildWorldbookDialogueFallback({
    projectName,
    genre: genre || "通用题材",
    brief: "用户在对话中描述的世界",
  });
  const json = JSON.stringify(template, null, 2);
  const stream = createFallbackStream(json);
  return new Response(stream, {
    headers: {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
    },
  });
}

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
    cancel() {},
  });
}

function errorResponse(status: number, message: string) {
  return new Response(JSON.stringify({ error: message }), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}