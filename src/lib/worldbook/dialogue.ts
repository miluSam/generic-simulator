import { WorldbookTemplateSchema, type WorldbookTemplate } from "@/lib/worldbook/template";
import { executeStructuredSkill } from "@/lib/skill/runtime";

const worldGenerationSchema = WorldbookTemplateSchema;

export async function generateWorldbookTemplateFromDialogue(input: {
  projectName: string;
  genre: string;
  brief: string;
}) {
  return executeStructuredSkill({
    skillKey: "world_generation_dialogue",
    variables: input,
    schema: worldGenerationSchema,
    fallback: () => buildWorldbookDialogueFallback(input),
  });
}

export function buildWorldbookDialogueFallback(input: {
  projectName: string;
  genre: string;
  brief: string;
}): WorldbookTemplate {
  const headline =
    input.brief
      .split(/[\n。！？]/)
      .map((item) => item.trim())
      .find(Boolean) || `${input.genre}世界的开场冲突`;

  return {
    meta: {
      templateVersion: "1.0.0",
      genre: input.genre || "通用题材",
      language: "zh-CN",
    },
    world: {
      name: `${input.projectName}世界`,
      summary: headline,
      tone: "紧张、连续、可推进",
      background: `${input.genre}题材下的可交互叙事世界`,
      timeScale: "按场景推进",
      geography: ["主场景", "次级场景", "风险场景"],
      factions: ["主角阵营", "对立阵营", "中立势力"],
      rules: [
        {
          key: "推进约束",
          description: "每一轮行动都必须推动信息、关系或任务状态发生变化。",
          priority: "high",
        },
      ],
    },
    playableActor: {
      name: "主控角色",
      role: "局中人",
      biography: input.brief,
      relationshipHints: ["与关键角色存在未解冲突"],
      initialResources: [],
      tags: ["可塑", "有目标"],
    },
    supportingActors: [
      {
        name: "关键对手",
        role: "阻力来源",
        biography: "掌握主线冲突另一端的重要线索。",
        relationshipHints: ["与主控角色存在明确的利益冲突"],
        initialResources: [],
        tags: ["强势"],
      },
    ],
    initialState: {
      location: "主场景",
      task: "先确认第一轮最值得推进的冲突",
      resources: [],
      flags: {
        source: "fallback",
      },
    },
  };
}
