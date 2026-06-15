/**
 * 选项生成 API
 *
 * POST /api/chat/choices
 *
 * 在正文流式输出完成后调用，使用 CHOICE_GENERATOR 模块生成结构化选项。
 * 这是一个非流式端点，返回 JSON。
 */

import { NextRequest } from "next/server";
import { executeWorldRuntimeStructuredPrompt } from "@/lib/world-prompt/service";
import { z } from "zod";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

const choiceOptionSchema = z.object({
  id: z.string(),
  label: z.string(),
  intent: z.string(),
  difficulty: z.string(),
});

const choiceGeneratorSchema = z.array(choiceOptionSchema).min(1);

export async function POST(request: NextRequest) {
  try {
    const body = await request.json();
    const { worldbookVersionId, currentScene, currentTask, summary } = body as {
      worldbookVersionId: number;
      currentScene: string;
      currentTask: string;
      summary: string;
    };

    if (!worldbookVersionId) {
      return Response.json(
        { error: "缺少 worldbookVersionId" },
        { status: 400 },
      );
    }

    const result = await executeWorldRuntimeStructuredPrompt({
      worldbookVersionId,
      moduleKey: "CHOICE_GENERATOR",
      variables: {
        currentScene: currentScene || "未知场景",
        currentTask: currentTask || "未知任务",
        summary: summary || "剧情推进",
      },
      schema: choiceGeneratorSchema,
      fallback: () => buildDefaultChoices(currentScene, currentTask),
    });

    return Response.json(result.data);
  } catch (error) {
    console.error("Generate choices error:", error);
    // 出错时返回默认选项
    return Response.json(buildDefaultChoices("未知场景", "未知任务"));
  }
}

function buildDefaultChoices(currentScene: string, currentTask: string) {
  return [
    {
      id: "observe",
      label: `留在${currentScene}继续观察，拆解"${currentTask}"里的关键线索`,
      intent: "观察",
      difficulty: "低",
    },
    {
      id: "engage",
      label: `主动接触相关人物，尝试为"${currentTask}"打开突破口`,
      intent: "交涉",
      difficulty: "中",
    },
    {
      id: "risk",
      label: `冒险深入推进，以更激烈的方式逼近"${currentTask}"`,
      intent: "冒险",
      difficulty: "高",
    },
  ];
}