import { z } from "zod";
import type { Prisma } from "@/generated/prisma";
import { parseWorldbookTemplate, type WorldbookTemplate } from "@/lib/worldbook/template";

const BriefWorldbookSchema = z.object({
  worldName: z.string().min(1, "世界名称不能为空"),
  worldSummary: z.string().min(1, "世界简介不能为空"),
  worldTone: z.string().min(1, "叙事基调不能为空"),
  worldBackground: z.string().min(1, "时代背景不能为空"),
  currentLocation: z.string().min(1, "初始地点不能为空"),
  currentTask: z.string().min(1, "初始任务不能为空"),
  playableActorName: z.string().min(1, "主控角色名称不能为空"),
  playableActorRole: z.string().min(1, "主控角色身份不能为空"),
  playableActorBiography: z.string().min(1, "主控角色背景不能为空"),
  sourceBrief: z.string().min(1, "至少需要一段世界观设定说明"),
  genre: z.string().optional(),
  timeScale: z.string().optional(),
  geographyText: z.string().optional(),
  factionsText: z.string().optional(),
  rulesText: z.string().optional(),
  actorTagsText: z.string().optional(),
});

export type BriefWorldbookInput = z.infer<typeof BriefWorldbookSchema>;

export type WorldbookCreationSeed = {
  worldbook: {
    name: string;
    sourceType: "TEMPLATE_JSON" | "TEXT_BRIEF";
    summary: string;
    rules: Prisma.InputJsonValue;
    regions: Prisma.InputJsonValue;
    factions: Prisma.InputJsonValue;
    economy: Prisma.InputJsonValue;
    rawDefinition: Prisma.InputJsonValue;
  };
  playableActor: {
    name: string;
    role: string;
    biography: string;
    profile: Prisma.InputJsonValue;
    resources: Prisma.InputJsonValue;
  };
  supportingActors: Array<{
    name: string;
    role: string;
    biography: string;
    profile: Prisma.InputJsonValue;
    resources: Prisma.InputJsonValue;
  }>;
  initialState: {
    currentScene: string;
    currentTask: string;
    currentTime: string;
    globalState: Prisma.InputJsonValue;
    resourceState: Prisma.InputJsonValue;
  };
};

export function parseBriefWorldbookInput(input: unknown): BriefWorldbookInput {
  return BriefWorldbookSchema.parse(input);
}

export function parseWorldbookTemplateJson(input: string): WorldbookTemplate {
  let parsed: unknown;

  try {
    parsed = JSON.parse(input);
  } catch {
    throw new Error("模板 JSON 解析失败，请检查格式是否正确");
  }

  return parseWorldbookTemplate(parsed);
}

export function buildWorldbookSeedFromTemplate(template: WorldbookTemplate): WorldbookCreationSeed {
  return {
    worldbook: {
      name: template.world.name,
      sourceType: "TEMPLATE_JSON",
      summary: template.world.summary,
      rules: template.world.rules satisfies Prisma.InputJsonValue,
      regions: template.world.geography satisfies Prisma.InputJsonValue,
      factions: template.world.factions satisfies Prisma.InputJsonValue,
      economy: template.initialState.resources satisfies Prisma.InputJsonValue,
      rawDefinition: template satisfies Prisma.InputJsonValue,
    },
    playableActor: {
      name: template.playableActor.name,
      role: template.playableActor.role,
      biography: template.playableActor.biography,
      profile: {
        relationshipHints: template.playableActor.relationshipHints,
        tags: template.playableActor.tags,
        genre: template.meta.genre,
      } satisfies Prisma.InputJsonValue,
      resources: template.playableActor.initialResources satisfies Prisma.InputJsonValue,
    },
    supportingActors: template.supportingActors.map((actor) => ({
      name: actor.name,
      role: actor.role,
      biography: actor.biography,
      profile: {
        relationshipHints: actor.relationshipHints,
        tags: actor.tags,
      } satisfies Prisma.InputJsonValue,
      resources: actor.initialResources satisfies Prisma.InputJsonValue,
    })),
    initialState: {
      currentScene: template.initialState.location,
      currentTask: template.initialState.task,
      currentTime: template.world.timeScale,
      globalState: {
        worldTone: template.world.tone,
        worldBackground: template.world.background,
        flags: template.initialState.flags,
      } satisfies Prisma.InputJsonValue,
      resourceState: template.initialState.resources satisfies Prisma.InputJsonValue,
    },
  };
}

export function buildWorldbookSeedFromBrief(input: BriefWorldbookInput): WorldbookCreationSeed {
  const parsed = parseBriefWorldbookInput(input);
  const geography = splitByLineOrComma(parsed.geographyText);
  const factions = splitByLineOrComma(parsed.factionsText);
  const rules = splitByLineOrComma(parsed.rulesText).map((description, index) => ({
    key: `rule_${index + 1}`,
    description,
    priority: "medium" as const,
  }));
  const actorTags = splitByLineOrComma(parsed.actorTagsText);

  return {
    worldbook: {
      name: parsed.worldName,
      sourceType: "TEXT_BRIEF",
      summary: parsed.worldSummary,
      rules,
      regions: geography,
      factions,
      economy: [],
      rawDefinition: {
        sourceBrief: parsed.sourceBrief,
        genre: parsed.genre || null,
        worldTone: parsed.worldTone,
        worldBackground: parsed.worldBackground,
      } satisfies Prisma.InputJsonValue,
    },
    playableActor: {
      name: parsed.playableActorName,
      role: parsed.playableActorRole,
      biography: parsed.playableActorBiography,
      profile: {
        tags: actorTags,
        sourceBrief: parsed.sourceBrief,
      } satisfies Prisma.InputJsonValue,
      resources: [] satisfies Prisma.InputJsonValue,
    },
    supportingActors: [],
    initialState: {
      currentScene: parsed.currentLocation,
      currentTask: parsed.currentTask,
      currentTime: parsed.timeScale || "按场景推进",
      globalState: {
        worldTone: parsed.worldTone,
        worldBackground: parsed.worldBackground,
        sourceBrief: parsed.sourceBrief,
      } satisfies Prisma.InputJsonValue,
      resourceState: [] satisfies Prisma.InputJsonValue,
    },
  };
}

function splitByLineOrComma(value?: string) {
  if (!value) {
    return [];
  }

  return value
    .split(/[\n,，]/)
    .map((item) => item.trim())
    .filter(Boolean);
}
